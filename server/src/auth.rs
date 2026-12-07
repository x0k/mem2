//! Authentication for the HTTP surface.
//!
//! Three modes share one entry point, [`Authenticator::authenticate`]:
//!
//! - `static` compares one bearer token (`MEM2_TOKEN`);
//! - `oidc` verifies an Authelia/Keycloak-style JWT against the issuer's JWKS;
//! - `forward-auth` trusts Authelia's `Remote-User` header, but only when the
//!   request comes from a configured proxy address.
//!
//! Every successful mode produces the same [`Principal`], so the rest of the
//! service never has to branch on how a request was authenticated.
//!
//! The static comparison still lives here, and still uses `subtle`, because the
//! rule "a token check is never a plain `==`" should not depend on which mode is
//! configured.

use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::http::{HeaderMap, HeaderValue, header};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jsonwebtoken::jwk::{Jwk, JwkSet};
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header};
use serde::Deserialize;
use subtle::ConstantTimeEq;
use tokio::sync::Mutex;

use crate::config::{AuthMode, Config};

/// The identity every static-token request maps to.
pub const DEFAULT_USER_ID: &str = "default";

/// Bounds a principal id before it reaches a database column or a log line.
const MAX_ID_CHARS: usize = 256;

/// How long a fetched JWKS document is trusted before it is fetched again.
const JWKS_TTL: Duration = Duration::from_secs(3_600);

/// The minimum gap between forced refreshes triggered by an unknown `kid`. Without
/// it, unauthenticated requests with invented key ids could make mem2 hammer the
/// identity provider.
const JWKS_MIN_REFRESH: Duration = Duration::from_secs(30);

/// A bound on one discovery or JWKS call, so a dead identity provider cannot
/// hold an authentication request for the whole request timeout.
const JWKS_TIMEOUT: Duration = Duration::from_secs(10);

/// Who made the request. `issuer` is the authority that vouched for `id`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Principal {
    pub id: String,
    pub issuer: String,
    pub display_name: String,
}

/// A failed authentication, mapped to an HTTP status by the middleware.
///
/// The message is deliberately coarse: clients learn "unauthorized" or "identity
/// provider unavailable", never which byte of a token was wrong.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthError {
    Unauthorized(&'static str),
    Unavailable(&'static str),
}

impl AuthError {
    pub fn message(self) -> &'static str {
        match self {
            Self::Unauthorized(message) | Self::Unavailable(message) => message,
        }
    }
}

/// The configured authentication backend.
#[derive(Clone)]
pub struct Authenticator {
    backend: Backend,
}

#[derive(Clone)]
enum Backend {
    Static { token: Arc<str> },
    Oidc(Arc<OidcAuthenticator>),
    ForwardAuth { trusted_proxies: Arc<Vec<IpAddr>> },
}

impl Authenticator {
    /// Builds the backend selected by [`Config::auth_mode`].
    ///
    /// Configuration validation has already proved that the fields this mode
    /// needs are present; the fallbacks keep a malformed hand-built `Config`
    /// failing closed rather than panicking.
    pub fn from_config(cfg: &Config) -> Self {
        let backend = match cfg.auth_mode {
            AuthMode::Static => Backend::Static {
                token: Arc::from(cfg.static_token().unwrap_or_default()),
            },
            AuthMode::Oidc => Backend::Oidc(Arc::new(OidcAuthenticator::remote(
                cfg.oidc_issuer.clone().unwrap_or_default(),
                cfg.oidc_audience.clone().unwrap_or_default(),
            ))),
            AuthMode::ForwardAuth => Backend::ForwardAuth {
                trusted_proxies: Arc::new(cfg.trusted_proxies.clone()),
            },
        };
        Self { backend }
    }

