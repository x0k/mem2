//! The HTTP layer: routes, auth, JSON shapes.
//!
//! Every handler follows the same shape: parse and validate the request on the
//! async side, then run the SQL on the blocking pool through `with_conn`, which is
//! the only place the process takes the connection mutex. Nothing here talks to the
//! embedding endpoint except query embedding for semantic and hybrid search.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, Extension, Path, Query, Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri, header};
use axum::middleware::Next;
use axum::response::{Html, IntoResponse, Response};
use axum::{Json, routing::get};
use serde::Deserialize;
use std::time::Duration;
use tower_http::cors::{AllowOrigin, CorsLayer};
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::timeout::TimeoutLayer;
use tower_http::trace::TraceLayer;

use crate::auth::{AuthError, Authenticator, Principal};
use crate::capture::{self, CaptureError};
use crate::config::Config;
use crate::decide;
use crate::discover::{self, DiscoverError, DiscoverResponse, SearchSource};
use crate::embed::EmbedSource;
use crate::error::ApiError;
use crate::persistence::Store;
use crate::retention;
use crate::search::{self, Mode, SearchQuery, SearchRequest};
use crate::store::{CaptureInput, DocBody, RetentionRuleDraft, TagCount};
use crate::tag::DecisionSource;
use crate::taxonomy::TagKind;
use crate::tier::{StorageTier, TierError};
use crate::ui;
use crate::vec;

/// Largest value accepted for `limit`.
pub const MAX_LIMIT: u32 = 200;

/// The request's owner, resolved from [`crate::auth::Principal`] by the auth
/// middleware. Handlers take this extension instead of re-reading the principal,
/// so there is exactly one place where an identity becomes a database user.
#[derive(Debug, Clone, Copy)]
pub struct CurrentUser(pub i64);

/// How the request was authenticated. `/api/keys` is session-only, and `/api/me`
/// reports this so the SPA can tell a browser session from a script token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthKind {
    /// `Authorization: Bearer …`: `MEM2_TOKEN`, an OIDC JWT, or an API key.
    Bearer,
    /// The server-side browser session cookie.
    Session,
    /// `Remote-User` from a trusted reverse proxy.
    ForwardAuth,
}

impl AuthKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Bearer => "bearer",
            Self::Session => "session",
            Self::ForwardAuth => "forward-auth",
        }
    }
}

/// Everything the handlers need: cheap to clone, and cloned per blocking task so
/// the connection mutex is never held across an await.
#[derive(Clone)]
pub struct AppState<E: EmbedSource> {
    pub store: Arc<dyn Store>,
    pub cfg: Arc<Config>,
    pub auth: Authenticator,
    pub embedder: E,
    /// Nudges the embedding worker after a capture, so a new memory is searchable
    /// semantically seconds later instead of after the worker's idle poll.
    pub wake: Arc<tokio::sync::Notify>,
    /// The web-search source behind `/discover`. A trait object so tests can swap
    /// in a fake and no handler grows a second generic parameter.
    pub discover: Arc<dyn SearchSource>,
    /// The capture-decision source behind `/decide`. `None` means the route answers
    /// `degraded` without a model call.
    pub decide: Option<Arc<dyn DecisionSource>>,
}

impl<E: EmbedSource> AppState<E> {
    pub fn new(
        store: Arc<dyn Store>,
        cfg: Arc<Config>,
        embedder: E,
        wake: Arc<tokio::sync::Notify>,
    ) -> Self {
        let auth = Authenticator::from_config(&cfg);
        Self {
            store,
            cfg,
            auth,
            embedder,
            wake,
            discover: Arc::new(discover::Unavailable),
            decide: None,
        }
    }

    /// Installs a specific authenticator. Tests use this to exercise OIDC and
    /// forward-auth through the real middleware without a network.
    pub fn with_auth(mut self, auth: Authenticator) -> Self {
        self.auth = auth;
        self
    }

    /// Installs the real search client (or a test double). Kept separate from
    /// [`AppState::new`] so the existing handlers and tests do not have to thread a
    /// second argument through.
    pub fn with_discover(mut self, discover: Arc<dyn SearchSource>) -> Self {
        self.discover = discover;
        self
    }

    /// Installs the capture-decision client (or a test double). Keeping it optional
    /// lets the service start without an API key and answer `/decide` as degraded.
    pub fn with_decide(mut self, decide: Arc<dyn DecisionSource>) -> Self {
        self.decide = Some(decide);
        self
    }
}

/// Build the router. Separate from `serve` so tests can call handlers directly.
pub fn router<E: EmbedSource>(state: AppState<E>) -> Router {
    // API keys are managed from a browser session only: a leaked collector key
    // must not be able to mint or revoke other keys.
    let keys = Router::new()
        .route("/api/keys", get(list_keys::<E>).post(create_key::<E>))
        .route("/api/keys/{id}", axum::routing::delete(revoke_key::<E>))
        // Retention is destructive and archive-wide, so it is session-only too: a
        // leaked collector key must not be able to forget a corpus.
        .route(
            "/api/retention",
            get(list_retention::<E>).put(replace_retention::<E>),
        )
        .route(
            "/api/retention/apply",
            axum::routing::post(apply_retention::<E>),
        )
        .route_layer(axum::middleware::from_fn(require_session));

    // axum 0.8 path syntax is `{param}`.
    let api = Router::new()
        // `/documents` is the document store's create route.
        .route("/search", get(search_get::<E>).post(search_post::<E>))
        .route("/discover", axum::routing::post(discover_route::<E>))
        .route("/decide", axum::routing::post(decide_route::<E>))
        .route("/tags", get(list_tags::<E>).delete(delete_tag_route::<E>))
        .route("/tags/rename", axum::routing::post(rename_tag_route::<E>))
        .route(
            "/taxonomy",
            get(list_kinds_route::<E>).put(replace_kinds_route::<E>),
        )
        .route(
            "/documents",
            get(list_documents::<E>)
                .post(create_document::<E>)
                .delete(delete_all_documents::<E>),
        )
        .route(
            "/documents/{id}",
            get(get_document::<E>).delete(delete_document::<E>),
        )
        .route(
            "/documents/{id}/tier",
            axum::routing::post(set_document_tier::<E>),
        )
        .merge(keys)
        .route("/api/me", get(me::<E>))
        .route("/admin/requeue", axum::routing::post(requeue::<E>));

    let open = Router::new()
        .route("/health", get(health::<E>))
        .route("/", get(index::<E>))
        // The session route authenticates by itself: it has to accept a bearer
        // token before a cookie exists, and it clears a cookie that may already be
        // invalid. Everything else under `/api/` goes through `require_auth`.
        // `POST` is the login/bootstrap step; `GET` refreshes the CSRF token for
        // an existing session; `DELETE` is an idempotent sign-out.
        .route(
            "/api/session",
            get(get_session::<E>)
                .post(create_session::<E>)
                .delete(delete_session::<E>),
        );

    let mut router = Router::new()
        .merge(open)
        .merge(api.route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            require_auth::<E>,
        )))
        .fallback(spa_or_not_found::<E>)
        .with_state(state.clone())
        // Body size and wall clock limits come from the configuration, so the same
        // variables govern this layer and `capture`'s own check.
        .layer(RequestBodyLimitLayer::new(state.cfg.max_body_bytes))
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            state.cfg.request_timeout,
        ))
        .layer(TraceLayer::new_for_http());

    // Only an explicit allowlist turns CORS on. Without one the service answers
    // same-origin requests only, which is all the bundled SPA needs.
    if !state.cfg.cors_origins.is_empty() {
        router = router.layer(cors_layer(&state.cfg));
    }

    // Outermost, so every response — including a timeout — carries the headers.
    router.layer(axum::middleware::from_fn_with_state(
        SecurityHeaders::new(&state.cfg),
        security_headers,
    ))
}

/// Response headers built once, when the router is built.
#[derive(Clone)]
struct SecurityHeaders {
    csp: HeaderValue,
}

impl SecurityHeaders {
    fn new(cfg: &Config) -> Self {
        let csp = ui::content_security_policy(cfg.oidc_issuer.as_deref());
        Self {
            csp: HeaderValue::from_str(&csp).expect("the generated CSP is a valid header value"),
        }
    }
}

/// Hardening that does not depend on the handler: MIME sniffing off, no
/// referrer, no framing, and a CSP that names the shell's inline scripts.
/// Everything except the hashed immutable assets is `no-store`, so private
/// notes do not linger in a browser or proxy cache.
async fn security_headers(
    State(headers): State<SecurityHeaders>,
    req: Request,
    next: Next,
) -> Response {
    let immutable = req.uri().path().starts_with("/_app/immutable/");
    let mut response = next.run(req).await;
    let out = response.headers_mut();
    out.insert(header::CONTENT_SECURITY_POLICY, headers.csp);
    out.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    out.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    out.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    out.insert(
        header::STRICT_TRANSPORT_SECURITY,
        HeaderValue::from_static("max-age=31536000"),
    );
    out.insert(
        header::CACHE_CONTROL,
        if immutable {
            HeaderValue::from_static("public, max-age=31536000, immutable")
        } else {
            HeaderValue::from_static("no-store")
        },
    );
    response
}

/// Exact-origin CORS built from `MEM2_CORS_ORIGINS`. Credentials are allowed
/// because the SPA authenticates with a cookie; the allowlist is exact, so the
/// request origin can be echoed instead of wildcarded.
fn cors_layer(cfg: &Config) -> CorsLayer {
    let origins = cfg
        .cors_origins
        .iter()
        .filter_map(|origin| HeaderValue::from_str(origin).ok());
    CorsLayer::new()
        .allow_origin(AllowOrigin::list(origins))
        .allow_credentials(true)
        .allow_methods([Method::GET, Method::POST, Method::DELETE, Method::OPTIONS])
        .allow_headers([
            header::AUTHORIZATION,
            header::ACCEPT,
            header::CONTENT_TYPE,
            HeaderName::from_static("x-mem2-csrf"),
            HeaderName::from_static("idempotency-key"),
        ])
        .max_age(Duration::from_secs(600))
}

async fn require_auth<E: EmbedSource>(
    State(state): State<AppState<E>>,
    mut req: Request,
    next: Next,
) -> Response {
    // `ConnectInfo` is populated by `serve`'s `into_make_service_with_connect_info`.
    // Tests that call the router directly have no peer and therefore fail forward-auth
    // closed, which is the behaviour a proxy-less request deserves.
    let peer = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|info| info.0.ip());

    // An explicit `Authorization` header always takes the token path, even if a
    // session cookie is also present: a bad bearer is never rescued by a good
    // session. Only requests without one may use the session cookie.
    let resolved = if req.headers().contains_key(header::AUTHORIZATION) {
        match principal_for_bearer(&state, req.headers(), peer).await {
            Ok(principal) => (principal, AuthKind::Bearer, None),
            Err(error) => return auth_failure(error),
        }
    } else if let Some((principal, csrf_hash)) = session_principal(&state, req.headers()).await {
        (principal, AuthKind::Session, Some(csrf_hash))
    } else {
        match state.auth.authenticate(req.headers(), peer).await {
            Ok(principal) => (principal, AuthKind::ForwardAuth, None),
            Err(error) => return auth_failure(error),
        }
    };
    let (principal, kind, csrf_hash) = resolved;

    if !req.method().is_safe() {
        let allowed = match kind {
            // Bearer clients are not CSRF-prone: the browser does not attach the
            // credential automatically.
            AuthKind::Bearer => true,
            AuthKind::Session => csrf_hash
                .as_deref()
                .is_some_and(|hash| crate::auth::csrf_matches(hash, req.headers())),
            // Forward-auth has no session-bound token to echo. The SPA creates a
            // session with `POST /api/session` first; scripts should use an API
            // key, which is exempt as a bearer credential.
            AuthKind::ForwardAuth => false,
        };
        if !allowed {
            return ApiError::forbidden("missing or invalid X-Mem2-CSRF header").into_response();
        }
    }

    // Materialise the user before any handler writes a document: the foreign key
    // needs a row, and the first request from a new identity does not otherwise
    // have one.
    let user = state
        .store
        .ensure_user(
            principal.issuer.clone(),
            principal.id.clone(),
            principal.display_name.clone(),
        )
        .await;
    match user {
        Ok(user) => {
            req.extensions_mut().insert(CurrentUser(user.id));
            req.extensions_mut().insert(principal);
            req.extensions_mut().insert(kind);
            next.run(req).await
        }
        Err(e) => {
            tracing::error!("could not resolve the authenticated user: {e:#}");
            ApiError::internal("could not resolve the authenticated user").into_response()
        }
    }
}

