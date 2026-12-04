//! The HTTP layer: routes, auth, JSON shapes.
//!
//! Every handler follows the same shape: parse and validate the request on the
//! async side, then run the SQL on the blocking pool through `with_conn`, which is
//! the only place the process takes the connection mutex. Nothing here talks to the
//! embedding endpoint except query embedding for semantic and hybrid search.

use std::net::SocketAddr;
use std::sync::Arc;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, Extension, Path, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{Html, IntoResponse, Response};
use axum::{Json, routing::get};
use serde::Deserialize;
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::timeout::TimeoutLayer;
use tower_http::trace::TraceLayer;

use crate::Shared;
use crate::auth::{AuthError, Authenticator};
use crate::capture::{self, CaptureError};
use crate::config::Config;
use crate::decide;
use crate::discover::{self, DiscoverError, DiscoverResponse, SearchSource};
use crate::embed::EmbedSource;
use crate::error::ApiError;
use crate::search::{self, Mode, SearchQuery, SearchRequest};
use crate::store::{self, CaptureInput, DocBody, TagCount};
use crate::tag::DecisionSource;
use crate::ui;
use crate::vec;

/// Largest value accepted for `limit`.
pub const MAX_LIMIT: u32 = 200;

/// The request's owner, resolved from [`crate::auth::Principal`] by the auth
/// middleware. Handlers take this extension instead of re-reading the principal,
/// so there is exactly one place where an identity becomes a database user.
#[derive(Debug, Clone, Copy)]
pub struct CurrentUser(pub i64);

/// Everything the handlers need: cheap to clone, and cloned per blocking task so
/// the connection mutex is never held across an await.
#[derive(Clone)]
pub struct AppState<E: EmbedSource> {
    pub db: Shared,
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
    pub fn new(db: Shared, cfg: Arc<Config>, embedder: E, wake: Arc<tokio::sync::Notify>) -> Self {
        let auth = Authenticator::from_config(&cfg);
        Self {
            db,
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
    // axum 0.8 path syntax is `{param}`.
    let api = Router::new()
        .route("/capture", axum::routing::post(capture_route::<E>))
        .route("/search", get(search_get::<E>).post(search_post::<E>))
        .route("/discover", axum::routing::post(discover_route::<E>))
        .route("/decide", axum::routing::post(decide_route::<E>))
        .route("/tags", get(list_tags::<E>))
        .route("/documents", get(list_documents::<E>))
        .route(
            "/documents/{id}",
            get(get_document::<E>).delete(delete_document::<E>),
        )
        .route("/admin/requeue", axum::routing::post(requeue::<E>));

    let open = Router::new()
        .route("/health", get(health::<E>))
        .route("/", get(index::<E>))
        .route("/app.js", get(app_js));

    Router::new()
        .merge(open)
        .merge(api.route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            require_auth::<E>,
        )))
        .fallback(not_found)
        .with_state(state.clone())
        // Body size and wall clock limits come from the configuration, so the same
        // variables govern this layer and `capture`'s own check.
        .layer(RequestBodyLimitLayer::new(state.cfg.max_body_bytes))
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            state.cfg.request_timeout,
        ))
        .layer(TraceLayer::new_for_http())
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

    match state.auth.authenticate(req.headers(), peer).await {
        Ok(principal) => {
            // Materialise the user before any handler writes a document: the
            // foreign key needs a row, and the first request from a new identity
            // does not otherwise have one.
            let db = state.db.clone();
            let issuer = principal.issuer.clone();
            let subject = principal.id.clone();
            let display_name = principal.display_name.clone();
            let user = crate::migrate::with_conn(&db, move |conn| {
                store::ensure_user(conn, &issuer, &subject, &display_name)
            })
            .await;
            match user {
                Ok(user) => {
                    req.extensions_mut().insert(CurrentUser(user.id));
                    req.extensions_mut().insert(principal);
                    next.run(req).await
                }
                Err(e) => {
                    tracing::error!("could not resolve the authenticated user: {e:#}");
                    ApiError::internal("could not resolve the authenticated user").into_response()
                }
            }
        }
        Err(AuthError::Unauthorized(message)) => ApiError::unauthorized(message).into_response(),
        Err(AuthError::Unavailable(message)) => {
            ApiError::service_unavailable(message).into_response()
        }
    }
}