    /// Authenticates one request. `peer` is the socket address the request
    /// actually arrived from, not `X-Forwarded-For`: forward-auth trusts a proxy
    /// address, and a header claiming an address is just another header.
    pub async fn authenticate(
        &self,
        headers: &HeaderMap,
        peer: Option<IpAddr>,
    ) -> Result<Principal, AuthError> {
        match &self.backend {
            Backend::Static { token } => {
                let presented = bearer_token(headers)?;
                if !token.is_empty() && matches(token, presented) {
                    Ok(Principal {
                        id: DEFAULT_USER_ID.to_string(),
                        issuer: "static".to_string(),
                        display_name: DEFAULT_USER_ID.to_string(),
                    })
                } else {
                    Err(AuthError::Unauthorized("invalid token"))
                }
            }
            Backend::Oidc(oidc) => oidc.verify(bearer_token(headers)?).await,
            Backend::ForwardAuth { trusted_proxies } => {
                let trusted = peer.is_some_and(|peer| trusted_proxies.contains(&peer));
                if !trusted {
                    return Err(AuthError::Unauthorized(
                        "request did not come from a trusted proxy",
                    ));
                }
                let user = header_str(headers, "remote-user")
                    .ok_or(AuthError::Unauthorized("missing Remote-User header"))?;
                if !valid_id(user) {
                    return Err(AuthError::Unauthorized("invalid Remote-User header"));
                }
                let display_name = header_str(headers, "remote-name")
                    .or_else(|| header_str(headers, "remote-email"))
                    .unwrap_or(user)
                    .to_string();
                Ok(Principal {
                    id: user.to_string(),
                    issuer: "forward-auth".to_string(),
                    display_name,
                })
            }
        }
    }

    /// A concrete JWKS lets authentication be tested without a network or an
    /// identity provider. Only tests call this.
    #[cfg(test)]
    pub(crate) fn oidc_for_tests(issuer: &str, audience: &str) -> Self {
        let jwks: JwkSet =
            serde_json::from_str(TEST_JWKS).expect("the embedded test JWKS is valid");
        Self {
            backend: Backend::Oidc(Arc::new(OidcAuthenticator {
                issuer: issuer.to_string(),
                audience: audience.to_string(),
                source: KeySource::Static(jwks),
                cache: Mutex::new(KeyCache::default()),
            })),
        }
    }
}

/// True when `presented` is exactly `expected`.
///
/// Lengths differ, this returns false without looking at the contents; `subtle`
/// already handles that, and both branches take the same time for a given pair.
pub fn matches(expected: &str, presented: &str) -> bool {
    expected.as_bytes().ct_eq(presented.as_bytes()).into()
}

/// Requires `Authorization: Bearer <token>`, with the scheme matched
/// case-insensitively as HTTP defines it. A bare token is rejected: it is not a
/// valid credentials form, and accepting it made every proxy and client agree on
/// an accidental format. The value is not trimmed, so a padded token is a
/// different token rather than an accidental match.
pub(crate) fn bearer_token(headers: &HeaderMap) -> Result<&str, AuthError> {
    let value = headers
        .get(header::AUTHORIZATION)
        .ok_or(AuthError::Unauthorized("missing Authorization header"))?
        .to_str()
        .map_err(|_| AuthError::Unauthorized("unreadable Authorization header"))?;
    let (scheme, token) = value
        .split_once(' ')
        .ok_or(AuthError::Unauthorized("invalid Authorization header"))?;
    if !scheme.eq_ignore_ascii_case("Bearer") || token.is_empty() {
        return Err(AuthError::Unauthorized("invalid Authorization header"));
    }
    Ok(token)
}

/// The browser's session cookie. Its value is an opaque, high-entropy session
/// id; the server stores only its SHA-256, so a database leak does not hand out
/// working sessions. `HttpOnly` keeps it out of `document.cookie`, and the
/// `__Host-` prefix stops a sibling subdomain from shadowing it with a `Domain`
/// cookie of the same name.
pub(crate) const SESSION_COOKIE: &str = "__Host-mem2_session";

/// The header carrying the session-bound CSRF token. The token is not a
/// credential: it proves that a script on this origin made the request, because
/// a cross-site form cannot set a custom header.
pub(crate) const CSRF_HEADER: &str = "x-mem2-csrf";