/// Rejects every route that is not authenticated by a browser session. The
/// `/api/keys` routes sit behind this so an API key cannot mint another key.
async fn require_session(req: Request, next: Next) -> Response {
    if req.extensions().get::<AuthKind>() == Some(&AuthKind::Session) {
        next.run(req).await
    } else {
        ApiError::forbidden("API keys are managed from a browser session").into_response()
    }
}

/// The credential a session is bound to, when that credential can rotate. In
/// static mode, changing `MEM2_TOKEN` therefore signs every browser out; OIDC
/// and forward-auth sessions have no comparable secret and are bound to nothing.
fn session_fingerprint(cfg: &Config) -> String {
    match cfg.auth_mode {
        crate::config::AuthMode::Static => cfg
            .static_token()
            .map(crate::store::hash_secret)
            .unwrap_or_default(),
        _ => String::new(),
    }
}

/// Resolves an existing browser session from the cookie. Returns the principal
/// and the CSRF hash the middleware needs for unsafe requests.
async fn session_principal<E: EmbedSource>(
    state: &AppState<E>,
    headers: &HeaderMap,
) -> Option<(Principal, String)> {
    let id = crate::auth::session_id(headers)?;
    match state
        .store
        .session_record(id.clone(), state.cfg.session_idle)
        .await
    {
        Ok(Some(session)) => {
            if session.auth_fingerprint != session_fingerprint(&state.cfg) {
                let _ = state.store.delete_session(id).await;
                return None;
            }
            Some((
                Principal {
                    id: session.user.subject,
                    issuer: session.user.issuer,
                    display_name: session.user.display_name,
                },
                session.csrf_hash,
            ))
        }
        Ok(None) => None,
        Err(error) => {
            tracing::error!("could not look up a session: {error:#}");
            None
        }
    }
}

/// Resolves an `Authorization: Bearer` credential, trying the configured mode
/// first and then the API-key store.
async fn principal_for_bearer<E: EmbedSource>(
    state: &AppState<E>,
    headers: &HeaderMap,
    peer: Option<IpAddr>,
) -> Result<Principal, AuthError> {
    match state.auth.authenticate(headers, peer).await {
        Ok(principal) => Ok(principal),
        // A bearer token can also be one of the user's API keys. It is checked
        // only after the configured mode rejected it, so `MEM2_TOKEN`, an OIDC
        // JWT and forward-auth keep their exact meaning; the store lookup also
        // filters `revoked_at`, which is what makes revocation immediate.
        Err(AuthError::Unauthorized(message)) => match api_key_principal(state, headers).await {
            Some(principal) => Ok(principal),
            None => Err(AuthError::Unauthorized(message)),
        },
        Err(error) => Err(error),
    }
}

fn auth_failure(error: AuthError) -> Response {
    match error {
        AuthError::Unauthorized(message) => ApiError::unauthorized(message).into_response(),
        AuthError::Unavailable(message) => ApiError::service_unavailable(message).into_response(),
    }
}

/// `POST /api/session` — turn a configured credential (`MEM2_TOKEN`, an OIDC JWT
/// or a forward-auth identity) into an opaque server-side session. API keys are
/// deliberately not accepted here: they are for collectors, not for creating a
/// browser session.
async fn create_session<E: EmbedSource>(
    State(state): State<AppState<E>>,
    req: Request,
) -> Response {
    let peer = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|info| info.0.ip());
    let principal = match state.auth.authenticate(req.headers(), peer).await {
        Ok(principal) => principal,
        Err(error) => return auth_failure(error),
    };

    let user = match state
        .store
        .ensure_user(
            principal.issuer.clone(),
            principal.id.clone(),
            principal.display_name.clone(),
        )
        .await
    {
        Ok(user) => user,
        Err(e) => {
            tracing::error!("could not resolve the authenticated user: {e:#}");
            return ApiError::internal("could not resolve the authenticated user").into_response();
        }
    };

    // Logging in from an existing browser rotates the session rather than
    // layering a second cookie on top of it.
    if let Some(old) = crate::auth::session_id(req.headers()) {
        let _ = state.store.delete_session(old).await;
    }

    let session = match state
        .store
        .create_session(
            user.id,
            state.cfg.session_idle,
            state.cfg.session_max,
            session_fingerprint(&state.cfg),
        )
        .await
    {
        Ok(session) => session,
        Err(e) => {
            tracing::error!("could not create a session: {e:#}");
            return ApiError::internal("could not create a session").into_response();
        }
    };

    let mut response = Json(serde_json::json!({
        "csrf_token": session.csrf,
        "expires_at": session.expires_at,
    }))
    .into_response();
    response
        .headers_mut()
        .append(header::SET_COOKIE, crate::auth::session_cookie(&session.id));
    response
}

/// `GET /api/session` — refresh the CSRF token for an existing session. The
/// plaintext token exists only in this response; the row keeps its hash.
async fn get_session<E: EmbedSource>(
    State(state): State<AppState<E>>,
    headers: HeaderMap,
) -> Response {
    let Some(id) = crate::auth::session_id(&headers) else {
        return ApiError::unauthorized("no session").into_response();
    };
    let session = match state
        .store
        .session_record(id.clone(), state.cfg.session_idle)
        .await
    {
        Ok(Some(session)) => session,
        Ok(None) => return ApiError::unauthorized("invalid or expired session").into_response(),
        Err(e) => {
            tracing::error!("could not look up a session: {e:#}");
            return ApiError::internal("could not resolve the session").into_response();
        }
    };
    if session.auth_fingerprint != session_fingerprint(&state.cfg) {
        let _ = state.store.delete_session(id).await;
        return ApiError::unauthorized("invalid or expired session").into_response();
    }
    match state.store.rotate_session_csrf(id).await {
        Ok(Some(csrf)) => Json(serde_json::json!({
            "csrf_token": csrf,
            "expires_at": session.expires_at,
        }))
        .into_response(),
        Ok(None) => ApiError::unauthorized("invalid or expired session").into_response(),
        Err(e) => {
            tracing::error!("could not rotate the session CSRF token: {e:#}");
            ApiError::internal("could not refresh the session").into_response()
        }
    }
}

/// `DELETE /api/session` — delete the server-side session and clear the cookie.
/// Idempotent: clearing an absent or expired session is not an error.
async fn delete_session<E: EmbedSource>(
    State(state): State<AppState<E>>,
    headers: HeaderMap,
) -> Response {
    if let Some(id) = crate::auth::session_id(&headers) {
        if let Err(e) = state.store.delete_session(id).await {
            tracing::warn!("could not delete a session: {e:#}");
        }
    }
    let mut response = StatusCode::NO_CONTENT.into_response();
    response
        .headers_mut()
        .append(header::SET_COOKIE, crate::auth::clear_session_cookie());
    response
}

/// Resolves `Authorization: Bearer mem2_…` as an API key.
///
/// The prefix check avoids a database write on every failed static/OIDC request:
/// only keys minted by this service can reach the lookup.
async fn api_key_principal<E: EmbedSource>(
    state: &AppState<E>,
    headers: &HeaderMap,
) -> Option<Principal> {
    let secret = crate::auth::bearer_token(headers).ok()?;
    if !secret.starts_with("mem2_") {
        return None;
    }
    match state.store.api_key_user(secret.to_string()).await {
        Ok(Some(user)) => Some(Principal {
            id: user.subject,
            issuer: user.issuer,
            display_name: user.display_name,
        }),
        Ok(None) => None,
        Err(error) => {
            tracing::error!("could not look up an API key: {error:#}");
            None
        }
    }
}

async fn health<E: EmbedSource>(State(state): State<AppState<E>>) -> Response {
    let counts = state.store.counts().await.ok();
    let cfg = &state.cfg;
    Json(serde_json::json!({
        "ok": true,
        "version": crate::VERSION,
        "schema_version": crate::schema::SCHEMA_VERSION,
        "db_backend": state.store.backend(),
        "embedding_model": cfg.model,
        "embedding_dim": cfg.dim,
        "auth_mode": cfg.auth_mode.as_str(),
        "token_required": cfg.token_required(),
        // Public OIDC settings for the SPA's authorization-code + PKCE flow. No
        // client secret exists here: the SPA is a public client.
        "oidc_issuer": cfg.oidc_issuer,
        "oidc_client_id": cfg.oidc_client_id,
        "counts": counts,
    }))
    .into_response()
}

async fn index<E: EmbedSource>(State(state): State<AppState<E>>) -> Response {
    let html = ui::render_index(state.cfg.token_required(), &state.cfg.title);
    Html(html).into_response()
}

/// Anything that is not an API route or a bundled asset is a client-side route:
/// `/document/…`, `/labels`, `/keys`, `/account`, `/auth/callback`. Serving the
/// SPA shell here makes a reload or a deep link work without a second web server.
async fn spa_or_not_found<E: EmbedSource>(
    State(state): State<AppState<E>>,
    method: Method,
    uri: Uri,
) -> Response {
    let path = uri.path();
    let read = method == Method::GET || method == Method::HEAD;
    // Static files live at their real paths (`/_app/immutable/…`, `/favicon.svg`)
    // because SvelteKit's adapter-static writes them there. Serving them here as
    // well as through the explicit route keeps any future top-level asset working
    // without a new route.
    if read {
        if let Some((bytes, content_type)) = ui::asset(path) {
            return ([(axum::http::header::CONTENT_TYPE, content_type)], bytes).into_response();
        }
    }
    let api = [
        "/api/",
        "/admin/",
        "/search",
        "/discover",
        "/decide",
        "/tags",
        "/documents",
    ]
    .iter()
    .any(|prefix| path.starts_with(prefix));
    let has_extension = path
        .rsplit('/')
        .next()
        .is_some_and(|last| last.contains('.'));
    if read && !api && !has_extension {
        let html = ui::render_index(state.cfg.token_required(), &state.cfg.title);
        Html(html).into_response()
    } else {
        not_found().await
    }
}

/// Stores one document: the create half of `/documents`.
async fn create_document<E: EmbedSource>(
    State(state): State<AppState<E>>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ApiError> {
    if body.is_empty() {
        return Err(ApiError::bad_request("request body is empty"));
    }
    let mut input: CaptureInput = serde_json::from_slice(&body)
        .map_err(|e| ApiError::bad_request(format!("request body is not valid JSON: {e}")))?;
    // The idempotency key from the header takes precedence over the body (if both
    // are present the header is the authoritative retry signal).
    if let Some(header_key) = idempotency_key(&headers)? {
        input.idempotency_key = Some(header_key);
    }

    let cfg = state.cfg.clone();
    let user_id = user.0;
    // Validation is pure CPU over bytes already in memory, so it stays off the
    // database path. The write itself is one backend transaction.
    let prepared = capture::prepare(&cfg, &capture::Request::from_capture_input(&input))
        .map_err(capture_failure)?;
    let out = state
        .store
        .capture(cfg, user_id, prepared)
        .await
        .map_err(capture_failure)?;

    // Only wake the worker when there is actually something to embed: a replay or a
    // content duplicate produced no new chunks.
    if !out.chunks.is_empty() {
        state.wake.notify_one();
    }

    // The status code describes what storage did, not whether this request was new:
    // a fresh document is 201, a duplicate or an in-place refresh is 200, and an
    // idempotent replay answers with the code the original capture got. That is what
    // makes a retried POST indistinguishable from the request it retries;
    // `matched_by` is how a client tells them apart.
    let status = if out.result.status == "created" {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    let json = serde_json::to_value(&out.result).map_err(|e| ApiError::internal(e.to_string()))?;
    Ok((status, Json(json)).into_response())
}

fn capture_failure(err: anyhow::Error) -> ApiError {
    match err.downcast::<CaptureError>() {
        Ok(CaptureError::EmptyBody) => ApiError::bad_request("body is empty"),
        Ok(CaptureError::TooBig { bytes, limit }) => ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "too_large",
            format!("body is {bytes} bytes, over the limit of {limit} bytes"),
        ),
        Ok(CaptureError::BadProcessing { given }) => ApiError::bad_request(format!(
            "processing {given:?} is not one of: prose, verbatim"
        )),
        Ok(CaptureError::BadSourceType { given, allowed }) => ApiError::bad_request(format!(
            "source_type {given:?} is not one of: {}",
            allowed.join(", ")
        )),
        Ok(CaptureError::IdempotencyKeyTooLong) => {
            ApiError::bad_request("idempotency key is too long")
        }
        Ok(CaptureError::ExternalIdTooLong) => ApiError::bad_request("external_id is too long"),
        Ok(CaptureError::VerbatimNeedsExternalId) => {
            ApiError::bad_request("processing verbatim requires a non-empty external_id")
        }
        Err(e) => {
            tracing::error!("capture task failed: {e:#}");
            ApiError::internal("capture failed")
        }
    }
}

/// `GET /search?q=...&mode=hybrid` is the everyday path; POST takes the same
/// fields as JSON in the body (query string still fills in anything the body omits).
async fn search_get<E: EmbedSource>(
    State(state): State<AppState<E>>,
    Extension(user): Extension<CurrentUser>,
    Query(params): Query<SearchQuery>,
) -> Result<Response, ApiError> {
    run_search(state, user.0, params, None).await
}

async fn search_post<E: EmbedSource>(
    State(state): State<AppState<E>>,
    Extension(user): Extension<CurrentUser>,
    Query(params): Query<SearchQuery>,
    body: Bytes,
) -> Result<Response, ApiError> {
    let from_body =
        if body.is_empty() {
            None
        } else {
            Some(serde_json::from_slice::<SearchQuery>(&body).map_err(|e| {
                ApiError::bad_request(format!("request body is not valid JSON: {e}"))
            })?)
        };
    run_search(state, user.0, params, from_body).await
}

async fn run_search<E: EmbedSource>(
    state: AppState<E>,
    user_id: i64,
    params: SearchQuery,
    from_body: Option<SearchQuery>,
) -> Result<Response, ApiError> {
    let query = from_body.unwrap_or(params);
    let req = SearchRequest::parse(query, state.cfg.max_query_chars)
        .map_err(anyhow::Error::from)
        .map_err(search_failure)?;

    let embedder = state.embedder.clone();

    // Query embedding is the one network call in the request path. It happens
    // before the connection mutex is taken, and its failure degrades hybrid search
    // rather than ending it.
    let query_vec = if req.mode == Mode::Text {
        None
    } else {
        match embedder.embed(vec![req.q.clone()]).await {
            Ok(vectors) => vectors.into_iter().next().map(|e| vec::quantize(&e.vector)),
            Err(err) => {
                tracing::warn!("query embedding failed: {err:#}");
                if req.mode == Mode::Semantic {
                    return Err(ApiError::service_unavailable(
                        "the embedding endpoint is unavailable, so semantic search cannot run",
                    ));
                }
                None
            }
        }
    };
    let degraded = req.mode != Mode::Text && query_vec.is_none();

    let out = search::run(state.store.as_ref(), user_id, &req, query_vec.as_deref())
        .await
        .map_err(search_failure)?;

    let json = serde_json::to_value(out.with_degraded(degraded))
        .map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(json).into_response())
}

