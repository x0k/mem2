//! Configuration from the environment (plus `.env` in the working directory).
//!
//! Secrets are never printed: [`Config`]'s `Debug` redacts them, and startup logs
//! name variables, never values.

use anyhow::{Context as _, Result, bail};
use std::net::IpAddr;
use std::time::Duration;

/// Defaults are chosen for the target host: 1 vCPU, 1 GB RAM, one process.
pub const DEFAULT_ADDR: &str = "127.0.0.1:8799";
pub const DEFAULT_DB: &str = "data/mem2.db";
pub const DEFAULT_MODEL: &str = "bge-m3";
/// Name shown in the web app header and browser tab unless `MEM2_TITLE` says
/// otherwise. Short enough to sit next to the mark on a narrow header.
pub const DEFAULT_TITLE: &str = "mem2";
pub const MAX_TITLE_CHARS: usize = 48;
/// bge-m3's output width. Not really configurable: the pinned model fixes it, and
/// any change invalidates every stored vector.
pub const DEFAULT_DIM: usize = 1024;

const DEFAULT_BATCH: usize = 32;
/// A person pasting a whole article is far under this; a mistaken 50 MB paste is
/// not worth the memory on a 1 GB box. It is also the limit the HTTP body cap uses.
const DEFAULT_MAX_BODY: usize = 1_048_576;
const DEFAULT_MAX_QUERY: usize = 2_000;
/// Wall clock limit for one request. Capture never blocks on embedding (the worker
/// does that), so this only has to cover chunking and SQLite.
const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(25);
/// Budget for the one network call inside a search (embedding the query). It is
/// shorter than the request timeout on purpose: when the embedding endpoint is
/// slow or down, hybrid search should give up on the vector leg quickly and still
/// answer from full text.
const DEFAULT_SEARCH_TIMEOUT: Duration = Duration::from_secs(10);

/// Budget for the proxy's web-search call behind `/discover`. Independent of the
/// embedding timeout: discovery is an interactive request, while embeddings run in
/// the background.
const DEFAULT_DISCOVER_TIMEOUT: Duration = Duration::from_secs(20);

/// Budget for one decisions call. The proxy answers in about a second; the margin
/// is for a cold model, not for a hung endpoint.
const DEFAULT_TAG_TIMEOUT: Duration = Duration::from_secs(20);

/// How much of a document's body is sent to the decisions endpoint. The whole body
/// would be both expensive and unnecessary: the topic is almost always visible in
/// the opening.
const DEFAULT_TAG_MAX_CHARS: usize = 6_000;

/// Budget for one summary call. Like decisions, the proxy answers quickly; the
/// worker is background work and nobody is waiting on it.
const DEFAULT_SUMMARY_TIMEOUT: Duration = Duration::from_secs(20);

/// How much of the body is sent to the summary endpoint. A summary does not get
/// better from the tail of a long article, and the opening is what a preview needs.
const DEFAULT_SUMMARY_MAX_CHARS: usize = 6_000;

/// Budget for one capture-decision call. Shorter than tagging: the collector is
/// waiting, and a slow model should fall back to the local policy quickly.
const DEFAULT_DECIDE_TIMEOUT: Duration = Duration::from_secs(8);

/// How often the retention worker looks for documents that crossed an age rule.
const DEFAULT_RETENTION_INTERVAL: Duration = Duration::from_secs(3_600);

/// How long a browser session may sit idle before the server rejects it.
const DEFAULT_SESSION_IDLE: Duration = Duration::from_secs(12 * 60 * 60);

/// Absolute lifetime of a browser session, regardless of activity.
const DEFAULT_SESSION_MAX: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// Topics offered to the decisions model. Override with `MEM2_TOPICS`; the values
/// are only labels, and changing them does not invalidate stored tags (old rows
/// keep their label, they just stop being produced).
pub const DEFAULT_TOPICS: &[&str] = &[
    "technology",
    "science",
    "health",
    "money",
    "culture",
    "other",
];

/// The seed for a user's `topic` kind has to stay small enough for the model
/// prompt and large enough to be useful. Both limits are enforced by
/// `MEM2_TOPICS` parsing, the HTTP API and the editor.
pub const MIN_TOPICS: usize = 2;
pub const MAX_TOPICS: usize = 12;

/// One seed label for the `topic` kind and the description the model sees.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Topic {
    pub label: String,
    #[serde(default)]
    pub description: String,
}

/// Coerces a free-form label (such as a former manual tag) into a topic label:
/// lowercase, ASCII letters/digits/`-`/`_`, at most 32 characters. Returns `None`
/// when nothing usable is left.
pub fn normalize_topic_label(raw: &str) -> Option<String> {
    let mut label = String::new();
    for c in raw.trim().chars() {
        let c = c.to_ascii_lowercase();
        let c = if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
            c
        } else {
            '-'
        };
        if label.len() == 32 {
            break;
        }
        label.push(c);
    }
    let label = label.trim_matches('-');
    (!label.is_empty()).then(|| label.to_string())
}

/// How much the capture path may ask the decision model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureDecisions {
    /// Never call the model; the local policy is the whole decision.
    Off,
    /// Ask only about candidates the local policy cannot confidently classify.
    Ambiguous,
    /// Ask about every candidate that passes the local policy and quality gate.
    All,
}

impl CaptureDecisions {
    fn parse(raw: Option<&str>) -> Result<Self> {
        match raw.map(|v| v.trim().to_ascii_lowercase()) {
            None => Ok(Self::Ambiguous),
            Some(v) if v == "off" => Ok(Self::Off),
            Some(v) if v == "ambiguous" => Ok(Self::Ambiguous),
            Some(v) if v == "all" => Ok(Self::All),
            Some(v) => bail!("MEM2_CAPTURE_DECISIONS must be off, ambiguous or all (got {v:?})"),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Ambiguous => "ambiguous",
            Self::All => "all",
        }
    }
}