/// True when the `X-Mem2-CSRF` header hashes to the session's stored value. The
/// comparison is constant-time so a mismatch does not leak the hash byte by byte.
pub(crate) fn csrf_matches(expected_hash: &str, headers: &HeaderMap) -> bool {
    let Some(presented) = headers
        .get(CSRF_HEADER)
        .and_then(|value| value.to_str().ok())
        .filter(|value| !value.is_empty())
    else {
        return false;
    };
    matches(expected_hash, &crate::store::hash_secret(presented))
}

/// A `Set-Cookie` value for the browser session. There is no `Max-Age`: the
/// cookie ends with the browser session, while the server row enforces both the
/// idle and absolute deadlines.
pub(crate) fn session_cookie(id: &str) -> HeaderValue {
    let value = format!(
        "{SESSION_COOKIE}={}; HttpOnly; Secure; SameSite=Strict; Path=/",
        URL_SAFE_NO_PAD.encode(id)
    );
    HeaderValue::from_str(&value).expect("a base64url session id is a valid cookie value")
}

/// A `Set-Cookie` value that removes the browser session immediately.
pub(crate) fn clear_session_cookie() -> HeaderValue {
    HeaderValue::from_str(&format!(
        "{SESSION_COOKIE}=; HttpOnly; Secure; SameSite=Strict; Path=/; Max-Age=0"
    ))
    .expect("the clearing cookie is a valid header value")
}

/// The opaque session id from the request's cookie, decoded and bounded before
/// it reaches the store. The id is not a credential in itself: the server only
/// accepts one that hashes to a live row.
pub(crate) fn session_id(headers: &HeaderMap) -> Option<String> {
    let encoded = cookie_value(headers, SESSION_COOKIE)?;
    let bytes = URL_SAFE_NO_PAD.decode(encoded).ok()?;
    let id = String::from_utf8(bytes).ok()?;
    (!id.is_empty() && id.len() <= 256).then_some(id)
}

fn cookie_value<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| {
            let (key, value) = pair.trim().split_once('=')?;
            (key == name).then_some(value)
        })
        .next()
}

fn header_str<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.chars().count() <= MAX_ID_CHARS && id.chars().all(|c| !c.is_control())
}

struct OidcAuthenticator {
    issuer: String,
    audience: String,
    source: KeySource,
    cache: Mutex<KeyCache>,
}

enum KeySource {
    /// Fetch `/.well-known/openid-configuration`, then its `jwks_uri`.
    Remote {
        client: reqwest::Client,
        discovery_url: String,
    },
    /// A fixed set, used by tests.
    #[cfg(test)]
    Static(JwkSet),
}

#[derive(Default)]
struct KeyCache {
    keys: Option<JwkSet>,
    fetched: Option<Instant>,
    jwks_uri: Option<String>,
}

impl OidcAuthenticator {
    fn remote(issuer: String, audience: String) -> Self {
        let discovery_url = format!(
            "{}/.well-known/openid-configuration",
            issuer.trim_end_matches('/')
        );
        Self {
            issuer,
            audience,
            source: KeySource::Remote {
                client: reqwest::Client::new(),
                discovery_url,
            },
            cache: Mutex::new(KeyCache::default()),
        }
    }