fn search_failure(err: anyhow::Error) -> ApiError {
    match err.downcast::<search::SearchError>() {
        Ok(search::SearchError::Invalid(msg)) => ApiError::bad_request(msg),
        Ok(search::SearchError::Db(e)) => {
            tracing::error!("search failed: {e:#}");
            ApiError::internal("search failed")
        }
        Err(e) => {
            tracing::error!("search task failed: {e:#}");
            ApiError::internal("search failed")
        }
    }
}

#[derive(Debug, Default, Deserialize)]
struct DiscoverRequest {
    #[serde(default)]
    query: String,
    #[serde(default)]
    max_results: Option<u32>,
}

/// `POST /discover` — proxy one web-search call, persist nothing.
///
/// The upstream is not keyed by document, so there is no cache and no write. The
/// query and the result text deliberately never reach `tracing`: the request line
/// (POST body) is not logged, and the failure mapper only reports the status.
async fn discover_route<E: EmbedSource>(
    State(state): State<AppState<E>>,
    body: Bytes,
) -> Result<Response, ApiError> {
    if !state.cfg.embeddings_available() {
        return Err(ApiError::service_unavailable(
            "no OPENAI_API_KEY is configured, so discovery is disabled",
        ));
    }
    if body.is_empty() {
        return Err(ApiError::bad_request("request body is empty"));
    }
    let input: DiscoverRequest = serde_json::from_slice(&body)
        .map_err(|e| ApiError::bad_request(format!("request body is not valid JSON: {e}")))?;
    let (query, max_results) =
        discover::parse_request(&input.query, input.max_results, state.cfg.max_query_chars)
            .map_err(anyhow::Error::from)
            .map_err(discover_failure)?;

    let started = std::time::Instant::now();
    let results = state
        .discover
        .search(&query, max_results)
        .await
        .map_err(discover_failure)?;
    let response = DiscoverResponse {
        query,
        results,
        took_ms: started.elapsed().as_millis(),
    };
    Ok(Json(response).into_response())
}

/// `POST /decide` answers one capture question. It is intentionally not a
/// general-purpose classifier: the request shape is the extension's candidate
/// summary, and the response is a closed label set.
async fn decide_route<E: EmbedSource>(
    State(state): State<AppState<E>>,
    body: Bytes,
) -> Result<Response, ApiError> {
    if body.is_empty() {
        return Err(ApiError::bad_request("request body is empty"));
    }
    let req: decide::Request = serde_json::from_slice(&body)
        .map_err(|e| ApiError::bad_request(format!("request body is not valid JSON: {e}")))?;
    req.validate().map_err(ApiError::bad_request)?;

    let out = decide::evaluate(state.decide.as_deref(), &state.cfg, &req).await;
    Ok(Json(out).into_response())
}

fn discover_failure(err: anyhow::Error) -> ApiError {
    match err.downcast::<DiscoverError>() {
        Ok(DiscoverError::Invalid(msg)) => ApiError::bad_request(msg),
        Ok(DiscoverError::Unavailable) => {
            ApiError::service_unavailable("the search endpoint is not configured")
        }
        Ok(DiscoverError::Timeout) => ApiError::new(
            StatusCode::GATEWAY_TIMEOUT,
            "upstream_timeout",
            "the search endpoint timed out",
        ),
        Ok(DiscoverError::Status(status)) => {
            tracing::warn!(status, "discover upstream returned an error");
            ApiError::new(
                StatusCode::BAD_GATEWAY,
                "upstream_error",
                "the search endpoint failed",
            )
        }
        Ok(DiscoverError::Decode) => {
            tracing::warn!("discover upstream returned an unreadable response");
            ApiError::new(
                StatusCode::BAD_GATEWAY,
                "upstream_error",
                "the search endpoint returned an unreadable response",
            )
        }
        Err(e) => {
            tracing::error!(error = format!("{e:#}"), "discover task failed");
            ApiError::new(
                StatusCode::BAD_GATEWAY,
                "upstream_error",
                "the search endpoint failed",
            )
        }
    }
}

/// `GET /tags` — labels in use, with document counts.
async fn list_tags<E: EmbedSource>(
    State(state): State<AppState<E>>,
    Extension(user): Extension<CurrentUser>,
) -> Result<Response, ApiError> {
    let tags: Vec<TagCount> = state.store.list_tags(user.0).await?;
    Ok(Json(serde_json::json!({ "tags": tags })).into_response())
}

/// `GET /taxonomy` — the caller's tag kinds, seeding them from `MEM2_TOPICS`
/// the first time a user asks.
async fn list_kinds_route<E: EmbedSource>(
    State(state): State<AppState<E>>,
    Extension(user): Extension<CurrentUser>,
) -> Result<Response, ApiError> {
    let defaults = crate::taxonomy::default_tag_kinds(&state.cfg.topics);
    let kinds = state.store.list_tag_kinds(user.0, defaults).await?;
    Ok(Json(serde_json::json!({ "kinds": kinds })).into_response())
}

#[derive(Debug, Default, Deserialize)]
struct ReplaceKindsRequest {
    #[serde(default)]
    kinds: Vec<TagKind>,
}

/// `PUT /taxonomy` — replace the caller's kinds and their variants.
async fn replace_kinds_route<E: EmbedSource>(
    State(state): State<AppState<E>>,
    Extension(user): Extension<CurrentUser>,
    body: Bytes,
) -> Result<Response, ApiError> {
    let input: ReplaceKindsRequest = serde_json::from_slice(&body)
        .map_err(|e| ApiError::bad_request(format!("request body is not valid JSON: {e}")))?;
    let kinds = crate::taxonomy::clean_kinds(input.kinds).map_err(ApiError::bad_request)?;
    let kinds = state.store.replace_tag_kinds(user.0, kinds).await?;
    Ok(Json(serde_json::json!({ "kinds": kinds })).into_response())
}

#[derive(Debug, Default, Deserialize)]
struct CreateKeyRequest {
    #[serde(default)]
    name: String,
}

fn clean_label(raw: &str, field: &str) -> Result<String, ApiError> {
    let label = raw.trim();
    if label.is_empty() {
        return Err(ApiError::bad_request(format!("{field} is required")));
    }
    if label.chars().count() > 200 {
        return Err(ApiError::bad_request(format!(
            "{field} must be at most 200 characters"
        )));
    }
    if label.chars().any(char::is_control) {
        return Err(ApiError::bad_request(format!(
            "{field} must not contain control characters"
        )));
    }
    Ok(label.to_string())
}

fn clean_kind(raw: &str) -> Result<String, ApiError> {
    let kind = raw.trim().to_ascii_lowercase();
    if kind.is_empty() || kind.chars().count() > 40 {
        return Err(ApiError::bad_request(
            "kind must be a non-empty label of at most 40 characters",
        ));
    }
    if !kind
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(ApiError::bad_request(
            "kind may only contain letters, digits, '-' and '_'",
        ));
    }
    Ok(kind)
}

/// `GET /api/keys` — list the caller's keys, never their secrets.
async fn list_keys<E: EmbedSource>(
    State(state): State<AppState<E>>,
    Extension(user): Extension<CurrentUser>,
) -> Result<Response, ApiError> {
    let keys = state.store.list_api_keys(user.0).await?;
    Ok(Json(serde_json::json!({ "keys": keys })).into_response())
}

/// `POST /api/keys` — mint one key. The `secret` field is the only copy.
async fn create_key<E: EmbedSource>(
    State(state): State<AppState<E>>,
    Extension(user): Extension<CurrentUser>,
    body: Bytes,
) -> Result<Response, ApiError> {
    let input: CreateKeyRequest = if body.is_empty() {
        CreateKeyRequest::default()
    } else {
        serde_json::from_slice(&body)
            .map_err(|e| ApiError::bad_request(format!("request body is not valid JSON: {e}")))?
    };
    let name = input.name.trim();
    if name.is_empty() {
        return Err(ApiError::bad_request("name is required"));
    }
    if name.chars().count() > 100 {
        return Err(ApiError::bad_request("name must be at most 100 characters"));
    }
    if name.chars().any(char::is_control) {
        return Err(ApiError::bad_request(
            "name must not contain control characters",
        ));
    }
    let created = state.store.create_api_key(user.0, name.to_string()).await?;
    Ok((StatusCode::CREATED, Json(created)).into_response())
}

/// `DELETE /api/keys/{id}` — revoke one of the caller's keys.
async fn revoke_key<E: EmbedSource>(
    State(state): State<AppState<E>>,
    Extension(user): Extension<CurrentUser>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    if state.store.revoke_api_key(user.0, id).await? {
        Ok(StatusCode::NO_CONTENT.into_response())
    } else {
        Err(ApiError::not_found("no such key"))
    }
}

/// `GET /api/retention` — the caller's age-based storage rules.
async fn list_retention<E: EmbedSource>(
    State(state): State<AppState<E>>,
    Extension(user): Extension<CurrentUser>,
) -> Result<Response, ApiError> {
    let rules = state.store.list_retention_rules(user.0).await?;
    Ok(Json(serde_json::json!({ "rules": rules })).into_response())
}

#[derive(Debug, Default, Deserialize)]
struct RetentionInput {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    name: String,
    #[serde(default)]
    after_days: i64,
    #[serde(default)]
    target_tier: String,
    #[serde(default)]
    filters: search::FilterQuery,
    #[serde(default = "enabled_by_default")]
    enabled: bool,
}

fn enabled_by_default() -> bool {
    true
}

#[derive(Debug, Default, Deserialize)]
struct ReplaceRetentionRequest {
    #[serde(default)]
    rules: Vec<RetentionInput>,
}

/// `PUT /api/retention` — replace the caller's rules as one list.
async fn replace_retention<E: EmbedSource>(
    State(state): State<AppState<E>>,
    Extension(user): Extension<CurrentUser>,
    body: Bytes,
) -> Result<Response, ApiError> {
    let input: ReplaceRetentionRequest = serde_json::from_slice(&body)
        .map_err(|e| ApiError::bad_request(format!("request body is not valid JSON: {e}")))?;
    let mut drafts = Vec::with_capacity(input.rules.len());
    for rule in input.rules {
        let target = StorageTier::parse(rule.target_tier.trim()).ok_or_else(|| {
            ApiError::bad_request("target_tier must be one of: archived, semantic, stub")
        })?;
        drafts.push(RetentionRuleDraft {
            id: rule.id,
            name: rule.name.trim().to_string(),
            after_days: rule.after_days,
            target_tier: target,
            filters: rule.filters,
            enabled: rule.enabled,
        });
    }
    let drafts = retention::clean_drafts(drafts).map_err(ApiError::bad_request)?;
    let rules = state.store.replace_retention_rules(user.0, drafts).await?;
    Ok(Json(serde_json::json!({ "rules": rules })).into_response())
}

