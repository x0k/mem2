//! Posting captures to the mem2 server.
//!
//! The collector is a client like the browser extension: it sends extracted
//! text to the server with a stable `external_id` (path-based for
//! files, GUID/Message-ID for feeds and mail), so re-imports update in place
//! and retries are duplicates, never second copies. The server stays
//! network-quiet; only this user-hosted process fetches feeds, mail and
//! files.

use anyhow::{Context as _, Result, bail};
use serde::Serialize;
use sha2::{Digest as _, Sha256};

/// Largest body one capture may carry. The server's ceiling is configurable
/// (`MEM2_MAX_BODY_BYTES`, default 1 MiB) and larger bodies are a 413, so the
/// collector splits long extractions into part-documents under one
/// `external_id` rather than failing on a whole book.
pub const MAX_PART_BYTES: usize = 700_000;

/// One extracted document, ready to capture.
#[derive(Debug, Clone)]
pub struct CapturedDoc {
    pub title: Option<String>,
    /// Provenance URL (feed item link, bookmark URL). Never fetched by the
    /// server; the collector sends it only as stored metadata.
    pub url: Option<String>,
    /// One of the server's closed set: `note`, `web`, `video`, `document`,
    /// `other`.
    pub source_type: &'static str,
    pub external_id: String,
    pub body: String,
}

#[derive(Serialize)]
struct CaptureBody<'a> {
    body: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: &'a Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    url: &'a Option<String>,
    source_type: &'a str,
    external_id: &'a str,
}

/// Outcome counters for one source poll, for the log line.
#[derive(Debug, Default, Clone, Copy, serde::Serialize)]
pub struct Stats {
    pub created: usize,
    pub updated: usize,
    pub duplicate: usize,
    pub skipped: usize,
    pub failed: usize,
}

impl Stats {
    pub fn add(&mut self, other: Stats) {
        self.created += other.created;
        self.updated += other.updated;
        self.duplicate += other.duplicate;
        self.skipped += other.skipped;
        self.failed += other.failed;
    }
}

pub enum Client {
    Http {
        http: reqwest::Client,
        base: String,
        token: String,
    },
    /// `--dry-run`: print what would be sent, post nothing.
    DryRun,
}

impl Client {
    pub fn new(base: &str, token: &str) -> Result<Client> {
        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(60))
            .user_agent("mem2-collect")
            .build()
            .context("build HTTP client")?;
        Ok(Client::Http {
            http,
            base: base.trim_end_matches('/').to_string(),
            token: token.to_string(),
        })
    }

    /// Capture one document, splitting oversized bodies into part documents
    /// (`<external_id>#p1`, `#p2`, …) each under the server ceiling.
    pub async fn capture(&self, doc: &CapturedDoc) -> Result<Stats> {
        let parts = split_body(&doc.body, MAX_PART_BYTES);
        let multi = parts.len() > 1;
        let mut stats = Stats::default();
        for (i, part) in parts.iter().enumerate() {
            let part_doc = CapturedDoc {
                title: doc.title.clone(),
                url: doc.url.clone(),
                source_type: doc.source_type,
                external_id: if multi {
                    format!("{}#p{}", doc.external_id, i + 1)
                } else {
                    doc.external_id.clone()
                },
                body: part.to_string(),
            };
            let one = self.capture_one(&part_doc).await?;
            stats.add(one);
        }
        Ok(stats)
    }

    async fn capture_one(&self, doc: &CapturedDoc) -> Result<Stats> {
        match self {
            Client::DryRun => {
                tracing::info!(
                    external_id = %doc.external_id,
                    source_type = doc.source_type,
                    title = ?doc.title,
                    chars = doc.body.chars().count(),
                    "dry-run: would capture"
                );
                Ok(Stats {
                    created: 1,
                    ..Default::default()
                })
            }
            Client::Http { http, base, token } => {
                let payload = CaptureBody {
                    body: &doc.body,
                    title: &doc.title,
                    url: &doc.url,
                    source_type: doc.source_type,
                    external_id: &doc.external_id,
                };
                // A stable idempotency key derived from identity + content:
                // if the collector dies between the server committing and
                // the state file being written, the retry of the *same*
                // extraction replays instead of double-capturing, while an
                // edited file (same external_id, new body) is a new capture
                // that updates in place. Keying on identity alone would
                // replay the original response for every later edit.
                let mut hasher = Sha256::new();
                hasher.update(doc.external_id.as_bytes());
                hasher.update(b"\n");
                hasher.update(doc.body.as_bytes());
                let idem = format!("mc-{}", hex::encode(hasher.finalize()));
                let url = format!("{base}/api/v1/documents");
                let mut attempt = 0u32;
                loop {
                    attempt += 1;
                    let resp = http
                        .post(&url)
                        .bearer_auth(token)
                        .header("idempotency-key", &idem)
                        .json(&payload)
                        .send()
                        .await;
                    match resp {
                        Ok(resp) if resp.status().is_success() => {
                            let text = resp.text().await.unwrap_or_default();
                            let status = serde_json::from_str::<serde_json::Value>(&text)
                                .ok()
                                .and_then(|v| {
                                    v.get("status").and_then(|s| s.as_str()).map(str::to_string)
                                })
                                .unwrap_or_else(|| "created".into());
                            let mut stats = Stats::default();
                            match status.as_str() {
                                "updated" => stats.updated = 1,
                                "duplicate" => stats.duplicate = 1,
                                _ => stats.created = 1,
                            }
                            tracing::debug!(
                                external_id = %doc.external_id,
                                status = %status,
                                "captured"
                            );
                            return Ok(stats);
                        }
                        Ok(resp) => {
                            let code = resp.status();
                            let text = resp.text().await.unwrap_or_default();
                            if code.is_client_error() && code.as_u16() != 429 {
                                bail!(
                                    "capture {} rejected (HTTP {code}): {}",
                                    doc.external_id,
                                    truncate(&text, 300)
                                );
                            }
                            if attempt >= 3 {
                                bail!(
                                    "capture {} failed after {attempt} attempts (HTTP {code}): {}",
                                    doc.external_id,
                                    truncate(&text, 300)
                                );
                            }
                        }
                        Err(e) => {
                            if attempt >= 3 {
                                return Err(e).context(format!(
                                    "capture {} unreachable after {attempt} attempts",
                                    doc.external_id
                                ));
                            }
                        }
                    }
                    tokio::time::sleep(std::time::Duration::from_secs(1 << attempt)).await;
                }
            }
        }
    }
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(max).collect::<String>())
    }
}