    async fn verify(&self, token: &str) -> Result<Principal, AuthError> {
        let header = decode_header(token).map_err(|e| {
            tracing::debug!(error = %e, "unreadable JWT header");
            AuthError::Unauthorized("invalid token")
        })?;

        // JWKS documents can contain symmetric keys. Accepting the token's own
        // `alg` here would let an `HS256` token be checked with a public key as
        // the HMAC secret, so only asymmetric algorithms are allowed.
        if is_symmetric(header.alg) {
            return Err(AuthError::Unauthorized("invalid token"));
        }

        let key = self.decoding_key(header.kid.as_deref()).await?;
        let claims = claims(token, header.alg, &key, &self.issuer, &self.audience)?;

        if !valid_id(&claims.sub) {
            return Err(AuthError::Unauthorized("invalid token subject"));
        }
        let display_name = claims
            .name
            .or(claims.preferred_username)
            .or(claims.email)
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| claims.sub.clone());
        Ok(Principal {
            id: claims.sub,
            issuer: self.issuer.clone(),
            display_name,
        })
    }

    async fn decoding_key(&self, kid: Option<&str>) -> Result<DecodingKey, AuthError> {
        let keys = self.keys(false).await?;
        let mut selected = select_key(&keys, kid);

        // Key rotation: a `kid` we do not know is the signal to refresh once,
        // not to reject a legitimate login until the cache happens to expire.
        if selected.is_none() && kid.is_some() {
            let refreshed = self.keys(true).await?;
            selected = select_key(&refreshed, kid);
        }

        let jwk = selected.ok_or(AuthError::Unauthorized("unknown signing key"))?;
        DecodingKey::from_jwk(&jwk).map_err(|e| {
            tracing::warn!(error = %e, "JWKS contained an unusable signing key");
            AuthError::Unauthorized("unknown signing key")
        })
    }

    async fn keys(&self, force: bool) -> Result<JwkSet, AuthError> {
        match &self.source {
            #[cfg(test)]
            KeySource::Static(keys) => Ok(keys.clone()),
            KeySource::Remote { .. } => self.remote_keys(force).await,
        }
    }

    async fn remote_keys(&self, force: bool) -> Result<JwkSet, AuthError> {
        let mut cache = self.cache.lock().await;
        if let (Some(keys), Some(fetched)) = (&cache.keys, cache.fetched) {
            let age = fetched.elapsed();
            if age < JWKS_TTL && (!force || age < JWKS_MIN_REFRESH) {
                return Ok(keys.clone());
            }
        }

        let (client, discovery_url) = match &self.source {
            KeySource::Remote {
                client,
                discovery_url,
            } => (client, discovery_url),
            #[cfg(test)]
            KeySource::Static(_) => unreachable!("static key source returned from remote_keys"),
        };

        if cache.jwks_uri.is_none() {
            cache.jwks_uri = Some(fetch_discovery(client, discovery_url).await?);
        }
        let jwks_uri = cache.jwks_uri.clone().expect("jwks_uri was just populated");
        let keys = fetch_jwks(client, &jwks_uri).await?;

        cache.keys = Some(keys.clone());
        cache.fetched = Some(Instant::now());
        Ok(keys)
    }
}

#[derive(Debug, Deserialize)]
struct Claims {
    sub: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    preferred_username: Option<String>,
    #[serde(default)]
    email: Option<String>,
}

fn claims(
    token: &str,
    algorithm: Algorithm,
    key: &DecodingKey,
    issuer: &str,
    audience: &str,
) -> Result<Claims, AuthError> {
    // `decode` checks that the key family matches this algorithm, and the
    // algorithm came from the token's own header after the HMAC rejection above.
    let mut validation = Validation::new(algorithm);
    validation.set_issuer(&[issuer]);
    validation.set_audience(&[audience]);
    validation.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);
    validation.validate_nbf = true;

    let data = decode::<Claims>(token, key, &validation).map_err(|e| {
        tracing::debug!(error = %e, "JWT validation failed");
        AuthError::Unauthorized("invalid token")
    })?;
    Ok(data.claims)
}

fn is_symmetric(alg: Algorithm) -> bool {
    matches!(alg, Algorithm::HS256 | Algorithm::HS384 | Algorithm::HS512)
}

fn select_key(keys: &JwkSet, kid: Option<&str>) -> Option<Jwk> {
    match kid {
        Some(kid) => keys.find(kid).cloned(),
        None if keys.keys.len() == 1 => keys.keys.first().cloned(),
        None => None,
    }
}

#[derive(Debug, Deserialize)]
struct DiscoveryDocument {
    jwks_uri: String,
}