#[derive(Debug, Default, Deserialize)]
struct ApplyRetentionParams {
    /// Kept as text because `?dry_run=1` is the shape people type, while
    /// `serde_urlencoded` only accepts `true`/`false` for a bool.
    #[serde(default)]
    dry_run: Option<String>,
}

/// `POST /api/retention/apply?dry_run=1` — run the rules now.
async fn apply_retention<E: EmbedSource>(
    State(state): State<AppState<E>>,
    Extension(user): Extension<CurrentUser>,
    Query(params): Query<ApplyRetentionParams>,
) -> Result<Response, ApiError> {
    let dry_run = match params.dry_run.as_deref() {
        None | Some("0") | Some("false") => false,
        Some("") | Some("1") | Some("true") => true,
        Some(other) => {
            return Err(ApiError::bad_request(format!(
                "dry_run must be 0/1 or true/false, got {other:?}"
            )));
        }
    };
    let report = retention::apply(state.store.as_ref(), user.0, dry_run).await?;
    Ok(Json(report).into_response())
}

/// `GET /api/me` — the identity behind the current bearer token, session cookie
/// or proxy header.
async fn me<E: EmbedSource>(
    State(state): State<AppState<E>>,
    Extension(user): Extension<CurrentUser>,
    Extension(principal): Extension<Principal>,
    Extension(kind): Extension<AuthKind>,
) -> Response {
    Json(serde_json::json!({
        "user": {
            "id": user.0,
            "subject": principal.id,
            "issuer": principal.issuer,
            "display_name": principal.display_name,
        },
        "auth_mode": state.cfg.auth_mode.as_str(),
        "auth": kind.as_str(),
    }))
    .into_response()
}

#[derive(Debug, Deserialize)]
struct RenameTagRequest {
    kind: String,
    from: String,
    to: String,
}

/// `POST /tags/rename` — rename one label across the caller's documents.
async fn rename_tag_route<E: EmbedSource>(
    State(state): State<AppState<E>>,
    Extension(user): Extension<CurrentUser>,
    body: Bytes,
) -> Result<Response, ApiError> {
    let input: RenameTagRequest = serde_json::from_slice(&body)
        .map_err(|e| ApiError::bad_request(format!("request body is not valid JSON: {e}")))?;
    let kind = clean_kind(&input.kind)?;
    let from = clean_label(&input.from, "from")?;
    let to = clean_label(&input.to, "to")?;
    let updated = state.store.rename_tag(user.0, kind, from, to).await?;
    Ok(Json(serde_json::json!({ "updated": updated })).into_response())
}

#[derive(Debug, Deserialize)]
struct TagQuery {
    kind: String,
    label: String,
}

/// `DELETE /tags?kind=…&label=…` — remove one label from every document.
async fn delete_tag_route<E: EmbedSource>(
    State(state): State<AppState<E>>,
    Extension(user): Extension<CurrentUser>,
    Query(params): Query<TagQuery>,
) -> Result<Response, ApiError> {
    let kind = clean_kind(&params.kind)?;
    let label = clean_label(&params.label, "label")?;
    let deleted = state.store.delete_tag(user.0, kind, label).await?;
    Ok(Json(serde_json::json!({ "deleted": deleted })).into_response())
}

/// The list takes the same filter fields as `/search`, so a filtered archive
/// listing and a filtered search narrow the corpus identically.
#[derive(Debug, Default, Deserialize)]
struct ListParams {
    #[serde(default)]
    limit: Option<u32>,
    #[serde(default)]
    offset: Option<u32>,
    #[serde(flatten)]
    filters: search::FilterQuery,
}

async fn list_documents<E: EmbedSource>(
    State(state): State<AppState<E>>,
    Extension(user): Extension<CurrentUser>,
    Query(params): Query<ListParams>,
) -> Result<Response, ApiError> {
    let limit = params.limit.unwrap_or(25).clamp(1, MAX_LIMIT);
    let offset = params.offset.unwrap_or(0);
    let filters = search::Filters::parse(&params.filters).map_err(list_filter_failure)?;
    let docs = state
        .store
        .list_documents(user.0, limit as i64, offset as i64, filters)
        .await?;
    Ok(
        Json(serde_json::json!({ "documents": docs, "limit": limit, "offset": offset }))
            .into_response(),
    )
}

fn list_filter_failure(err: search::SearchError) -> ApiError {
    match err {
        search::SearchError::Invalid(message) => ApiError::bad_request(message),
        search::SearchError::Db(err) => {
            tracing::error!("document filters failed: {err:#}");
            ApiError::internal("list documents failed")
        }
    }
}

async fn get_document<E: EmbedSource>(
    State(state): State<AppState<E>>,
    Extension(user): Extension<CurrentUser>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let doc: Option<DocBody> = state.store.get_document(user.0, id).await?;
    doc.map(|doc| Json(doc).into_response())
        .ok_or_else(|| ApiError::not_found("no such document"))
}

#[derive(Debug, Deserialize)]
struct TierRequest {
    tier: String,
}

/// `POST /documents/{id}/tier` — move one memory along the storage ladder.
///
/// Only the forward moves (`full`/`archived` to a later tier) and the
/// `archived -> full` restoration are accepted; a move past `semantic` cannot be
/// undone and needs no confirmation beyond the explicit target.
async fn set_document_tier<E: EmbedSource>(
    State(state): State<AppState<E>>,
    Extension(user): Extension<CurrentUser>,
    Path(id): Path<String>,
    body: Bytes,
) -> Result<Response, ApiError> {
    let input: TierRequest = serde_json::from_slice(&body)
        .map_err(|e| ApiError::bad_request(format!("request body is not valid JSON: {e}")))?;
    let target = StorageTier::parse(input.tier.trim()).ok_or_else(|| {
        ApiError::bad_request("tier must be one of: full, archived, semantic, stub")
    })?;
    match state.store.set_tier(user.0, id, target).await {
        Ok(Some(tier)) => Ok(Json(serde_json::json!({ "storage_tier": tier })).into_response()),
        Ok(None) => Err(ApiError::not_found("no such document")),
        Err(error) => match error.downcast::<TierError>() {
            Ok(TierError::Unknown(raw)) => Err(ApiError::bad_request(format!(
                "tier {raw:?} is not one of: full, archived, semantic, stub"
            ))),
            Ok(error) => Err(ApiError::bad_request(error.to_string())),
            Err(error) => {
                tracing::error!("could not change storage tier: {error:#}");
                Err(ApiError::internal("could not change storage tier"))
            }
        },
    }
}

async fn delete_document<E: EmbedSource>(
    State(state): State<AppState<E>>,
    Extension(user): Extension<CurrentUser>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let removed = state.store.delete_document(user.0, id).await?;
    if removed.is_some() {
        Ok(StatusCode::NO_CONTENT.into_response())
    } else {
        Err(ApiError::not_found("no such document"))
    }
}

/// `DELETE /documents` — the caller's whole archive. Other users are untouched.
async fn delete_all_documents<E: EmbedSource>(
    State(state): State<AppState<E>>,
    Extension(user): Extension<CurrentUser>,
) -> Result<Response, ApiError> {
    let deleted = state.store.delete_all_documents(user.0).await?;
    Ok(Json(serde_json::json!({ "deleted": deleted })).into_response())
}

async fn requeue<E: EmbedSource>(
    State(state): State<AppState<E>>,
    Extension(user): Extension<CurrentUser>,
) -> Result<Response, ApiError> {
    let n = state.store.requeue_user(user.0).await?;
    Ok(Json(serde_json::json!({ "requeued_chunks": n })).into_response())
}

async fn not_found() -> Response {
    ApiError::not_found("no such route").into_response()
}

fn idempotency_key(headers: &HeaderMap) -> Result<Option<String>, ApiError> {
    let Some(value) = headers.get("idempotency-key") else {
        return Ok(None);
    };
    let value = value
        .to_str()
        .map_err(|_| ApiError::bad_request("Idempotency-Key must be visible ASCII"))?
        .trim();
    if value.is_empty() {
        return Ok(None);
    }
    if value.len() > 200 {
        return Err(ApiError::bad_request(
            "Idempotency-Key must be at most 200 characters",
        ));
    }
    Ok(Some(value.to_string()))
}