/// How requests prove who they are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthMode {
    /// One bearer token in `MEM2_TOKEN`, compared in constant time.
    Static,
    /// A JWT verified against the issuer's JWKS.
    Oidc,
    /// Authelia's `Remote-User` header, accepted only from trusted proxies.
    ForwardAuth,
}

impl AuthMode {
    fn parse(raw: Option<&str>) -> Result<Self> {
        match raw.map(|value| value.trim().to_ascii_lowercase()) {
            None => Ok(Self::Static),
            Some(value) if value == "static" => Ok(Self::Static),
            Some(value) if value == "oidc" => Ok(Self::Oidc),
            Some(value) if value == "forward-auth" || value == "forward_auth" => {
                Ok(Self::ForwardAuth)
            }
            Some(value) => {
                bail!("MEM2_AUTH_MODE must be static, oidc or forward-auth (got {value:?})")
            }
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Static => "static",
            Self::Oidc => "oidc",
            Self::ForwardAuth => "forward-auth",
        }
    }
}

/// Where documents, chunks and vectors live.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DbBackend {
    /// The original single SQLite file. Default, and the only mode that needs no
    /// additional service.
    Sqlite,
    /// A Postgres server with `pg_trgm` and `pgvector` (0.7+ for `halfvec`).
    Postgres,
}

impl DbBackend {
    fn parse(raw: Option<&str>) -> Result<Self> {
        match raw.map(|v| v.trim().to_ascii_lowercase()) {
            None => Ok(Self::Sqlite),
            Some(v) if v == "sqlite" => Ok(Self::Sqlite),
            Some(v) if v == "postgres" || v == "postgresql" => Ok(Self::Postgres),
            Some(v) => bail!("MEM2_DB_BACKEND must be sqlite or postgres (got {v:?})"),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sqlite => "sqlite",
            Self::Postgres => "postgres",
        }
    }
}

#[derive(Clone)]
pub struct Config {
    pub addr: String,
    pub db_backend: DbBackend,
    /// SQLite path. Ignored when `db_backend` is `Postgres`.
    pub db_path: String,
    /// Postgres connection string. Required when `db_backend` is `Postgres`.
    pub database_url: Option<String>,

    pub auth_mode: AuthMode,
    token: String,
    pub oidc_issuer: Option<String>,
    pub oidc_audience: Option<String>,
    pub oidc_client_id: Option<String>,
    pub trusted_proxies: Vec<IpAddr>,
    /// Idle timeout for a browser session.
    pub session_idle: Duration,
    /// Absolute lifetime for a browser session.
    pub session_max: Duration,
    api_key: Option<String>,

    pub base_url: String,
    pub model: String,
    pub dim: usize,
    /// Instance name in the web app header and tab. Override with `MEM2_TITLE`.
    pub title: String,

    pub batch: usize,
    pub max_body_bytes: usize,
    pub max_query_chars: usize,
    pub chunk_target: usize,
    pub chunk_overlap: usize,

    pub request_timeout: Duration,
    /// Timeout for the query-embedding call inside a search. `Config` keeps it
    /// separate from `request_timeout` because a slow embeddings endpoint must not
    /// be able to hold a hybrid search for the whole request budget.
    pub search_timeout: Duration,
    /// Timeout for the proxy's web-search call behind `/discover`.
    pub discover_timeout: Duration,
    /// Whether the background tagging worker may run. On by default; set
    /// `MEM2_TAGGING=0` to keep documents untagged.
    pub tagging: bool,
    /// Topic labels and the descriptions the decisions model chooses between.
    pub topics: Vec<Topic>,
    /// Body characters sent to the decisions endpoint.
    pub tag_max_chars: usize,
    /// Timeout for one decisions call.
    pub tag_timeout: Duration,
    /// Optional model id sent to the decisions endpoint. `None` lets the proxy
    /// choose its default.
    pub decisions_model: Option<String>,
    /// Whether the background summary worker may run. On by default; set
    /// `MEM2_SUMMARY=0` to keep documents without previews.
    pub summary: bool,
    /// Body characters sent to the summary endpoint.
    pub summary_max_chars: usize,
    /// Timeout for one summary call.
    pub summary_timeout: Duration,
    /// Optional model id sent to the chat-completions endpoint used for
    /// summaries. `None` lets the proxy choose its default.
    pub summary_model: Option<String>,
    /// Whether automatic capture may ask the decision model about a candidate.
    pub capture_decisions: CaptureDecisions,
    /// Timeout for one capture-decision call.
    pub decide_timeout: Duration,
    /// How often the retention worker applies age rules.
    pub retention_interval: Duration,
    /// Origins allowed to call the API from a browser. Empty means same-origin
    /// only, which is all the bundled UI needs.
    pub cors_origins: Vec<String>,
}

impl Config {
    /// Reads `.env` (if present) and then the process environment.
    pub fn load() -> Result<Self> {
        // A missing .env is normal under systemd, where the environment comes
        // from EnvironmentFile= instead.
        dotenvy::dotenv().ok();
        Self::from_env()
    }

    pub fn from_env() -> Result<Self> {
        Self::from_lookup(|k| std::env::var(k).ok())
    }

