//! Configuration from the environment (plus `.env` in the working directory).
//!
//! Secrets are never printed: [`Config`]'s `Debug` redacts them, and startup logs
//! name variables, never values.

use anyhow::{Context as _, Result, bail};
use std::time::Duration;

/// Defaults are chosen for the target host: 1 vCPU, 1 GB RAM, one process.
pub const DEFAULT_ADDR: &str = "127.0.0.1:8799";
pub const DEFAULT_DB: &str = "data/mem2.db";
pub const DEFAULT_MODEL: &str = "bge-m3";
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

/// Budget for one capture-decision call. Shorter than tagging: the collector is
/// waiting, and a slow model should fall back to the local policy quickly.
const DEFAULT_DECIDE_TIMEOUT: Duration = Duration::from_secs(8);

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

/// One topic label and the description the model sees for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Topic {
    pub label: String,
    pub description: String,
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

#[derive(Clone)]
pub struct Config {
    pub addr: String,
    pub db_path: String,

    token: String,
    api_key: Option<String>,

    pub base_url: String,
    pub model: String,
    pub dim: usize,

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
    /// Whether automatic capture may ask the decision model about a candidate.
    pub capture_decisions: CaptureDecisions,
    /// Timeout for one capture-decision call.
    pub decide_timeout: Duration,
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
            db_path: var("MEM2_DB").unwrap_or_else(|| DEFAULT_DB.to_string()),
            token: var("MEM2_TOKEN").unwrap_or_default(),
            api_key: var("OPENAI_API_KEY"),
            base_url: var("OPENAI_BASE_URL")
                .unwrap_or_else(|| "https://api.openai.com/v1".to_string())
                .trim_end_matches('/')
                .to_string(),
            model: var("EMBED_MODEL").unwrap_or_else(|| DEFAULT_MODEL.to_string()),
            dim: num("EMBED_DIM", DEFAULT_DIM)?,
            batch: num("MEM2_EMBED_BATCH", DEFAULT_BATCH)?,
            max_body_bytes: num("MEM2_MAX_BODY_BYTES", DEFAULT_MAX_BODY)?,
            max_query_chars: num("MEM2_MAX_QUERY_CHARS", DEFAULT_MAX_QUERY)?,
            chunk_target: num("MEM2_CHUNK_TARGET", crate::chunk::TARGET_CHARS)?,
            chunk_overlap: num("MEM2_CHUNK_OVERLAP", crate::chunk::OVERLAP_CHARS)?,
            request_timeout: dur("MEM2_REQUEST_TIMEOUT_SECS", DEFAULT_REQUEST_TIMEOUT)?,
            search_timeout: dur("MEM2_SEARCH_TIMEOUT_SECS", DEFAULT_SEARCH_TIMEOUT)?,
            discover_timeout: dur("MEM2_DISCOVER_TIMEOUT_SECS", DEFAULT_DISCOVER_TIMEOUT)?,
            tagging: parse_bool(var("MEM2_TAGGING").as_deref(), true)?,
            topics: parse_topics(var("MEM2_TOPICS"))?,
            tag_max_chars: num("MEM2_TAG_MAX_CHARS", DEFAULT_TAG_MAX_CHARS)?,
            tag_timeout: dur("MEM2_TAG_TIMEOUT_SECS", DEFAULT_TAG_TIMEOUT)?,
            decisions_model: var("MEM2_DECISIONS_MODEL"),
            capture_decisions: CaptureDecisions::parse(var("MEM2_CAPTURE_DECISIONS").as_deref())?,
            decide_timeout: dur("MEM2_DECIDE_TIMEOUT_SECS", DEFAULT_DECIDE_TIMEOUT)?,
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
        if self.token.is_empty() {
            bail!(
                "MEM2_TOKEN is required. Generate one with `openssl rand -hex 16` and keep it \
                 in .env (mode 600) or an EnvironmentFile."
            );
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
        if !self.addr.contains(':') {
            bail!("MEM2_ADDR must be HOST:PORT (got {:?})", self.addr);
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

    pub fn has_auth(&self) -> bool {
        !self.token.is_empty()
    }

    /// The bearer token as `Option`, which is how the HTTP layer wants it: `None`
    /// means the service is open and every request is allowed.
    ///
    /// In practice always `Some`, because [`validate`](Self::validate) refuses an
    /// empty token. The `None` branch of [`crate::http::authorize`] exists so the
    /// gate is the only thing that decides this, not a half-remembered assumption.
    pub fn token(&self) -> Option<&str> {
        Some(self.token.as_str())
    }

    /// What stored vectors must look like, for [`crate::migrate::open`].
    pub fn expect(&self) -> crate::migrate::Expect {
        crate::migrate::Expect::new(self.model.clone(), self.dim as i64)
    }

    /// Constant-time bearer comparison, so a wrong token cannot be found out one
    /// byte at a time through response timing.
    pub fn check_token(&self, presented: Option<&str>) -> bool {
        let Some(presented) = presented else {
            return false;
        };
        use subtle::ConstantTimeEq as _;
        presented.as_bytes().ct_eq(self.token.as_bytes()).into()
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
            .field("db_path", &self.db_path)
            .field("token", &redacted(Some(&self.token)))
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
            .field("capture_decisions", &self.capture_decisions)
            .field("decide_timeout", &self.decide_timeout)
            .field("cors_origins", &self.cors_origins)
            .finish()
    }
}

/// Boolean env values, accepting the spellings people actually use. An unset or
/// blank variable takes the default; a typo is a startup error, not a silent
/// `false`.
fn parse_bool(raw: Option<&str>, default: bool) -> Result<bool> {
    match raw.map(|v| v.trim().to_ascii_lowercase()) {
        None => Ok(default),
        Some(v) if ["1", "true", "yes", "on"].contains(&v.as_str()) => Ok(true),
        Some(v) if ["0", "false", "no", "off"].contains(&v.as_str()) => Ok(false),
        Some(v) => bail!("MEM2_TAGGING must be one of 1/0, true/false, yes/no, on/off (got {v:?})"),
    }
}

/// `MEM2_TOPICS`: comma-separated `label` or `label=description` entries.
///
/// Labels are lowercased and restricted to letters, digits, `-` and `_`: they are
/// stored in `document_tag` and used as the `?tag=` filter, so a label that needs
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
    if !(2..=12).contains(&out.len()) {
        bail!(
            "MEM2_TOPICS must contain 2 to 12 entries (got {})",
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
        assert_eq!(c.model, "bge-m3");
        assert_eq!(c.dim, 1024);
        assert_eq!(c.batch, 32);
        assert_eq!(c.chunk_target, 3500);
        assert_eq!(c.chunk_overlap, 300);
        assert_eq!(c.max_body_bytes, 1_048_576);
        assert!(c.cors_origins.is_empty());
        assert!(!c.embeddings_available());
        assert_eq!(c.embeddings_url(), "https://api.openai.com/v1/embeddings");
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
    fn bearer_comparison_is_exact() {
        let c = env(&[("MEM2_TOKEN", "abc123def456abc123")]);
        assert!(c.check_token(Some("abc123def456abc123")));
        assert!(!c.check_token(Some("abc123def456abc12")));
        assert!(!c.check_token(Some("abc123def456abc1234")));
        assert!(!c.check_token(Some("")));
        assert!(!c.check_token(None));
    }

    #[test]
    fn a_valid_config_always_has_a_token() {
        // `Config::token()` is an `Option` and `http::authorize` allows everything
        // when it is `None`. Pin the invariant that anything which passed validation
        // has a token, so the open branch is unreachable rather than a default.
        let c = env(&[("MEM2_TOKEN", "abc123def456abc123")]);
        assert!(c.has_auth());
        assert_eq!(c.token(), Some("abc123def456abc123"));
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
}