/// Bind `addr` and serve until `shutdown` fires.
pub async fn serve<E: EmbedSource>(
    state: AppState<E>,
    listener: tokio::net::TcpListener,
    shutdown: tokio::sync::watch::Receiver<bool>,
) -> anyhow::Result<()> {
    let app = router(state);
    let mut shutdown = shutdown;
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        let _ = shutdown.wait_for(|value| *value).await;
    })
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::embed::Embedding;
    use crate::sqlite::{SqliteStore, open_in_memory, shared};
    use crate::store;
    use anyhow::{Result as AnyResult, bail};
    use axum::body::Body;
    use axum::http::{HeaderValue, Request};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    const TOKEN: &str = "test-token-0123456789";

    /// Embedder that never touches the network: a fixed vector per text, with an
    /// optional scripted failure so the degraded-search paths are exercised.
    #[derive(Clone)]
    struct Deterministic {
        dim: usize,
        fail: bool,
    }

    impl Deterministic {
        fn ok() -> Self {
            Self {
                dim: 4,
                fail: false,
            }
        }
        fn broken() -> Self {
            Self { dim: 4, fail: true }
        }
    }

    impl EmbedSource for Deterministic {
        async fn embed(&self, texts: Vec<String>) -> AnyResult<Vec<Embedding>> {
            if self.fail {
                bail!("fake endpoint is down");
            }
            Ok(texts
                .iter()
                .map(|text| {
                    let seed = text.len() as f32;
                    Embedding {
                        vector: (0..self.dim)
                            .map(|i| ((i as f32) / self.dim as f32 + seed).sin())
                            .collect(),
                    }
                })
                .collect())
        }
    }

    fn config(extra: &[(&str, &str)]) -> Arc<Config> {
        let mut vars: Vec<(&str, &str)> = vec![
            ("MEM2_TOKEN", TOKEN),
            ("EMBED_MODEL", "test-model"),
            ("EMBED_DIM", "4"),
        ];
        vars.extend_from_slice(extra);
        Arc::new(
            Config::from_lookup(|key| {
                vars.iter()
                    .find(|(k, _)| *k == key)
                    .map(|(_, v)| v.to_string())
            })
            .unwrap(),
        )
    }

    fn state(cfg: Arc<Config>, embedder: Deterministic) -> AppState<Deterministic> {
        AppState::new(
            Arc::new(SqliteStore::new(shared(
                open_in_memory(&cfg.expect()).unwrap(),
            ))),
            cfg,
            embedder,
            Arc::new(tokio::sync::Notify::new()),
        )
    }

    async fn call(app: &Router, req: Request<Body>) -> Response {
        app.clone().oneshot(req).await.unwrap()
    }

    async fn json_of(resp: Response) -> serde_json::Value {
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap()
    }

    fn post_json(path: &str, body: &str) -> Request<Body> {
        Request::builder()
            .method("POST")
            .uri(path)
            .header("content-type", "application/json")
            .header("authorization", format!("Bearer {TOKEN}"))
            .body(Body::from(body.to_string()))
            .unwrap()
    }

    fn put_json(path: &str, body: &str) -> Request<Body> {
        Request::builder()
            .method("PUT")
            .uri(path)
            .header("content-type", "application/json")
            .header("authorization", format!("Bearer {TOKEN}"))
            .body(Body::from(body.to_string()))
            .unwrap()
    }

    fn get_uri(path: &str) -> Request<Body> {
        Request::builder()
            .uri(path)
            .header("authorization", format!("Bearer {TOKEN}"))
            .body(Body::empty())
            .unwrap()
    }

    fn with_token(method: &str, path: &str, token: &str) -> Request<Body> {
        Request::builder()
            .method(method)
            .uri(path)
            .header("authorization", format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap()
    }

    /// The `name=value` part of each `Set-Cookie` header, joined for a request.
    fn set_cookies(response: &Response) -> Vec<String> {
        response
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .map(|value| {
                value
                    .to_str()
                    .unwrap()
                    .split(';')
                    .next()
                    .unwrap()
                    .to_string()
            })
            .collect()
    }

    /// A request authenticated by the forward-auth middleware, as if it arrived
    /// from the trusted 127.0.0.1 proxy for `user`.
    fn forward(method: &str, path: &str, user: &str, body: Option<String>) -> Request<Body> {
        let mut req = Request::builder()
            .method(method)
            .uri(path)
            .header("remote-user", user)
            .body(body.map(Body::from).unwrap_or_else(Body::empty))
            .unwrap();
        req.extensions_mut()
            .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 4000))));
        req
    }

    /// Creates a browser session through the public endpoint and returns the
    /// `Cookie` header and CSRF token a browser would keep.
    async fn session_for_token(app: &Router, token: &str) -> (String, String) {
        let created = call(
            app,
            Request::builder()
                .method("POST")
                .uri("/api/session")
                .header("authorization", format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(created.status(), StatusCode::OK);
        let cookie = set_cookies(&created).join("; ");
        let body = json_of(created).await;
        (cookie, body["csrf_token"].as_str().unwrap().to_string())
    }

    /// A forward-auth session: the proxy identity bootstraps it, then the
    /// browser uses the cookie exactly like a token login.
    async fn session_for_forward(app: &Router, user: &str) -> (String, String) {
        let created = call(app, forward("POST", "/api/session", user, None)).await;
        assert_eq!(created.status(), StatusCode::OK);
        let cookie = set_cookies(&created).join("; ");
        let body = json_of(created).await;
        (cookie, body["csrf_token"].as_str().unwrap().to_string())
    }

    /// A request carrying a session cookie, plus the CSRF header when the method
    /// is unsafe.
    fn with_session(
        method: &str,
        path: &str,
        cookie: &str,
        csrf: &str,
        body: Option<String>,
    ) -> Request<Body> {
        let mut req = Request::builder()
            .method(method)
            .uri(path)
            .header("cookie", cookie)
            .body(body.map(Body::from).unwrap_or_else(Body::empty))
            .unwrap();
        if !matches!(method, "GET" | "HEAD" | "OPTIONS") {
            req.headers_mut().insert(
                crate::auth::CSRF_HEADER,
                HeaderValue::from_str(csrf).unwrap(),
            );
        }
        req
    }

    fn capture_body(text: &str) -> String {
        serde_json::json!({
            "body": text,
            "title": "Brushless motors",
            "url": "https://example.org/brushless",
            "source_type": "web",
        })
        .to_string()
    }

    fn keyed_body(text: &str, external_id: &str) -> String {
        serde_json::json!({
            "body": text,
            "title": "Brushless motors",
            "url": "https://example.org/brushless",
            "source_type": "web",
            "external_id": external_id,
        })
        .to_string()
    }

    fn keyed_json(path: &str, body: &str, key: &str) -> Request<Body> {
        let mut req = post_json(path, body);
        req.headers_mut()
            .insert("idempotency-key", HeaderValue::from_str(key).unwrap());
        req
    }

    #[tokio::test(flavor = "current_thread")]
    async fn protected_routes_reject_a_missing_token() {
        let app = router(state(config(&[]), Deterministic::ok()));
        for (method, path) in [
            ("GET", "/search?q=anything"),
            ("POST", "/discover"),
            ("POST", "/decide"),
            ("GET", "/tags"),
            ("GET", "/documents"),
            ("POST", "/admin/requeue"),
        ] {
            let resp = call(
                &app,
                Request::builder()
                    .method(method)
                    .uri(path)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
            assert_eq!(resp.status(), StatusCode::UNAUTHORIZED, "{method} {path}");
            let body = json_of(resp).await;
            assert_eq!(body["error"], "unauthorized");
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn the_session_route_creates_and_clears_a_server_session() {
        let app = router(state(config(&[]), Deterministic::ok()));
        let created = call(
            &app,
            Request::builder()
                .method("POST")
                .uri("/api/session")
                .header("authorization", format!("Bearer {TOKEN}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(created.status(), StatusCode::OK);

        let headers: Vec<String> = created
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .map(|value| value.to_str().unwrap().to_string())
            .collect();
        // One cookie only: the CSRF token lives in the JSON body and in the
        // session row, never in a JavaScript-readable cookie.
        assert_eq!(headers.len(), 1, "{headers:?}");
        let session = &headers[0];
        assert!(session.starts_with(&format!("{}=", crate::auth::SESSION_COOKIE)));
        assert!(session.contains("HttpOnly"), "{session}");
        assert!(session.contains("Secure"), "{session}");
        assert!(session.contains("SameSite=Strict"), "{session}");
        assert!(session.contains("Path=/"), "{session}");

        let body = json_of(created).await;
        let first_csrf = body["csrf_token"].as_str().unwrap().to_string();
        assert!(!first_csrf.is_empty());

        // The session cookie alone authenticates a safe request, and `/api/me`
        // says which kind of credential it was.
        let cookie = session.split(';').next().unwrap().to_string();
        let me = call(
            &app,
            Request::builder()
                .uri("/api/me")
                .header("cookie", &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(me.status(), StatusCode::OK);
        let me = json_of(me).await;
        assert_eq!(me["auth"], "session");
        assert_eq!(me["user"]["subject"], "default");

        // `GET /api/session` refreshes the token; the old one stops working.
        let refreshed = call(
            &app,
            Request::builder()
                .uri("/api/session")
                .header("cookie", &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(refreshed.status(), StatusCode::OK);
        let refreshed = json_of(refreshed).await;
        let second_csrf = refreshed["csrf_token"].as_str().unwrap().to_string();
        assert_ne!(first_csrf, second_csrf);

        let cleared = call(
            &app,
            Request::builder()
                .method("DELETE")
                .uri("/api/session")
                .header("cookie", &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(cleared.status(), StatusCode::NO_CONTENT);
        let cleared: Vec<String> = cleared
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .map(|value| value.to_str().unwrap().to_string())
            .collect();
        assert_eq!(cleared.len(), 1);
        assert!(cleared[0].contains("Max-Age=0"), "{}", cleared[0]);

        // The deleted row no longer authenticates, even though the browser may
        // still have sent the old cookie value.
        let after = call(
            &app,
            Request::builder()
                .uri("/api/me")
                .header("cookie", &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(after.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_session_cookie_requires_a_matching_csrf_token_for_unsafe_methods() {
        let app = router(state(config(&[]), Deterministic::ok()));
        let (cookie, csrf) = session_for_token(&app, TOKEN).await;

        // A safe request needs no CSRF token.
        let me = call(&app, with_session("GET", "/api/me", &cookie, &csrf, None)).await;
        assert_eq!(me.status(), StatusCode::OK);

        // A cross-site form cannot set this header, so its POST is rejected even
        // though the session cookie is valid.
        let refused = call(
            &app,
            Request::builder()
                .method("POST")
                .uri("/api/keys")
                .header("cookie", &cookie)
                .header("content-type", "application/json")
                .body(Body::from(r#"{"name":"laptop"}"#))
                .unwrap(),
        )
        .await;
        assert_eq!(refused.status(), StatusCode::FORBIDDEN);
        assert_eq!(json_of(refused).await["error"], "forbidden");

        // A guessed value is rejected too; the token is not a constant.
        let guessed = call(
            &app,
            Request::builder()
                .method("POST")
                .uri("/api/keys")
                .header("cookie", &cookie)
                .header(crate::auth::CSRF_HEADER, "1")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"name":"laptop"}"#))
                .unwrap(),
        )
        .await;
        assert_eq!(guessed.status(), StatusCode::FORBIDDEN);

        // With the session's token the request behaves like a bearer request.
        let allowed = call(
            &app,
            with_session(
                "POST",
                "/api/keys",
                &cookie,
                &csrf,
                Some(r#"{"name":"laptop"}"#.to_string()),
            ),
        )
        .await;
        assert_eq!(allowed.status(), StatusCode::CREATED);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_bad_bearer_is_not_rescued_by_a_valid_session() {
        let app = router(state(config(&[]), Deterministic::ok()));
        let (cookie, csrf) = session_for_token(&app, TOKEN).await;

        // An explicit but wrong Authorization header takes the bearer path and
        // fails, even though the cookie alone would have authenticated.
        let mut req = with_session("GET", "/api/me", &cookie, &csrf, None);
        req.headers_mut().insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer wrong-token"),
        );
        let refused = call(&app, req).await;
        assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);

        // The scheme is mandatory: a bare token is not a bearer credential.
        let mut req = with_session("GET", "/api/me", &cookie, &csrf, None);
        req.headers_mut()
            .insert(header::AUTHORIZATION, HeaderValue::from_str(TOKEN).unwrap());
        let bare = call(&app, req).await;
        assert_eq!(bare.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn forward_auth_needs_a_session_for_unsafe_requests() {
        let cfg = config(&[
            ("MEM2_AUTH_MODE", "forward-auth"),
            ("MEM2_TRUSTED_PROXIES", "127.0.0.1"),
        ]);
        let app = router(state(cfg, Deterministic::ok()));

        // Safe requests still work with the proxy identity alone.
        let safe = call(&app, forward("GET", "/tags", "alice", None)).await;
        assert_eq!(safe.status(), StatusCode::OK);

        // Mutations need the session-bound CSRF token, which only exists after
        // the SPA bootstraps a session.
        let refused = call(&app, forward("POST", "/admin/requeue", "alice", None)).await;
        assert_eq!(refused.status(), StatusCode::FORBIDDEN);

        let (cookie, csrf) = session_for_forward(&app, "alice").await;
        let allowed = call(
            &app,
            with_session("POST", "/admin/requeue", &cookie, &csrf, None),
        )
        .await;
        assert_eq!(allowed.status(), StatusCode::OK);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn forward_auth_reads_the_socket_peer_not_just_the_header() {
        let cfg = config(&[
            ("MEM2_AUTH_MODE", "forward-auth"),
            ("MEM2_TRUSTED_PROXIES", "127.0.0.1"),
        ]);
        let app = router(state(cfg, Deterministic::ok()));

        let request = |peer: SocketAddr| {
            let mut req = Request::builder()
                .uri("/tags")
                .header("remote-user", "alice")
                .body(Body::empty())
                .unwrap();
            req.extensions_mut().insert(ConnectInfo(peer));
            req
        };

        let trusted = call(&app, request(SocketAddr::from(([127, 0, 0, 1], 4000)))).await;
        assert_eq!(trusted.status(), StatusCode::OK);

        // The same `Remote-User` header from an untrusted socket is rejected.
        let spoofed = call(&app, request(SocketAddr::from(([10, 0, 0, 5], 4000)))).await;
        assert_eq!(spoofed.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn oidc_tokens_authenticate_through_the_middleware() {
        use crate::auth::test_support::{AUDIENCE, ISSUER, signed};

        let cfg = config(&[
            ("MEM2_AUTH_MODE", "oidc"),
            ("MEM2_OIDC_ISSUER", ISSUER),
            ("MEM2_OIDC_AUDIENCE", AUDIENCE),
            ("MEM2_OIDC_CLIENT_ID", "mem2-web"),
        ]);
        let app = router(
            state(cfg, Deterministic::ok())
                .with_auth(Authenticator::oidc_for_tests(ISSUER, AUDIENCE)),
        );

        let token = signed(
            ISSUER,
            AUDIENCE,
            jsonwebtoken::get_current_timestamp() + 600,
            "alice",
        );
        let allowed = call(&app, with_token("GET", "/tags", &token)).await;
        assert_eq!(allowed.status(), StatusCode::OK);

        // A non-JWT never reaches a handler.
        let refused = call(&app, with_token("GET", "/tags", "not-a-jwt")).await;
        assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn two_users_capture_the_same_url_and_cannot_read_each_other() {
        let cfg = config(&[
            ("MEM2_AUTH_MODE", "forward-auth"),
            ("MEM2_TRUSTED_PROXIES", "127.0.0.1"),
        ]);
        let app = router(state(cfg, Deterministic::ok()));
        let text = "An isolated memory contains the word isolated for every user that captured it.";
        let (alice_cookie, alice_csrf) = session_for_forward(&app, "alice").await;
        let (bob_cookie, bob_csrf) = session_for_forward(&app, "bob").await;

        let alice = call(
            &app,
            with_session(
                "POST",
                "/documents",
                &alice_cookie,
                &alice_csrf,
                Some(capture_body(text)),
            ),
        )
        .await;
        assert_eq!(alice.status(), StatusCode::CREATED);
        let alice = json_of(alice).await;
        let alice_id = alice["id"].as_str().unwrap().to_string();
        assert_eq!(alice["status"], "created");

        // The same URL and body from another user is a new memory, not a duplicate.
        let bob = call(
            &app,
            with_session(
                "POST",
                "/documents",
                &bob_cookie,
                &bob_csrf,
                Some(capture_body(text)),
            ),
        )
        .await;
        assert_eq!(bob.status(), StatusCode::CREATED);
        let bob = json_of(bob).await;
        let bob_id = bob["id"].as_str().unwrap().to_string();
        assert_eq!(bob["status"], "created");
        assert_ne!(alice_id, bob_id);

        // Each user lists and searches only their own copy.
        let listed = json_of(
            call(
                &app,
                with_session("GET", "/documents", &alice_cookie, &alice_csrf, None),
            )
            .await,
        )
        .await;
        assert_eq!(listed["documents"].as_array().unwrap().len(), 1);
        assert_eq!(listed["documents"][0]["id"], alice_id);
        let hits = json_of(
            call(
                &app,
                with_session(
                    "GET",
                    "/search?q=isolated&mode=text",
                    &bob_cookie,
                    &bob_csrf,
                    None,
                ),
            )
            .await,
        )
        .await;
        assert_eq!(hits["total"], 1);
        assert_eq!(hits["results"][0]["document_id"], bob_id);

        // Bob's id is indistinguishable from a missing document for Alice.
        let denied = call(
            &app,
            with_session(
                "GET",
                &format!("/documents/{bob_id}"),
                &alice_cookie,
                &alice_csrf,
                None,
            ),
        )
        .await;
        assert_eq!(denied.status(), StatusCode::NOT_FOUND);
        let denied = call(
            &app,
            with_session(
                "DELETE",
                &format!("/documents/{bob_id}"),
                &alice_cookie,
                &alice_csrf,
                None,
            ),
        )
        .await;
        assert_eq!(denied.status(), StatusCode::NOT_FOUND);

        // The owner still has it after that failed delete.
        let owned = call(
            &app,
            with_session(
                "GET",
                &format!("/documents/{bob_id}"),
                &bob_cookie,
                &bob_csrf,
                None,
            ),
        )
        .await;
        assert_eq!(owned.status(), StatusCode::OK);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn capture_created_replays_with_the_code_it_first_got() {
        let st = state(config(&[]), Deterministic::ok());
        let app = router(st.clone());
        let text = "A brushless DC motor has no brushes: the rotor is a permanent magnet and commutation is electronic.";

        let first = call(
            &app,
            keyed_json("/documents", &keyed_body(text, "page-1"), "key-1"),
        )
        .await;
        assert_eq!(first.status(), StatusCode::CREATED);
        let a = json_of(first).await;
        assert_eq!(a["status"], "created");
        assert_eq!(a["matched_by"], "none");
        assert_eq!(a["duplicate"], false);
        assert_eq!(a["chunk_count"], 1);
        assert_eq!(a["embedded"], false);
        assert!(a["seq"].as_i64().unwrap() >= 1);

        // The same key twice more: same document, same status code, and `matched_by`
        // is the only thing that says this was a replay.
        for _ in 0..2 {
            let replay = call(
                &app,
                keyed_json("/documents", &keyed_body(text, "page-1"), "key-1"),
            )
            .await;
            assert_eq!(replay.status(), StatusCode::CREATED);
            let body = json_of(replay).await;
            assert_eq!(body["id"], a["id"]);
            assert_eq!(body["seq"], a["seq"]);
            assert_eq!(body["status"], "created");
            assert_eq!(body["matched_by"], "idempotency_key");
        }

        // Same identity without an idempotency key: a duplicate matched by the
        // client key, which is 200 because storage created nothing.
        let dup =
            json_of(call(&app, post_json("/documents", &keyed_body(text, "page-1"))).await).await;
        assert_eq!(dup["status"], "duplicate");
        assert_eq!(dup["matched_by"], "external_id");
        assert_eq!(dup["duplicate"], true);
        assert_eq!(dup["id"], a["id"]);

        // A different idempotency key that first saw the duplicate answers 200
        // forever after: the code follows what storage did, not how often the
        // client knocked.
        let other = call(
            &app,
            keyed_json("/documents", &keyed_body(text, "page-1"), "key-2"),
        )
        .await;
        assert_eq!(other.status(), StatusCode::OK);
        assert_eq!(json_of(other).await["matched_by"], "external_id");
        let again = call(
            &app,
            keyed_json("/documents", &keyed_body(text, "page-1"), "key-2"),
        )
        .await;
        assert_eq!(again.status(), StatusCode::OK);
        let again = json_of(again).await;
        assert_eq!(again["matched_by"], "idempotency_key");
        assert_eq!(again["status"], "duplicate");

        // Same identity, new text: refreshed in place with a new seq, and 200
        // because storage created nothing.
        let refresh = call(
            &app,
            post_json(
                "/documents",
                &keyed_body(
                    "A brushless motor with hall sensors needs esc timing calibration before it spins up.",
                    "page-1",
                ),
            ),
        )
        .await;
        assert_eq!(refresh.status(), StatusCode::OK);
        let refresh = json_of(refresh).await;
        assert_eq!(refresh["status"], "updated");
        assert_eq!(refresh["matched_by"], "external_id");
        assert_eq!(refresh["id"], a["id"]);
        assert!(refresh["seq"].as_i64().unwrap() > a["seq"].as_i64().unwrap());

        // The refreshed document is still findable: the text leg resolves its FTS
        // rowid to `document.seq`, so if the two drifted apart the hit would be
        // dropped when the candidate list is joined back to `document`.
        let found = json_of(call(&app, get_uri("/search?q=hall+sensors&mode=text")).await).await;
        assert_eq!(found["total"].as_i64().unwrap(), 1, "{found}");
        assert_eq!(
            found["results"][0]["document_id"].as_str(),
            Some(a["id"].as_str().unwrap())
        );
        // And the replaced text is gone from the index.
        let stale =
            json_of(call(&app, get_uri("/search?q=permanent+magnet&mode=text")).await).await;
        assert_eq!(stale["total"].as_i64().unwrap(), 0, "{stale}");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn capture_validation_answers_bad_request_or_too_large() {
        let app = router(state(config(&[]), Deterministic::ok()));

        let empty = call(&app, post_json("/documents", r#"{"body":"   \n  "}"#)).await;
        assert_eq!(empty.status(), StatusCode::BAD_REQUEST);
        assert_eq!(json_of(empty).await["error"], "bad_request");

        let bad_type = call(
            &app,
            post_json(
                "/documents",
                r#"{"body":"long enough to be a real memory","source_type":"email"}"#,
            ),
        )
        .await;
        assert_eq!(bad_type.status(), StatusCode::BAD_REQUEST);
        assert!(
            json_of(bad_type).await["message"]
                .as_str()
                .unwrap()
                .contains("note"),
            "the message must list the allowed kinds"
        );

        let bad_processing = call(
            &app,
            post_json(
                "/documents",
                r#"{"body":"long enough to be a real memory","processing":"html"}"#,
            ),
        )
        .await;
        assert_eq!(bad_processing.status(), StatusCode::BAD_REQUEST);

        // Verbatim has no hash fallback, so it must carry a key.
        let verbatim_without_key = call(
            &app,
            post_json(
                "/documents",
                r#"{"body":"{\"a\":1}","processing":"verbatim"}"#,
            ),
        )
        .await;
        assert_eq!(verbatim_without_key.status(), StatusCode::BAD_REQUEST);

        // A non-web URL is provenance, not a rejected capture.
        let extension_url = call(
            &app,
            post_json(
                "/documents",
                r#"{"body":"{\"a\":1}","external_id":"cfg","processing":"verbatim","url":"chrome-extension://abc/options.html"}"#,
            ),
        )
        .await;
        assert_eq!(extension_url.status(), StatusCode::CREATED);
        assert_eq!(json_of(extension_url).await["chunk_count"], 0);

        // Oversized bodies are handled by the transport layer, not here: see
        // `oversized_bodies_are_rejected_by_the_transport_limit`.
    }

    #[tokio::test(flavor = "current_thread")]
    async fn oversized_bodies_are_rejected_by_the_transport_limit() {
        let cfg = config(&[("MEM2_MAX_BODY_BYTES", "1024")]);
        let app = router(state(cfg, Deterministic::ok()));
        let resp = call(
            &app,
            post_json(
                "/documents",
                &format!(r#"{{"body":"{}"}}"#, "y".repeat(4096)),
            ),
        )
        .await;
        // The limit layer answers before the handler runs; axum uses 413 for a body
        // over the limit and 400 for one it cannot read to the end.
        assert!(
            resp.status() == StatusCode::PAYLOAD_TOO_LARGE
                || resp.status() == StatusCode::BAD_REQUEST,
            "got {}",
            resp.status()
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn search_legs_and_degradation() {
        let stored = "Commutation of a brushless motor depends on hall sensor timing and back emf.";

        let app = router(state(config(&[]), Deterministic::ok()));
        let captured =
            json_of(call(&app, post_json("/documents", &capture_body(stored))).await).await;
        let id = captured["id"].as_str().unwrap().to_string();

        let hits = json_of(call(&app, get_uri("/search?q=hall%20sensor&mode=text")).await).await;
        assert_eq!(hits["mode"], "text");
        assert_eq!(hits["degraded"], false);
        assert_eq!(hits["total"], 1);
        assert_eq!(hits["results"][0]["document_id"], id);
        assert_eq!(hits["results"][0]["matched"], "text");
        assert_eq!(hits["results"][0]["domain"], "example.org");
        assert!(
            hits["results"][0]["snippet"]
                .as_str()
                .unwrap()
                .contains("hall"),
            "the snippet must carry the matched text: {:?}",
            hits["results"][0]["snippet"]
        );

        // A working endpoint makes hybrid run both legs. The stored chunks have no
        // vectors in this test (no worker runs), so the document can only be found
        // by the text leg — but the semantic leg did run, so it is not degraded.
        let hybrid = json_of(call(&app, get_uri("/search?q=commutation&mode=hybrid")).await).await;
        assert_eq!(hybrid["mode"], "hybrid");
        assert_eq!(hybrid["degraded"], false);
        assert_eq!(hybrid["total"], 1);
        assert_eq!(hybrid["results"][0]["matched"], "text");
        assert!(hybrid["notes"].as_array().unwrap().is_empty());

        // With the endpoint down, hybrid degrades to text and says so; semantic
        // cannot run at all.
        let app = router(state(config(&[]), Deterministic::broken()));
        call(&app, post_json("/documents", &capture_body(stored))).await;

        let degraded =
            json_of(call(&app, get_uri("/search?q=commutation&mode=hybrid")).await).await;
        assert_eq!(degraded["degraded"], true);
        assert_eq!(degraded["total"], 1);
        assert_eq!(degraded["results"][0]["matched"], "text");
        assert!(!degraded["notes"].as_array().unwrap().is_empty());

        let semantic = call(&app, get_uri("/search?q=commutation&mode=semantic")).await;
        assert_eq!(semantic.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(json_of(semantic).await["error"], "service_unavailable");

        // A query made only of short words cannot be matched by a trigram index, and
        // the response has to explain why it is empty.
        let app = router(state(config(&[]), Deterministic::ok()));
        call(&app, post_json("/documents", &capture_body(stored))).await;
        let none = json_of(call(&app, get_uri("/search?q=ab+cd&mode=text")).await).await;
        assert_eq!(none["total"], 0);
        assert_eq!(none["results"].as_array().unwrap().len(), 0);
        assert!(!none["notes"].as_array().unwrap().is_empty());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn post_search_takes_the_query_in_the_body() {
        let app = router(state(config(&[]), Deterministic::ok()));
        call(
            &app,
            post_json(
                "/documents",
                &capture_body("Sourdough starter hydration sits best near a hundred percent."),
            ),
        )
        .await;

        let resp = call(
            &app,
            post_json("/search", r#"{"q":"hydration","mode":"text","limit":5}"#),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::OK);
        let body = json_of(resp).await;
        assert_eq!(body["query"], "hydration");
        assert_eq!(body["limit"], 5);
        assert_eq!(body["total"], 1);

        let bad = call(&app, post_json("/search", "not json")).await;
        assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn document_routes_round_trip_and_delete() {
        let app = router(state(config(&[]), Deterministic::ok()));
        let created = json_of(
            call(
                &app,
                post_json(
                    "/documents",
                    &capture_body(
                        "Esc timing affects kv rating and back emf on a brushless motor.",
                    ),
                ),
            )
            .await,
        )
        .await;
        let id = created["id"].as_str().unwrap().to_string();

        let listed = json_of(call(&app, get_uri("/documents?limit=10")).await).await;
        assert_eq!(listed["documents"].as_array().unwrap().len(), 1);
        assert_eq!(listed["documents"][0]["id"], id);
        assert_eq!(listed["documents"][0]["domain"], "example.org");
        // The list never carries the stored text.
        assert!(listed["documents"][0].get("body").is_none());

        // The archive listing narrows by the same filters as search.
        let by_domain = json_of(call(&app, get_uri("/documents?domain=example.org")).await).await;
        assert_eq!(by_domain["documents"].as_array().unwrap().len(), 1);
        let other_domain =
            json_of(call(&app, get_uri("/documents?domain=example.net")).await).await;
        assert_eq!(other_domain["documents"].as_array().unwrap().len(), 0);
        let by_source = json_of(call(&app, get_uri("/documents?source_type=web")).await).await;
        assert_eq!(by_source["documents"].as_array().unwrap().len(), 1);
        let other_source = json_of(call(&app, get_uri("/documents?source_type=note")).await).await;
        assert_eq!(other_source["documents"].as_array().unwrap().len(), 0);
        // A bare `since` date includes that day, which is well before this capture.
        let since = json_of(call(&app, get_uri("/documents?since=2000-01-01")).await).await;
        assert_eq!(since["documents"].as_array().unwrap().len(), 1);
        let until = json_of(call(&app, get_uri("/documents?until=2000-01-01")).await).await;
        assert_eq!(until["documents"].as_array().unwrap().len(), 0);
        let bad_filter = call(&app, get_uri("/documents?since=nonsense")).await;
        assert_eq!(bad_filter.status(), StatusCode::BAD_REQUEST);

        let one = json_of(call(&app, get_uri(&format!("/documents/{id}"))).await).await;
        assert_eq!(one["id"], id);
        assert!(one["body"].as_str().unwrap().contains("kv rating"));

        let deleted = call(
            &app,
            Request::builder()
                .method("DELETE")
                .uri(format!("/documents/{id}"))
                .header("authorization", format!("Bearer {TOKEN}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(deleted.status(), StatusCode::NO_CONTENT);

        let missing = call(&app, get_uri(&format!("/documents/{id}"))).await;
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);
        assert_eq!(json_of(missing).await["error"], "not_found");

        let counts = json_of(
            call(
                &app,
                Request::builder()
                    .uri("/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await,
        )
        .await;
        assert_eq!(counts["counts"]["documents"], 0);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_verbatim_settings_document_is_keyed_and_readable_by_external_id() {
        let app = router(state(config(&[]), Deterministic::ok()));
        let body = "{\n  \"theme\":   \"dark\",\n  \"sync\": true\n}\n";
        let first = json_of(
            call(
                &app,
                post_json(
                    "/documents",
                    &serde_json::json!({
                        "body": body,
                        "title": "mem2 extension settings",
                        "url": "chrome-extension://abc/options.html",
                        "source_type": "other",
                        "external_id": "mem2-extension/settings",
                        "processing": "verbatim",
                    })
                    .to_string(),
                ),
            )
            .await,
        )
        .await;
        assert_eq!(first["status"], "created");
        assert_eq!(first["chunk_count"], 0);
        let id = first["id"].as_str().unwrap().to_string();

        // The extension finds its document by the client key, not by URL.
        let listed = json_of(
            call(
                &app,
                get_uri("/documents?external_id=mem2-extension/settings"),
            )
            .await,
        )
        .await;
        assert_eq!(listed["documents"].as_array().unwrap().len(), 1);
        assert_eq!(listed["documents"][0]["id"], id);

        let other = json_of(
            call(
                &app,
                get_uri("/documents?external_id=mem2-extension/elsewhere"),
            )
            .await,
        )
        .await;
        assert_eq!(other["documents"].as_array().unwrap().len(), 0);

        let stored = json_of(call(&app, get_uri(&format!("/documents/{id}"))).await).await;
        assert_eq!(stored["body"], body, "verbatim bytes must round-trip");
        assert_eq!(stored["external_id"], "mem2-extension/settings");
        assert_eq!(stored["domain"], serde_json::Value::Null);

        // A changed backup replaces the body in place under the same id.
        let changed = "{\"theme\":\"light\"}";
        let second = json_of(
            call(
                &app,
                post_json(
                    "/documents",
                    &serde_json::json!({
                        "body": changed,
                        "url": "chrome-extension://abc/options.html",
                        "source_type": "other",
                        "external_id": "mem2-extension/settings",
                        "processing": "verbatim",
                    })
                    .to_string(),
                ),
            )
            .await,
        )
        .await;
        assert_eq!(second["id"], id);
        assert_eq!(second["status"], "updated");
        assert_eq!(second["matched_by"], "external_id");

        let stored = json_of(call(&app, get_uri(&format!("/documents/{id}"))).await).await;
        assert_eq!(stored["body"], changed);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn capture_is_no_longer_a_store_route() {
        // `/capture` is only the SPA page now; it no longer accepts writes.
        let app = router(state(config(&[]), Deterministic::ok()));
        let resp = call(&app, post_json("/capture", "{}")).await;
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn deleting_all_documents_empties_the_archive() {
        let app = router(state(config(&[]), Deterministic::ok()));
        for (body, url) in [
            (
                "Sourdough needs a levain and a long, slow fermentation.",
                "https://example.org/sourdough",
            ),
            (
                "A brushless motor switches windings with hall sensors.",
                "https://example.org/brushless",
            ),
        ] {
            let resp = call(
                &app,
                post_json(
                    "/documents",
                    &serde_json::json!({
                        "body": body,
                        "title": "Two memories",
                        "url": url,
                        "source_type": "web",
                    })
                    .to_string(),
                ),
            )
            .await;
            assert_eq!(resp.status(), StatusCode::CREATED);
        }

        let resp = call(
            &app,
            Request::builder()
                .method("DELETE")
                .uri("/documents")
                .header("authorization", format!("Bearer {TOKEN}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(json_of(resp).await["deleted"], 2);

        let listed = json_of(call(&app, get_uri("/documents?limit=10")).await).await;
        assert!(listed["documents"].as_array().unwrap().is_empty());
        let counts = json_of(
            call(
                &app,
                Request::builder()
                    .uri("/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await,
        )
        .await;
        assert_eq!(counts["counts"]["documents"], 0);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn requeue_reports_the_chunks_it_reset() {
        let st = state(config(&[]), Deterministic::ok());
        let app = router(st.clone());
        call(
            &app,
            post_json(
                "/documents",
                &capture_body("Levain and autolyse decide the crumb of a sourdough loaf."),
            ),
        )
        .await;

        let resp = call(
            &app,
            Request::builder()
                .method("POST")
                .uri("/admin/requeue")
                .header("authorization", format!("Bearer {TOKEN}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::OK);
        // Nothing was embedded yet, so nothing was in a state worth requeuing.
        assert_eq!(json_of(resp).await["requeued_chunks"], 0);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn health_and_ui_are_open_and_the_token_flag_is_rendered() {
        let app = router(state(config(&[]), Deterministic::ok()));
        let health = call(
            &app,
            Request::builder()
                .uri("/health")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(health.status(), StatusCode::OK);
        let body = json_of(health).await;
        assert_eq!(body["ok"], true);
        assert_eq!(body["version"], crate::VERSION);
        assert_eq!(body["auth_mode"], "static");
        assert_eq!(body["token_required"], true);
        assert_eq!(body["embedding_model"], "test-model");
        assert_eq!(body["embedding_dim"], 4);
        assert_eq!(body["schema_version"], crate::schema::SCHEMA_VERSION);

        let page = call(
            &app,
            Request::builder().uri("/").body(Body::empty()).unwrap(),
        )
        .await;
        assert_eq!(page.status(), StatusCode::OK);
        let html = String::from_utf8(
            page.into_body()
                .collect()
                .await
                .unwrap()
                .to_bytes()
                .to_vec(),
        )
        .unwrap();
        assert!(html.contains("content=\"true\""));
        assert!(html.contains("window.MEM2_TOKEN_REQUIRED"));
        assert!(!html.contains("__TOKEN_REQUIRED__"));

        // SvelteKit writes hashed files under `/_app/`; the fallback must serve
        // them instead of answering with the shell or a 404.
        if crate::ui::BUILT {
            let asset = crate::ui::ASSETS
                .iter()
                .find(|asset| asset.path.ends_with(".js"))
                .expect("a built SPA has JavaScript assets");
            let served = call(&app, get_uri(&format!("/{}", asset.path))).await;
            assert_eq!(served.status(), StatusCode::OK);
            assert_eq!(
                served.headers()[axum::http::header::CONTENT_TYPE],
                asset.content_type
            );
        }
    }

    /// Search source that answers with one fixed result, or fails, so the
    /// `/discover` route can be exercised without a network.
    #[derive(Clone)]
    struct FakeSearch {
        fail: bool,
    }

    impl SearchSource for FakeSearch {
        fn search<'a>(
            &'a self,
            _query: &'a str,
            _max_results: usize,
        ) -> std::pin::Pin<
            Box<
                dyn std::future::Future<Output = AnyResult<Vec<discover::DiscoverResult>>>
                    + Send
                    + 'a,
            >,
        > {
            let fail = self.fail;
            Box::pin(async move {
                if fail {
                    bail!("upstream is down");
                }
                Ok(vec![discover::DiscoverResult {
                    title: Some("A result".into()),
                    url: "https://example.test/a".into(),
                    content: "Some excerpt.".into(),
                    score: Some(0.75),
                }])
            })
        }
    }

    fn discover_state(cfg: Arc<Config>, fail: bool) -> AppState<Deterministic> {
        state(cfg, Deterministic::ok()).with_discover(Arc::new(FakeSearch { fail }))
    }

    /// Decision source that answers a fixed label set, or fails, so `/decide` can be
    /// exercised without a model.
    #[derive(Clone)]
    struct FakeDecision {
        answers: std::collections::HashMap<String, String>,
        fail: bool,
    }

    impl crate::tag::DecisionSource for FakeDecision {
        fn decide<'a>(
            &'a self,
            _state: serde_json::Value,
            _questions: serde_json::Value,
        ) -> std::pin::Pin<
            Box<
                dyn std::future::Future<
                        Output = AnyResult<std::collections::HashMap<String, String>>,
                    > + Send
                    + 'a,
            >,
        > {
            let answers = self.answers.clone();
            let fail = self.fail;
            Box::pin(async move {
                if fail {
                    bail!("upstream is down");
                }
                Ok(answers)
            })
        }
    }

    fn decide_state(
        cfg: Arc<Config>,
        answers: &[(&str, &str)],
        fail: bool,
    ) -> AppState<Deterministic> {
        state(cfg, Deterministic::ok()).with_decide(Arc::new(FakeDecision {
            answers: answers
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            fail,
        }))
    }

    #[tokio::test(flavor = "current_thread")]
    async fn discover_proxies_results_and_never_writes() {
        let cfg = config(&[("OPENAI_API_KEY", "test-key-not-real")]);
        let app = router(discover_state(cfg, false));

        let resp = call(
            &app,
            post_json(
                "/discover",
                r#"{"query":"  brushless motors  ","max_results":3}"#,
            ),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::OK);
        let body = json_of(resp).await;
        assert_eq!(body["query"], "brushless motors");
        assert_eq!(body["results"].as_array().unwrap().len(), 1);
        assert_eq!(body["results"][0]["url"], "https://example.test/a");

        // The call is a proxy: a document listing afterwards is still empty.
        let listed = call(&app, get_uri("/documents")).await;
        assert_eq!(
            json_of(listed).await["documents"].as_array().unwrap().len(),
            0
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn discover_rejects_bad_input_and_maps_upstream_failure() {
        let cfg = config(&[("OPENAI_API_KEY", "test-key-not-real")]);
        let app = router(discover_state(cfg.clone(), false));

        let empty = call(&app, post_json("/discover", r#"{"query":"   "}"#)).await;
        assert_eq!(empty.status(), StatusCode::BAD_REQUEST);
        assert_eq!(json_of(empty).await["error"], "bad_request");

        let too_many = call(
            &app,
            post_json("/discover", r#"{"query":"x","max_results":99}"#),
        )
        .await;
        assert_eq!(too_many.status(), StatusCode::BAD_REQUEST);

        let broken = router(discover_state(cfg, true));
        let failed = call(&broken, post_json("/discover", r#"{"query":"x"}"#)).await;
        assert_eq!(failed.status(), StatusCode::BAD_GATEWAY);
        assert_eq!(json_of(failed).await["error"], "upstream_error");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn discover_without_a_key_is_503() {
        let app = router(discover_state(config(&[]), false));
        let resp = call(&app, post_json("/discover", r#"{"query":"x"}"#)).await;
        assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn decide_answers_closed_labels_and_degrades_instead_of_failing() {
        let body = r#"{
            "url": "https://example.org/post",
            "title": "A post",
            "source_type": "web",
            "quality": {"root": "body", "chars": 900, "link_density": 0.6, "paragraphs": 1}
        }"#;

        let cfg = config(&[("OPENAI_API_KEY", "test-key-not-real")]);
        let app = router(decide_state(cfg.clone(), &[("capture", "skip")], false));
        let resp = call(&app, post_json("/decide", body)).await;
        assert_eq!(resp.status(), StatusCode::OK);
        let out = json_of(resp).await;
        assert_eq!(out["decision"], "skip");
        assert_eq!(out["degraded"], false);

        // A model failure is a degraded answer, not a 5xx: capture must keep
        // working when the proxy is down.
        let broken = router(decide_state(cfg, &[], true));
        let out = json_of(call(&broken, post_json("/decide", body)).await).await;
        assert_eq!(out["decision"], "unsure");
        assert_eq!(out["degraded"], true);

        // Without a client, the route still answers and says why.
        let no_client = router(state(config(&[]), Deterministic::ok()));
        let out = json_of(call(&no_client, post_json("/decide", body)).await).await;
        assert_eq!(out["decision"], "unsure");
        assert_eq!(out["degraded"], true);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn decide_rejects_an_empty_url() {
        let app = router(decide_state(
            config(&[("OPENAI_API_KEY", "test-key-not-real")]),
            &[],
            false,
        ));
        let resp = call(&app, post_json("/decide", r#"{"url":"   "}"#)).await;
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
        assert_eq!(json_of(resp).await["error"], "bad_request");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn tags_are_listed_with_counts() {
        let cfg = config(&[]);
        let db = shared(open_in_memory(&cfg.expect()).unwrap());
        let app = router(AppState::new(
            Arc::new(SqliteStore::new(db.clone())),
            cfg,
            Deterministic::ok(),
            Arc::new(tokio::sync::Notify::new()),
        ));
        let empty = call(&app, get_uri("/tags")).await;
        assert_eq!(empty.status(), StatusCode::OK);
        assert_eq!(json_of(empty).await["tags"].as_array().unwrap().len(), 0);

        let captured = call(&app, post_json("/documents", &capture_body("tagged body"))).await;
        assert_eq!(captured.status(), StatusCode::CREATED);
        let id = json_of(captured).await["id"].as_str().unwrap().to_string();

        // The worker is not running in this test, so plant the tags and check the
        // listing shape (kind, label, count) rather than the tagging machinery.
        {
            let conn = db.lock().unwrap();
            for (kind, label) in [("topic", "technology"), ("language", "english")] {
                conn.execute(
                    "INSERT INTO document_tag (document_id, kind, label, created_at)
                     VALUES (?1, ?2, ?3, '2026-01-01T00:00:00.000Z')",
                    rusqlite::params![id, kind, label],
                )
                .unwrap();
            }
        }

        let listed = call(&app, get_uri("/tags")).await;
        assert_eq!(listed.status(), StatusCode::OK);
        let body = json_of(listed).await;
        let tags = body["tags"].as_array().unwrap();
        assert_eq!(tags.len(), 2);
        assert!(
            tags.iter()
                .any(|t| t["kind"] == "topic" && t["label"] == "technology" && t["count"] == 1)
        );

        let found = call(&app, get_uri("/documents")).await;
        let doc = json_of(found).await;
        assert_eq!(doc["documents"][0]["tags"].as_array().unwrap().len(), 2);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn api_keys_are_minted_used_and_revoked_immediately() {
        let app = router(state(config(&[]), Deterministic::ok()));
        let (cookie, csrf) = session_for_token(&app, TOKEN).await;

        let created = call(
            &app,
            with_session(
                "POST",
                "/api/keys",
                &cookie,
                &csrf,
                Some(r#"{"name":"laptop"}"#.to_string()),
            ),
        )
        .await;
        assert_eq!(created.status(), StatusCode::CREATED);
        let created = json_of(created).await;
        let secret = created["secret"].as_str().unwrap().to_string();
        let id = created["key"]["id"].as_str().unwrap().to_string();
        assert!(secret.starts_with("mem2_"));
        assert_eq!(created["key"]["name"], "laptop");

        // The list never carries the secret, only the readable prefix.
        let listed =
            json_of(call(&app, with_session("GET", "/api/keys", &cookie, &csrf, None)).await).await;
        let keys = listed["keys"].as_array().unwrap();
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0]["id"], id);
        assert_eq!(keys[0]["prefix"], &secret[..store::API_KEY_PREFIX_CHARS]);
        assert!(keys[0].get("secret").is_none());
        assert!(keys[0].get("key_hash").is_none());

        // The key authenticates collectors by itself, even though static mode has
        // a different bearer token.
        let documents = call(&app, with_token("GET", "/documents", &secret)).await;
        assert_eq!(documents.status(), StatusCode::OK);
        let me = json_of(call(&app, with_token("GET", "/api/me", &secret)).await).await;
        assert_eq!(me["auth_mode"], "static");
        assert_eq!(me["auth"], "bearer");
        assert_eq!(me["user"]["subject"], crate::auth::DEFAULT_USER_ID);

        // A key is not a browser credential: it cannot create a session, and it
        // cannot manage keys.
        let session = call(
            &app,
            Request::builder()
                .method("POST")
                .uri("/api/session")
                .header("authorization", format!("Bearer {secret}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(session.status(), StatusCode::UNAUTHORIZED);
        let keys = call(&app, with_token("GET", "/api/keys", &secret)).await;
        assert_eq!(keys.status(), StatusCode::FORBIDDEN);

        // Revocation is immediate: the same key is rejected on the next request.
        let revoked = call(
            &app,
            with_session("DELETE", &format!("/api/keys/{id}"), &cookie, &csrf, None),
        )
        .await;
        assert_eq!(revoked.status(), StatusCode::NO_CONTENT);
        let denied = call(&app, with_token("GET", "/documents", &secret)).await;
        assert_eq!(denied.status(), StatusCode::UNAUTHORIZED);

        // Revoking an unknown id (or somebody else's) is a 404, not a 500.
        let missing = call(
            &app,
            with_session("DELETE", "/api/keys/not-a-key", &cookie, &csrf, None),
        )
        .await;
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);

        let listed =
            json_of(call(&app, with_session("GET", "/api/keys", &cookie, &csrf, None)).await).await;
        assert!(listed["keys"][0]["revoked_at"].is_string());
        assert!(listed["keys"][0]["last_used_at"].is_string());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn taxonomy_is_per_user_and_validated() {
        let app = router(state(config(&[]), Deterministic::ok()));

        // A user who never edited the list gets the configured defaults.
        let listed = json_of(call(&app, get_uri("/taxonomy")).await).await;
        let kinds = listed["kinds"].as_array().unwrap();
        assert_eq!(kinds.len(), 3, "{listed}");
        assert_eq!(kinds[0]["kind"], "topic");
        assert!(
            kinds[0]["variants"]
                .as_array()
                .unwrap()
                .iter()
                .any(|variant| variant["label"] == "technology")
        );

        let too_few = call(
            &app,
            put_json(
                "/taxonomy",
                r#"{"kinds":[{"kind":"topic","title":"Topic","instructions":"pick","required":true,"variants":[{"label":"only","description":"one"}]}]}"#,
            ),
        )
        .await;
        assert_eq!(too_few.status(), StatusCode::BAD_REQUEST);

        let bad_slug = call(
            &app,
            put_json(
                "/taxonomy",
                r#"{"kinds":[{"kind":"not ok","title":"Topic","instructions":"pick","required":true,"variants":[{"label":"one","description":"x"},{"label":"two","description":"x"}]}]}"#,
            ),
        )
        .await;
        assert_eq!(bad_slug.status(), StatusCode::BAD_REQUEST);

        let saved = call(
            &app,
            put_json(
                "/taxonomy",
                r#"{"kinds":[
                    {"kind":"topic","title":"Topic","instructions":"pick one","required":true,"variants":[{"label":"Rust","description":"systems"},{"label":"cooking","description":"food"}]},
                    {"kind":"Mood","title":"Mood","instructions":"how it feels","required":false,"variants":[{"label":"calm","description":"quiet"},{"label":"urgent","description":"now"}]}
                ]}"#,
            ),
        )
        .await;
        assert_eq!(saved.status(), StatusCode::OK);
        let saved = json_of(saved).await;
        assert_eq!(saved["kinds"][0]["kind"], "topic");
        assert_eq!(saved["kinds"][0]["variants"][0]["label"], "rust");
        assert_eq!(saved["kinds"][0]["variants"][0]["description"], "systems");
        assert_eq!(saved["kinds"][1]["kind"], "mood");

        // A second read keeps the user's list instead of reseeding defaults.
        let listed = json_of(call(&app, get_uri("/taxonomy")).await).await;
        assert_eq!(listed["kinds"].as_array().unwrap().len(), 2);
        assert_eq!(listed["kinds"][0]["variants"][0]["label"], "rust");

        // Manual tags are retired: the per-document route no longer exists.
        let captured = json_of(
            call(
                &app,
                post_json(
                    "/documents",
                    &capture_body("A page about systems programming."),
                ),
            )
            .await,
        )
        .await;
        let id = captured["id"].as_str().unwrap();
        let gone = call(
            &app,
            post_json(&format!("/documents/{id}/tags"), r#"{"label":"manual"}"#),
        )
        .await;
        assert_eq!(gone.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn unknown_routes_and_bad_limits() {
        let app = router(state(config(&[]), Deterministic::ok()));

        // A client-side route gets the SPA shell so a reload or a deep link works.
        let page = call(
            &app,
            Request::builder()
                .uri("/document/some-id")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(page.status(), StatusCode::OK);
        let html = String::from_utf8(
            page.into_body()
                .collect()
                .await
                .unwrap()
                .to_bytes()
                .to_vec(),
        )
        .unwrap();
        assert!(html.contains("__TOKEN_REQUIRED__") || html.contains("MEM2_TOKEN_REQUIRED"));

        // API and asset paths do not fall back to HTML.
        let missing = call(&app, get_uri("/api/nope")).await;
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);
        assert_eq!(json_of(missing).await["error"], "not_found");
        let missing_asset = call(&app, get_uri("/_app/nope.js")).await;
        assert_eq!(missing_asset.status(), StatusCode::NOT_FOUND);

        let over = call(&app, get_uri("/search?q=motor&mode=text&limit=99999")).await;
        assert_eq!(over.status(), StatusCode::BAD_REQUEST);

        let bad_mode = call(&app, get_uri("/search?q=motor&mode=fuzzy")).await;
        assert_eq!(bad_mode.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn every_response_carries_the_hardening_headers() {
        let app = router(state(config(&[]), Deterministic::ok()));
        let resp = call(&app, get_uri("/health")).await;
        assert_eq!(resp.headers()["x-content-type-options"], "nosniff");
        assert_eq!(resp.headers()["x-frame-options"], "DENY");
        assert_eq!(resp.headers()["referrer-policy"], "no-referrer");
        assert_eq!(resp.headers()["cache-control"], "no-store");
        assert!(
            resp.headers()["content-security-policy"]
                .to_str()
                .unwrap()
                .contains("frame-ancestors 'none'")
        );

        // The SPA shell is never cached either.
        let page = call(&app, get_uri("/")).await;
        assert_eq!(page.headers()["cache-control"], "no-store");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn cors_is_off_by_default_and_honours_the_exact_allowlist() {
        let app = router(state(config(&[]), Deterministic::ok()));
        let bare = call(
            &app,
            Request::builder()
                .uri("/health")
                .header("origin", "https://app.example.test")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert!(bare.headers().get("access-control-allow-origin").is_none());

        let app = router(state(
            config(&[("MEM2_CORS_ORIGINS", "https://app.example.test")]),
            Deterministic::ok(),
        ));

        let allowed = call(
            &app,
            Request::builder()
                .uri("/health")
                .header("origin", "https://app.example.test")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(
            allowed.headers()["access-control-allow-origin"],
            "https://app.example.test"
        );

        // The preflight is answered before authentication and allows the CSRF
        // header the SPA has to send.
        let preflight = call(
            &app,
            Request::builder()
                .method("OPTIONS")
                .uri("/documents")
                .header("origin", "https://app.example.test")
                .header("access-control-request-method", "POST")
                .header(
                    "access-control-request-headers",
                    "content-type, x-mem2-csrf",
                )
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(preflight.status(), StatusCode::OK);
        assert_eq!(
            preflight.headers()["access-control-allow-origin"],
            "https://app.example.test"
        );
        assert!(
            preflight.headers()["access-control-allow-headers"]
                .to_str()
                .unwrap()
                .to_ascii_lowercase()
                .contains("x-mem2-csrf")
        );

        let denied = call(
            &app,
            Request::builder()
                .uri("/health")
                .header("origin", "https://evil.example")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert!(
            denied
                .headers()
                .get("access-control-allow-origin")
                .is_none()
        );
    }
}