    /// The real parser, over an injectable lookup so tests do not mutate the
    /// process environment (which other tests are reading concurrently).
    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<Self> {
        let var = |name: &str| {
            get(name)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };

        let num = |name: &str, default: usize| -> Result<usize> {
            match var(name) {
                None => Ok(default),
                Some(raw) => raw
                    .parse()
                    .with_context(|| format!("{name} must be a positive integer, got {raw:?}")),
            }
        };

        let dur = |name: &str, default: Duration| -> Result<Duration> {
            match var(name) {
                None => Ok(default),
                Some(raw) => {
                    let secs: f64 = raw
                        .parse()
                        .with_context(|| format!("{name} must be seconds, got {raw:?}"))?;
                    if !secs.is_finite() || secs <= 0.0 {
                        bail!("{name} must be a finite number greater than 0");
                    }
                    Ok(Duration::from_secs_f64(secs))
                }
            }
        };

        let mut cfg = Config {
            addr: var("MEM2_ADDR").unwrap_or_else(|| DEFAULT_ADDR.to_string()),
            db_backend: DbBackend::parse(var("MEM2_DB_BACKEND").as_deref())?,
            db_path: var("MEM2_DB").unwrap_or_else(|| DEFAULT_DB.to_string()),
            database_url: var("MEM2_DATABASE_URL"),
            auth_mode: AuthMode::parse(var("MEM2_AUTH_MODE").as_deref())?,
            token: var("MEM2_TOKEN").unwrap_or_default(),
            oidc_issuer: var("MEM2_OIDC_ISSUER"),
            oidc_audience: var("MEM2_OIDC_AUDIENCE"),
            oidc_client_id: var("MEM2_OIDC_CLIENT_ID"),
            trusted_proxies: parse_trusted_proxies(var("MEM2_TRUSTED_PROXIES"))?,
            api_key: var("OPENAI_API_KEY"),
            base_url: var("OPENAI_BASE_URL")
                .unwrap_or_else(|| "https://api.openai.com/v1".to_string())
                .trim_end_matches('/')
                .to_string(),
            model: var("EMBED_MODEL").unwrap_or_else(|| DEFAULT_MODEL.to_string()),
            dim: num("EMBED_DIM", DEFAULT_DIM)?,
            title: var("MEM2_TITLE").unwrap_or_else(|| DEFAULT_TITLE.to_string()),
            batch: num("MEM2_EMBED_BATCH", DEFAULT_BATCH)?,
            max_body_bytes: num("MEM2_MAX_BODY_BYTES", DEFAULT_MAX_BODY)?,
            max_query_chars: num("MEM2_MAX_QUERY_CHARS", DEFAULT_MAX_QUERY)?,
            chunk_target: num("MEM2_CHUNK_TARGET", crate::chunk::TARGET_CHARS)?,
            chunk_overlap: num("MEM2_CHUNK_OVERLAP", crate::chunk::OVERLAP_CHARS)?,
            request_timeout: dur("MEM2_REQUEST_TIMEOUT_SECS", DEFAULT_REQUEST_TIMEOUT)?,
            search_timeout: dur("MEM2_SEARCH_TIMEOUT_SECS", DEFAULT_SEARCH_TIMEOUT)?,
            discover_timeout: dur("MEM2_DISCOVER_TIMEOUT_SECS", DEFAULT_DISCOVER_TIMEOUT)?,
            tagging: parse_bool("MEM2_TAGGING", var("MEM2_TAGGING").as_deref(), true)?,
            topics: parse_topics(var("MEM2_TOPICS"))?,
            tag_max_chars: num("MEM2_TAG_MAX_CHARS", DEFAULT_TAG_MAX_CHARS)?,
            tag_timeout: dur("MEM2_TAG_TIMEOUT_SECS", DEFAULT_TAG_TIMEOUT)?,
            decisions_model: var("MEM2_DECISIONS_MODEL"),
            summary: parse_bool("MEM2_SUMMARY", var("MEM2_SUMMARY").as_deref(), true)?,
            summary_max_chars: num("MEM2_SUMMARY_MAX_CHARS", DEFAULT_SUMMARY_MAX_CHARS)?,
            summary_timeout: dur("MEM2_SUMMARY_TIMEOUT_SECS", DEFAULT_SUMMARY_TIMEOUT)?,
            summary_model: var("MEM2_SUMMARY_MODEL"),
            capture_decisions: CaptureDecisions::parse(var("MEM2_CAPTURE_DECISIONS").as_deref())?,
            decide_timeout: dur("MEM2_DECIDE_TIMEOUT_SECS", DEFAULT_DECIDE_TIMEOUT)?,
            retention_interval: dur("MEM2_RETENTION_INTERVAL_SECS", DEFAULT_RETENTION_INTERVAL)?,
            session_idle: dur("MEM2_SESSION_IDLE_SECS", DEFAULT_SESSION_IDLE)?,
            session_max: dur("MEM2_SESSION_MAX_SECS", DEFAULT_SESSION_MAX)?,
            cors_origins: var("MEM2_CORS_ORIGINS")
                .map(|raw| {
                    raw.split(',')
                        .map(|s| s.trim().trim_end_matches('/').to_string())
                        .filter(|s| !s.is_empty())
                        .collect()
                })
                .unwrap_or_default(),
        };
        cfg.normalize()?;
        cfg.validate()?;
        Ok(cfg)
    }

    fn normalize(&mut self) -> Result<()> {
        if self.addr == "localhost" || self.addr.starts_with("localhost:") {
            // Harmless intent, but it hides whether IPv6 or IPv4 was meant; and
            // many embedding endpoints are only reachable on 127.0.0.1.
            self.addr = self.addr.replace("localhost", "127.0.0.1");
        }
        Ok(())
    }

