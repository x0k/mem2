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
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tower_http::cors::{AllowOrigin, CorsLayer};
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::timeout::TimeoutLayer;
use tower_http::trace::TraceLayer;
use utoipa::{Modify, OpenApi, ToSchema};

use crate::auth::{AuthError, Authenticator, Principal};
use crate::capture::{self, CaptureError};
use crate::config::Config;
use crate::decide;
use crate::discover::{self, DiscoverError, DiscoverResponse, SearchSource};
use crate::embed::EmbedSource;
use crate::error::{ApiError, ApiErrorBody};
use crate::persistence::Store;
use crate::store::{ApiKey, CategoryCount, Counts, Doc};

use crate::decide::DecisionSource;
use crate::policy;
use crate::search::{self, Mode, SearchQuery, SearchRequest};
use crate::store::{CaptureInput, DocBody};
use crate::ui;
use crate::vec;

/// Largest value accepted for `limit`.
pub const MAX_LIMIT: u32 = 200;

/// The request's owner, resolved from [`crate::auth::Principal`] by the auth
/// middleware. Handlers take this extension instead of re-reading the principal,
/// so there is exactly one place where an identity becomes a database user.
#[derive(Debug, Clone, Copy)]
pub struct CurrentUser(pub i64);

/// How the request was authenticated. `/api/internal/keys` is session-only, and
/// `/api/v1/me` reports this so the SPA can tell a browser session from a
/// script token.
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

/// `GET /health` — the public status shape the SPA and `mem2 Capture` poll.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct HealthResponse {
    pub ok: bool,
    pub version: &'static str,
    pub schema_version: i64,
    pub db_backend: &'static str,
    pub embedding_model: String,
    pub embedding_dim: usize,
    /// `static`, `oidc` or `forward-auth`.
    pub auth_mode: &'static str,
    pub token_required: bool,
    /// Public OIDC settings for the SPA's authorization-code + PKCE flow. No
    /// client secret exists here: the SPA is a public client.
    pub oidc_issuer: Option<String>,
    pub oidc_client_id: Option<String>,
    /// `None` when the store could not be read.
    pub counts: Option<Counts>,
}

/// `POST`/`GET /api/internal/session` — a browser session's CSRF token and expiry.
/// The session id itself travels only in the `Set-Cookie` header.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct SessionResponse {
    pub csrf_token: String,
    pub expires_at: String,
}

/// `GET /api/v1/me` — the identity behind the current credential.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct MeResponse {
    pub user: MeUser,
    pub auth_mode: &'static str,
    /// `bearer`, `session` or `forward-auth`.
    pub auth: &'static str,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct MeUser {
    pub id: i64,
    pub subject: String,
    pub issuer: String,
    pub display_name: String,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ListKeysResponse {
    pub keys: Vec<ApiKey>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ListDocumentsResponse {
    pub documents: Vec<Doc>,
    /// Documents matching the filters, before paging — the same `total`
    /// `/search` reports for a query, so a filtered listing can number
    /// its full result set (e.g. a select-all confirmation) from the
    /// pages it already fetched.
    pub total: u64,
    pub limit: u32,
    pub offset: u32,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CategoriesResponse {
    pub categories: Vec<CategoryCount>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct RelatedResponse {
    pub document_id: String,
    pub related: Vec<crate::search::Hit>,
    pub limit: usize,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DeletedResponse {
    pub deleted: u64,
}

/// Body of `POST /api/v1/documents/bulk` — the one endpoint for bulk
/// document operations. `operation` names what to do (currently only
/// `"delete"`); future bulk operations add an operation value here rather
/// than a new route per verb. Every operation shares the selection fields:
/// exactly one of `ids` (an explicit list) or `query` (resolved server-side
/// — every hit of that search, or every document of that filtered listing,
/// covering results the client never paged in). Counting a selection needs no
/// operation of its own: `/search` and the document list both return the
/// matching `total`.
#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
pub struct BulkRequest {
    /// The operation to apply to the selection: `"delete"` today. Unknown
    /// operations are rejected with 400.
    #[serde(default)]
    pub operation: String,
    /// Document ids to apply the operation to (at most 1000 for `delete`;
    /// duplicates are collapsed). Mutually exclusive with `query`.
    #[serde(default)]
    pub ids: Vec<String>,
    /// The search or filtered listing to select by, resolved server-side.
    /// Mutually exclusive with `ids`.
    #[serde(default)]
    pub query: Option<BulkQuery>,
    /// Document ids matched by `query` but individually deselected; they
    /// are kept. Only valid with `query` (at most 10000 entries).
    #[serde(default)]
    pub exclude_ids: Vec<String>,
    // Operation-specific parameters join here as future operations land
    // (each validated only for the operation that defines it).
}

/// The `query` selection of a bulk operation: the search text and mode plus
/// the same filter fields `/search` and `/documents` accept. With an empty
/// `q` the filters alone select (the filtered latest list, no text search).
#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
pub struct BulkQuery {
    /// Search text. Empty selects by the filter fields alone.
    #[serde(default)]
    pub q: String,
    /// `text`, `semantic` or `hybrid` (default); only consulted when `q` is
    /// non-empty. Aliases `fts`/`full` and `vector`/`nn` are also accepted.
    #[serde(default)]
    pub mode: Option<String>,
    /// The same filter fields `/search` and `/documents` accept.
    #[serde(flatten)]
    pub filters: search::FilterQuery,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct BulkResponse {
    /// The operation that was applied (echoed from the request).
    pub operation: String,
    /// Documents selected for the operation, after de-duplication (and, for
    /// a query selection, after exclusions): how many the call applied to.
    pub matched: u64,
    /// `delete` only: how many of the selected documents existed and were
    /// deleted. Absent for operations it does not apply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted: Option<u64>,
    /// `delete` only: selected ids with no such document. Absent for
    /// operations it does not apply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub missing: Option<u64>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ResetReviewsResponse {
    pub reset: u64,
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
    /// The web-search source behind the discover route. A trait object so tests
    /// can swap in a fake and no handler grows a second generic parameter.
    pub discover: Arc<dyn SearchSource>,
    /// The capture-decision source behind the decide route. `None` means the route answers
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
    /// lets the service start without an API key and still answer decide calls as degraded.
    pub fn with_decide(mut self, decide: Arc<dyn DecisionSource>) -> Self {
        self.decide = Some(decide);
        self
    }
}

/// Security schemes for the three auth modes plus the browser session's CSRF
/// header. Per-operation `security` in each `#[utoipa::path]` picks the
/// alternative(s) that actually authenticate that route — notably, key
/// management and consolidation writes are session-only, and unsafe
/// forward-auth requests must bootstrap a session first.
struct SecurityAddon;

impl Modify for SecurityAddon {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        use utoipa::openapi::security::{
            ApiKey, ApiKeyValue, HttpAuthScheme, HttpBuilder, SecurityScheme,
        };
        let components = openapi.components.as_mut().expect("components");
        components.add_security_scheme(
            "bearerAuth",
            SecurityScheme::Http(
                HttpBuilder::new()
                    .scheme(HttpAuthScheme::Bearer)
                    .description(Some(
                        "`Authorization: Bearer …` — `MEM2_TOKEN` in static mode, an OIDC JWT in oidc mode, or a `mem2_…` API key minted from a browser session (any mode, checked per request so revocation is immediate)",
                    ))
                    .build(),
            ),
        );
        components.add_security_scheme(
            "sessionCookie",
            SecurityScheme::ApiKey(ApiKey::Cookie(ApiKeyValue::with_description(
                crate::auth::SESSION_COOKIE,
                "Server-side browser session from `POST /api/internal/session` (`HttpOnly; Secure; SameSite=Strict`). Unsafe requests must also send the `csrfToken` header; bearer requests are CSRF-exempt",
            ))),
        );
        components.add_security_scheme(
            "csrfToken",
            SecurityScheme::ApiKey(ApiKey::Header(ApiKeyValue::with_description(
                "X-Mem2-CSRF",
                "CSRF token returned by `POST`/`GET /api/internal/session`; its SHA-256 is stored in the session row. Required on every unsafe request authenticated by the session cookie",
            ))),
        );
        components.add_security_scheme(
            "forwardAuth",
            SecurityScheme::ApiKey(ApiKey::Header(ApiKeyValue::with_description(
                "Remote-User",
                "Identity asserted by a trusted reverse proxy (forward-auth mode, trusted peers only). Unsafe requests still need a session: bootstrap one via `POST /api/internal/session`",
            ))),
        );
    }
}

/// The OpenAPI document for this API, generated at compile time from
/// the `#[utoipa::path]` annotations and the DTOs' `ToSchema` derives.
/// Served at `GET /api/v1/openapi.json`; `server/openapi.json` is the same
/// document committed to the repo, and a test keeps the two byte-identical
/// so drift fails CI. It describes the public `/api/v1/*` surface plus the
/// first-party `/api/internal/*` routes (see the `info.description` note on
/// their status) and the unversioned `/health` probe. The SPA shell and its
/// assets are not API operations and do not appear.
#[derive(OpenApi)]
#[openapi(
    info(
        title = "mem2 API",
        version = crate::OPENAPI_VERSION,
        description = "A private, searchable second memory for the pages you read and the videos you watch. Capture is opt-in: clients extract text at the edge and `POST /api/v1/documents`; the server never fetches URLs. Document identity is explicit: an idempotency key, then `external_id`, then the body hash — `url` is provenance only and never merges documents. Every route except `/health` and `/api/v1/openapi.json` requires authentication (see the security schemes). Every failure answers the same shape: `{\"error\": \"<code>\", \"message\": \"<text>\"}` with a 4xx/5xx status. The `/api/internal/*` operations documented here are first-party only: they carry no version segment of their own, but they are versioned together with the version named in `info.version` and ship in lockstep with the bundled clients. They are not a public contract and may change in any release — build on `/api/v1/*` instead."
    ),
    modifiers(&SecurityAddon),
    tags(
        (name = "system", description = "Public status and this schema"),
        (name = "documents", description = "Store, list, read, relate and delete memories"),
        (name = "search", description = "Full-text, semantic and hybrid search over the archive"),
        (name = "discovery", description = "Web search proxy and the capture-decision question; both store nothing"),
        (name = "consolidation", description = "The per-user retention graph: what settles, defers or is removed, and when"),
        (name = "session", description = "Browser sessions: exchange a credential for an HttpOnly cookie plus CSRF token"),
        (name = "api-keys", description = "Collector API keys, managed from a browser session only"),
        (name = "account", description = "The identity behind the current credential"),
    ),
    paths(
        health,
        openapi_json,
        create_session,
        get_session,
        delete_session,
        create_document,
        create_document_internal,
        list_documents,
        delete_all_documents,
        get_document,
        delete_document,
        bulk_documents,
        get_related_documents,
        list_categories,
        search_get,
        search_post,
        discover_route,
        decide_route,
        get_consolidation,
        put_consolidation,
        reset_consolidation,
        reset_deferred_reviews,
        list_keys,
        create_key,
        revoke_key,
        me,
    ),
    components(schemas(
        ApiErrorBody,
        HealthResponse,
        SessionResponse,
        MeResponse,
        MeUser,
        ListKeysResponse,
        ListDocumentsResponse,
        CategoriesResponse,
        RelatedResponse,
        DeletedResponse,
        BulkRequest,
        BulkQuery,
        BulkResponse,
        ResetReviewsResponse,
        ConsolidationResponse,
        PutConsolidationRequest,
        CreateKeyRequest,
        DiscoverRequest,
        crate::store::CaptureInput,
        crate::store::CaptureResult,
        crate::store::Doc,
        crate::store::DocBody,
        crate::store::ApiKey,
        crate::store::NewApiKey,
        crate::discover::DiscoverResponse,
        crate::decide::DecideRequest,
        crate::decide::DecideResponse,
        crate::search::SearchQuery,
        crate::search::SearchResponse,
        crate::policy::Pipeline,
    ))
)]
struct ApiDoc;

/// The generated OpenAPI document as a JSON value, built once and cached.
/// Used by `GET /api/v1/openapi.json`, the `openapi` binary that regenerates
/// `server/openapi.json`, and the drift test.
pub fn openapi_spec() -> serde_json::Value {
    static SPEC: std::sync::OnceLock<serde_json::Value> = std::sync::OnceLock::new();
    SPEC.get_or_init(|| {
        serde_json::from_str(&ApiDoc::openapi().to_json().expect("openapi serialises"))
            .expect("generated openapi is valid JSON")
    })
    .clone()
}

/// Build the router. Separate from `serve` so tests can call handlers directly.
///
/// Two route spaces share one auth middleware but not one contract:
///
/// - **Public** `/api/v1/*` — the supported contract: Bearer token / OIDC JWT /
///   API key, explicit identity (idempotency key → `external_id` → body hash);
///   the URL is provenance only, and clients that want page identity
///   canonicalise it themselves (`urlcanon`).
/// - **Internal** `/api/internal/*` — the bundled SPA only, session-only
///   (the session-bootstrap route excepted: it creates the session). These
///   routes are documented in the same OpenAPI document (versioned together
///   with v1, per the `info.description` note) so the SPA can generate from
///   one spec, but they are not a public contract. The test for
///   includability in the public surface is a standalone client (extension,
///   collector, GUI, Android, or a script): routes only the bundled SPA
///   calls stay here.
///
/// `/health` stays unversioned at the root; it is an ops probe, not API.
pub fn router<E: EmbedSource>(state: AppState<E>) -> Router {
    // API keys are managed from a browser session only: a leaked collector key
    // must not be able to mint or revoke other keys.
    let keys = Router::new()
        .route(
            "/api/internal/keys",
            get(list_keys::<E>).post(create_key::<E>),
        )
        .route(
            "/api/internal/keys/{id}",
            axum::routing::delete(revoke_key::<E>),
        );

    // Rewriting the retention graph is a session-only capability, like key
    // management: a leaked collector key must not be able to reconfigure (or
    // reset) how the corpus is forgotten.
    let consolidation_write = Router::new()
        .route(
            "/api/internal/consolidation",
            axum::routing::put(put_consolidation::<E>).delete(reset_consolidation::<E>),
        )
        .route(
            "/api/internal/consolidation/reset-reviews",
            axum::routing::post(reset_deferred_reviews::<E>),
        );

    // Internal is session-only as a whole: the browser-session sub-routers
    // plus the deriving create and the SPA-only routes no standalone client
    // calls (consolidation read — a bearer key must neither derive
    // identities nor manage keys or the retention graph). The session
    // bootstrap route itself lives in the `open` router below and stays
    // self-authenticating, since it is what creates the session. Reads and
    // creates the GUI/Android/extension/collector/scripts make stay on
    // public v1, where they canonicalise client-side via `urlcanon`.
    // Discover is public v1 too (next to `decide`): the desktop GUI runs
    // web search beside memory search, so a bearer key may spend upstream
    // search quota there — the one internal route that crossed over.
    let internal = Router::new()
        .route(
            "/api/internal/documents",
            axum::routing::post(create_document_internal::<E>),
        )
        .route("/api/internal/consolidation", get(get_consolidation::<E>))
        .merge(consolidation_write)
        .merge(keys)
        .route_layer(axum::middleware::from_fn(require_session));

    // axum 0.8 path syntax is `{param}`.
    let api = Router::new()
        .route(
            "/api/v1/search",
            get(search_get::<E>).post(search_post::<E>),
        )
        .route("/api/v1/decide", axum::routing::post(decide_route::<E>))
        .route("/api/v1/discover", axum::routing::post(discover_route::<E>))
        .route("/api/v1/categories", get(list_categories::<E>))
        .route(
            "/api/v1/documents",
            get(list_documents::<E>)
                .post(create_document::<E>)
                .delete(delete_all_documents::<E>),
        )
        .route(
            "/api/v1/documents/bulk",
            axum::routing::post(bulk_documents::<E>),
        )
        .route(
            "/api/v1/documents/{id}",
            get(get_document::<E>).delete(delete_document::<E>),
        )
        .route(
            "/api/v1/documents/{id}/related",
            get(get_related_documents::<E>),
        )
        .route("/api/v1/me", get(me::<E>));

    let open = Router::new()
        .route("/health", get(health::<E>))
        .route("/api/v1/openapi.json", get(openapi_json))
        .route("/", get(index::<E>))
        // The session route authenticates by itself: it has to accept a bearer
        // token before a cookie exists, and it clears a cookie that may already be
        // invalid. Everything else under `/api/v1/` and `/api/internal/` goes
        // through `require_auth`. `POST` is the login/bootstrap step; `GET`
        // refreshes the CSRF token for an existing session; `DELETE` is an
        // idempotent sign-out.
        .route(
            "/api/internal/session",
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
        .merge(internal.route_layer(axum::middleware::from_fn_with_state(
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
            // session with `POST /api/internal/session` first; scripts should use an API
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

/// Rejects every internal route that is not authenticated by a browser
/// session, so a leaked API key cannot mint keys, rewrite the retention
/// graph, or derive identities. Key management is the sharpest instance:
/// a key must never mint another key.
async fn require_session(req: Request, next: Next) -> Response {
    if req.extensions().get::<AuthKind>() == Some(&AuthKind::Session) {
        next.run(req).await
    } else {
        ApiError::forbidden("internal routes require a browser session").into_response()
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
        // JWT and forward-auth keep their exact meaning; revocation
        // deletes the key row, so the store lookup misses it — which
        // is what makes revocation immediate.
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

/// `POST /api/internal/session` — turn a configured credential (`MEM2_TOKEN`, an OIDC JWT
/// or a forward-auth identity) into an opaque server-side session. API keys are
/// deliberately not accepted here: they are for collectors, not for creating a
/// browser session.
#[utoipa::path(
    post,
    path = "/api/internal/session",
    tag = "session",
    security(("bearerAuth" = []), ("forwardAuth" = [])),
    responses(
        (status = 200, description = "Session created; the session id is set as an HttpOnly `__Host-mem2_session` cookie and the CSRF token returned in the body. An existing session is rotated. API keys are rejected here", body = SessionResponse,
            headers(("set-cookie" = String, description = "`__Host-mem2_session=<id>; HttpOnly; Secure; SameSite=Strict; Path=/`"))),
        (status = 401, description = "Missing or invalid credential", body = ApiErrorBody),
        (status = 500, description = "Could not resolve the user or create the session", body = ApiErrorBody),
    )
)]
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

    let mut response = Json(SessionResponse {
        csrf_token: session.csrf,
        expires_at: session.expires_at,
    })
    .into_response();
    response
        .headers_mut()
        .append(header::SET_COOKIE, crate::auth::session_cookie(&session.id));
    response
}

/// `GET /api/internal/session` — refresh the CSRF token for an existing session. The
/// plaintext token exists only in this response; the row keeps its hash.
#[utoipa::path(
    get,
    path = "/api/internal/session",
    tag = "session",
    security(("sessionCookie" = [])),
    responses(
        (status = 200, description = "Fresh CSRF token for the existing session (the previous token stops working)", body = SessionResponse),
        (status = 401, description = "No, invalid or expired session", body = ApiErrorBody),
        (status = 500, description = "Could not refresh the session", body = ApiErrorBody),
    )
)]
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
        Ok(Some(csrf)) => Json(SessionResponse {
            csrf_token: csrf,
            expires_at: session.expires_at,
        })
        .into_response(),
        Ok(None) => ApiError::unauthorized("invalid or expired session").into_response(),
        Err(e) => {
            tracing::error!("could not rotate the session CSRF token: {e:#}");
            ApiError::internal("could not refresh the session").into_response()
        }
    }
}

/// `DELETE /api/internal/session` — delete the server-side session and clear the cookie.
/// Idempotent: clearing an absent or expired session is not an error.
#[utoipa::path(
    delete,
    path = "/api/internal/session",
    tag = "session",
    security(("sessionCookie" = [])),
    responses(
        (status = 204, description = "Session deleted and cookie cleared (idempotent)",
            headers(("set-cookie" = String, description = "`__Host-mem2_session=; HttpOnly; Secure; SameSite=Strict; Path=/; Max-Age=0`"))),
    )
)]
async fn delete_session<E: EmbedSource>(
    State(state): State<AppState<E>>,
    headers: HeaderMap,
) -> Response {
    if let Some(id) = crate::auth::session_id(&headers)
        && let Err(e) = state.store.delete_session(id).await
    {
        tracing::warn!("could not delete a session: {e:#}");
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

#[utoipa::path(
    get,
    path = "/health",
    tag = "system",
    responses(
        (status = 200, description = "Service status, version, auth mode and document/chunk counts", body = HealthResponse),
    )
)]
async fn health<E: EmbedSource>(State(state): State<AppState<E>>) -> Response {
    let counts = state.store.counts().await.ok();
    let cfg = &state.cfg;
    Json(HealthResponse {
        ok: true,
        version: crate::VERSION,
        schema_version: crate::schema::SCHEMA_VERSION,
        db_backend: state.store.backend(),
        embedding_model: cfg.model.clone(),
        embedding_dim: cfg.dim,
        auth_mode: cfg.auth_mode.as_str(),
        token_required: cfg.token_required(),
        oidc_issuer: cfg.oidc_issuer.clone(),
        oidc_client_id: cfg.oidc_client_id.clone(),
        counts,
    })
    .into_response()
}

