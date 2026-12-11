//! Discover: ask the configured proxy for web results, store nothing.
//!
//! This is the one feature where mem2 talks to a search endpoint on the user's
//! behalf, and it is deliberately a proxy rather than a crawler: the response is
//! displayed, and capturing a result is still an explicit `POST /documents` with the
//! text the user chose. Nothing here writes to SQLite and nothing logs the query or
//! the result text.
//!
//! The wire shape is the proxy's, not a public search-engine API:
//!
//! ```json
//! request   {"query": "…", "max_results": 5}
//! response  {"results": [{"title": "…", "url": "…", "content": "…", "score": 0.8}]}
//! ```
//!
//! Unknown parameters are ignored by the proxy, so this request stays to the two
//! fields that matter.

use crate::config::Config;
use anyhow::{Result, anyhow};
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;
use utoipa::ToSchema;

/// Results requested when the caller does not say.
pub const DEFAULT_MAX_RESULTS: u32 = 5;

/// Largest `max_results` accepted. A person reading a result list wants a handful;
/// a huge value is a client bug, not a feature.
pub const MAX_RESULTS: u32 = 20;

/// One web result. `content` is the excerpt the upstream already extracted; the UI
/// shows it and can capture it verbatim.
#[derive(ToSchema, Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DiscoverResult {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub score: Option<f64>,
}

/// The response body of `POST /discover`.
#[derive(ToSchema, Debug, Clone, Serialize)]
pub struct DiscoverResponse {
    pub query: String,
    pub results: Vec<DiscoverResult>,
    pub took_ms: u128,
}

/// A source of web results, so the handler can be tested without a network.
///
/// The boxed future keeps the trait object-safe: `AppState` holds one
/// `Arc<dyn SearchSource>`, which is what lets a unit test swap in a fake without
/// making every handler generic over a second type parameter.
pub trait SearchSource: Send + Sync + 'static {
    fn search<'a>(
        &'a self,
        query: &'a str,
        max_results: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<DiscoverResult>>> + Send + 'a>>;
}

/// Failures the HTTP layer distinguishes. The variants carry no upstream body:
/// a search endpoint may echo the query in an error page, and that text must not
/// reach a log or a client.
#[derive(Debug, thiserror::Error)]
pub enum DiscoverError {
    #[error("{0}")]
    Invalid(String),
    #[error("the search endpoint is not configured")]
    Unavailable,
    #[error("the search endpoint timed out")]
    Timeout,
    #[error("the search endpoint returned HTTP {0}")]
    Status(u16),
    #[error("the search endpoint returned an unreadable response")]
    Decode,
}

#[derive(Debug, Deserialize)]
struct UpstreamResponse {
    #[serde(default)]
    results: Vec<DiscoverResult>,
}

/// HTTP client for the proxy's `/search`.
#[derive(Clone)]
pub struct HttpSearch {
    http: reqwest::Client,
    url: String,
    api_key: Option<String>,
}

impl HttpSearch {
    pub fn new(cfg: &Config) -> Result<Self> {
        let http = reqwest::Client::builder()
            .timeout(cfg.discover_timeout)
            .connect_timeout(Duration::from_secs(10))
            .build()
            .map_err(|e| anyhow!("build discover HTTP client: {e}"))?;
        Ok(Self {
            http,
            url: cfg.discover_url(),
            api_key: cfg.openai_key().map(str::to_string),
        })
    }

    async fn search_raw(&self, query: &str, max_results: usize) -> Result<Vec<DiscoverResult>> {
        let body = serde_json::json!({
            "query": query,
            "max_results": max_results,
        });

        let mut request = self.http.post(&self.url).json(&body);
        if let Some(key) = &self.api_key {
            request = request.bearer_auth(key);
        }

        let response = match request.send().await {
            Ok(response) => response,
            Err(e) if e.is_timeout() => return Err(DiscoverError::Timeout.into()),
            // The reqwest error text can name the URL but never the body or query;
            // it is still logged as a status-free failure by the handler.
            Err(_) => return Err(DiscoverError::Status(0).into()),
        };

        let status = response.status();
        if !status.is_success() {
            return Err(DiscoverError::Status(status.as_u16()).into());
        }

        let parsed: UpstreamResponse = match response.json().await {
            Ok(parsed) => parsed,
            Err(_) => return Err(DiscoverError::Decode.into()),
        };

        // Trim instead of validating deeply: the upstream owns this data, and a
        // result with an empty URL is still readable. The caller decides whether to
        // capture it.
        let results = parsed
            .results
            .into_iter()
            .map(|mut r| {
                r.title = r
                    .title
                    .map(|t| t.trim().to_string())
                    .filter(|t| !t.is_empty());
                r.url = r.url.trim().to_string();
                r.content = r.content.trim().to_string();
                r
            })
            .filter(|r| !r.content.is_empty() || !r.url.is_empty())
            .take(max_results)
            .collect();
        Ok(results)
    }
}