    fn validate(&self) -> Result<()> {
        if self.title.chars().count() > MAX_TITLE_CHARS {
            bail!("MEM2_TITLE must be at most {MAX_TITLE_CHARS} characters");
        }
        if self.db_backend == DbBackend::Postgres {
            let url = self
                .database_url
                .as_deref()
                .filter(|value| !value.is_empty())
                .context("MEM2_DATABASE_URL is required when MEM2_DB_BACKEND=postgres")?;
            let parsed = url::Url::parse(url).with_context(|| {
                format!("MEM2_DATABASE_URL must be a postgres:// URL (got {url:?})")
            })?;
            if !matches!(parsed.scheme(), "postgres" | "postgresql") {
                bail!(
                    "MEM2_DATABASE_URL must start with postgres:// or postgresql:// (got {url:?})"
                );
            }
        }
        match self.auth_mode {
            AuthMode::Static if self.token.is_empty() => {
                bail!(
                    "MEM2_TOKEN is required when MEM2_AUTH_MODE=static. Generate one with \
                     `openssl rand -hex 16` and keep it in .env (mode 600) or an EnvironmentFile."
                );
            }
            AuthMode::Oidc => {
                let issuer = self
                    .oidc_issuer
                    .as_deref()
                    .filter(|value| !value.is_empty())
                    .context("MEM2_OIDC_ISSUER is required when MEM2_AUTH_MODE=oidc")?;
                let parsed = url::Url::parse(issuer).with_context(|| {
                    format!("MEM2_OIDC_ISSUER must be an absolute http(s) URL (got {issuer:?})")
                })?;
                if !matches!(parsed.scheme(), "http" | "https") || parsed.host().is_none() {
                    bail!("MEM2_OIDC_ISSUER must be an absolute http(s) URL (got {issuer:?})");
                }
                if self
                    .oidc_audience
                    .as_deref()
                    .filter(|value| !value.is_empty())
                    .is_none()
                {
                    bail!("MEM2_OIDC_AUDIENCE is required when MEM2_AUTH_MODE=oidc");
                }
                if self
                    .oidc_client_id
                    .as_deref()
                    .filter(|value| !value.is_empty())
                    .is_none()
                {
                    bail!("MEM2_OIDC_CLIENT_ID is required when MEM2_AUTH_MODE=oidc");
                }
            }
            AuthMode::ForwardAuth if self.trusted_proxies.is_empty() => {
                bail!(
                    "MEM2_TRUSTED_PROXIES is required when MEM2_AUTH_MODE=forward-auth; list \
                     the proxy addresses, for example 127.0.0.1,::1"
                );
            }
            _ => {}
        }
        if !(1..=2048).contains(&self.dim) {
            bail!("EMBED_DIM must be between 1 and 2048 (got {})", self.dim);
        }
        if !(1..=256).contains(&self.batch) {
            bail!(
                "MEM2_EMBED_BATCH must be between 1 and 256 (got {}); a bigger batch wastes \
                 more work when a request fails",
                self.batch
            );
        }
        if !(1024..=8_000_000).contains(&self.max_body_bytes) {
            bail!(
                "MEM2_MAX_BODY_BYTES must be between 1024 and 8000000 (got {})",
                self.max_body_bytes
            );
        }
        if self.chunk_target < 256 || self.chunk_target > 8192 {
            bail!(
                "MEM2_CHUNK_TARGET must be between 256 and 8192 (got {})",
                self.chunk_target
            );
        }
        if self.chunk_overlap >= self.chunk_target / 2 {
            bail!(
                "MEM2_CHUNK_OVERLAP ({}) must stay below half of MEM2_CHUNK_TARGET ({})",
                self.chunk_overlap,
                self.chunk_target
            );
        }
        if self.max_query_chars < 8 {
            bail!("MEM2_MAX_QUERY_CHARS must be at least 8");
        }
        if !(500..=50_000).contains(&self.tag_max_chars) {
            bail!(
                "MEM2_TAG_MAX_CHARS must be between 500 and 50000 (got {})",
                self.tag_max_chars
            );
        }
        if !(500..=50_000).contains(&self.summary_max_chars) {
            bail!(
                "MEM2_SUMMARY_MAX_CHARS must be between 500 and 50000 (got {})",
                self.summary_max_chars
            );
        }
        if self.session_idle > self.session_max {
            bail!(
                "MEM2_SESSION_IDLE_SECS ({}) must not exceed MEM2_SESSION_MAX_SECS ({})",
                self.session_idle.as_secs(),
                self.session_max.as_secs()
            );
        }
        if !self.addr.contains(':') {
            bail!("MEM2_ADDR must be HOST:PORT (got {:?})", self.addr);
        }
        for origin in &self.cors_origins {
            let parsed = url::Url::parse(origin).with_context(|| {
                format!("MEM2_CORS_ORIGINS entry must be an exact http(s) origin (got {origin:?})")
            })?;
            if !matches!(parsed.scheme(), "http" | "https")
                || parsed.host().is_none()
                || !parsed.username().is_empty()
                || parsed.password().is_some()
                || parsed.query().is_some()
                || parsed.fragment().is_some()
                || parsed.path() != "/"
            {
                bail!(
                    "MEM2_CORS_ORIGINS entries must be exact origins like https://mem.example \
                     (got {origin:?})"
                );
            }
        }
        if self.base_url == "https:" || !self.base_url.starts_with("http") {
            bail!(
                "OPENAI_BASE_URL must be an http(s) URL like https://api.openai.com/v1 \
                 (got {:?})",
                self.base_url
            );
        }
        Ok(())
    }

    /// Whether the browser UI asks for a bearer token. Only `static` mode needs
    /// one; OIDC and forward-auth installations have no token prompt.
    pub fn token_required(&self) -> bool {
        self.auth_mode == AuthMode::Static
    }