#[utoipa::path(
    get,
    path = "/api/v1/openapi.json",
    tag = "system",
    responses(
        (status = 200, description = "This OpenAPI 3 document, generated from the router and DTOs this binary serves"),
    )
)]
async fn openapi_json() -> Json<serde_json::Value> {
    Json(openapi_spec())
}

async fn index<E: EmbedSource>(State(state): State<AppState<E>>) -> Response {
    let html = ui::render_index(state.cfg.token_required(), &state.cfg.title);
    Html(html).into_response()
}

/// Anything that is not an API route or a bundled asset is a client-side route:
/// `/document/…`, `/keys`, `/account`, `/auth/callback`. Serving the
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
    if read && let Some((bytes, content_type)) = ui::asset(path) {
        return ([(axum::http::header::CONTENT_TYPE, content_type)], bytes).into_response();
    }
    let api = [
        // `/api/v1/…` (public) and `/api/internal/…` (first-party) both live
        // under this one prefix.
        "/api/",
        // Retired root routes (the pre-split flat space, plus the encounter
        // redesign's `/tags` family). Kept here so stale clients get a JSON
        // 404 instead of SPA HTML they cannot parse.
        "/admin/",
        "/search",
        "/discover",
        "/decide",
        "/documents",
        "/categories",
        "/consolidation",
        "/tags",
        "/taxonomy",
        "/topics",
        "/labels",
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

/// Stores one document: the create half of `/api/v1/documents`.
#[utoipa::path(
    post,
    path = "/api/v1/documents",
    tag = "documents",
    security(("bearerAuth" = []), ("sessionCookie" = [], "csrfToken" = [])),
    params(
        ("idempotency-key" = Option<String>, Header, description = "Retry key (at most 200 chars). Takes precedence over the body's `idempotency_key`; a replay answers with the original response and status code"),
    ),
    request_body(content = CaptureInput, description = "The captured text and metadata. Identity: idempotency key, then `external_id`, then body hash", content_type = "application/json"),
    responses(
        (status = 201, description = "A new document was created", body = crate::store::CaptureResult),
        (status = 200, description = "Duplicate, in-place refresh under the same `external_id`, or idempotent replay; `matched_by` says which", body = crate::store::CaptureResult),
        (status = 400, description = "Empty or invalid JSON body, unknown `processing`/`source_type`, verbatim without `external_id`, or `quality.link_density` outside 0–1", body = ApiErrorBody),
        (status = 401, description = "Missing or invalid credential", body = ApiErrorBody),
        (status = 403, description = "Session request without a valid `X-Mem2-CSRF` header", body = ApiErrorBody),
        (status = 413, description = "Body over the configured `MEM2_MAX_BODY_BYTES` limit", body = ApiErrorBody),
        (status = 500, description = "Capture failed", body = ApiErrorBody),
    )
)]
async fn create_document<E: EmbedSource>(
    State(state): State<AppState<E>>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ApiError> {
    let input = parse_capture_input(&headers, &body)?;
    store_capture(state, user.0, &input).await
}

/// `POST /api/internal/documents` — the web app's create route. Identical to
/// the public create except for one step, done here in the handler wrapper
/// (never in `capture::prepare`, so the public semantics stay unchanged):
/// a prose capture carrying a URL but no `external_id` derives its identity
/// from the canonical URL, via the shared `urlcanon` crate, so the SPA
/// ships no canonicaliser of its own. Session-only like the rest of the
/// internal surface; every other client canonicalises client-side and
/// posts an explicit key to the public create.
#[utoipa::path(
    post,
    path = "/api/internal/documents",
    tag = "documents",
    security(("sessionCookie" = [], "csrfToken" = [])),
    params(
        ("idempotency-key" = Option<String>, Header, description = "Retry key (at most 200 chars). Takes precedence over the body's `idempotency_key`; a replay answers with the original response and status code"),
    ),
    request_body(content = CaptureInput, description = "Like the public create, plus server-side derivation: a prose capture with a URL but no `external_id` is keyed by the canonical URL", content_type = "application/json"),
    responses(
        (status = 201, description = "A new document was created", body = crate::store::CaptureResult),
        (status = 200, description = "Duplicate, in-place refresh under the same `external_id`, or idempotent replay; `matched_by` says which", body = crate::store::CaptureResult),
        (status = 400, description = "Empty or invalid JSON body, unknown `processing`/`source_type`, verbatim without `external_id`, or `quality.link_density` outside 0–1", body = ApiErrorBody),
        (status = 401, description = "Missing or invalid credential", body = ApiErrorBody),
        (status = 403, description = "Session request without a valid `X-Mem2-CSRF` header", body = ApiErrorBody),
        (status = 413, description = "Body over the configured `MEM2_MAX_BODY_BYTES` limit", body = ApiErrorBody),
        (status = 500, description = "Capture failed", body = ApiErrorBody),
    )
)]
async fn create_document_internal<E: EmbedSource>(
    State(state): State<AppState<E>>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ApiError> {
    let mut input = parse_capture_input(&headers, &body)?;
    derive_external_id(&mut input);
    store_capture(state, user.0, &input).await
}

/// The internal route's one convenience, applied by
/// [`create_document_internal`] only: no explicit key + a URL + prose →
/// `external_id = canonicalize(url)`. An explicit key always wins; verbatim
/// is never derived (it still requires an explicit key, enforced by
/// `capture::prepare`); a URL that does not canonicalise, or whose canonical
/// form exceeds the external-id ceiling, keeps no key and falls back to
/// body-hash identity. The stored `url` is never rewritten.
fn derive_external_id(input: &mut CaptureInput) {
    use crate::store::Processing;

    if input.processing == Some(Processing::Verbatim) {
        return;
    }
    if input
        .external_id
        .as_deref()
        .is_some_and(|id| !id.trim().is_empty())
    {
        return;
    }
    let Some(url) = input
        .url
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
    else {
        return;
    };
    if let Some(canonical) =
        crate::url::canonicalize(url).filter(|c| c.len() <= capture::MAX_EXTERNAL_ID_BYTES)
    {
        input.external_id = Some(canonical);
    }
}

/// Parse the capture body and fold in the `Idempotency-Key` header, which
/// takes precedence over the body's key (if both are present the header is
/// the authoritative retry signal).
fn parse_capture_input(headers: &HeaderMap, body: &Bytes) -> Result<CaptureInput, ApiError> {
    if body.is_empty() {
        return Err(ApiError::bad_request("request body is empty"));
    }
    let mut input: CaptureInput = serde_json::from_slice(body)
        .map_err(|e| ApiError::bad_request(format!("request body is not valid JSON: {e}")))?;
    if let Some(header_key) = idempotency_key(headers)? {
        input.idempotency_key = Some(header_key);
    }
    Ok(input)
}

async fn store_capture<E: EmbedSource>(
    state: AppState<E>,
    user_id: i64,
    input: &CaptureInput,
) -> Result<Response, ApiError> {
    let cfg = state.cfg.clone();
    // Validation is pure CPU over bytes already in memory, so it stays off the
    // database path. The write itself is one backend transaction.
    let prepared = capture::prepare(&cfg, &capture::Request::from_capture_input(input))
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
    Ok((status, Json(out.result)).into_response())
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
        Ok(CaptureError::BadQuality) => {
            ApiError::bad_request("quality link_density must be a finite number between 0 and 1")
        }
        Err(e) => {
            tracing::error!("capture task failed: {e:#}");
            ApiError::internal("capture failed")
        }
    }
}