async fn fetch_discovery(
    client: &reqwest::Client,
    discovery_url: &str,
) -> Result<String, AuthError> {
    let response = client
        .get(discovery_url)
        .timeout(JWKS_TIMEOUT)
        .send()
        .await
        .map_err(|e| {
            tracing::warn!(error = %e, url = discovery_url, "OIDC discovery request failed");
            AuthError::Unavailable("the identity provider is unavailable")
        })?;
    if !response.status().is_success() {
        tracing::warn!(
            status = response.status().as_u16(),
            url = discovery_url,
            "OIDC discovery returned an error"
        );
        return Err(AuthError::Unavailable(
            "the identity provider is unavailable",
        ));
    }
    let document: DiscoveryDocument = response.json().await.map_err(|e| {
        tracing::warn!(error = %e, url = discovery_url, "OIDC discovery response is unreadable");
        AuthError::Unavailable("the identity provider is unavailable")
    })?;
    if !document.jwks_uri.starts_with("http") {
        tracing::warn!(
            jwks_uri = %document.jwks_uri,
            url = discovery_url,
            "OIDC discovery returned an invalid jwks_uri"
        );
        return Err(AuthError::Unavailable(
            "the identity provider is misconfigured",
        ));
    }
    Ok(document.jwks_uri)
}

async fn fetch_jwks(client: &reqwest::Client, jwks_uri: &str) -> Result<JwkSet, AuthError> {
    let response = client
        .get(jwks_uri)
        .timeout(JWKS_TIMEOUT)
        .send()
        .await
        .map_err(|e| {
            tracing::warn!(error = %e, url = jwks_uri, "JWKS request failed");
            AuthError::Unavailable("the identity provider is unavailable")
        })?;
    if !response.status().is_success() {
        tracing::warn!(
            status = response.status().as_u16(),
            url = jwks_uri,
            "JWKS endpoint returned an error"
        );
        return Err(AuthError::Unavailable(
            "the identity provider is unavailable",
        ));
    }
    let set: JwkSet = response.json().await.map_err(|e| {
        tracing::warn!(error = %e, url = jwks_uri, "JWKS response is unreadable");
        AuthError::Unavailable("the identity provider is unavailable")
    })?;
    if set.keys.is_empty() {
        tracing::warn!(url = jwks_uri, "JWKS document contains no keys");
        return Err(AuthError::Unavailable(
            "the identity provider is misconfigured",
        ));
    }
    Ok(set)
}