async fn health<E: EmbedSource>(State(state): State<AppState<E>>) -> Response {
    let db = state.db.clone();
    let counts = crate::migrate::with_conn(&db, |conn| store::counts(conn))
        .await
        .ok();
    let cfg = &state.cfg;
    Json(serde_json::json!({
        "ok": true,
        "schema_version": crate::migrate::SCHEMA_VERSION,
        "embedding_model": cfg.model,
        "embedding_dim": cfg.dim,
        "auth_mode": cfg.auth_mode.as_str(),
        "token_required": cfg.token_required(),
        "counts": counts,
    }))
    .into_response()
}

async fn index<E: EmbedSource>(State(state): State<AppState<E>>) -> Response {
    let html = ui::render_index(state.cfg.token_required());
    Html(html).into_response()
}

async fn app_js() -> Response {
    (
        [(
            axum::http::header::CONTENT_TYPE,
            HeaderValue::from_static("text/javascript; charset=utf-8"),
        )],
        ui::APP_JS,
    )
        .into_response()
}

async fn capture_route<E: EmbedSource>(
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

    let db = state.db.clone();
    let cfg = state.cfg.clone();
    let user_id = user.0;
    let out = crate::migrate::with_conn(&db, move |conn| {
        // Validation happens on the connection thread on purpose: `prepare` is pure
        // CPU over bytes we already have, and doing it here keeps the whole
        // validate-then-write sequence in one blocking task.
        let prepared = capture::prepare(&cfg, &capture::Request::from_capture_input(&input))?;
        capture::capture(conn, &cfg, user_id, &prepared)
    })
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
        Ok(CaptureError::EmptyBody) => {
            ApiError::bad_request("body is empty after whitespace normalization")
        }
        Ok(CaptureError::TooBig { bytes, limit }) => ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "too_large",
            format!("body is {bytes} bytes, over the limit of {limit} bytes"),
        ),
        Ok(CaptureError::BadUrl(url)) => {
            ApiError::bad_request(format!("url {url:?} is not an http(s) URL with a host"))
        }
        Ok(CaptureError::BadSourceType { given, allowed }) => ApiError::bad_request(format!(
            "source_type {given:?} is not one of: {}",
            allowed.join(", ")
        )),
        Ok(CaptureError::IdempotencyKeyTooLong) => {
            ApiError::bad_request("idempotency key is too long")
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

    let db = state.db.clone();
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

    let out = crate::migrate::with_conn(&db, move |conn| {
        search::run(conn, user_id, &req, query_vec.as_deref())
    })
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
    let db = state.db.clone();
    let user_id = user.0;
    let tags: Vec<TagCount> =
        crate::migrate::with_conn(&db, move |conn| store::list_tags(conn, user_id)).await?;
    Ok(Json(serde_json::json!({ "tags": tags })).into_response())
}

#[derive(Debug, Default, Deserialize)]
struct ListParams {
    #[serde(default)]
    limit: Option<u32>,
    #[serde(default)]
    offset: Option<u32>,
    #[serde(default)]
    domain: Option<String>,
    #[serde(default)]
    source_type: Option<String>,
}

async fn list_documents<E: EmbedSource>(
    State(state): State<AppState<E>>,
    Extension(user): Extension<CurrentUser>,
    Query(params): Query<ListParams>,
) -> Result<Response, ApiError> {
    let limit = params.limit.unwrap_or(25).clamp(1, MAX_LIMIT);
    let offset = params.offset.unwrap_or(0);
    let db = state.db.clone();
    let user_id = user.0;
    let domain = params.domain.clone();
    let source_type = params.source_type.clone();
    let docs = crate::migrate::with_conn(&db, move |conn| {
        store::list_documents(
            conn,
            user_id,
            limit as i64,
            offset as i64,
            domain.as_deref(),
            source_type.as_deref(),
        )
    })
    .await?;
    Ok(
        Json(serde_json::json!({ "documents": docs, "limit": limit, "offset": offset }))
            .into_response(),
    )
}

async fn get_document<E: EmbedSource>(
    State(state): State<AppState<E>>,
    Extension(user): Extension<CurrentUser>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let db = state.db.clone();
    let user_id = user.0;
    let doc: Option<DocBody> =
        crate::migrate::with_conn(&db, move |conn| store::get_document(conn, user_id, &id)).await?;
    doc.map(|doc| Json(doc).into_response())
        .ok_or_else(|| ApiError::not_found("no such document"))
}

async fn delete_document<E: EmbedSource>(
    State(state): State<AppState<E>>,
    Extension(user): Extension<CurrentUser>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let db = state.db.clone();
    let user_id = user.0;
    let removed =
        crate::migrate::with_conn(&db, move |conn| store::delete_document(conn, user_id, &id))
            .await?;
    if removed.is_some() {
        Ok(StatusCode::NO_CONTENT.into_response())
    } else {
        Err(ApiError::not_found("no such document"))
    }
}