/// `GET /api/v1/search?q=...&mode=hybrid` is the everyday path; POST takes the same
/// fields as JSON in the body (query string still fills in anything the body omits).
#[utoipa::path(
    get,
    path = "/api/v1/search",
    tag = "search",
    security(("bearerAuth" = []), ("sessionCookie" = []), ("forwardAuth" = [])),
    params(
        ("q" = String, Query, description = "Search text (required, non-empty; at most `MEM2_MAX_QUERY_CHARS` characters)"),
        ("mode" = Option<String>, Query, description = "`text`, `semantic` or `hybrid` (default). Aliases `fts`/`full`, `vector`/`nn` are also accepted"),
        ("limit" = Option<u32>, Query, description = "Results per page, 1–200 (default 25)", minimum = 1, maximum = 200),
        ("offset" = Option<u32>, Query, description = "Results to skip (default 0)"),
        ("source_type" = Option<String>, Query, description = "Only this source type (`note`, `web`, `video`, `document`, `other`)"),
        ("domain" = Option<String>, Query, description = "Only this exact domain"),
        ("since" = Option<String>, Query, description = "Captured at or after this timestamp"),
        ("until" = Option<String>, Query, description = "Captured before this timestamp"),
        ("external_id" = Option<String>, Query, description = "Only the document stored under this client key"),
        ("url" = Option<String>, Query, description = "Only documents stored with this exact provenance URL"),
        ("category" = Option<Vec<String>>, Query, style = Form, explode = true, description = "Assigned categories as repeatable `kind:label` entries (e.g. `durability:ephemeral`). OR within a kind, AND across kinds"),
    ),
    responses(
        (status = 200, description = "Search results. Hybrid/semantic degrade to text-only with `degraded: true` when the embedding endpoint is unavailable", body = crate::search::SearchResponse),
        (status = 400, description = "Missing `q`, unknown `mode`, `limit` outside 1–200, invalid category filter or timestamp", body = ApiErrorBody),
        (status = 401, description = "Missing or invalid credential", body = ApiErrorBody),
        (status = 403, description = "Forbidden", body = ApiErrorBody),
        (status = 503, description = "Semantic search requested but the embedding endpoint is unavailable", body = ApiErrorBody),
        (status = 500, description = "Search failed", body = ApiErrorBody),
    )
)]
async fn search_get<E: EmbedSource>(
    State(state): State<AppState<E>>,
    Extension(user): Extension<CurrentUser>,
    Query(params): Query<SearchQuery>,
) -> Result<Response, ApiError> {
    run_search(state, user.0, params, None).await
}

#[utoipa::path(
    post,
    path = "/api/v1/search",
    tag = "search",
    security(("bearerAuth" = []), ("sessionCookie" = [], "csrfToken" = [])),
    params(
        ("q" = Option<String>, Query, description = "Used only when no JSON body is sent; see the body description"),
        ("mode" = Option<String>, Query, description = "Used only when no JSON body is sent"),
        ("limit" = Option<u32>, Query, description = "Used only when no JSON body is sent"),
        ("offset" = Option<u32>, Query, description = "Used only when no JSON body is sent"),
        ("source_type" = Option<String>, Query, description = "Used only when no JSON body is sent"),
        ("domain" = Option<String>, Query, description = "Used only when no JSON body is sent"),
        ("since" = Option<String>, Query, description = "Used only when no JSON body is sent"),
        ("until" = Option<String>, Query, description = "Used only when no JSON body is sent"),
        ("external_id" = Option<String>, Query, description = "Used only when no JSON body is sent"),
        ("url" = Option<String>, Query, description = "Used only when no JSON body is sent"),
        ("category" = Option<Vec<String>>, Query, style = Form, explode = true, description = "Used only when no JSON body is sent"),
    ),
    request_body(content = SearchQuery, description = "Same fields as the GET query string. A non-empty body replaces the query string entirely; with no body, the query string is used", content_type = "application/json"),
    responses(
        (status = 200, description = "Search results", body = crate::search::SearchResponse),
        (status = 400, description = "Missing `q`, unknown `mode`, `limit` outside 1–200, invalid body or filter", body = ApiErrorBody),
        (status = 401, description = "Missing or invalid credential", body = ApiErrorBody),
        (status = 403, description = "Session request without a valid `X-Mem2-CSRF` header", body = ApiErrorBody),
        (status = 503, description = "Semantic search requested but the embedding endpoint is unavailable", body = ApiErrorBody),
        (status = 500, description = "Search failed", body = ApiErrorBody),
    )
)]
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

    let query_vec = embed_query(&state, &req).await?;
    let degraded = req.mode != Mode::Text && query_vec.is_none();

    let out = search::run(state.store.as_ref(), user_id, &req, query_vec.as_deref())
        .await
        .map_err(search_failure)?;

    Ok(Json(out.with_degraded(degraded)).into_response())
}

/// Embeds the query text for the semantic leg. Query embedding is the one
/// network call in the request path: it happens before the connection mutex
/// is taken, and its failure degrades hybrid search rather than ending it —
/// except a purely semantic search, which has no text leg to fall back on
/// and answers 503. `None` for text mode, and for a degraded hybrid/semantic
/// run whose caller may still use the text leg.
async fn embed_query<E: EmbedSource>(
    state: &AppState<E>,
    req: &SearchRequest,
) -> Result<Option<Vec<i8>>, ApiError> {
    if req.mode == Mode::Text {
        return Ok(None);
    }
    match state.embedder.embed(vec![req.q.clone()]).await {
        Ok(vectors) => Ok(vectors.into_iter().next().map(|e| vec::quantize(&e.vector))),
        Err(err) => {
            tracing::warn!("query embedding failed: {err:#}");
            if req.mode == Mode::Semantic {
                return Err(ApiError::service_unavailable(
                    "the embedding endpoint is unavailable, so semantic search cannot run",
                ));
            }
            Ok(None)
        }
    }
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

/// `POST /api/v1/discover` body. `max_results` defaults to 5 and caps at 20.
#[derive(Debug, Default, Deserialize, ToSchema)]
struct DiscoverRequest {
    #[serde(default)]
    query: String,
    #[serde(default)]
    #[schema(minimum = 1, maximum = 20)]
    max_results: Option<u32>,
}

/// `POST /api/v1/discover` — proxy one web-search call, persist nothing.
///
/// The upstream is not keyed by document, so there is no cache and no write. The
/// query and the result text deliberately never reach `tracing`: the request line
/// (POST body) is not logged, and the failure mapper only reports the status.
/// Public like `decide`: standalone clients (the desktop GUI above all) run web
/// search beside memory search with a bearer credential, so an API key may
/// spend upstream search quota here.
#[utoipa::path(
    post,
    path = "/api/v1/discover",
    tag = "discovery",
    security(("bearerAuth" = []), ("sessionCookie" = [], "csrfToken" = [])),
    request_body = DiscoverRequest,
    responses(
        (status = 200, description = "Web results from the configured search endpoint; nothing is stored", body = crate::discover::DiscoverResponse),
        (status = 400, description = "Empty query or invalid body", body = ApiErrorBody),
        (status = 401, description = "Missing or invalid credential", body = ApiErrorBody),
        (status = 403, description = "Session request without a valid `X-Mem2-CSRF` header", body = ApiErrorBody),
        (status = 502, description = "The search endpoint failed or returned an unreadable response", body = ApiErrorBody),
        (status = 503, description = "No `OPENAI_API_KEY` configured, so discovery is disabled", body = ApiErrorBody),
        (status = 504, description = "The search endpoint timed out", body = ApiErrorBody),
    )
)]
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

/// `POST /api/v1/decide` answers one capture question. It is intentionally
/// not a general-purpose classifier: the request shape is the extension's
/// candidate summary, and the response is a closed label set.
#[utoipa::path(
    post,
    path = "/api/v1/decide",
    tag = "discovery",
    security(("bearerAuth" = []), ("sessionCookie" = [], "csrfToken" = [])),
    request_body = crate::decide::DecideRequest,
    responses(
        (status = 200, description = "One closed label (`keep`, `skip` or `unsure`); `degraded` means no model answer was available and the local policy wins", body = crate::decide::DecideResponse),
        (status = 400, description = "Missing/non-http(s) `url`, overlong fields, or invalid body", body = ApiErrorBody),
        (status = 401, description = "Missing or invalid credential", body = ApiErrorBody),
        (status = 403, description = "Session request without a valid `X-Mem2-CSRF` header", body = ApiErrorBody),
    )
)]
async fn decide_route<E: EmbedSource>(
    State(state): State<AppState<E>>,
    body: Bytes,
) -> Result<Response, ApiError> {
    if body.is_empty() {
        return Err(ApiError::bad_request("request body is empty"));
    }
    let req: decide::DecideRequest = serde_json::from_slice(&body)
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

/// `POST /api/internal/keys` body. The name is required, at most 100 characters.
#[derive(Debug, Default, Deserialize, ToSchema)]
struct CreateKeyRequest {
    #[serde(default)]
    #[schema(max_length = 100)]
    name: String,
}

/// `GET /api/internal/keys` — list the caller's keys, never their secrets.
/// Session-only: a leaked collector key cannot list keys.
#[utoipa::path(
    get,
    path = "/api/internal/keys",
    tag = "api-keys",
    security(("sessionCookie" = [])),
    responses(
        (status = 200, description = "The caller's keys, never their secrets. Session-only: a leaked collector key cannot list keys", body = ListKeysResponse),
        (status = 401, description = "Missing or invalid credential", body = ApiErrorBody),
        (status = 403, description = "Not a browser session", body = ApiErrorBody),
    )
)]
async fn list_keys<E: EmbedSource>(
    State(state): State<AppState<E>>,
    Extension(user): Extension<CurrentUser>,
) -> Result<Response, ApiError> {
    let keys = state.store.list_api_keys(user.0).await?;
    Ok(Json(ListKeysResponse { keys }).into_response())
}

/// `POST /api/internal/keys` — mint one key. The `secret` field is the only copy.
#[utoipa::path(
    post,
    path = "/api/internal/keys",
    tag = "api-keys",
    security(("sessionCookie" = [], "csrfToken" = [])),
    request_body(content = CreateKeyRequest, description = "An absent/empty body is treated as an empty name and rejected", content_type = "application/json"),
    responses(
        (status = 201, description = "Minted key; `secret` is the only copy — the database stores its hash and a short prefix", body = crate::store::NewApiKey),
        (status = 400, description = "Name missing, over 100 characters, or containing control characters", body = ApiErrorBody),
        (status = 401, description = "Missing or invalid credential", body = ApiErrorBody),
        (status = 403, description = "Not a browser session, or session without a valid `X-Mem2-CSRF` header", body = ApiErrorBody),
    )
)]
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