    /// The static token, when static mode is configured. `None` in the other
    /// modes: a bearer token there is a JWT or an API key, not `MEM2_TOKEN`.
    pub fn static_token(&self) -> Option<&str> {
        if self.auth_mode == AuthMode::Static && !self.token.is_empty() {
            Some(self.token.as_str())
        } else {
            None
        }
    }

    /// What stored vectors must look like, for [`crate::sqlite::open`].
    pub fn expect(&self) -> crate::schema::Expect {
        crate::schema::Expect::new(self.model.clone(), self.dim as i64)
    }

    /// The database destination for a startup log line, with any credentials
    /// stripped. A connection string is allowed to carry a password, and the log is
    /// not.
    pub fn database_label(&self) -> String {
        match self.db_backend {
            DbBackend::Sqlite => self.db_path.clone(),
            DbBackend::Postgres => {
                let Some(raw) = self.database_url.as_deref() else {
                    return "postgres (unconfigured)".to_string();
                };
                match url::Url::parse(raw) {
                    Ok(mut parsed) => {
                        if !parsed.username().is_empty() {
                            let _ = parsed.set_username("<user>");
                        }
                        if parsed.password().is_some() {
                            let _ = parsed.set_password(Some("<redacted>"));
                        }
                        parsed.to_string()
                    }
                    Err(_) => "postgres (unparseable URL)".to_string(),
                }
            }
        }
    }

    /// Whether embeddings can be produced at all. When false, the service still
    /// answers full-text queries and marks semantic results as degraded.
    pub fn embeddings_available(&self) -> bool {
        self.api_key.as_deref().is_some_and(|k| !k.is_empty())
    }

    pub fn openai_key(&self) -> Option<&str> {
        self.api_key.as_deref()
    }

    pub fn embeddings_url(&self) -> String {
        format!("{}/embeddings", self.base_url)
    }

    /// The proxy's web-search endpoint, used by `/discover` only.
    pub fn discover_url(&self) -> String {
        format!("{}/search", self.base_url)
    }

    /// The proxy's decisions endpoint, used by the tagging worker and `/decide`.
    pub fn decisions_url(&self) -> String {
        format!("{}/decisions", self.base_url)
    }

    /// The OpenAI-compatible chat-completions endpoint used for summaries. The
    /// proxy forwards it to the configured model.
    pub fn chat_url(&self) -> String {
        format!("{}/chat/completions", self.base_url)
    }

    /// Exact-origin CORS check: no wildcards, no path or suffix matching. A
    /// personal service does not need pattern matching, and pattern matching is
    /// where CORS mistakes come from.
    pub fn is_allowed_origin(&self, origin: &str) -> bool {
        self.cors_origins.iter().any(|a| a == origin)
    }
}

/// Redacting `Debug`, so a `dbg!` or a panic message cannot drop a token into a
/// journal.
impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("addr", &self.addr)
            .field("db_backend", &self.db_backend)
            .field("db_path", &self.db_path)
            .field("database_url", &redacted(self.database_url.as_deref()))
            .field("auth_mode", &self.auth_mode)
            .field("token", &redacted(Some(&self.token)))
            .field("oidc_issuer", &self.oidc_issuer)
            .field("oidc_audience", &self.oidc_audience)
            .field("oidc_client_id", &self.oidc_client_id)
            .field("trusted_proxies", &self.trusted_proxies)
            .field("session_idle", &self.session_idle)
            .field("session_max", &self.session_max)
            .field("api_key", &redacted(self.api_key.as_deref()))
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .field("dim", &self.dim)
            .field("batch", &self.batch)
            .field("max_body_bytes", &self.max_body_bytes)
            .field("max_query_chars", &self.max_query_chars)
            .field("chunk_target", &self.chunk_target)
            .field("chunk_overlap", &self.chunk_overlap)
            .field("request_timeout", &self.request_timeout)
            .field("search_timeout", &self.search_timeout)
            .field("discover_timeout", &self.discover_timeout)
            .field("tagging", &self.tagging)
            .field("topics", &self.topics)
            .field("tag_max_chars", &self.tag_max_chars)
            .field("tag_timeout", &self.tag_timeout)
            .field("decisions_model", &self.decisions_model)
            .field("summary", &self.summary)
            .field("summary_max_chars", &self.summary_max_chars)
            .field("summary_timeout", &self.summary_timeout)
            .field("summary_model", &self.summary_model)
            .field("capture_decisions", &self.capture_decisions)
            .field("decide_timeout", &self.decide_timeout)
            .field("cors_origins", &self.cors_origins)
            .finish()
    }
}

/// Boolean env values, accepting the spellings people actually use. An unset or
/// blank variable takes the default; a typo is a startup error, not a silent
/// `false`.
fn parse_bool(name: &str, raw: Option<&str>, default: bool) -> Result<bool> {
    match raw.map(|v| v.trim().to_ascii_lowercase()) {
        None => Ok(default),
        Some(v) if ["1", "true", "yes", "on"].contains(&v.as_str()) => Ok(true),
        Some(v) if ["0", "false", "no", "off"].contains(&v.as_str()) => Ok(false),
        Some(v) => {
            bail!("{name} must be one of 1/0, true/false, yes/no, on/off (got {v:?})")
        }
    }
}

/// `MEM2_TRUSTED_PROXIES`: comma-separated exact socket addresses.
///
/// CIDR ranges are deliberately not accepted: "the proxy is this address" is a
/// much smaller rule to reason about than "the proxy is in this network", and a
/// reverse proxy on the same host needs only a loopback address.
fn parse_trusted_proxies(raw: Option<String>) -> Result<Vec<IpAddr>> {
    let Some(raw) = raw else {
        return Ok(Vec::new());
    };
    let mut proxies = Vec::new();
    for part in raw.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let ip: IpAddr = part
            .parse()
            .with_context(|| format!("MEM2_TRUSTED_PROXIES entry {part:?} is not an IP address"))?;
        if !proxies.contains(&ip) {
            proxies.push(ip);
        }
    }
    Ok(proxies)
}