/// Test-only RSA key pair, DER-encoded PKCS#1. The private half signs tokens in
/// unit tests; it is not a secret and must never be used outside these tests.
#[cfg(test)]
const TEST_KEY_DER: &str = concat!(
    "MIIEpAIBAAKCAQEAj2u2aKwxM/EidoOXs3AhoKXs+3ygCuW9C4o7YzwVIsft/sTWrcLrorMYYHp/",
    "7GSb8ttqzqf3QVVrGhlNxfV5OGn9+Q7l4/ARtPKuCuJCnaE96nKppoON0APpPh0jWE2XzsMHzBrA",
    "cWcDyQvs7lFj6M1DGmz0U+8oCk/xdxWP5Nz0SGY5nkJWfZ1ssoxRiCCPB603Q1WQhtWKarD2K57X",
    "u7OVkrPP2wHMynRKuy3QvpJJi6GAlHl7mrDVVcpbT7KS44lFs/H6pG3D46NDb/BZPLEdg1MOhxql",
    "nA3VI6OzXHoZG/J+A15zo30zo2QZCwk5OujqapnQTI6Qs6luSGoKPQIDAQABAoIBADbxGnXK0SaG",
    "z577FlhFMnyqU7ibq2vBSsRq9gkz8Rzb3k5k9aCnNUGkvkfnZa4XdK56Y9Y6/jtnD5p16xdUzFVS",
    "NVr93A+P3hilhwrgVoiwRlnUBy2k4+S2Otnyq6GeR/OLPydvcB2BSy/vg5pgT5fVWkl7R7YHvh0F",
    "NwlZl0Ai2hkzfuTJuSKcEKx4i6YqMx433wZMm6CubfyoayO5w1bidGFvx00yeGpF/rs92qNXxupA",
    "MB1K1F15CzhhnXVdxqK9wI0IFhnkz2CB123KrkEVl97dx6oxvIGaacHrIdRh2FcJZTS8axTufheL",
    "i7qED5ZCQLH4upD+/6DYoNjrJnkCgYEAwWvkLAWrriO78wE6Kc6G5LxX5jScauSigzfEccw0IaRp",
    "bwTcIGptZI+GT2HX+sfSk8pEYXXjAeiQJfG68DOJVJm/+Wo9JrfKVrx3gCJu/FpAf+SCzzqSra6D",
    "42gZ8P2OCIEBlCyiMKgWBKWNK/GsflKJbAiF78Tv+q+6IPOWzlcCgYEAvdKE8rGvyIIgFz9j5XWM",
    "b+dAixiEEDpF94aNuuIW4g2F87GXO/YuGMT4IKgRmasa4wdX1f5bPFQemRDYmisTmxLSYV3o6/fy",
    "j4sgq2KHqfl3O96WbRpjuNZH5WlX1qWcA0y21Ia3CvJ+1GH5uZWaDWqrPvT6ZmqFuExpKBO1Z4sC",
    "gYAJaKosygnT6sEVzRV7OySss8zC0gRZ3s1Y/Ll9n6VZjZnjYKUknoi7v4+VBPlwpY/EyK4S350v",
    "VpTMg7nIPXmMt/3ysAxReddJ6NkXTpV/iRRiJEeItRy1fivEQCgi5PKnzz64aoNpQoPvre30GUl+",
    "y50LuE5rn3TdCPdQ6wiG+QKBgQCAeHF4XB/vYXpcoY93pgYFWorJWS9QWFAwRYW43PnFxodJNoF3",
    "mJb8NpsEZxt6WF6bFsYw07Rl8TzANbGTLeJYCvYN5eQViDtHQU88DzRoKqmzAGPotXqWh5gjQRes",
    "82rSpOH8lqxdoV+LWEAOhZy8xdvegSjTlfaolDZ7ZFNbHwKBgQCLKBQHVzGDpmCWz5jTlWK3KBbR",
    "zVEdLUxona9XAkX8vi4kjB6wVQ73dUC/Vm+wnwCSmcsmSeEzNgRCyRBCd4RZZexlIyDorwpzKNq4",
    "O2gLu0Ss0tzogAom1HWG8oOGJ5gYX+7goXDQD65F/xDdYI8YaWvZhDxh17QOA2srhtb7/g==",
);

#[cfg(test)]
const TEST_JWKS: &str = r#"{
  "keys": [{
    "kty": "RSA",
    "kid": "test-key",
    "alg": "RS256",
    "use": "sig",
    "n": "j2u2aKwxM_EidoOXs3AhoKXs-3ygCuW9C4o7YzwVIsft_sTWrcLrorMYYHp_7GSb8ttqzqf3QVVrGhlNxfV5OGn9-Q7l4_ARtPKuCuJCnaE96nKppoON0APpPh0jWE2XzsMHzBrAcWcDyQvs7lFj6M1DGmz0U-8oCk_xdxWP5Nz0SGY5nkJWfZ1ssoxRiCCPB603Q1WQhtWKarD2K57Xu7OVkrPP2wHMynRKuy3QvpJJi6GAlHl7mrDVVcpbT7KS44lFs_H6pG3D46NDb_BZPLEdg1MOhxqlnA3VI6OzXHoZG_J-A15zo30zo2QZCwk5OujqapnQTI6Qs6luSGoKPQ",
    "e": "AQAB"
  }]
}"#;

/// Helpers shared by this module's tests and the HTTP-layer tests, which
/// exercise OIDC through the real middleware without a network.
#[cfg(test)]
pub(crate) mod test_support {
    use super::*;
    use jsonwebtoken::{EncodingKey, Header as JwtHeader, encode};