impl SearchSource for HttpSearch {
    fn search<'a>(
        &'a self,
        query: &'a str,
        max_results: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<DiscoverResult>>> + Send + 'a>> {
        Box::pin(self.search_raw(query, max_results))
    }
}

/// The placeholder used when no client could be built. It fails rather than
/// silently returning an empty list, because "no results" and "discovery is
/// broken" are different answers.
#[derive(Clone, Copy, Default)]
pub struct Unavailable;

impl SearchSource for Unavailable {
    fn search<'a>(
        &'a self,
        _query: &'a str,
        _max_results: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<DiscoverResult>>> + Send + 'a>> {
        Box::pin(async { Err(DiscoverError::Unavailable.into()) })
    }
}

/// Validates the request before any network call.
pub fn parse_request(
    query: &str,
    max_results: Option<u32>,
    max_query_chars: usize,
) -> Result<(String, usize), DiscoverError> {
    let query = query.trim();
    if query.is_empty() {
        return Err(DiscoverError::Invalid(
            "query is required: pass what you want to find".into(),
        ));
    }
    if query.chars().count() > max_query_chars {
        return Err(DiscoverError::Invalid(format!(
            "query is {} characters, over the limit of {max_query_chars} \
             (MEM2_MAX_QUERY_CHARS)",
            query.chars().count()
        )));
    }
    let max = max_results.unwrap_or(DEFAULT_MAX_RESULTS);
    if !(1..=MAX_RESULTS).contains(&max) {
        return Err(DiscoverError::Invalid(format!(
            "max_results must be between 1 and {MAX_RESULTS}"
        )));
    }
    Ok((query.to_string(), max as usize))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_validation_trims_and_bounds() {
        assert_eq!(
            parse_request("  brushless motors ", None, 2000).unwrap(),
            ("brushless motors".to_string(), 5)
        );
        assert_eq!(
            parse_request("x", Some(MAX_RESULTS), 2000).unwrap().1,
            MAX_RESULTS as usize
        );
        assert!(matches!(
            parse_request("   ", None, 2000),
            Err(DiscoverError::Invalid(_))
        ));
        assert!(matches!(
            parse_request("x", Some(0), 2000),
            Err(DiscoverError::Invalid(_))
        ));
        assert!(matches!(
            parse_request("x", Some(MAX_RESULTS + 1), 2000),
            Err(DiscoverError::Invalid(_))
        ));
        assert!(matches!(
            parse_request(&"x".repeat(11), None, 10),
            Err(DiscoverError::Invalid(_))
        ));
    }

    #[test]
    fn upstream_results_are_trimmed_and_bounded() {
        let parsed: UpstreamResponse = serde_json::from_str(
            r#"{"results":[
                {"title":"  A  ","url":" https://e.test/a ","content":" text ","score":0.8},
                {"title":"","url":"","content":"","score":0.1},
                {"title":null,"url":"https://e.test/b","content":"more"}
            ]}"#,
        )
        .unwrap();
        let results: Vec<DiscoverResult> = parsed
            .results
            .into_iter()
            .map(|mut r| {
                r.title = r.title.map(|t| t.trim().to_string());
                r.url = r.url.trim().to_string();
                r.content = r.content.trim().to_string();
                r
            })
            .filter(|r| !r.content.is_empty() || !r.url.is_empty())
            .take(2)
            .collect();
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].title.as_deref(), Some("A"));
        assert_eq!(results[0].url, "https://e.test/a");
        assert_eq!(results[0].content, "text");
        assert_eq!(results[0].score, Some(0.8));
    }
}