/// `MEM2_TOPICS`: comma-separated `label` or `label=description` entries.
///
/// Labels are lowercased and restricted to letters, digits, `-` and `_`: they are
/// stored in `document_tag` and used as the `?tags=` filter, so a label that needs
/// quoting or URL escaping is a footgun, not a feature.
fn parse_topics(raw: Option<String>) -> Result<Vec<Topic>> {
    let raw = raw.unwrap_or_else(|| DEFAULT_TOPICS.join(","));
    let mut out: Vec<Topic> = Vec::new();
    for part in raw.split(',') {
        let part = part.trim();
        if part.is_empty() {
            bail!("MEM2_TOPICS contains an empty entry");
        }
        let (label, description) = match part.split_once('=') {
            Some((label, description)) => (label.trim(), description.trim()),
            None => (part, part),
        };
        let label = label.to_ascii_lowercase();
        if label.is_empty() {
            bail!("MEM2_TOPICS contains an empty label");
        }
        if label.chars().count() > 32 {
            bail!("MEM2_TOPICS label {label:?} is longer than 32 characters");
        }
        if !label
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            bail!("MEM2_TOPICS label {label:?} may only contain letters, digits, '-' and '_'");
        }
        if out.iter().any(|t| t.label == label) {
            bail!("MEM2_TOPICS repeats the label {label:?}");
        }
        let description = if description.is_empty() {
            label.clone()
        } else {
            description.to_string()
        };
        if description.chars().count() > 100 {
            bail!("MEM2_TOPICS description for {label:?} is longer than 100 characters");
        }
        out.push(Topic { label, description });
    }
    if !(MIN_TOPICS..=MAX_TOPICS).contains(&out.len()) {
        bail!(
            "MEM2_TOPICS must contain {MIN_TOPICS} to {MAX_TOPICS} entries (got {})",
            out.len()
        );
    }
    Ok(out)
}

