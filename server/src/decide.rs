//! The capture decision endpoint.
//!
//! Automatic capture is a policy question, not a search question. The extension
//! applies the user's site registries and a readability gate in the browser; pages
//! that survive both but are still ambiguous can be sent here. The model answers
//! one closed question (`capture`) through the same `/decisions` proxy used for
//! summaries and other model calls, so it cannot invent an action.
//!
//! Two properties matter more than the model itself:
//!
//! - **URL-only input.** The browser sends the page URL (without its query string),
//!   title, source type and a few readability numbers. The page text never leaves
//!   the browser just to ask whether it is worth keeping.
//! - **Fail open.** A missing key, a disabled endpoint, a timeout or a bad answer
//!   all return `degraded: true` and `unsure`; the extension then keeps the page,
//!   because the local policy already decided it was worth considering. A decision
//!   service that is down must not silently stop the collector.

use crate::config::{CaptureDecisions, Config};
use anyhow::{Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;
use utoipa::ToSchema;

/// Provider answers after parsing: question name → chosen label.
pub type Answers = HashMap<String, String>;

/// The decisions source, so tests can drive callers without a network. The boxed
/// future keeps the trait object usable behind `Arc`.
///
/// `model` is a per-call override; `None` uses the configured default. The
/// consolidation policy uses it so a single model node can name its own model
/// without another process-wide setting.
pub trait DecisionSource: Send + Sync + 'static {
    fn decide<'a>(
        &'a self,
        model: Option<&'a str>,
        state: Value,
        questions: Value,
    ) -> Pin<Box<dyn Future<Output = Result<Answers>> + Send + 'a>>;
}

#[derive(Debug, Deserialize)]
struct DecisionsResponse {
    #[serde(default)]
    answers: HashMap<String, Answer>,
}

#[derive(Debug, Deserialize)]
struct Answer {
    #[serde(default)]
    choice: Option<String>,
}

/// HTTP client for `{base}/decisions`.
#[derive(Clone)]
pub struct DecisionsClient {
    http: reqwest::Client,
    url: String,
    api_key: Option<String>,
    model: Option<String>,
}

impl DecisionsClient {
    /// Builds a client with an explicit request budget. Capture decisions use a
    /// short timeout because the collector is waiting.
    pub fn with_timeout(cfg: &Config, timeout: Duration) -> Result<Self> {
        let http = reqwest::Client::builder()
            .timeout(timeout)
            .connect_timeout(Duration::from_secs(10))
            .build()
            .map_err(|e| anyhow!("build decisions HTTP client: {e}"))?;
        Ok(Self {
            http,
            url: cfg.decisions_url(),
            api_key: cfg.openai_key().map(str::to_string),
            model: cfg.decisions_model.clone(),
        })
    }

    async fn decide_raw(
        &self,
        model: Option<&str>,
        state: Value,
        questions: Value,
    ) -> Result<Answers> {
        let key = self
            .api_key
            .as_deref()
            .ok_or_else(|| anyhow!("no OPENAI_API_KEY is configured"))?;

        let mut body = json!({
            "state": state,
            "questions": questions,
        });
        let model = model.or(self.model.as_deref());
        if let Some(model) = model {
            body["model"] = Value::String(model.to_string());
        }

        let response = self
            .http
            .post(&self.url)
            .bearer_auth(key)
            .json(&body)
            .send()
            .await
            .map_err(|e| anyhow!("call decisions endpoint: {e}"))?;
        let status = response.status();
        if !status.is_success() {
            // The body can echo the state (and therefore the document); keep it out
            // of the error and out of the log.
            bail!("decisions endpoint returned {status}");
        }

        let parsed: DecisionsResponse = response
            .json()
            .await
            .map_err(|e| anyhow!("parse decisions response: {e}"))?;
        Ok(parsed
            .answers
            .into_iter()
            .filter_map(|(name, answer)| answer.choice.map(|choice| (name, choice)))
            .collect())
    }
}

impl DecisionSource for DecisionsClient {
    fn decide<'a>(
        &'a self,
        model: Option<&'a str>,
        state: Value,
        questions: Value,
    ) -> Pin<Box<dyn Future<Output = Result<Answers>> + Send + 'a>> {
        Box::pin(self.decide_raw(model, state, questions))
    }
}

/// Answers accepted for the `capture` question.
pub const DECISIONS: [&str; 3] = ["keep", "skip", "unsure"];

/// Longest custom prompt accepted from the extension.
pub const MAX_PROMPT_CHARS: usize = 2_000;

/// Base instructions. The label set stays fixed, so a custom prompt can only
/// add guidance, never invent an answer.
const INSTRUCTIONS: &str = "Should this page be saved to a personal memory archive? You only have its URL, title, source type and readability numbers; there is no page text. Keep pages whose URL and title clearly name durable, reference-like content. Skip obvious feeds, search results, login, checkout and application routes. Answer unsure when the URL alone cannot tell.";