    pub(crate) const ISSUER: &str = "https://id.example.test";
    pub(crate) const AUDIENCE: &str = "mem2";

    pub(crate) fn signed(issuer: &str, audience: &str, expires_at: u64, subject: &str) -> String {
        let mut header = JwtHeader::new(Algorithm::RS256);
        header.kid = Some("test-key".to_string());
        let claims = serde_json::json!({
            "iss": issuer,
            "aud": audience,
            "sub": subject,
            "exp": expires_at,
            "name": "Roman",
        });
        let der = base64::engine::general_purpose::STANDARD
            .decode(TEST_KEY_DER)
            .unwrap();
        encode(&header, &claims, &EncodingKey::from_rsa_der(&der)).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::{AUDIENCE, ISSUER, signed};
    use super::*;
    use std::collections::HashMap;

    fn config(pairs: &[(&str, &str)]) -> Config {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
            .collect();
        Config::from_lookup(|key| map.get(key).cloned()).unwrap()
    }

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for (name, value) in pairs {
            headers.insert(*name, value.parse().unwrap());
        }
        headers
    }

    #[tokio::test]
    async fn static_token_still_works_and_keeps_the_default_identity() {
        let auth = Authenticator::from_config(&config(&[("MEM2_TOKEN", "a-test-token-value")]));

        let principal = auth
            .authenticate(
                &headers(&[("authorization", "Bearer a-test-token-value")]),
                None,
            )
            .await
            .unwrap();
        assert_eq!(principal.id, DEFAULT_USER_ID);
        assert_eq!(principal.issuer, "static");

        // A bare token is not a credentials form, so it is rejected.
        assert!(
            auth.authenticate(&headers(&[("authorization", "a-test-token-value")]), None)
                .await
                .is_err()
        );
        // The scheme itself is case-insensitive.
        assert!(
            auth.authenticate(
                &headers(&[("authorization", "bearer a-test-token-value")]),
                None
            )
            .await
            .is_ok()
        );
        assert!(
            auth.authenticate(
                &headers(&[("authorization", "Bearer wrong-token-value")]),
                None
            )
            .await
            .is_err()
        );
        assert!(auth.authenticate(&HeaderMap::new(), None).await.is_err());
    }

    #[tokio::test]
    async fn a_session_cookie_is_not_a_bearer_token() {
        let auth = Authenticator::from_config(&config(&[("MEM2_TOKEN", "a-test-token-value")]));
        let cookie = format!(
            "{}={}",
            SESSION_COOKIE,
            URL_SAFE_NO_PAD.encode("a-test-token-value")
        );

        // The cookie is an opaque session id now. Only the session store may
        // resolve it; the token authenticator never looks at it.
        assert!(
            auth.authenticate(&headers(&[("cookie", &cookie)]), None)
                .await
                .is_err()
        );
    }

    #[test]
    fn csrf_matches_the_session_bound_hash() {
        let token = "csrf-token-for-tests";
        let hash = crate::store::hash_secret(token);

        assert!(csrf_matches(&hash, &headers(&[(CSRF_HEADER, token)])));
        assert!(!csrf_matches(&hash, &HeaderMap::new()));
        assert!(!csrf_matches(
            &hash,
            &headers(&[(CSRF_HEADER, "wrong-token")])
        ));
        // An empty header is never a valid token, even if a row somehow held the
        // hash of an empty string.
        assert!(!csrf_matches(
            &crate::store::hash_secret(""),
            &headers(&[(CSRF_HEADER, "")])
        ));
    }

    #[tokio::test]
    async fn a_valid_oidc_token_becomes_a_principal() {
        let auth = Authenticator::oidc_for_tests(ISSUER, AUDIENCE);
        let token = signed(
            ISSUER,
            AUDIENCE,
            jsonwebtoken::get_current_timestamp() + 600,
            "user-1",
        );

        let principal = auth
            .authenticate(
                &headers(&[("authorization", &format!("Bearer {token}"))]),
                None,
            )
            .await
            .unwrap();
        assert_eq!(
            principal,
            Principal {
                id: "user-1".to_string(),
                issuer: ISSUER.to_string(),
                display_name: "Roman".to_string(),
            }
        );
    }