fn redacted(v: Option<&str>) -> String {
    match v {
        None => "<unset>".to_string(),
        Some("") => "<empty>".to_string(),
        Some(v) => format!("<{} chars>", v.len()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// Lookup backed by a map, with the shipped defaults absent. No process
    /// environment is touched, so these tests are parallel-safe.
    fn env(pairs: &[(&str, &str)]) -> Config {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect();
        Config::from_lookup(|k| map.get(k).cloned()).unwrap()
    }

    fn err(pairs: &[(&str, &str)]) -> String {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect();
        Config::from_lookup(|k| map.get(k).cloned())
            .err()
            .map(|e| e.to_string())
            .unwrap_or_default()
    }

    const TOKEN: [(&str, &str); 1] = [("MEM2_TOKEN", "a-test-token-value-1234")];

    #[test]
    fn token_is_required() {
        let message = err(&[]);
        assert!(message.contains("MEM2_TOKEN"), "{message}");
    }

    #[test]
    fn an_empty_token_counts_as_missing() {
        let message = err(&[("MEM2_TOKEN", "   ")]);
        assert!(message.contains("MEM2_TOKEN"), "{message}");
    }

    #[test]
    fn defaults_match_the_documented_ones() {
        let c = env(&TOKEN);
        assert_eq!(c.addr, DEFAULT_ADDR);
        assert_eq!(c.db_path, DEFAULT_DB);
        assert_eq!(c.auth_mode, AuthMode::Static);
        assert!(c.token_required());
        assert_eq!(c.oidc_issuer, None);
        assert!(c.trusted_proxies.is_empty());
        assert_eq!(c.model, "bge-m3");
        assert_eq!(c.dim, 1024);
        assert_eq!(c.title, DEFAULT_TITLE);
        assert_eq!(c.batch, 32);
        assert_eq!(c.chunk_target, 3500);
        assert_eq!(c.chunk_overlap, 300);
        assert_eq!(c.max_body_bytes, 1_048_576);
        assert_eq!(c.session_idle, DEFAULT_SESSION_IDLE);
        assert_eq!(c.session_max, DEFAULT_SESSION_MAX);
        assert!(c.cors_origins.is_empty());
        assert!(!c.embeddings_available());
        assert_eq!(c.embeddings_url(), "https://api.openai.com/v1/embeddings");
        assert!(c.summary);
        assert_eq!(c.summary_max_chars, 6_000);
        assert_eq!(c.summary_timeout, DEFAULT_SUMMARY_TIMEOUT);
        assert_eq!(c.summary_model, None);
        assert_eq!(c.chat_url(), "https://api.openai.com/v1/chat/completions");
    }

    #[test]
    fn the_instance_title_defaults_to_mem2_and_can_be_set() {
        assert_eq!(env(&TOKEN).title, "mem2");
        assert_eq!(
            env(&[
                ("MEM2_TOKEN", "t-token-long-enough"),
                ("MEM2_TITLE", "  Second memory  "),
            ])
            .title,
            "Second memory"
        );
        // Whitespace alone counts as unset, like every other string option.
        assert_eq!(
            env(&[("MEM2_TOKEN", "t-token-long-enough"), ("MEM2_TITLE", "   ")]).title,
            "mem2"
        );
        let long = "x".repeat(MAX_TITLE_CHARS + 1);
        assert!(
            err(&[("MEM2_TOKEN", "t-token-long-enough"), ("MEM2_TITLE", &long)])
                .contains("MEM2_TITLE")
        );
    }

    #[test]
    fn topics_take_labels_and_descriptions() {
        let c = env(&[
            ("MEM2_TOKEN", "t-token-long-enough"),
            ("MEM2_TOPICS", "Tech=Computing, life = Biology "),
        ]);
        assert_eq!(c.topics.len(), 2);
        assert_eq!(c.topics[0].label, "tech");
        assert_eq!(c.topics[0].description, "Computing");
        assert_eq!(c.topics[1].label, "life");
        assert_eq!(c.topics[1].description, "Biology");
        assert_eq!(env(&TOKEN).topics.len(), DEFAULT_TOPICS.len());

        // A single topic, a duplicate, punctuation or a long label are startup
        // errors: these labels become filter values and tag rows.
        assert!(
            err(&[
                ("MEM2_TOKEN", "t-token-long-enough"),
                ("MEM2_TOPICS", "only")
            ])
            .contains("2 to 12")
        );
        assert!(
            err(&[
                ("MEM2_TOKEN", "t-token-long-enough"),
                ("MEM2_TOPICS", "a=one,a=two")
            ])
            .contains("repeats")
        );
        assert!(
            err(&[
                ("MEM2_TOKEN", "t-token-long-enough"),
                ("MEM2_TOPICS", "bad label=x,ok=y")
            ])
            .contains("may only contain")
        );
    }

    #[test]
    fn tagging_can_be_switched_off_but_not_misspelled() {
        let on = env(&[("MEM2_TOKEN", "t-token-long-enough")]);
        assert!(on.tagging);
        assert!(
            !env(&[
                ("MEM2_TOKEN", "t-token-long-enough"),
                ("MEM2_TAGGING", "off")
            ])
            .tagging
        );
        assert!(
            err(&[
                ("MEM2_TOKEN", "t-token-long-enough"),
                ("MEM2_TAGGING", "maybe")
            ])
            .contains("MEM2_TAGGING")
        );
    }

    #[test]
    fn summaries_can_be_switched_off_and_are_bounded() {
        let on = env(&TOKEN);
        assert!(on.summary);
        assert!(
            !env(&[
                ("MEM2_TOKEN", "t-token-long-enough"),
                ("MEM2_SUMMARY", "off")
            ])
            .summary
        );
        assert!(
            err(&[
                ("MEM2_TOKEN", "t-token-long-enough"),
                ("MEM2_SUMMARY", "maybe")
            ])
            .contains("MEM2_SUMMARY")
        );
        assert!(
            err(&[
                ("MEM2_TOKEN", "t-token-long-enough"),
                ("MEM2_SUMMARY_MAX_CHARS", "100")
            ])
            .contains("MEM2_SUMMARY_MAX_CHARS")
        );
        assert_eq!(
            env(&[
                ("MEM2_TOKEN", "t-token-long-enough"),
                ("MEM2_SUMMARY_MODEL", "small-model")
            ])
            .summary_model
            .as_deref(),
            Some("small-model")
        );
    }

    #[test]
    fn a_valid_static_config_exposes_the_token_only_to_static_auth() {
        let c = env(&[("MEM2_TOKEN", "abc123def456abc123")]);
        assert!(c.token_required());
        assert_eq!(c.static_token(), Some("abc123def456abc123"));
    }

    #[test]
    fn auth_mode_is_parsed_and_unknown_values_are_rejected() {
        assert_eq!(
            env(&[
                ("MEM2_TOKEN", "t-token-long-enough"),
                ("MEM2_AUTH_MODE", " STATIC "),
            ])
            .auth_mode,
            AuthMode::Static
        );

        let oidc = env(&[
            ("MEM2_AUTH_MODE", "oidc"),
            ("MEM2_OIDC_ISSUER", "https://id.example.test"),
            ("MEM2_OIDC_AUDIENCE", "mem2"),
            ("MEM2_OIDC_CLIENT_ID", "mem2-spa"),
        ]);
        assert_eq!(oidc.auth_mode, AuthMode::Oidc);
        assert!(!oidc.token_required());
        assert_eq!(oidc.static_token(), None);
        assert_eq!(oidc.oidc_client_id.as_deref(), Some("mem2-spa"));

        let fwd = env(&[
            ("MEM2_AUTH_MODE", "forward-auth"),
            ("MEM2_TRUSTED_PROXIES", "127.0.0.1, ::1,127.0.0.1"),
        ]);
        assert_eq!(fwd.auth_mode, AuthMode::ForwardAuth);
        assert_eq!(fwd.trusted_proxies.len(), 2);

        let message = err(&[
            ("MEM2_TOKEN", "t-token-long-enough"),
            ("MEM2_AUTH_MODE", "password"),
        ]);
        assert!(message.contains("MEM2_AUTH_MODE"), "{message}");
    }

    #[test]
    fn oidc_and_forward_auth_require_their_own_settings() {
        let oidc = err(&[("MEM2_AUTH_MODE", "oidc")]);
        assert!(oidc.contains("MEM2_OIDC_ISSUER"), "{oidc}");

        let audience = err(&[
            ("MEM2_AUTH_MODE", "oidc"),
            ("MEM2_OIDC_ISSUER", "https://id.example.test"),
        ]);
        assert!(audience.contains("MEM2_OIDC_AUDIENCE"), "{audience}");

        let client_id = err(&[
            ("MEM2_AUTH_MODE", "oidc"),
            ("MEM2_OIDC_ISSUER", "https://id.example.test"),
            ("MEM2_OIDC_AUDIENCE", "mem2"),
        ]);
        assert!(client_id.contains("MEM2_OIDC_CLIENT_ID"), "{client_id}");

        let issuer = err(&[
            ("MEM2_AUTH_MODE", "oidc"),
            ("MEM2_OIDC_ISSUER", "not a url"),
            ("MEM2_OIDC_AUDIENCE", "mem2"),
        ]);
        assert!(issuer.contains("MEM2_OIDC_ISSUER"), "{issuer}");

        let proxies = err(&[("MEM2_AUTH_MODE", "forward-auth")]);
        assert!(proxies.contains("MEM2_TRUSTED_PROXIES"), "{proxies}");

        let bad_proxy = err(&[
            ("MEM2_AUTH_MODE", "forward-auth"),
            ("MEM2_TRUSTED_PROXIES", "127.0.0.1,10.0.0.0/8"),
        ]);
        assert!(bad_proxy.contains("MEM2_TRUSTED_PROXIES"), "{bad_proxy}");
    }

    #[test]
    fn debug_and_display_never_reveal_secrets() {
        let c = env(&[
            ("MEM2_TOKEN", "super-secret-token-value"),
            ("OPENAI_API_KEY", "sk-another-secret-value"),
        ]);
        let rendered = format!("{c:?}");
        assert!(!rendered.contains("super-secret"), "{rendered}");
        assert!(!rendered.contains("sk-another"), "{rendered}");
        // The length is disclosed, which is all an operator needs.
        assert!(rendered.contains("24 chars"), "{rendered}");
    }

    #[test]
    fn numeric_bounds_are_enforced() {
        assert!(
            err(&[
                ("MEM2_TOKEN", "t-token-long-enough"),
                ("MEM2_EMBED_BATCH", "0")
            ])
            .contains("BATCH")
        );
        assert!(
            err(&[
                ("MEM2_TOKEN", "t-token-long-enough"),
                ("MEM2_EMBED_BATCH", "1000")
            ])
            .contains("BATCH")
        );
        assert!(
            err(&[
                ("MEM2_TOKEN", "t-token-long-enough"),
                ("MEM2_CHUNK_OVERLAP", "4000")
            ])
            .contains("OVERLAP")
        );
        assert!(
            err(&[
                ("MEM2_TOKEN", "t-token-long-enough"),
                ("MEM2_REQUEST_TIMEOUT_SECS", "abc")
            ])
            .contains("seconds")
        );
        assert!(
            err(&[("MEM2_TOKEN", "t-token-long-enough"), ("EMBED_DIM", "0")]).contains("EMBED_DIM")
        );
        assert!(
            err(&[("MEM2_TOKEN", "t-token-long-enough"), ("MEM2_ADDR", "8787")])
                .contains("MEM2_ADDR")
        );
    }

    #[test]
    fn session_lifetimes_are_ordered_and_configurable() {
        let c = env(&[
            ("MEM2_TOKEN", "t-token-long-enough"),
            ("MEM2_SESSION_IDLE_SECS", "60"),
            ("MEM2_SESSION_MAX_SECS", "120"),
        ]);
        assert_eq!(c.session_idle, Duration::from_secs(60));
        assert_eq!(c.session_max, Duration::from_secs(120));

        let message = err(&[
            ("MEM2_TOKEN", "t-token-long-enough"),
            ("MEM2_SESSION_IDLE_SECS", "120"),
            ("MEM2_SESSION_MAX_SECS", "60"),
        ]);
        assert!(message.contains("SESSION_IDLE"), "{message}");
    }

    #[test]
    fn durations_accept_fractions() {
        let c = env(&[
            ("MEM2_TOKEN", "t-token-long-enough"),
            ("MEM2_SEARCH_TIMEOUT_SECS", "0.5"),
        ]);
        assert_eq!(c.search_timeout, Duration::from_millis(500));
    }

    #[test]
    fn base_url_and_localhost_are_normalized() {
        let c = env(&[
            ("MEM2_TOKEN", "t-token-long-enough"),
            ("OPENAI_BASE_URL", "https://llm.internal.example/v1///"),
            ("MEM2_ADDR", "localhost:8787"),
        ]);
        assert_eq!(
            c.embeddings_url(),
            "https://llm.internal.example/v1/embeddings"
        );
        assert_eq!(c.addr, "127.0.0.1:8787");
    }

    #[test]
    fn a_malformed_base_url_is_rejected() {
        let message = err(&[
            ("MEM2_TOKEN", "t-token-long-enough"),
            ("OPENAI_BASE_URL", "not a url"),
        ]);
        assert!(message.contains("OPENAI_BASE_URL"), "{message}");
    }

    #[test]
    fn cors_origins_match_exactly() {
        let c = env(&[
            ("MEM2_TOKEN", "t-token-long-enough"),
            (
                "MEM2_CORS_ORIGINS",
                "https://mem.example, http://127.0.0.1:8787 ,",
            ),
        ]);
        assert_eq!(
            c.cors_origins,
            vec!["https://mem.example", "http://127.0.0.1:8787"]
        );
        assert!(c.is_allowed_origin("https://mem.example"));
        assert!(c.is_allowed_origin("http://127.0.0.1:8787"));
        assert!(!c.is_allowed_origin("https://mem.example.evil"));
        assert!(!c.is_allowed_origin("https://evil.example/mem"));
        assert!(!c.is_allowed_origin("*"));
    }

    #[test]
    fn cors_origins_must_be_exact_origins() {
        for bad in ["*", "https://mem.example/path", "file:///tmp/x"] {
            let message = err(&[
                ("MEM2_TOKEN", "t-token-long-enough"),
                ("MEM2_CORS_ORIGINS", bad),
            ]);
            assert!(
                message.contains("MEM2_CORS_ORIGINS"),
                "{bad:?} should be rejected: {message}"
            );
        }
    }
}