/// What the extension sends. `url` is required because it is the decision input;
/// the rest is context that may be missing on a poorly marked-up page.
#[derive(ToSchema, Debug, Deserialize)]
pub struct DecideRequest {
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub source_type: Option<String>,
    /// True when a site-specific adapter (for example YouTube) produced the text.
    #[serde(default)]
    pub trusted: bool,
    #[serde(default)]
    pub quality: Option<DecideQuality>,
    /// Extra guidance from the pipeline's Decision model node.
    #[serde(default)]
    pub prompt: Option<String>,
}

/// The readability numbers computed in the page. They are context for the model,
/// not a second decision: the extension has already used them as a gate.
#[derive(ToSchema, Debug, Clone, Deserialize, Serialize)]
pub struct DecideQuality {
    #[serde(default)]
    pub root: Option<String>,
    #[serde(default)]
    pub chars: Option<u64>,
    #[serde(default)]
    pub link_density: Option<f64>,
    #[serde(default)]
    pub paragraphs: Option<u64>,
}

/// One closed capture label.
#[derive(ToSchema, Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Keep,
    Skip,
    Unsure,
}

impl Decision {
    fn parse(label: &str) -> Self {
        match label {
            "keep" => Decision::Keep,
            "skip" => Decision::Skip,
            _ => Decision::Unsure,
        }
    }
}

/// The answer returned to the extension. The model answers one closed question;
/// `degraded` means no usable answer was available and the local policy wins.
#[derive(ToSchema, Debug, Clone, Serialize, PartialEq, Eq)]
pub struct DecideResponse {
    pub decision: Decision,
    pub degraded: bool,
}

impl DecideRequest {
    /// Cheap validation before any model call. The body limit already bounds the
    /// request, so this only rejects a request that cannot be classified at all.
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.url.as_deref().unwrap_or("").trim().is_empty() {
            return Err("url is empty");
        }
        if self
            .url
            .as_deref()
            .is_some_and(|url| url.chars().count() > 2_048)
        {
            return Err("url is too long");
        }
        if decision_url(self.url.as_deref().unwrap_or("")).is_empty() {
            return Err("url must be an http(s) URL");
        }
        if self
            .title
            .as_deref()
            .is_some_and(|title| title.chars().count() > 500)
        {
            return Err("title is too long");
        }
        if let Some(quality) = &self.quality {
            if quality.link_density.is_some_and(|d| !d.is_finite()) {
                return Err("link_density must be a finite number");
            }
        }
        if self
            .prompt
            .as_deref()
            .is_some_and(|prompt| prompt.trim().chars().count() > MAX_PROMPT_CHARS)
        {
            return Err("prompt is too long");
        }
        Ok(())
    }
}

impl DecideResponse {
    fn degraded() -> Self {
        Self {
            decision: Decision::Unsure,
            degraded: true,
        }
    }
}

/// The one closed question. The instructions describe the decision the archive
/// wants; the criteria are the only labels the model may answer with. A custom
/// prompt is appended to the base instructions and cannot change the labels.
pub fn questions(prompt: Option<&str>) -> Value {
    let instructions = match prompt.map(str::trim).filter(|value| !value.is_empty()) {
        Some(extra) => format!("{INSTRUCTIONS} The archive owner adds: {extra}"),
        None => INSTRUCTIONS.to_string(),
    };
    json!({
        "capture": {
            "type": "choice",
            "instructions": instructions,
            "criteria": {
                "keep": "an article, documentation page, video or other durable content identified by the URL and title",
                "skip": "a feed, app shell, search results, login or checkout route, or another page with no durable content",
                "unsure": "the URL and title are too ambiguous to decide",
            },
        },
    })
}

/// The URL the model may see. Query strings often carry search terms, tokens or
/// article ids; the path is enough for a capture judgement. The client already
/// does this, but enforcing it here means another client cannot accidentally
/// send more than the route promises.
fn decision_url(raw: &str) -> String {
    let Ok(mut url) = url::Url::parse(raw) else {
        return String::new();
    };
    if url.scheme() != "http" && url.scheme() != "https" {
        return String::new();
    }
    url.set_fragment(None);
    url.set_query(None);
    url.to_string()
}

/// The state sent with the question. It contains metadata only: no page text, no
/// query string, no credentials.
pub fn state(req: &DecideRequest) -> Value {
    let mut state = json!({
        "url": decision_url(req.url.as_deref().unwrap_or("")),
        "title": req.title.as_deref().unwrap_or(""),
        "source_type": normalized_source_type(req),
    });
    if let Some(quality) = &req.quality {
        state["quality"] = json!(quality);
    }
    state
}