    #[tokio::test]
    async fn expired_wrong_issuer_and_wrong_audience_tokens_are_rejected() {
        let auth = Authenticator::oidc_for_tests(ISSUER, AUDIENCE);
        let now = jsonwebtoken::get_current_timestamp();

        let cases = [
            ("expired", signed(ISSUER, AUDIENCE, now - 120, "user-1")),
            (
                "wrong issuer",
                signed("https://evil.example.test", AUDIENCE, now + 600, "user-1"),
            ),
            (
                "wrong audience",
                signed(ISSUER, "another-service", now + 600, "user-1"),
            ),
        ];
        for (name, token) in cases {
            let result = auth
                .authenticate(
                    &headers(&[("authorization", &format!("Bearer {token}"))]),
                    None,
                )
                .await;
            assert!(result.is_err(), "{name} token was accepted");
        }

        // The header is never a substitute for a signature.
        let unsigned = signed(ISSUER, AUDIENCE, now + 600, "user-1");
        let mut tampered = unsigned.rsplit_once('.').unwrap().0.to_string();
        tampered.push_str(".AAAA");
        assert!(
            auth.authenticate(
                &headers(&[("authorization", &format!("Bearer {tampered}"))]),
                None
            )
            .await
            .is_err()
        );
    }

    #[tokio::test]
    async fn forward_auth_accepts_a_trusted_proxy_only() {
        let auth = Authenticator::from_config(&config(&[
            ("MEM2_AUTH_MODE", "forward-auth"),
            ("MEM2_TRUSTED_PROXIES", "127.0.0.1,::1"),
        ]));
        let trusted = "127.0.0.1".parse().unwrap();
        let untrusted = "10.0.0.5".parse().unwrap();

        let principal = auth
            .authenticate(
                &headers(&[("remote-user", "alice"), ("remote-email", "a@example.test")]),
                Some(trusted),
            )
            .await
            .unwrap();
        assert_eq!(principal.id, "alice");
        assert_eq!(principal.issuer, "forward-auth");
        assert_eq!(principal.display_name, "a@example.test");

        // The same header from anywhere else is a spoofing attempt: only the
        // socket peer decides whether the proxy is trusted.
        assert!(
            auth.authenticate(&headers(&[("remote-user", "alice")]), Some(untrusted))
                .await
                .is_err()
        );
        // No peer information at all also fails closed.
        assert!(
            auth.authenticate(&headers(&[("remote-user", "alice")]), None)
                .await
                .is_err()
        );
        // A trusted proxy still has to name a user.
        assert!(
            auth.authenticate(&HeaderMap::new(), Some(trusted))
                .await
                .is_err()
        );
    }

    #[test]
    fn an_exact_token_matches() {
        assert!(matches("0f4a9c1b2d3e4f50", "0f4a9c1b2d3e4f50"));
    }

    #[test]
    fn a_prefix_or_suffix_of_the_token_does_not_match() {
        assert!(!matches("0f4a9c1b2d3e4f50", "0f4a9c1b2d3e4f5"));
        assert!(!matches("0f4a9c1b2d3e4f50", "0f4a9c1b2d3e4f500"));
        assert!(!matches("0f4a9c1b2d3e4f50", ""));
    }

    #[test]
    fn comparison_is_exact_in_case_and_whitespace() {
        assert!(!matches("Abc123", "abc123"));
        assert!(!matches("abc123", " abc123"));
        assert!(!matches("abc123", "abc123 "));
    }

    #[test]
    fn an_empty_expected_token_matches_nothing_useful() {
        // The configuration layer refuses an empty static token; if that ever
        // changes, this keeps the behaviour explicit rather than accidental.
        assert!(matches("", ""));
        assert!(!matches("", "x"));
    }
}