async fn requeue<E: EmbedSource>(
    State(state): State<AppState<E>>,
    Extension(user): Extension<CurrentUser>,
) -> Result<Response, ApiError> {
    let db = state.db.clone();
    let user_id = user.0;
    let n = crate::migrate::with_conn(&db, move |conn| store::requeue_user(conn, user_id)).await?;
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
    use crate::migrate::{open_in_memory, shared};
    use anyhow::{Result as AnyResult, bail};
    use axum::body::Body;
    use axum::http::Request;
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
            shared(open_in_memory(&cfg.expect()).unwrap()),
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

    /// A capture carrying an `Idempotency-Key` header.
    fn keyed(path: &str, body: &str, key: &str) -> Request<Body> {
        let mut req = post_json(path, &capture_body(body));
        req.headers_mut()
            .insert("idempotency-key", HeaderValue::from_str(key).unwrap());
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

    #[tokio::test(flavor = "current_thread")]
    async fn protected_routes_reject_a_missing_token() {
        let app = router(state(config(&[]), Deterministic::ok()));
        for (method, path) in [
            ("POST", "/capture"),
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
    async fn two_users_capture_the_same_url_and_cannot_read_each_other() {
        let cfg = config(&[
            ("MEM2_AUTH_MODE", "forward-auth"),
            ("MEM2_TRUSTED_PROXIES", "127.0.0.1"),
        ]);
        let app = router(state(cfg, Deterministic::ok()));
        let text = "An isolated memory contains the word isolated for every user that captured it.";

        let alice = call(
            &app,
            forward("POST", "/capture", "alice", Some(capture_body(text))),
        )
        .await;
        assert_eq!(alice.status(), StatusCode::CREATED);
        let alice = json_of(alice).await;
        let alice_id = alice["id"].as_str().unwrap().to_string();
        assert_eq!(alice["status"], "created");

        // The same URL and body from another user is a new memory, not a duplicate.
        let bob = call(
            &app,
            forward("POST", "/capture", "bob", Some(capture_body(text))),
        )
        .await;
        assert_eq!(bob.status(), StatusCode::CREATED);
        let bob = json_of(bob).await;
        let bob_id = bob["id"].as_str().unwrap().to_string();
        assert_eq!(bob["status"], "created");
        assert_ne!(alice_id, bob_id);

        // Each user lists and searches only their own copy.
        let listed = json_of(call(&app, forward("GET", "/documents", "alice", None)).await).await;
        assert_eq!(listed["documents"].as_array().unwrap().len(), 1);
        assert_eq!(listed["documents"][0]["id"], alice_id);
        let hits = json_of(
            call(
                &app,
                forward("GET", "/search?q=isolated&mode=text", "bob", None),
            )
            .await,
        )
        .await;
        assert_eq!(hits["total"], 1);
        assert_eq!(hits["results"][0]["document_id"], bob_id);

        // Bob's id is indistinguishable from a missing document for Alice.
        let denied = call(
            &app,
            forward("GET", &format!("/documents/{bob_id}"), "alice", None),
        )
        .await;
        assert_eq!(denied.status(), StatusCode::NOT_FOUND);
        let denied = call(
            &app,
            forward("DELETE", &format!("/documents/{bob_id}"), "alice", None),
        )
        .await;
        assert_eq!(denied.status(), StatusCode::NOT_FOUND);

        // The owner still has it after that failed delete.
        let owned = call(
            &app,
            forward("GET", &format!("/documents/{bob_id}"), "bob", None),
        )
        .await;
        assert_eq!(owned.status(), StatusCode::OK);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn capture_created_replays_with_the_code_it_first_got() {
        let st = state(config(&[]), Deterministic::ok());
        let app = router(st.clone());
        let text = "A brushless DC motor has no brushes: the rotor is a permanent magnet and commutation is electronic.";

        let first = call(&app, keyed("/capture", text, "key-1")).await;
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
            let replay = call(&app, keyed("/capture", text, "key-1")).await;
            assert_eq!(replay.status(), StatusCode::CREATED);
            let body = json_of(replay).await;
            assert_eq!(body["id"], a["id"]);
            assert_eq!(body["seq"], a["seq"]);
            assert_eq!(body["status"], "created");
            assert_eq!(body["matched_by"], "idempotency_key");
        }

        // Same text without a key: a content duplicate, which is 200.
        let dup = json_of(call(&app, post_json("/capture", &capture_body(text))).await).await;
        assert_eq!(dup["status"], "duplicate");
        assert_eq!(dup["matched_by"], "content_hash");
        assert_eq!(dup["duplicate"], true);
        assert_eq!(dup["id"], a["id"]);

        // A different key that first saw the duplicate answers 200 forever after:
        // the code follows what storage did, not how often the client knocked.
        let other = call(&app, keyed("/capture", text, "key-2")).await;
        assert_eq!(other.status(), StatusCode::OK);
        assert_eq!(json_of(other).await["matched_by"], "content_hash");
        let again = call(&app, keyed("/capture", text, "key-2")).await;
        assert_eq!(again.status(), StatusCode::OK);
        let again = json_of(again).await;
        assert_eq!(again["matched_by"], "idempotency_key");
        assert_eq!(again["status"], "duplicate");

        // Same URL, new text: refreshed in place with a new seq, and 200 because
        // storage created nothing.
        let refresh = call(
            &app,
            post_json(
                "/capture",
                &capture_body("A brushless motor with hall sensors needs esc timing calibration before it spins up."),
            ),
        )
        .await;
        assert_eq!(refresh.status(), StatusCode::OK);
        let refresh = json_of(refresh).await;
        assert_eq!(refresh["status"], "updated");
        assert_eq!(refresh["matched_by"], "canonical_url");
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

        let empty = call(&app, post_json("/capture", r#"{"body":"   \n  "}"#)).await;
        assert_eq!(empty.status(), StatusCode::BAD_REQUEST);
        assert_eq!(json_of(empty).await["error"], "bad_request");

        let bad_type = call(
            &app,
            post_json(
                "/capture",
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

        let bad_url = call(
            &app,
            post_json(
                "/capture",
                r#"{"body":"long enough to be a real memory","url":"javascript:alert(1)"}"#,
            ),
        )
        .await;
        assert_eq!(bad_url.status(), StatusCode::BAD_REQUEST);

        // Oversized bodies are handled by the transport layer, not here: see
        // `oversized_bodies_are_rejected_by_the_transport_limit`.
    }

    #[tokio::test(flavor = "current_thread")]
    async fn oversized_bodies_are_rejected_by_the_transport_limit() {
        let cfg = config(&[("MEM2_MAX_BODY_BYTES", "1024")]);
        let app = router(state(cfg, Deterministic::ok()));
        let resp = call(
            &app,
            post_json("/capture", &format!(r#"{{"body":"{}"}}"#, "y".repeat(4096))),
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
            json_of(call(&app, post_json("/capture", &capture_body(stored))).await).await;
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
        call(&app, post_json("/capture", &capture_body(stored))).await;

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
        call(&app, post_json("/capture", &capture_body(stored))).await;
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
                "/capture",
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
                    "/capture",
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
    async fn requeue_reports_the_chunks_it_reset() {
        let st = state(config(&[]), Deterministic::ok());
        let app = router(st.clone());
        call(
            &app,
            post_json(
                "/capture",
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
        assert_eq!(body["auth_mode"], "static");
        assert_eq!(body["token_required"], true);
        assert_eq!(body["embedding_model"], "test-model");
        assert_eq!(body["embedding_dim"], 4);
        assert_eq!(body["schema_version"], crate::migrate::SCHEMA_VERSION);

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
        assert!(html.contains("window.MEM2_TOKEN_REQUIRED = true;"));
        assert!(!html.contains("__TOKEN_REQUIRED__"));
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
            db.clone(),
            cfg,
            Deterministic::ok(),
            Arc::new(tokio::sync::Notify::new()),
        ));
        let empty = call(&app, get_uri("/tags")).await;
        assert_eq!(empty.status(), StatusCode::OK);
        assert_eq!(json_of(empty).await["tags"].as_array().unwrap().len(), 0);

        let captured = call(&app, post_json("/capture", &capture_body("tagged body"))).await;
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
    async fn unknown_routes_and_bad_limits() {
        let app = router(state(config(&[]), Deterministic::ok()));
        let missing = call(&app, get_uri("/nope")).await;
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);
        assert_eq!(json_of(missing).await["error"], "not_found");

        let over = call(&app, get_uri("/search?q=motor&mode=text&limit=99999")).await;
        assert_eq!(over.status(), StatusCode::BAD_REQUEST);

        let bad_mode = call(&app, get_uri("/search?q=motor&mode=fuzzy")).await;
        assert_eq!(bad_mode.status(), StatusCode::BAD_REQUEST);
    }
}