/// A page the local gates already classify confidently. In `ambiguous` mode these
/// skip the model entirely; in `all` mode even they are reviewed.
fn is_confident(req: &DecideRequest) -> bool {
    if req.trusted {
        return true;
    }
    let Some(quality) = &req.quality else {
        return false;
    };
    let root = quality.root.as_deref().unwrap_or("");
    let chars = quality.chars.unwrap_or(0);
    let density = quality.link_density.unwrap_or(0.0).clamp(0.0, 1.0);
    let paragraphs = quality.paragraphs.unwrap_or(0);
    (root == "article" && chars >= 800 && density <= 0.35)
        || (root == "main" && chars >= 1_500 && density <= 0.25 && paragraphs >= 4)
        || (chars >= 2_500 && density <= 0.20)
}

fn normalized_source_type(req: &DecideRequest) -> &str {
    req.source_type
        .as_deref()
        .map(str::trim)
        .map(str::to_ascii_lowercase)
        .filter(|value| crate::capture::SOURCE_TYPES.contains(&value.as_str()))
        .map(|value| {
            // `SOURCE_TYPES` is a fixed list; the leaked string is one of its
            // entries, not caller-controlled memory.
            crate::capture::SOURCE_TYPES
                .iter()
                .copied()
                .find(|allowed| *allowed == value)
                .unwrap_or("web")
        })
        .unwrap_or("web")
}

fn pick(
    answers: &Answers,
    name: &str,
    allowed: &[&'static str],
    fallback: &'static str,
) -> &'static str {
    answers
        .get(name)
        .and_then(|value| allowed.iter().copied().find(|label| *label == value))
        .unwrap_or(fallback)
}

fn from_answers(answers: &Answers) -> DecideResponse {
    DecideResponse {
        decision: Decision::parse(pick(answers, "capture", &DECISIONS, "unsure")),
        degraded: false,
    }
}