/// `DELETE /api/internal/keys/{id}` — revoke one of the caller's keys.
#[utoipa::path(
    delete,
    path = "/api/internal/keys/{id}",
    tag = "api-keys",
    security(("sessionCookie" = [], "csrfToken" = [])),
    params(("id" = String, Path, description = "API key id")),
    responses(
        (status = 204, description = "Revoked; takes effect on the next request using it"),
        (status = 401, description = "Missing or invalid credential", body = ApiErrorBody),
        (status = 403, description = "Not a browser session, or session without a valid `X-Mem2-CSRF` header", body = ApiErrorBody),
        (status = 404, description = "No such key", body = ApiErrorBody),
    )
)]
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

/// `GET /api/v1/me` — the identity behind the current bearer token, session
/// cookie or proxy header.
#[utoipa::path(
    get,
    path = "/api/v1/me",
    tag = "account",
    security(("bearerAuth" = []), ("sessionCookie" = []), ("forwardAuth" = [])),
    responses(
        (status = 200, description = "The identity behind the current bearer token, session cookie or proxy header, and how it authenticated", body = MeResponse),
        (status = 401, description = "Missing or invalid credential", body = ApiErrorBody),
        (status = 403, description = "Forbidden", body = ApiErrorBody),
    )
)]
async fn me<E: EmbedSource>(
    State(state): State<AppState<E>>,
    Extension(user): Extension<CurrentUser>,
    Extension(principal): Extension<Principal>,
    Extension(kind): Extension<AuthKind>,
) -> Response {
    Json(MeResponse {
        user: MeUser {
            id: user.0,
            subject: principal.id,
            issuer: principal.issuer,
            display_name: principal.display_name,
        },
        auth_mode: state.cfg.auth_mode.as_str(),
        auth: kind.as_str(),
    })
    .into_response()
}

/// `GET /api/internal/consolidation` — the caller's retention graph. Every user has a
/// stored row, seeded with the built-in default at creation.
#[utoipa::path(
    get,
    path = "/api/internal/consolidation",
    tag = "consolidation",
    security(("sessionCookie" = [])),
    responses(
        (status = 200, description = "The caller's retention graph", body = ConsolidationResponse),
        (status = 401, description = "Missing or invalid credential", body = ApiErrorBody),
        (status = 403, description = "Forbidden", body = ApiErrorBody),
    )
)]
async fn get_consolidation<E: EmbedSource>(
    State(state): State<AppState<E>>,
    Extension(user): Extension<CurrentUser>,
) -> Result<Response, ApiError> {
    let stored = state.store.consolidation_pipeline(user.0).await?;
    Ok(Json(consolidation_response(stored)).into_response())
}

/// `PUT /api/internal/consolidation` body.
#[derive(Debug, Deserialize, ToSchema)]
struct PutConsolidationRequest {
    pipeline: policy::Pipeline,
}

/// `PUT /api/internal/consolidation` — replace the graph. The server is the authority on what
/// the worker can evaluate, so validation happens here even though the editor
/// mirrors it.
#[utoipa::path(
    put,
    path = "/api/internal/consolidation",
    tag = "consolidation",
    security(("sessionCookie" = [], "csrfToken" = [])),
    request_body = PutConsolidationRequest,
    responses(
        (status = 200, description = "The normalised graph as stored", body = ConsolidationResponse),
        (status = 400, description = "Invalid graph (see `Pipeline` validation: entry, wiring, per-kind fields and ranges)", body = ApiErrorBody),
        (status = 401, description = "Missing or invalid credential", body = ApiErrorBody),
        (status = 403, description = "Not a browser session, or session without a valid `X-Mem2-CSRF` header", body = ApiErrorBody),
    )
)]
async fn put_consolidation<E: EmbedSource>(
    State(state): State<AppState<E>>,
    Extension(user): Extension<CurrentUser>,
    body: Bytes,
) -> Result<Response, ApiError> {
    if body.is_empty() {
        return Err(ApiError::bad_request("request body is empty"));
    }
    let request: PutConsolidationRequest = serde_json::from_slice(&body).map_err(|error| {
        ApiError::bad_request(format!("request body is not valid JSON: {error}"))
    })?;
    // Normalise first, then validate what will actually be stored: blanks
    // and duplicates are dropped by normalisation, so validating the raw
    // body could accept (and store) a graph that matches nothing.
    let pipeline = policy::normalise(&request.pipeline);
    policy::validate(&pipeline).map_err(ApiError::bad_request)?;
    let json =
        serde_json::to_string(&pipeline).map_err(|error| ApiError::internal(error.to_string()))?;
    state
        .store
        .save_consolidation_pipeline(user.0, json)
        .await?;
    Ok(Json(ConsolidationResponse { pipeline }).into_response())
}

/// `DELETE /api/internal/consolidation` — write the built-in default back over the stored
/// graph and return it. The row always exists; reset replaces its contents.
#[utoipa::path(
    delete,
    path = "/api/internal/consolidation",
    tag = "consolidation",
    security(("sessionCookie" = [], "csrfToken" = [])),
    responses(
        (status = 200, description = "The built-in default graph, written back over the stored one", body = ConsolidationResponse),
        (status = 401, description = "Missing or invalid credential", body = ApiErrorBody),
        (status = 403, description = "Not a browser session, or session without a valid `X-Mem2-CSRF` header", body = ApiErrorBody),
    )
)]
async fn reset_consolidation<E: EmbedSource>(
    State(state): State<AppState<E>>,
    Extension(user): Extension<CurrentUser>,
) -> Result<Response, ApiError> {
    let pipeline = policy::default_pipeline();
    let json =
        serde_json::to_string(&pipeline).map_err(|error| ApiError::internal(error.to_string()))?;
    state
        .store
        .save_consolidation_pipeline(user.0, json)
        .await?;
    Ok(Json(ConsolidationResponse { pipeline }).into_response())
}

/// `POST /api/internal/consolidation/reset-reviews` — make every deferred review of the
/// caller due now (`consolidate_after` in the future becomes now), so the
/// worker picks them up on its next pass instead of waiting out the defer.
/// Settled documents stay settled. Returns `{"reset": n}`.
#[utoipa::path(
    post,
    path = "/api/internal/consolidation/reset-reviews",
    tag = "consolidation",
    security(("sessionCookie" = [], "csrfToken" = [])),
    responses(
        (status = 200, description = "How many deferred reviews were made due now; settled documents are untouched", body = ResetReviewsResponse),
        (status = 401, description = "Missing or invalid credential", body = ApiErrorBody),
        (status = 403, description = "Not a browser session, or session without a valid `X-Mem2-CSRF` header", body = ApiErrorBody),
    )
)]
async fn reset_deferred_reviews<E: EmbedSource>(
    State(state): State<AppState<E>>,
    Extension(user): Extension<CurrentUser>,
) -> Result<Response, ApiError> {
    let reset = state
        .store
        .reset_deferred_reviews(user.0, crate::time::now_iso())
        .await?;
    Ok(Json(ResetReviewsResponse { reset }).into_response())
}

#[derive(Serialize, ToSchema)]
struct ConsolidationResponse {
    pipeline: policy::Pipeline,
}

fn consolidation_response(stored: Option<String>) -> ConsolidationResponse {
    match stored {
        Some(raw) => match policy::parse(&raw) {
            Ok(pipeline) => ConsolidationResponse { pipeline },
            Err(error) => {
                tracing::warn!(error = %error, "stored consolidation policy is invalid; using the default");
                ConsolidationResponse {
                    pipeline: policy::default_pipeline(),
                }
            }
        },
        // Defensive only: rows are seeded at user creation (schema v15
        // backfills older users), so a missing row should not happen.
        None => ConsolidationResponse {
            pipeline: policy::default_pipeline(),
        },
    }
}

/// The list takes the same filter fields as `/api/v1/search`, so a filtered archive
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

#[utoipa::path(
    get,
    path = "/api/v1/documents",
    tag = "documents",
    security(("bearerAuth" = []), ("sessionCookie" = []), ("forwardAuth" = [])),
    params(
        ("limit" = Option<u32>, Query, description = "Documents per page, clamped to 1–200 (default 25)"),
        ("offset" = Option<u32>, Query, description = "Documents to skip (default 0)"),
        ("source_type" = Option<String>, Query, description = "Only this source type"),
        ("domain" = Option<String>, Query, description = "Only this exact domain"),
        ("since" = Option<String>, Query, description = "Captured at or after this timestamp"),
        ("until" = Option<String>, Query, description = "Captured before this timestamp"),
        ("external_id" = Option<String>, Query, description = "Only the document stored under this client key"),
        ("url" = Option<String>, Query, description = "Only documents stored with this exact provenance URL"),
        ("category" = Option<Vec<String>>, Query, style = Form, explode = true, description = "Assigned categories as repeatable `kind:label` entries; OR within a kind, AND across kinds"),
    ),
    responses(
        (status = 200, description = "Newest first, with the filtered `total` before paging and `limit`/`offset` echoed as applied", body = ListDocumentsResponse),
        (status = 400, description = "Invalid filter or timestamp", body = ApiErrorBody),
        (status = 401, description = "Missing or invalid credential", body = ApiErrorBody),
        (status = 403, description = "Forbidden", body = ApiErrorBody),
    )
)]
async fn list_documents<E: EmbedSource>(
    State(state): State<AppState<E>>,
    Extension(user): Extension<CurrentUser>,
    Query(params): Query<ListParams>,
) -> Result<Response, ApiError> {
    let limit = params.limit.unwrap_or(25).clamp(1, MAX_LIMIT);
    let offset = params.offset.unwrap_or(0);
    let filters = search::Filters::parse(&params.filters).map_err(list_filter_failure)?;
    let total = state.store.count_documents(user.0, filters.clone()).await?;
    let docs = state
        .store
        .list_documents(user.0, limit as i64, offset as i64, filters)
        .await?;
    Ok(Json(ListDocumentsResponse {
        documents: docs,
        total,
        limit,
        offset,
    })
    .into_response())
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

/// `GET /api/v1/categories` — the caller's used category labels with document
/// counts, for the search filter's pill row. Unused labels are absent.
#[utoipa::path(
    get,
    path = "/api/v1/categories",
    tag = "documents",
    security(("bearerAuth" = []), ("sessionCookie" = []), ("forwardAuth" = [])),
    responses(
        (status = 200, description = "Used category labels with document counts; unused labels are absent", body = CategoriesResponse),
        (status = 401, description = "Missing or invalid credential", body = ApiErrorBody),
        (status = 403, description = "Forbidden", body = ApiErrorBody),
    )
)]
async fn list_categories<E: EmbedSource>(
    State(state): State<AppState<E>>,
    Extension(user): Extension<CurrentUser>,
) -> Result<Response, ApiError> {
    let categories = state.store.category_counts(user.0).await?;
    Ok(Json(CategoriesResponse { categories }).into_response())
}

#[utoipa::path(
    get,
    path = "/api/v1/documents/{id}",
    tag = "documents",
    security(("bearerAuth" = []), ("sessionCookie" = []), ("forwardAuth" = [])),
    params(("id" = String, Path, description = "Document id (UUIDv7)")),
    responses(
        (status = 200, description = "One document; `body` is null once the text has been settled away (`storage_tier` says which)", body = crate::store::DocBody),
        (status = 401, description = "Missing or invalid credential", body = ApiErrorBody),
        (status = 403, description = "Forbidden", body = ApiErrorBody),
        (status = 404, description = "No such document", body = ApiErrorBody),
    )
)]
async fn get_document<E: EmbedSource>(
    State(state): State<AppState<E>>,
    Extension(user): Extension<CurrentUser>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let doc: Option<DocBody> = state.store.get_document(user.0, id).await?;
    doc.map(|doc| Json(doc).into_response())
        .ok_or_else(|| ApiError::not_found("no such document"))
}

#[derive(Debug, Default, Deserialize)]
struct RelatedParams {
    #[serde(default)]
    limit: Option<u32>,
}