/// Split `body` into pieces of at most `max_bytes`, preferring paragraph
/// (then line, then char) boundaries so parts stay readable standalone.
pub fn split_body(body: &str, max_bytes: usize) -> Vec<&str> {
    if body.len() <= max_bytes {
        return vec![body];
    }
    let mut parts = Vec::new();
    let mut rest = body;
    while rest.len() > max_bytes {
        let limit = floor_char_boundary(rest, max_bytes);
        let cut = rest[..limit]
            .rfind("\n\n")
            .filter(|&i| i > max_bytes / 4)
            .map(|i| i + 2)
            .or_else(|| rest[..limit].rfind('\n').map(|i| i + 1))
            .unwrap_or(limit);
        let (head, tail) = rest.split_at(cut.max(1));
        parts.push(head);
        rest = tail;
    }
    if !rest.is_empty() {
        parts.push(rest);
    }
    parts
}

fn floor_char_boundary(s: &str, max: usize) -> usize {
    let mut end = max.min(s.len());
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    end
}

/// Probe the mem2 server for `--check`: unauthenticated `/health`, then an
/// authenticated document-list probe to verify the token.
pub async fn check_server(base: &str, token: &str) -> Result<String> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .user_agent("mem2-collect")
        .build()
        .context("build check HTTP client")?;
    let base = base.trim_end_matches('/');
    let health = client
        .get(format!("{base}/health"))
        .send()
        .await
        .with_context(|| format!("GET {base}/health"))?;
    if !health.status().is_success() {
        bail!("GET {base}/health returned HTTP {}", health.status());
    }
    let auth = client
        .get(format!("{base}/api/v1/documents?limit=1"))
        .bearer_auth(token)
        .send()
        .await
        .context("GET /api/v1/documents (auth probe)")?;
    if auth.status() == reqwest::StatusCode::UNAUTHORIZED
        || auth.status() == reqwest::StatusCode::FORBIDDEN
    {
        bail!(
            "mem2 server rejected the token (HTTP {}); check tools.server token / MEM2_API_KEY",
            auth.status()
        );
    }
    if !auth.status().is_success() {
        bail!("GET /api/v1/documents returned HTTP {}", auth.status());
    }
    Ok(format!(
        "health {}, auth {}",
        health.status(),
        auth.status()
    ))
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    hex::encode(h.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_long_bodies_on_paragraphs() {
        let para = "word ".repeat(100); // 500 bytes
        let body = [para.as_str(); 10].join("\n\n");
        let parts = split_body(&body, 1200);
        assert!(parts.len() >= 3, "{}", parts.len());
        assert!(parts.iter().all(|p| p.len() <= 1200));
        assert_eq!(parts.concat(), body, "no text lost or reordered");
    }

    #[test]
    fn short_body_is_one_part() {
        assert_eq!(split_body("hello", 700_000), vec!["hello"]);
    }

    async fn mock_mem2() -> String {
        use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            for _ in 0..2 {
                let Ok((stream, _)) = listener.accept().await else {
                    return;
                };
                let mut reader = BufReader::new(stream);
                let mut first = String::new();
                let _ = reader.read_line(&mut first).await;
                let mut headers = String::new();
                loop {
                    let mut line = String::new();
                    let n = reader.read_line(&mut line).await.unwrap_or(0);
                    if n == 0 || line == "\r\n" {
                        break;
                    }
                    headers.push_str(&line);
                }
                let (status, payload) = if first.contains("/health") {
                    ("200 OK", "{}")
                } else if headers.to_ascii_lowercase().contains("bearer good-token") {
                    ("200 OK", "[]")
                } else {
                    ("401 Unauthorized", "{}")
                };
                let response = format!(
                    "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                    payload.len(),
                    payload
                );
                let _ = reader.get_mut().write_all(response.as_bytes()).await;
                let _ = reader.get_mut().flush().await;
            }
        });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn check_server_accepts_good_token() {
        let base = mock_mem2().await;
        let msg = check_server(&base, "good-token").await.unwrap();
        assert!(msg.contains("200"), "{msg}");
    }

    #[tokio::test]
    async fn check_server_rejects_bad_token() {
        let base = mock_mem2().await;
        let err = check_server(&base, "wrong-token").await.unwrap_err();
        assert!(format!("{err:#}").contains("rejected the token"), "{err:#}");
    }

    #[test]
    fn splits_mid_word_only_at_char_boundaries() {
        let body = "é".repeat(10); // 20 bytes, 2 per char
        let parts = split_body(&body, 7);
        assert!(parts.iter().all(|p| p.len() <= 7));
        assert_eq!(parts.concat(), body);
    }
}