/// Classify one candidate. The caller has already authenticated the request and
/// validated its shape.
pub async fn evaluate(
    source: Option<&dyn DecisionSource>,
    cfg: &Config,
    req: &DecideRequest,
) -> DecideResponse {
    if cfg.capture_decisions == CaptureDecisions::Off {
        return DecideResponse::degraded();
    }
    if !cfg.embeddings_available() {
        return DecideResponse::degraded();
    }
    if cfg.capture_decisions == CaptureDecisions::Ambiguous && is_confident(req) {
        return DecideResponse {
            decision: Decision::Keep,
            degraded: false,
        };
    }
    let Some(source) = source else {
        return DecideResponse::degraded();
    };
    match source
        .decide(None, state(req), questions(req.prompt.as_deref()))
        .await
    {
        Ok(answers) => from_answers(&answers),
        Err(error) => {
            // The upstream error can contain the request URL, but never page text
            // or the API key. Keep it in the log and out of the response.
            tracing::warn!(error = %error, "capture decision failed");
            DecideResponse::degraded()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::{Arc, Mutex};

    fn cfg(extra: &[(&str, &str)]) -> Config {
        let mut vars: Vec<(&str, &str)> = vec![
            ("MEM2_TOKEN", "test-token-0123456789"),
            ("EMBED_MODEL", "test-model"),
            ("EMBED_DIM", "4"),
            ("OPENAI_API_KEY", "test-key"),
        ];
        vars.extend_from_slice(extra);
        Config::from_lookup(|key| {
            vars.iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| v.to_string())
        })
        .unwrap()
    }

    fn request() -> DecideRequest {
        DecideRequest {
            url: Some("https://example.org/post".into()),
            title: Some("A post".into()),
            source_type: Some("web".into()),
            trusted: false,
            quality: Some(DecideQuality {
                root: Some("body".into()),
                chars: Some(900),
                link_density: Some(0.6),
                paragraphs: Some(1),
            }),
            prompt: None,
        }
    }

    #[derive(Clone)]
    struct Fake {
        answers: Arc<Mutex<Vec<anyhow::Result<Answers>>>>,
        seen: Arc<Mutex<Vec<Value>>>,
    }

    impl Fake {
        fn new(answers: Vec<anyhow::Result<Answers>>) -> Self {
            Self {
                answers: Arc::new(Mutex::new(answers)),
                seen: Arc::new(Mutex::new(Vec::new())),
            }
        }
    }

    impl DecisionSource for Fake {
        fn decide<'a>(
            &'a self,
            _model: Option<&'a str>,
            state: Value,
            _questions: Value,
        ) -> Pin<Box<dyn Future<Output = Result<Answers>> + Send + 'a>> {
            Box::pin(async move {
                self.seen.lock().unwrap().push(state);
                let mut queue = self.answers.lock().unwrap();
                queue.remove(0)
            })
        }
    }

    fn answers(pairs: &[(&str, &str)]) -> Answers {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect::<HashMap<_, _>>()
    }

    #[tokio::test]
    async fn disabled_and_missing_key_degrade_without_calling_the_model() {
        let fake = Fake::new(vec![]);
        let off = cfg(&[("MEM2_CAPTURE_DECISIONS", "off")]);
        let out = evaluate(Some(&fake), &off, &request()).await;
        assert_eq!(out.decision, Decision::Unsure);
        assert!(out.degraded);

        let no_key = Config::from_lookup(|key| {
            [
                ("MEM2_TOKEN", "test-token-0123456789"),
                ("EMBED_MODEL", "test-model"),
                ("EMBED_DIM", "4"),
            ]
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v.to_string())
        })
        .unwrap();
        let out = evaluate(Some(&fake), &no_key, &request()).await;
        assert_eq!(out.decision, Decision::Unsure);
        assert!(out.degraded);
    }

    #[tokio::test]
    async fn ambiguous_mode_keeps_confident_pages_without_a_model_call() {
        let fake = Fake::new(vec![]);
        let mut req = request();
        req.quality = Some(DecideQuality {
            root: Some("article".into()),
            chars: Some(4_000),
            link_density: Some(0.1),
            paragraphs: Some(20),
        });
        let out = evaluate(Some(&fake), &cfg(&[]), &req).await;
        assert_eq!(out.decision, Decision::Keep);
        assert!(!out.degraded);
        assert!(fake.seen.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn all_mode_reviews_even_confident_pages() {
        let fake = Fake::new(vec![Ok(answers(&[("capture", "skip")]))]);
        let mut req = request();
        req.trusted = true;
        let out = evaluate(
            Some(&fake),
            &cfg(&[("MEM2_CAPTURE_DECISIONS", "all")]),
            &req,
        )
        .await;
        assert_eq!(out.decision, Decision::Skip);
        assert!(!out.degraded);
        assert_eq!(fake.seen.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn unknown_labels_and_upstream_errors_fail_open() {
        let fake = Fake::new(vec![Ok(answers(&[("capture", "maybe")]))]);
        let out = evaluate(Some(&fake), &cfg(&[]), &request()).await;
        assert_eq!(out.decision, Decision::Unsure);
        assert!(!out.degraded);

        let broken = Fake::new(vec![Err(anyhow::anyhow!("upstream is down"))]);
        let out = evaluate(Some(&broken), &cfg(&[]), &request()).await;
        assert_eq!(out.decision, Decision::Unsure);
        assert!(out.degraded);
    }

    #[test]
    fn the_state_contains_metadata_but_no_page_text() {
        let req = request();
        let state = state(&req);
        assert_eq!(state["url"], "https://example.org/post");
        assert_eq!(state["title"], "A post");
        assert_eq!(state["source_type"], "web");
        assert!(state.get("excerpt").is_none());
        assert!(state.get("body").is_none());
    }

    #[test]
    fn a_custom_prompt_extends_the_instructions_without_changing_labels() {
        let questions = questions(Some("  prefer documentation pages  "));
        let capture = &questions["capture"];
        let instructions = capture["instructions"].as_str().unwrap();
        assert!(instructions.contains("prefer documentation pages"));
        assert!(!instructions.contains("  prefer documentation pages"));
        for label in DECISIONS {
            assert!(capture["criteria"].get(label).is_some(), "missing {label}");
        }
    }

    #[test]
    fn blank_prompts_are_ignored_and_long_ones_are_rejected() {
        assert_eq!(questions(Some("   ")), questions(None));

        let mut req = request();
        req.prompt = Some("x".repeat(MAX_PROMPT_CHARS + 1));
        assert_eq!(req.validate(), Err("prompt is too long"));
        req.prompt = Some("x".repeat(MAX_PROMPT_CHARS));
        assert!(req.validate().is_ok());
    }

    #[test]
    fn decision_urls_drop_queries_and_fragments() {
        assert_eq!(
            decision_url("https://example.org/post?token=secret#section"),
            "https://example.org/post"
        );
        assert_eq!(
            decision_url("https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=42"),
            "https://www.youtube.com/watch"
        );
        assert_eq!(decision_url("file:///etc/passwd"), "");
    }

    #[test]
    fn source_types_outside_the_closed_set_become_web() {
        let mut req = request();
        req.source_type = Some("email".into());
        assert_eq!(normalized_source_type(&req), "web");
        req.source_type = Some("VIDEO".into());
        assert_eq!(normalized_source_type(&req), "video");
    }

    #[test]
    fn empty_urls_are_rejected() {
        let mut req = request();
        req.url = Some("   ".into());
        assert_eq!(req.validate(), Err("url is empty"));
        req.url = Some("https://example.org/post".into());
        assert!(req.validate().is_ok());
    }
}