/// `GET /api/v1/documents/{id}/related?limit=5` — the caller's documents closest to
/// this one by chunk embedding, closest first (see [`search::related`]).
/// Hits carry the closest chunk's distance and preview, like a semantic
/// search over the document itself. A document with no embedded chunks
/// (verbatim, `stub`, still embedding) relates to nothing and answers with
/// an empty list; a missing document is a 404, exactly as `GET
/// /api/v1/documents/{id}` answers.
#[utoipa::path(
    get,
    path = "/api/v1/documents/{id}/related",
    tag = "documents",
    security(("bearerAuth" = []), ("sessionCookie" = []), ("forwardAuth" = [])),
    params(
        ("id" = String, Path, description = "Document id (UUIDv7)"),
        ("limit" = Option<u32>, Query, description = "Closest documents, clamped to 1–20 (default 5)"),
    ),
    responses(
        (status = 200, description = "Closest other documents by chunk embedding. A document with no embedded chunks answers with an empty list. Within a cosine distance of 0.7 only", body = RelatedResponse),
        (status = 401, description = "Missing or invalid credential", body = ApiErrorBody),
        (status = 403, description = "Forbidden", body = ApiErrorBody),
        (status = 404, description = "No such document", body = ApiErrorBody),
    )
)]
async fn get_related_documents<E: EmbedSource>(
    State(state): State<AppState<E>>,
    Extension(user): Extension<CurrentUser>,
    Path(id): Path<String>,
    Query(params): Query<RelatedParams>,
) -> Result<Response, ApiError> {
    let doc = state
        .store
        .get_document(user.0, id)
        .await?
        .ok_or_else(|| ApiError::not_found("no such document"))?;
    let limit = params
        .limit
        .unwrap_or(search::DEFAULT_RELATED_LIMIT as u32)
        .clamp(1, search::MAX_RELATED_LIMIT as u32) as usize;
    let related = search::related(state.store.as_ref(), user.0, doc.seq, limit).await?;
    Ok(Json(RelatedResponse {
        document_id: doc.id,
        related,
        limit,
    })
    .into_response())
}

#[utoipa::path(
    delete,
    path = "/api/v1/documents/{id}",
    tag = "documents",
    security(("bearerAuth" = []), ("sessionCookie" = [], "csrfToken" = [])),
    params(("id" = String, Path, description = "Document id (UUIDv7)")),
    responses(
        (status = 204, description = "Deleted from documents, chunks, vectors and the text index"),
        (status = 401, description = "Missing or invalid credential", body = ApiErrorBody),
        (status = 403, description = "Session request without a valid `X-Mem2-CSRF` header", body = ApiErrorBody),
        (status = 404, description = "No such document", body = ApiErrorBody),
    )
)]
async fn delete_document<E: EmbedSource>(
    State(state): State<AppState<E>>,
    Extension(user): Extension<CurrentUser>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let removed = state.store.delete_document(user.0, id, None).await?;
    if removed.is_some() {
        Ok(StatusCode::NO_CONTENT.into_response())
    } else {
        Err(ApiError::not_found("no such document"))
    }
}

/// `POST /api/v1/documents/bulk` — apply a bulk operation to a selection of
/// the caller's documents. The operation is named on the body (`"delete"`
/// today); future bulk operations add a value rather than a new route. The
/// selection is shared by every operation: explicit `ids`, or a `query` the
/// server resolves itself (see [`matching_document_ids`]).
#[utoipa::path(
    post,
    path = "/api/v1/documents/bulk",
    tag = "documents",
    security(("bearerAuth" = []), ("sessionCookie" = [], "csrfToken" = [])),
    request_body = BulkRequest,
    responses(
        (status = 200, description = "Operation counts (matched, plus operation-specific results)", body = BulkResponse),
        (status = 400, description = "Unknown operation, both or neither of ids/query, empty or oversized ids, query-only fields without a query, invalid query/mode/filter, or too many exclude_ids", body = ApiErrorBody),
        (status = 401, description = "Missing or invalid credential", body = ApiErrorBody),
        (status = 403, description = "Session request without a valid `X-Mem2-CSRF` header", body = ApiErrorBody),
        (status = 503, description = "Semantic query but the embedding endpoint is unavailable", body = ApiErrorBody),
    )
)]
async fn bulk_documents<E: EmbedSource>(
    State(state): State<AppState<E>>,
    Extension(user): Extension<CurrentUser>,
    Json(req): Json<BulkRequest>,
) -> Result<Response, ApiError> {
    let result = match req.operation.as_str() {
        "delete" => bulk_delete(&state, user.0, &req).await?,
        other => {
            return Err(ApiError::bad_request(format!(
                "unknown bulk operation {other:?}"
            )));
        }
    };
    Ok(Json(result).into_response())
}

/// Resolves the selection of a bulk request to document ids: the explicit
/// `ids` as given (de-duplicated by the operation that uses them), or the
/// `query` resolved server-side minus `exclude_ids`. Exactly one of the
/// two must be named.
async fn selected_document_ids<E: EmbedSource>(
    state: &AppState<E>,
    user_id: i64,
    req: &BulkRequest,
) -> Result<Vec<String>, ApiError> {
    if let Some(query) = &req.query {
        if !req.ids.is_empty() {
            return Err(ApiError::bad_request(
                "provide either ids or query, not both",
            ));
        }
        if req.exclude_ids.len() > 10000 {
            return Err(ApiError::bad_request("too many exclude_ids (max 10000)"));
        }
        return matching_document_ids(state, user_id, query, &req.exclude_ids).await;
    }
    if !req.exclude_ids.is_empty() {
        return Err(ApiError::bad_request("exclude_ids require a query"));
    }
    if req.ids.is_empty() {
        return Err(ApiError::bad_request("ids must not be empty"));
    }
    if req.ids.len() > 1000 {
        return Err(ApiError::bad_request("too many ids (max 1000)"));
    }
    Ok(req.ids.clone())
}

/// The `delete` bulk operation: delete many of the caller's documents at
/// once (mass cleanup after a bad import). The selection is named either by
/// explicit `ids` (de-duplicated, at most 1000) or by a `query`, which the
/// server resolves itself — every hit of that search, or every document of
/// that filtered listing, minus `exclude_ids` — so "select all matching
/// results" covers documents the client never paged in. Each id is deleted
/// in its own transaction, like the single delete.
async fn bulk_delete<E: EmbedSource>(
    state: &AppState<E>,
    user_id: i64,
    req: &BulkRequest,
) -> Result<BulkResponse, ApiError> {
    let ids = selected_document_ids(state, user_id, req).await?;
    let (matched, deleted, missing) = delete_documents_by_id(state, user_id, &ids).await?;
    Ok(BulkResponse {
        operation: "delete".to_string(),
        matched,
        deleted: Some(deleted),
        missing: Some(missing),
    })
}

/// Deletes the given ids one by one (each in its own transaction, like the
/// single delete), collapsing duplicates. Returns `(matched, deleted,
/// missing)`, where `matched` is the de-duplicated id count.
async fn delete_documents_by_id<E: EmbedSource>(
    state: &AppState<E>,
    user_id: i64,
    ids: &[String],
) -> Result<(u64, u64, u64), ApiError> {
    let mut seen = std::collections::HashSet::new();
    let mut deleted = 0u64;
    let mut missing = 0u64;
    for id in ids {
        if !seen.insert(id.as_str()) {
            continue;
        }
        match state
            .store
            .delete_document(user_id, id.clone(), None)
            .await?
        {
            Some(_) => deleted += 1,
            None => missing += 1,
        }
    }
    Ok((seen.len() as u64, deleted, missing))
}

/// Resolves the documents a bulk-delete `query` selects: every hit of its
/// search, or every document of its filtered listing when `q` is empty.
/// Duplicates (one document, several hits) collapse, and `exclude_ids` —
/// documents the user individually deselected — are kept.
async fn matching_document_ids<E: EmbedSource>(
    state: &AppState<E>,
    user_id: i64,
    query: &BulkQuery,
    exclude_ids: &[String],
) -> Result<Vec<String>, ApiError> {
    let excluded: std::collections::HashSet<&str> =
        exclude_ids.iter().map(String::as_str).collect();
    let mut ids: Vec<String> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut push = |id: String| {
        if !excluded.contains(id.as_str()) && seen.insert(id.clone()) {
            ids.push(id);
        }
    };

    if query.q.trim().is_empty() {
        // The filtered latest list: page through the store collecting ids
        // before anything is deleted, so deletes cannot shift the offsets
        // mid-walk.
        let filters = search::Filters::parse(&query.filters).map_err(list_filter_failure)?;
        let mut offset = 0i64;
        loop {
            let page = state
                .store
                .list_documents(user_id, 200, offset, filters.clone())
                .await?;
            let fetched = page.len() as i64;
            for doc in page {
                push(doc.id);
            }
            if fetched < 200 {
                break;
            }
            offset += fetched;
        }
    } else {
        // The search universe is one fused candidate set behind the paging
        // (`search::run` computes every hit, then slices), so a single run
        // with no page limit resolves exactly what scrolling the results
        // would eventually show — without the client paging through it.
        let mut search_req = SearchRequest::parse(
            SearchQuery {
                q: query.q.clone(),
                mode: query.mode.clone(),
                limit: None,
                offset: None,
                filters: query.filters.clone(),
            },
            state.cfg.max_query_chars,
        )
        .map_err(anyhow::Error::from)
        .map_err(search_failure)?;
        search_req.limit = usize::MAX;
        search_req.offset = 0;
        let query_vec = embed_query(state, &search_req).await?;
        let out = search::run(
            state.store.as_ref(),
            user_id,
            &search_req,
            query_vec.as_deref(),
        )
        .await
        .map_err(search_failure)?;
        for hit in out.results {
            push(hit.document_id);
        }
    }
    Ok(ids)
}

/// `DELETE /api/v1/documents` — the caller's whole archive. Other users are untouched.
#[utoipa::path(
    delete,
    path = "/api/v1/documents",
    tag = "documents",
    security(("bearerAuth" = []), ("sessionCookie" = [], "csrfToken" = [])),
    responses(
        (status = 200, description = "The caller's whole archive deleted, with their derived rows; other users are untouched", body = DeletedResponse),
        (status = 401, description = "Missing or invalid credential", body = ApiErrorBody),
        (status = 403, description = "Session request without a valid `X-Mem2-CSRF` header", body = ApiErrorBody),
    )
)]
async fn delete_all_documents<E: EmbedSource>(
    State(state): State<AppState<E>>,
    Extension(user): Extension<CurrentUser>,
) -> Result<Response, ApiError> {
    let deleted = state.store.delete_all_documents(user.0).await?;
    Ok(Json(DeletedResponse { deleted }).into_response())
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
                .uri("/api/internal/session")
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
        let created = call(app, forward("POST", "/api/internal/session", user, None)).await;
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
            ("GET", "/api/v1/search?q=anything"),
            ("POST", "/api/v1/discover"),
            ("POST", "/api/v1/decide"),
            ("GET", "/api/v1/documents"),
            ("GET", "/api/v1/categories"),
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
                .uri("/api/internal/session")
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
                .uri("/api/v1/me")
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
                .uri("/api/internal/session")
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
                .uri("/api/internal/session")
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
                .uri("/api/v1/me")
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
        let me = call(
            &app,
            with_session("GET", "/api/v1/me", &cookie, &csrf, None),
        )
        .await;
        assert_eq!(me.status(), StatusCode::OK);

        // A cross-site form cannot set this header, so its POST is rejected even
        // though the session cookie is valid.
        let refused = call(
            &app,
            Request::builder()
                .method("POST")
                .uri("/api/internal/keys")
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
                .uri("/api/internal/keys")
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
                "/api/internal/keys",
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
        let mut req = with_session("GET", "/api/v1/me", &cookie, &csrf, None);
        req.headers_mut().insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer wrong-token"),
        );
        let refused = call(&app, req).await;
        assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);

        // The scheme is mandatory: a bare token is not a bearer credential.
        let mut req = with_session("GET", "/api/v1/me", &cookie, &csrf, None);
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
        let safe = call(&app, forward("GET", "/api/v1/documents", "alice", None)).await;
        assert_eq!(safe.status(), StatusCode::OK);

        // Mutations need the session-bound CSRF token, which only exists after
        // the SPA bootstraps a session.
        let refused = call(
            &app,
            forward(
                "POST",
                "/api/v1/documents",
                "alice",
                Some(capture_body("A forward-auth capture that must be refused.")),
            ),
        )
        .await;
        assert_eq!(refused.status(), StatusCode::FORBIDDEN);

        let (cookie, csrf) = session_for_forward(&app, "alice").await;
        let allowed = call(
            &app,
            with_session(
                "POST",
                "/api/v1/documents",
                &cookie,
                &csrf,
                Some(capture_body("A forward-auth capture with a session.")),
            ),
        )
        .await;
        assert_eq!(allowed.status(), StatusCode::CREATED);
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
                .uri("/api/v1/documents")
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
        let allowed = call(&app, with_token("GET", "/api/v1/documents", &token)).await;
        assert_eq!(allowed.status(), StatusCode::OK);

        // A non-JWT never reaches a handler.
        let refused = call(&app, with_token("GET", "/api/v1/documents", "not-a-jwt")).await;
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
                "/api/v1/documents",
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
                "/api/v1/documents",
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
                with_session("GET", "/api/v1/documents", &alice_cookie, &alice_csrf, None),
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
                    "/api/v1/search?q=isolated&mode=text",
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
                &format!("/api/v1/documents/{bob_id}"),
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
                &format!("/api/v1/documents/{bob_id}"),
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
                &format!("/api/v1/documents/{bob_id}"),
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
            keyed_json("/api/v1/documents", &keyed_body(text, "page-1"), "key-1"),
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
                keyed_json("/api/v1/documents", &keyed_body(text, "page-1"), "key-1"),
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
        let dup = json_of(
            call(
                &app,
                post_json("/api/v1/documents", &keyed_body(text, "page-1")),
            )
            .await,
        )
        .await;
        assert_eq!(dup["status"], "duplicate");
        assert_eq!(dup["matched_by"], "external_id");
        assert_eq!(dup["duplicate"], true);
        assert_eq!(dup["id"], a["id"]);

        // A different idempotency key that first saw the duplicate answers 200
        // forever after: the code follows what storage did, not how often the
        // client knocked.
        let other = call(
            &app,
            keyed_json("/api/v1/documents", &keyed_body(text, "page-1"), "key-2"),
        )
        .await;
        assert_eq!(other.status(), StatusCode::OK);
        assert_eq!(json_of(other).await["matched_by"], "external_id");
        let again = call(
            &app,
            keyed_json("/api/v1/documents", &keyed_body(text, "page-1"), "key-2"),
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
                "/api/v1/documents",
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
        let found =
            json_of(call(&app, get_uri("/api/v1/search?q=hall+sensors&mode=text")).await).await;
        assert_eq!(found["total"].as_i64().unwrap(), 1, "{found}");
        assert_eq!(
            found["results"][0]["document_id"].as_str(),
            Some(a["id"].as_str().unwrap())
        );
        // And the replaced text is gone from the index.
        let stale =
            json_of(call(&app, get_uri("/api/v1/search?q=permanent+magnet&mode=text")).await).await;
        assert_eq!(stale["total"].as_i64().unwrap(), 0, "{stale}");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn internal_create_derives_identity_from_the_canonical_url() {
        let app = router(state(config(&[]), Deterministic::ok()));
        let (cookie, csrf) = session_for_token(&app, TOKEN).await;

        // Internal is session-only: the identical request with a bearer
        // token (no session) is refused before derivation ever runs.
        let bearer = call(
            &app,
            post_json(
                "/api/internal/documents",
                &serde_json::json!({
                    "body": "first version of the page",
                    "url": "HTTPS://Example.COM:443/Docs/#frag",
                    "source_type": "web",
                })
                .to_string(),
            ),
        )
        .await;
        assert_eq!(bearer.status(), StatusCode::FORBIDDEN);

        // The internal handler canonicalises the URL itself (the shared
        // `urlcanon` crate): equivalent spellings are one page, updated in
        // place, even though neither request carried an `external_id`.
        let first = json_of(
            call(
                &app,
                with_session(
                    "POST",
                    "/api/internal/documents",
                    &cookie,
                    &csrf,
                    Some(
                        serde_json::json!({
                            "body": "first version of the page",
                            "url": "HTTPS://Example.COM:443/Docs/#frag",
                            "source_type": "web",
                        })
                        .to_string(),
                    ),
                ),
            )
            .await,
        )
        .await;
        assert_eq!(first["status"], "created");
        let id = first["id"].as_str().unwrap().to_string();

        let second = json_of(
            call(
                &app,
                with_session(
                    "POST",
                    "/api/internal/documents",
                    &cookie,
                    &csrf,
                    Some(
                        serde_json::json!({
                            "body": "second version of the page",
                            "url": "https://example.com/Docs/",
                            "source_type": "web",
                        })
                        .to_string(),
                    ),
                ),
            )
            .await,
        )
        .await;
        assert_eq!(second["id"], id, "equivalent spellings collide: {second}");
        assert_eq!(second["status"], "updated");
        assert_eq!(second["matched_by"], "external_id");

        // The derived key is what the document is stored under; the public
        // read shows it, and the provenance URL is last-sent, verbatim.
        let stored = json_of(call(&app, get_uri(&format!("/api/v1/documents/{id}"))).await).await;
        assert_eq!(stored["external_id"], "https://example.com/Docs/");
        assert_eq!(stored["url"], "https://example.com/Docs/");

        // The public route does none of this: the same URL and body, without
        // a key, is a content-addressed capture in the unkeyed namespace —
        // a different document, not a refresh of the internal one.
        let public = json_of(
            call(
                &app,
                post_json(
                    "/api/v1/documents",
                    &serde_json::json!({
                        "body": "second version of the page",
                        "url": "https://example.com/Docs/",
                        "source_type": "web",
                    })
                    .to_string(),
                ),
            )
            .await,
        )
        .await;
        assert_eq!(public["status"], "created");
        assert_ne!(public["id"], id);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn internal_create_keeps_explicit_keys_and_falls_back_to_the_hash() {
        let app = router(state(config(&[]), Deterministic::ok()));
        let (cookie, csrf) = session_for_token(&app, TOKEN).await;

        // An explicit key always wins over the derived one.
        let explicit = json_of(
            call(
                &app,
                with_session(
                    "POST",
                    "/api/internal/documents",
                    &cookie,
                    &csrf,
                    Some(
                        serde_json::json!({
                            "body": "explicitly keyed text",
                            "url": "https://example.org/page",
                            "external_id": "notes/mine",
                        })
                        .to_string(),
                    ),
                ),
            )
            .await,
        )
        .await;
        let explicit_id = explicit["id"].as_str().unwrap().to_string();
        let stored =
            json_of(call(&app, get_uri(&format!("/api/v1/documents/{explicit_id}"))).await).await;
        assert_eq!(stored["external_id"], "notes/mine");

        // Verbatim is never derived: it still requires an explicit key.
        let verbatim = call(
            &app,
            with_session(
                "POST",
                "/api/internal/documents",
                &cookie,
                &csrf,
                Some(
                    serde_json::json!({
                        "body": "{\"a\":1}",
                        "url": "https://example.org/config",
                        "processing": "verbatim",
                    })
                    .to_string(),
                ),
            ),
        )
        .await;
        assert_eq!(verbatim.status(), StatusCode::BAD_REQUEST);

        // A URL that does not canonicalise falls back to body-hash identity:
        // the same text again is a content duplicate, not an error.
        let junk_body = serde_json::json!({
            "body": "captured under a junk url",
            "url": "not a url at all",
        })
        .to_string();
        let first = json_of(
            call(
                &app,
                with_session(
                    "POST",
                    "/api/internal/documents",
                    &cookie,
                    &csrf,
                    Some(junk_body.clone()),
                ),
            )
            .await,
        )
        .await;
        let again = json_of(
            call(
                &app,
                with_session(
                    "POST",
                    "/api/internal/documents",
                    &cookie,
                    &csrf,
                    Some(junk_body.clone()),
                ),
            )
            .await,
        )
        .await;
        assert_eq!(again["id"], first["id"]);
        assert_eq!(again["matched_by"], "content_hash");

        // An over-long canonical form falls back the same way, rather than
        // rejecting a capture whose URL merely happens to be very long.
        let long_url = format!("https://example.org/{}", "a".repeat(3000));
        let long_body = serde_json::json!({
            "body": "captured under a very long url",
            "url": long_url,
        })
        .to_string();
        let first = call(
            &app,
            with_session(
                "POST",
                "/api/internal/documents",
                &cookie,
                &csrf,
                Some(long_body.clone()),
            ),
        )
        .await;
        assert_eq!(first.status(), StatusCode::CREATED);
        let first = json_of(first).await;
        let again = json_of(
            call(
                &app,
                with_session(
                    "POST",
                    "/api/internal/documents",
                    &cookie,
                    &csrf,
                    Some(long_body.clone()),
                ),
            )
            .await,
        )
        .await;
        assert_eq!(again["id"], first["id"]);
        assert_eq!(again["matched_by"], "content_hash");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn retired_root_routes_answer_a_json_404() {
        let app = router(state(config(&[]), Deterministic::ok()));
        // The pre-split flat space is gone: stale clients get JSON, not the
        // SPA shell.
        for (method, path) in [
            ("GET", "/api/v1/nope"),
            ("GET", "/documents"),
            ("POST", "/documents"),
            ("GET", "/openapi.json"),
            ("POST", "/admin/requeue"),
            ("GET", "/api/internal/nope"),
        ] {
            let resp = call(
                &app,
                Request::builder()
                    .method(method)
                    .uri(path)
                    .header("authorization", format!("Bearer {TOKEN}"))
                    .header("content-type", "application/json")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await;
            assert_eq!(resp.status(), StatusCode::NOT_FOUND, "{method} {path}");
            assert_eq!(json_of(resp).await["error"], "not_found", "{method} {path}");
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn capture_validation_answers_bad_request_or_too_large() {
        let app = router(state(config(&[]), Deterministic::ok()));

        let empty = call(
            &app,
            post_json("/api/v1/documents", r#"{"body":"   \n  "}"#),
        )
        .await;
        assert_eq!(empty.status(), StatusCode::BAD_REQUEST);
        assert_eq!(json_of(empty).await["error"], "bad_request");

        let bad_type = call(
            &app,
            post_json(
                "/api/v1/documents",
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
                "/api/v1/documents",
                r#"{"body":"long enough to be a real memory","processing":"html"}"#,
            ),
        )
        .await;
        assert_eq!(bad_processing.status(), StatusCode::BAD_REQUEST);

        // Verbatim has no hash fallback, so it must carry a key.
        let verbatim_without_key = call(
            &app,
            post_json(
                "/api/v1/documents",
                r#"{"body":"{\"a\":1}","processing":"verbatim"}"#,
            ),
        )
        .await;
        assert_eq!(verbatim_without_key.status(), StatusCode::BAD_REQUEST);

        // A non-web URL is provenance, not a rejected capture.
        let extension_url = call(
            &app,
            post_json(
                "/api/v1/documents",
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
                "/api/v1/documents",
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
            json_of(call(&app, post_json("/api/v1/documents", &capture_body(stored))).await).await;
        let id = captured["id"].as_str().unwrap().to_string();

        let hits =
            json_of(call(&app, get_uri("/api/v1/search?q=hall%20sensor&mode=text")).await).await;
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
        let hybrid =
            json_of(call(&app, get_uri("/api/v1/search?q=commutation&mode=hybrid")).await).await;
        assert_eq!(hybrid["mode"], "hybrid");
        assert_eq!(hybrid["degraded"], false);
        assert_eq!(hybrid["total"], 1);
        assert_eq!(hybrid["results"][0]["matched"], "text");
        assert!(hybrid["notes"].as_array().unwrap().is_empty());

        // With the endpoint down, hybrid degrades to text and says so; semantic
        // cannot run at all.
        let app = router(state(config(&[]), Deterministic::broken()));
        call(&app, post_json("/api/v1/documents", &capture_body(stored))).await;

        let degraded =
            json_of(call(&app, get_uri("/api/v1/search?q=commutation&mode=hybrid")).await).await;
        assert_eq!(degraded["degraded"], true);
        assert_eq!(degraded["total"], 1);
        assert_eq!(degraded["results"][0]["matched"], "text");
        assert!(!degraded["notes"].as_array().unwrap().is_empty());

        let semantic = call(&app, get_uri("/api/v1/search?q=commutation&mode=semantic")).await;
        assert_eq!(semantic.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(json_of(semantic).await["error"], "service_unavailable");

        // A query made only of short words cannot be matched by a trigram index, and
        // the response has to explain why it is empty.
        let app = router(state(config(&[]), Deterministic::ok()));
        call(&app, post_json("/api/v1/documents", &capture_body(stored))).await;
        let none = json_of(call(&app, get_uri("/api/v1/search?q=ab+cd&mode=text")).await).await;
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
                "/api/v1/documents",
                &capture_body("Sourdough starter hydration sits best near a hundred percent."),
            ),
        )
        .await;

        let resp = call(
            &app,
            post_json(
                "/api/v1/search",
                r#"{"q":"hydration","mode":"text","limit":5}"#,
            ),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::OK);
        let body = json_of(resp).await;
        assert_eq!(body["query"], "hydration");
        assert_eq!(body["limit"], 5);
        assert_eq!(body["total"], 1);

        let bad = call(&app, post_json("/api/v1/search", "not json")).await;
        assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn document_routes_round_trip_and_delete() {
        let app = router(state(config(&[]), Deterministic::ok()));
        let created = json_of(
            call(
                &app,
                post_json(
                    "/api/v1/documents",
                    &capture_body(
                        "Esc timing affects kv rating and back emf on a brushless motor.",
                    ),
                ),
            )
            .await,
        )
        .await;
        let id = created["id"].as_str().unwrap().to_string();

        let listed = json_of(call(&app, get_uri("/api/v1/documents?limit=10")).await).await;
        assert_eq!(listed["documents"].as_array().unwrap().len(), 1);
        assert_eq!(listed["documents"][0]["id"], id);
        assert_eq!(listed["documents"][0]["domain"], "example.org");
        // The list never carries the stored text.
        assert!(listed["documents"][0].get("body").is_none());

        // The archive listing narrows by the same filters as search.
        let by_domain =
            json_of(call(&app, get_uri("/api/v1/documents?domain=example.org")).await).await;
        assert_eq!(by_domain["documents"].as_array().unwrap().len(), 1);
        let other_domain =
            json_of(call(&app, get_uri("/api/v1/documents?domain=example.net")).await).await;
        assert_eq!(other_domain["documents"].as_array().unwrap().len(), 0);
        let by_source =
            json_of(call(&app, get_uri("/api/v1/documents?source_type=web")).await).await;
        assert_eq!(by_source["documents"].as_array().unwrap().len(), 1);
        let other_source =
            json_of(call(&app, get_uri("/api/v1/documents?source_type=note")).await).await;
        assert_eq!(other_source["documents"].as_array().unwrap().len(), 0);
        // A bare `since` date includes that day, which is well before this capture.
        let since = json_of(call(&app, get_uri("/api/v1/documents?since=2000-01-01")).await).await;
        assert_eq!(since["documents"].as_array().unwrap().len(), 1);
        let until = json_of(call(&app, get_uri("/api/v1/documents?until=2000-01-01")).await).await;
        assert_eq!(until["documents"].as_array().unwrap().len(), 0);
        let bad_filter = call(&app, get_uri("/api/v1/documents?since=nonsense")).await;
        assert_eq!(bad_filter.status(), StatusCode::BAD_REQUEST);

        let one = json_of(call(&app, get_uri(&format!("/api/v1/documents/{id}"))).await).await;
        assert_eq!(one["id"], id);
        assert!(one["body"].as_str().unwrap().contains("kv rating"));

        let deleted = call(
            &app,
            Request::builder()
                .method("DELETE")
                .uri(format!("/api/v1/documents/{id}"))
                .header("authorization", format!("Bearer {TOKEN}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(deleted.status(), StatusCode::NO_CONTENT);

        let missing = call(&app, get_uri(&format!("/api/v1/documents/{id}"))).await;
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
    async fn bulk_delete_documents_counts_deleted_and_missing() {
        let app = router(state(config(&[]), Deterministic::ok()));
        let mut ids = Vec::new();
        for text in [
            "First bulk-delete target about brushless motors.",
            "Second bulk-delete target about kv ratings.",
        ] {
            let created =
                json_of(call(&app, post_json("/api/v1/documents", &capture_body(text))).await)
                    .await;
            ids.push(created["id"].as_str().unwrap().to_string());
        }

        // Duplicate ids collapse; unknown ids count as missing.
        let body = serde_json::json!({
            "operation": "delete",
            "ids": [ids[0], ids[1], ids[0], "no-such-document"],
        });
        let resp =
            json_of(call(&app, post_json("/api/v1/documents/bulk", &body.to_string())).await).await;
        assert_eq!(resp["operation"], "delete");
        assert_eq!(resp["matched"], 3);
        assert_eq!(resp["deleted"], 2);
        assert_eq!(resp["missing"], 1);

        let listed = json_of(call(&app, get_uri("/api/v1/documents?limit=10")).await).await;
        assert_eq!(listed["documents"].as_array().unwrap().len(), 0);

        let again = json_of(
            call(
                &app,
                post_json(
                    "/api/v1/documents/bulk",
                    &serde_json::json!({ "operation": "delete", "ids": [ids[0]] }).to_string(),
                ),
            )
            .await,
        )
        .await;
        assert_eq!(again["deleted"], 0);
        assert_eq!(again["missing"], 1);

        let empty = call(
            &app,
            post_json(
                "/api/v1/documents/bulk",
                &serde_json::json!({ "operation": "delete", "ids": [] }).to_string(),
            ),
        )
        .await;
        assert_eq!(empty.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn bulk_delete_operation_resolves_search_and_filters() {
        let app = router(state(config(&[]), Deterministic::ok()));
        let mut ids = Vec::new();
        for (key, title, text) in [
            (
                "byquery:a",
                "Motor timing",
                "First target about brushless motors and kv ratings.",
            ),
            (
                "byquery:b",
                "Baking notes",
                "Second target about sourdough hydration and ferment times.",
            ),
            (
                "byquery:c",
                "Controller bench",
                "Third target about brushless motor controllers.",
            ),
        ] {
            let body = serde_json::json!({
                "body": text,
                "title": title,
                "url": format!("https://example.org/{key}"),
                "source_type": "web",
                "external_id": key,
            })
            .to_string();
            let created = json_of(call(&app, post_json("/api/v1/documents", &body)).await).await;
            ids.push(created["id"].as_str().unwrap().to_string());
        }
        assert_eq!(
            ids.iter().collect::<std::collections::HashSet<_>>().len(),
            3,
            "each capture is its own document: {ids:?}"
        );

        // The search and list totals already carry the matching counts
        // (two brushless hits; three documents before paging) — no
        // counting call is needed to number a select-all.
        let searched = json_of(
            call(
                &app,
                post_json(
                    "/api/v1/search",
                    &serde_json::json!({ "q": "brushless", "mode": "text" }).to_string(),
                ),
            )
            .await,
        )
        .await;
        assert_eq!(searched["total"], 2);
        let listed = json_of(call(&app, get_uri("/api/v1/documents?limit=1")).await).await;
        assert_eq!(listed["documents"].as_array().unwrap().len(), 1);
        assert_eq!(listed["total"], 3);
        let filtered =
            json_of(call(&app, get_uri("/api/v1/documents?source_type=note")).await).await;
        assert_eq!(filtered["total"], 0);

        // The real call deletes only the non-excluded matches.
        let resp = json_of(
            call(
                &app,
                post_json(
                    "/api/v1/documents/bulk",
                    &serde_json::json!({
                        "operation": "delete",
                        "query": { "q": "brushless", "mode": "text" },
                        "exclude_ids": [ids[0]],
                    })
                    .to_string(),
                ),
            )
            .await,
        )
        .await;
        assert_eq!(resp["matched"], 1);
        assert_eq!(resp["deleted"], 1);
        assert_eq!(resp["missing"], 0);
        let gone = call(&app, get_uri(&format!("/api/v1/documents/{}", ids[2]))).await;
        assert_eq!(gone.status(), StatusCode::NOT_FOUND);
        let kept = call(&app, get_uri(&format!("/api/v1/documents/{}", ids[0]))).await;
        assert_eq!(kept.status(), StatusCode::OK);

        // With an empty `q` the same call resolves the filtered listing —
        // here unfiltered, i.e. everything left — minus exclusions.
        let listed_resp = json_of(
            call(
                &app,
                post_json(
                    "/api/v1/documents/bulk",
                    &serde_json::json!({
                        "operation": "delete",
                        "query": {},
                        "exclude_ids": [ids[1]],
                    })
                    .to_string(),
                ),
            )
            .await,
        )
        .await;
        assert_eq!(listed_resp["matched"], 1);
        assert_eq!(listed_resp["deleted"], 1);
        let remaining = json_of(call(&app, get_uri("/api/v1/documents?limit=10")).await).await;
        let remaining_ids: Vec<&str> = remaining["documents"]
            .as_array()
            .unwrap()
            .iter()
            .map(|doc| doc["id"].as_str().unwrap())
            .collect();
        assert_eq!(remaining_ids, [ids[1].as_str()]);

        // Invalid mode and filter values are rejected like `/search` rejects
        // them, not silently broadened — and the two selections (ids vs
        // query), plus query-only fields without a query, are ambiguous and
        // rejected rather than guessed at.
        for body in [
            serde_json::json!({ "operation": "bogus", "query": { "q": "brushless" } }),
            serde_json::json!({ "operation": "delete", "query": { "q": "brushless", "mode": "bogus" } }),
            serde_json::json!({ "operation": "delete", "query": { "q": "brushless", "category": ["bogus:x"] } }),
            serde_json::json!({ "operation": "delete", "query": { "since": "nonsense" } }),
            serde_json::json!({ "operation": "delete", "ids": [ids[1]], "query": { "q": "brushless" } }),
            serde_json::json!({ "operation": "delete", "exclude_ids": [ids[1]] }),
        ] {
            let resp = call(&app, post_json("/api/v1/documents/bulk", &body.to_string())).await;
            assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "{body}");
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn related_documents_route_uses_stored_vectors() {
        let app_state = state(config(&[]), Deterministic::ok());
        let store = app_state.store.clone();
        let app = router(app_state);

        // Capture and embed one document at a time (no worker runs in this
        // test): the first two directions are close, the third orthogonal.
        let mut ids = Vec::new();
        for (key, text, direction) in [
            (
                "related:a",
                "A brushless motor commutation timing note.",
                [1.0, 0.0, 0.0, 0.0],
            ),
            (
                "related:b",
                "Another brushless motor controller note.",
                [0.9, 0.1, 0.0, 0.0],
            ),
            (
                "related:c",
                "Sourdough hydration and ferment times.",
                [0.0, 1.0, 0.0, 0.0],
            ),
        ] {
            let created =
                json_of(call(&app, post_json("/api/v1/documents", &keyed_body(text, key))).await)
                    .await;
            ids.push(created["id"].as_str().unwrap().to_string());
            let claimed = store.claim_chunks(100).await.unwrap();
            assert!(
                !claimed.is_empty(),
                "the capture just made has pending chunks"
            );
            for chunk in &claimed {
                assert!(
                    store
                        .finish_chunk(chunk.clone(), crate::vec::quantize(&direction))
                        .await
                        .unwrap()
                );
            }
        }

        let related = json_of(
            call(
                &app,
                get_uri(&format!("/api/v1/documents/{}/related", ids[0])),
            )
            .await,
        )
        .await;
        assert_eq!(related["document_id"], ids[0]);
        assert_eq!(related["limit"], 5, "the default limit");
        let hits = related["related"].as_array().unwrap();
        assert_eq!(hits.len(), 1, "only the close document relates: {related}");
        assert_eq!(hits[0]["document_id"], ids[1]);
        assert_eq!(hits[0]["matched"], "semantic");
        assert!(
            hits[0]["distance"].as_f64().unwrap() < 0.7,
            "the hit carries its cosine distance: {hits:?}"
        );
        assert!(
            hits[0]["snippet"]
                .as_str()
                .unwrap()
                .contains("brushless motor controller"),
            "the snippet previews the closest chunk: {hits:?}"
        );

        // Orthogonal to both others: related to nothing, but the route is
        // still a 200 with an empty list.
        let none = json_of(
            call(
                &app,
                get_uri(&format!("/api/v1/documents/{}/related", ids[2])),
            )
            .await,
        )
        .await;
        assert_eq!(none["related"].as_array().unwrap().len(), 0);

        // The limit clamps instead of erroring.
        let clamped = json_of(
            call(
                &app,
                get_uri(&format!("/api/v1/documents/{}/related?limit=0", ids[0])),
            )
            .await,
        )
        .await;
        assert_eq!(clamped["limit"], 1);

        let missing = call(&app, get_uri("/api/v1/documents/no-such-id/related")).await;
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);
        assert_eq!(json_of(missing).await["error"], "not_found");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn consolidation_policy_round_trips_and_resets() {
        let app = router(state(config(&[]), Deterministic::ok()));
        let (cookie, csrf) = session_for_token(&app, TOKEN).await;

        // The read is internal and session-only, like the writes below.
        let bearer_get = call(&app, get_uri("/api/internal/consolidation")).await;
        assert_eq!(bearer_get.status(), StatusCode::FORBIDDEN);
        let default = json_of(
            call(
                &app,
                with_session("GET", "/api/internal/consolidation", &cookie, &csrf, None),
            )
            .await,
        )
        .await;
        assert!(default.get("custom").is_none(), "no custom flag: {default}");
        assert_eq!(default["pipeline"]["version"], 1);
        assert_eq!(default["pipeline"]["nodes"][0]["kind"], "entry");
        assert_eq!(
            default["pipeline"],
            serde_json::to_value(crate::policy::default_pipeline()).unwrap()
        );

        // Save a modified copy (the 7-day defer becomes 3), so the round trip
        // and the reset below have something observable to prove.
        let mut pipeline = serde_json::to_value(crate::policy::default_pipeline()).unwrap();
        for node in pipeline["nodes"].as_array_mut().unwrap() {
            if node["id"] == "defer" {
                node["deferDays"] = serde_json::json!(3);
            }
        }
        let body = serde_json::json!({ "pipeline": pipeline }).to_string();
        // The feature is session-only throughout: a bearer token must not
        // rewrite how the corpus is forgotten.
        let bearer_put = call(
            &app,
            Request::builder()
                .method("PUT")
                .uri("/api/internal/consolidation")
                .header("authorization", format!("Bearer {TOKEN}"))
                .header("content-type", "application/json")
                .body(Body::from(body.clone()))
                .unwrap(),
        )
        .await;
        assert_eq!(bearer_put.status(), StatusCode::FORBIDDEN);
        let saved = call(
            &app,
            with_session(
                "PUT",
                "/api/internal/consolidation",
                &cookie,
                &csrf,
                Some(body),
            ),
        )
        .await;
        assert_eq!(saved.status(), StatusCode::OK);
        assert!(json_of(saved).await.get("custom").is_none());

        let loaded = json_of(
            call(
                &app,
                with_session("GET", "/api/internal/consolidation", &cookie, &csrf, None),
            )
            .await,
        )
        .await;
        assert_eq!(
            loaded["pipeline"]["nodes"].as_array().unwrap().len(),
            crate::policy::default_pipeline().nodes.len()
        );
        let defer_days = loaded["pipeline"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|node| node["id"] == "defer")
            .map(|node| node["deferDays"].as_u64());
        assert_eq!(
            defer_days,
            Some(Some(3)),
            "the saved graph is the stored one"
        );
        assert!(
            loaded["pipeline"]["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|node| node["kind"] == "defer")
        );

        // The server, not the editor, owns the contract.
        let invalid = serde_json::json!({
            "pipeline": {
                "version": 1,
                "nodes": [{ "id": "settle", "kind": "settle" }],
                "edges": []
            }
        })
        .to_string();
        let rejected = call(
            &app,
            with_session(
                "PUT",
                "/api/internal/consolidation",
                &cookie,
                &csrf,
                Some(invalid),
            ),
        )
        .await;
        assert_eq!(rejected.status(), StatusCode::BAD_REQUEST);

        let bearer_delete = call(
            &app,
            with_token("DELETE", "/api/internal/consolidation", TOKEN),
        )
        .await;
        assert_eq!(bearer_delete.status(), StatusCode::FORBIDDEN);
        let reset = call(
            &app,
            with_session(
                "DELETE",
                "/api/internal/consolidation",
                &cookie,
                &csrf,
                None,
            ),
        )
        .await;
        assert_eq!(reset.status(), StatusCode::OK);
        assert!(json_of(reset).await.get("custom").is_none());
        let default = json_of(
            call(
                &app,
                with_session("GET", "/api/internal/consolidation", &cookie, &csrf, None),
            )
            .await,
        )
        .await;
        assert_eq!(
            default["pipeline"],
            serde_json::to_value(crate::policy::default_pipeline()).unwrap(),
            "reset writes the default graph back"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_verbatim_settings_document_is_keyed_and_readable_by_external_id() {
        let app = router(state(config(&[]), Deterministic::ok()));
        let body = "{\n  \"theme\":   \"dark\",\n  \"sync\": true\n}\n";
        let first = json_of(
            call(
                &app,
                post_json(
                    "/api/v1/documents",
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
                get_uri("/api/v1/documents?external_id=mem2-extension/settings"),
            )
            .await,
        )
        .await;
        assert_eq!(listed["documents"].as_array().unwrap().len(), 1);
        assert_eq!(listed["documents"][0]["id"], id);

        let other = json_of(
            call(
                &app,
                get_uri("/api/v1/documents?external_id=mem2-extension/elsewhere"),
            )
            .await,
        )
        .await;
        assert_eq!(other["documents"].as_array().unwrap().len(), 0);

        let stored = json_of(call(&app, get_uri(&format!("/api/v1/documents/{id}"))).await).await;
        assert_eq!(stored["body"], body, "verbatim bytes must round-trip");
        assert_eq!(stored["external_id"], "mem2-extension/settings");
        assert_eq!(stored["domain"], serde_json::Value::Null);

        // A changed backup replaces the body in place under the same id.
        let changed = "{\"theme\":\"light\"}";
        let second = json_of(
            call(
                &app,
                post_json(
                    "/api/v1/documents",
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

        let stored = json_of(call(&app, get_uri(&format!("/api/v1/documents/{id}"))).await).await;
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
                    "/api/v1/documents",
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
                .uri("/api/v1/documents")
                .header("authorization", format!("Bearer {TOKEN}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(json_of(resp).await["deleted"], 2);

        let listed = json_of(call(&app, get_uri("/api/v1/documents?limit=10")).await).await;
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
    /// `/api/v1/discover` route can be exercised without a network.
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

    /// Decision source that answers a fixed label set, or fails, so `/api/v1/decide` can be
    /// exercised without a model.
    #[derive(Clone)]
    struct FakeDecision {
        answers: std::collections::HashMap<String, String>,
        fail: bool,
    }

    impl DecisionSource for FakeDecision {
        fn decide<'a>(
            &'a self,
            _model: Option<&'a str>,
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
                "/api/v1/discover",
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
        let listed = call(&app, get_uri("/api/v1/documents")).await;
        assert_eq!(
            json_of(listed).await["documents"].as_array().unwrap().len(),
            0
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn discover_rejects_bad_input_and_maps_upstream_failure() {
        let cfg = config(&[("OPENAI_API_KEY", "test-key-not-real")]);
        let app = router(discover_state(cfg.clone(), false));

        let empty = call(&app, post_json("/api/v1/discover", r#"{"query":"   "}"#)).await;
        assert_eq!(empty.status(), StatusCode::BAD_REQUEST);
        assert_eq!(json_of(empty).await["error"], "bad_request");

        let too_many = call(
            &app,
            post_json("/api/v1/discover", r#"{"query":"x","max_results":99}"#),
        )
        .await;
        assert_eq!(too_many.status(), StatusCode::BAD_REQUEST);

        let broken = router(discover_state(cfg, true));
        let failed = call(&broken, post_json("/api/v1/discover", r#"{"query":"x"}"#)).await;
        assert_eq!(failed.status(), StatusCode::BAD_GATEWAY);
        assert_eq!(json_of(failed).await["error"], "upstream_error");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn discover_without_a_key_is_503() {
        let app = router(discover_state(config(&[]), false));
        let resp = call(&app, post_json("/api/v1/discover", r#"{"query":"x"}"#)).await;
        assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn discover_accepts_an_api_key_bearer() {
        // Discover is public v1: a collector-style API key (what the desktop
        // GUI sends) may run web search, while the session-only internal
        // surface stays refused to the same key.
        let cfg = config(&[("OPENAI_API_KEY", "test-key-not-real")]);
        let app = router(discover_state(cfg, false));
        let (cookie, csrf) = session_for_token(&app, TOKEN).await;
        let created = call(
            &app,
            with_session(
                "POST",
                "/api/internal/keys",
                &cookie,
                &csrf,
                Some(r#"{"name":"gui"}"#.to_string()),
            ),
        )
        .await;
        assert_eq!(created.status(), StatusCode::CREATED);
        let secret = json_of(created).await["secret"]
            .as_str()
            .unwrap()
            .to_string();

        let mut req = post_json("/api/v1/discover", r#"{"query":"brushless motors"}"#);
        req.headers_mut().insert(
            "authorization",
            HeaderValue::from_str(&format!("Bearer {secret}")).unwrap(),
        );
        let resp = call(&app, req).await;
        assert_eq!(resp.status(), StatusCode::OK);

        let keys = call(&app, with_token("GET", "/api/internal/keys", &secret)).await;
        assert_eq!(keys.status(), StatusCode::FORBIDDEN);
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
        let resp = call(&app, post_json("/api/v1/decide", body)).await;
        assert_eq!(resp.status(), StatusCode::OK);
        let out = json_of(resp).await;
        assert_eq!(out["decision"], "skip");
        assert_eq!(out["degraded"], false);

        // A model failure is a degraded answer, not a 5xx: capture must keep
        // working when the proxy is down.
        let broken = router(decide_state(cfg, &[], true));
        let out = json_of(call(&broken, post_json("/api/v1/decide", body)).await).await;
        assert_eq!(out["decision"], "unsure");
        assert_eq!(out["degraded"], true);

        // Without a client, the route still answers and says why.
        let no_client = router(state(config(&[]), Deterministic::ok()));
        let out = json_of(call(&no_client, post_json("/api/v1/decide", body)).await).await;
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
        let resp = call(&app, post_json("/api/v1/decide", r#"{"url":"   "}"#)).await;
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
        assert_eq!(json_of(resp).await["error"], "bad_request");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn api_keys_are_minted_used_and_revoked_immediately() {
        let app = router(state(config(&[]), Deterministic::ok()));
        let (cookie, csrf) = session_for_token(&app, TOKEN).await;

        let created = call(
            &app,
            with_session(
                "POST",
                "/api/internal/keys",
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
        let listed = json_of(
            call(
                &app,
                with_session("GET", "/api/internal/keys", &cookie, &csrf, None),
            )
            .await,
        )
        .await;
        let keys = listed["keys"].as_array().unwrap();
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0]["id"], id);
        assert_eq!(keys[0]["prefix"], &secret[..store::API_KEY_PREFIX_CHARS]);
        assert!(keys[0].get("secret").is_none());
        assert!(keys[0].get("key_hash").is_none());

        // The key authenticates collectors by itself, even though static mode has
        // a different bearer token.
        let documents = call(&app, with_token("GET", "/api/v1/documents", &secret)).await;
        assert_eq!(documents.status(), StatusCode::OK);
        let me = json_of(call(&app, with_token("GET", "/api/v1/me", &secret)).await).await;
        assert_eq!(me["auth_mode"], "static");
        assert_eq!(me["auth"], "bearer");
        assert_eq!(me["user"]["subject"], crate::auth::DEFAULT_USER_ID);

        // A key is not a browser credential: it cannot create a session, and it
        // cannot manage keys.
        let session = call(
            &app,
            Request::builder()
                .method("POST")
                .uri("/api/internal/session")
                .header("authorization", format!("Bearer {secret}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(session.status(), StatusCode::UNAUTHORIZED);
        let keys = call(&app, with_token("GET", "/api/internal/keys", &secret)).await;
        assert_eq!(keys.status(), StatusCode::FORBIDDEN);

        // Revocation is immediate: the same key is rejected on the next request.
        let revoked = call(
            &app,
            with_session(
                "DELETE",
                &format!("/api/internal/keys/{id}"),
                &cookie,
                &csrf,
                None,
            ),
        )
        .await;
        assert_eq!(revoked.status(), StatusCode::NO_CONTENT);
        let denied = call(&app, with_token("GET", "/api/v1/documents", &secret)).await;
        assert_eq!(denied.status(), StatusCode::UNAUTHORIZED);

        // Revoking an unknown id (or somebody else's) is a 404, not a 500.
        let missing = call(
            &app,
            with_session(
                "DELETE",
                "/api/internal/keys/not-a-key",
                &cookie,
                &csrf,
                None,
            ),
        )
        .await;
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);

        let listed = json_of(
            call(
                &app,
                with_session("GET", "/api/internal/keys", &cookie, &csrf, None),
            )
            .await,
        )
        .await;
        assert_eq!(
            listed["keys"].as_array().map(Vec::len),
            Some(0),
            "revoked keys are deleted, not listed as tombstones: {listed}"
        );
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

        let over = call(
            &app,
            get_uri("/api/v1/search?q=motor&mode=text&limit=99999"),
        )
        .await;
        assert_eq!(over.status(), StatusCode::BAD_REQUEST);

        let bad_mode = call(&app, get_uri("/api/v1/search?q=motor&mode=fuzzy")).await;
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
                .uri("/api/v1/documents")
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

    #[test]
    fn the_committed_openapi_matches_the_generated_one() {
        let committed: serde_json::Value =
            serde_json::from_str(include_str!("../openapi.json")).expect("committed spec parses");
        assert_eq!(
            committed,
            openapi_spec(),
            "server/openapi.json drifted from the generated spec; regenerate with \
             `cargo run -q -p mem2 --bin openapi > server/openapi.json`"
        );
    }

    #[tokio::test]
    async fn openapi_json_is_served_without_auth_and_describes_the_graph() {
        let app = router(state(config(&[]), Deterministic::ok()));
        let resp = call(
            &app,
            Request::builder()
                .uri("/api/v1/openapi.json")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::OK);
        let spec = json_of(resp).await;
        assert_eq!(spec["info"]["title"], "mem2 API");
        // Public and internal surfaces, plus the unversioned health probe.
        // The SPA shell is not an operation.
        for path in [
            "/api/v1/documents",
            "/api/v1/search",
            "/api/v1/decide",
            "/api/v1/me",
            "/api/internal/documents",
            "/api/internal/session",
            "/api/internal/consolidation",
            "/api/v1/discover",
            "/health",
        ] {
            assert!(spec["paths"].get(path).is_some(), "missing {path}");
        }
        assert!(spec["paths"].get("/").is_none());
        // Every documented path is versioned public, versioned-with-v1
        // internal, or the health probe — nothing else leaks into the spec.
        for path in spec["paths"].as_object().unwrap().keys() {
            assert!(
                path == "/health"
                    || path.starts_with("/api/v1/")
                    || path.starts_with("/api/internal/"),
                "undocumented-surface path in the spec: {path}"
            );
        }
        // The internal routes are documented as first-party, versioned with
        // `info.version` — the note travels with the spec itself.
        assert!(
            spec["info"]["description"]
                .as_str()
                .is_some_and(|d| d.contains("/api/internal/*")),
            "internal-versioning note missing from the spec description"
        );
        let schemes = spec["components"]["securitySchemes"].as_object().unwrap();
        for scheme in ["bearerAuth", "sessionCookie", "csrfToken", "forwardAuth"] {
            assert!(schemes.contains_key(scheme), "missing scheme {scheme}");
        }
        // The retention graph is a discriminated union on `kind`.
        let node = &spec["components"]["schemas"]["Node"];
        let kinds: Vec<&str> = node["oneOf"]
            .as_array()
            .expect("Node is a oneOf")
            .iter()
            .filter_map(|variant| variant["allOf"][1]["properties"]["kind"]["enum"][0].as_str())
            .collect();
        assert_eq!(kinds.len(), 12, "{kinds:?}");
        assert!(kinds.contains(&"domain") && kinds.contains(&"settle"));
        // Public create: bearer is one alternative, never the only way in.
        let create = &spec["paths"]["/api/v1/documents"]["post"]["security"];
        assert!(create.to_string().contains("bearerAuth"), "{create}");
    }
}
