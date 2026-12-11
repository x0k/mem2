//! YouTube imports: Takeout watch-history exports (the only supported way
//! to get watch history — the Data API has no history endpoint) and
//! channel uploads via the Data API v3.
//!
//! Takeout history entries are metadata only (title, channel, time, URL).
//! When `fetch_transcripts` is on and `yt-dlp` is configured, the
//! collector additionally downloads the video's published subtitles on the
//! user's machine — the same "prefer published transcripts" rule as
//! podcasts. Without it, history still imports as searchable metadata,
//! which is what makes "what was that video about last month?" answerable.

use anyhow::{Context as _, Result};

use crate::client::CapturedDoc;
use crate::text::html_to_text;

#[derive(Debug, Clone)]
pub struct WatchEntry {
    pub video_id: String,
    pub title: String,
    pub url: String,
    pub channel: String,
    pub watched_at: String,
}

/// Extract the `v=` video id from a watch URL (or an `youtu.be/` short URL).
pub fn video_id_of(url: &str) -> Option<String> {
    if let Some(short) = url.split("youtu.be/").nth(1) {
        let id: String = short
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect();
        if !id.is_empty() {
            return Some(id);
        }
    }
    let query = url.split('?').nth(1)?;
    for pair in query.split('&') {
        if let Some(id) = pair.strip_prefix("v=") {
            let id = id.split('#').next().unwrap_or(id);
            if !id.is_empty() {
                return Some(id.to_string());
            }
        }
    }
    None
}

/// Parse a Takeout `watch-history.json`. Returns `None` when the document
/// is not a JSON array of history entries (sniffing for folder sources).
pub fn parse_watch_history_json(bytes: &[u8]) -> Option<Vec<WatchEntry>> {
    let value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let items = value.as_array()?;
    let mut out = Vec::new();
    for item in items {
        let url = item.get("titleUrl")?.as_str()?;
        let Some(video_id) = video_id_of(url) else {
            continue;
        };
        let raw_title = item
            .get("title")
            .and_then(|t| t.as_str())
            .unwrap_or("")
            .trim();
        let title = raw_title
            .strip_prefix("Watched ")
            .unwrap_or(raw_title)
            .trim()
            .to_string();
        let channel = item
            .get("subtitles")
            .and_then(|s| s.as_array())
            .and_then(|a| a.first())
            .and_then(|s| s.get("name"))
            .and_then(|n| n.as_str())
            .unwrap_or("")
            .to_string();
        out.push(WatchEntry {
            video_id,
            title: if title.is_empty() {
                url.to_string()
            } else {
                title
            },
            url: url.to_string(),
            channel,
            watched_at: item
                .get("time")
                .and_then(|t| t.as_str())
                .unwrap_or("")
                .to_string(),
        });
    }
    if out.is_empty() { None } else { Some(out) }
}

/// Parse a Takeout `watch-history.html`. Entries repeat as
/// `<a href="…watch?v=…">Title</a><br><a …>Channel</a><br>timestamp`;
/// anything else in the file is chrome around the same shape.
pub fn parse_watch_history_html(html: &str) -> Vec<WatchEntry> {
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(start) = rest.find("youtube.com/watch?v=") {
        let after_href = &rest[start..];
        let Some(gt) = after_href.find('>') else {
            break;
        };
        let title_text = &after_href[gt + 1..];
        let Some(end) = title_text.to_ascii_lowercase().find("</a>") else {
            break;
        };
        let title = html_to_text(&title_text[..end]);
        let url_start = rest[..start]
            .rfind("href=\"")
            .map(|i| i + 6)
            .unwrap_or(start);
        let url_end = rest[start..]
            .find('"')
            .map(|i| start + i)
            .unwrap_or(rest.len());
        let url = rest[url_start.min(url_end)..url_end].to_string();
        let tail = &title_text[end..];
        let next = tail.find("youtube.com/watch?v=").unwrap_or(tail.len());
        let (channel, watched_at) = parse_history_tail(&tail[..next]);
        if let Some(video_id) = video_id_of(&url) {
            out.push(WatchEntry {
                video_id,
                title: if title.is_empty() { url.clone() } else { title },
                url,
                channel,
                watched_at,
            });
        }
        rest = &tail[next..];
    }
    out
}

fn parse_history_tail(tail: &str) -> (String, String) {
    let text = html_to_text(tail);
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let channel = lines
        .first()
        .map(|l| l.trim().to_string())
        .unwrap_or_default();
    let watched_at = lines
        .iter()
        .rev()
        .find(|l| l.chars().filter(|c| c.is_ascii_digit()).count() >= 4)
        .map(|l| l.trim().to_string())
        .unwrap_or_default();
    (channel, watched_at)
}

/// Build the capture document for one history entry. `transcript` is the
/// locally fetched subtitle text when enabled, else `None`.
pub fn entry_doc(entry: &WatchEntry, transcript: Option<&str>) -> CapturedDoc {
    let mut body = String::new();
    if !entry.channel.is_empty() {
        body.push_str(&format!("Channel: {}\n", entry.channel));
    }
    if !entry.watched_at.is_empty() {
        body.push_str(&format!("Watched: {}\n", entry.watched_at));
    }
    body.push_str(&entry.url);
    if let Some(text) = transcript {
        body.push_str(&format!("\n\n--- Transcript ---\n{}", text.trim()));
    }
    CapturedDoc {
        title: Some(entry.title.clone()),
        url: Some(entry.url.clone()),
        source_type: "video",
        external_id: format!("youtube:{}", entry.video_id),
        body: body.trim().to_string(),
    }
}

/// One uploads-playlist item from the Data API, already flattened.
#[derive(Debug, Clone)]
pub struct UploadEntry {
    pub video_id: String,
    pub title: String,
    pub description: String,
    pub url: String,
    pub published_at: String,
    pub channel: String,
}

pub fn upload_doc(entry: &UploadEntry, transcript: Option<&str>) -> CapturedDoc {
    let mut body = String::new();
    if !entry.channel.is_empty() {
        body.push_str(&format!("Channel: {}\n\n", entry.channel));
    }
    body.push_str(entry.description.trim());
    if let Some(text) = transcript {
        if !body.is_empty() {
            body.push_str("\n\n");
        }
        body.push_str(&format!("--- Transcript ---\n{}", text.trim()));
    }
    if body.trim().is_empty() {
        body = entry.url.clone();
    }
    CapturedDoc {
        title: Some(entry.title.clone()),
        url: Some(entry.url.clone()),
        source_type: "video",
        external_id: format!("youtube:{}", entry.video_id),
        body: body.trim().to_string(),
    }
}

/// Resolve a channel's uploads playlist id from a `channels.list` response.
pub fn uploads_playlist_id(channels_json: &serde_json::Value) -> Result<String> {
    channels_json
        .get("items")
        .and_then(|i| i.as_array())
        .and_then(|a| a.first())
        .and_then(|i| i.get("contentDetails"))
        .and_then(|c| c.get("relatedPlaylists"))
        .and_then(|r| r.get("uploads"))
        .and_then(|u| u.as_str())
        .map(str::to_string)
        .context("YouTube channel response has no relatedPlaylists.uploads")
}

/// Flatten a `playlistItems.list` response into upload entries.
pub fn parse_playlist_items(value: &serde_json::Value, fallback_channel: &str) -> Vec<UploadEntry> {
    let mut out = Vec::new();
    let Some(items) = value.get("items").and_then(|i| i.as_array()) else {
        return out;
    };
    for item in items {
        let Some(snippet) = item.get("snippet") else {
            continue;
        };
        let video_id = snippet
            .get("resourceId")
            .and_then(|r| r.get("videoId"))
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        if video_id.is_empty() {
            continue;
        }
        out.push(UploadEntry {
            url: format!("https://www.youtube.com/watch?v={video_id}"),
            video_id,
            title: snippet
                .get("title")
                .and_then(|t| t.as_str())
                .unwrap_or("")
                .to_string(),
            description: snippet
                .get("description")
                .and_then(|d| d.as_str())
                .unwrap_or("")
                .to_string(),
            published_at: snippet
                .get("publishedAt")
                .and_then(|p| p.as_str())
                .unwrap_or("")
                .to_string(),
            channel: snippet
                .get("videoOwnerChannelTitle")
                .and_then(|c| c.as_str())
                .unwrap_or(fallback_channel)
                .to_string(),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takeout_json_entries_parse() {
        let json = br#"[{"header":"YouTube","title":"Watched Lo-fi beats","titleUrl":"https://www.youtube.com/watch?v=abc123_-X","time":"2024-05-01T12:00:00.000Z","subtitles":[{"name":"Chill Channel","url":"https://www.youtube.com/channel/UCx"}]},
        {"header":"YouTube","title":"Watched Ad","titleUrl":"https://www.youtube.com/watch?v=zzz999","time":"2024-05-01T12:01:00.000Z"}]"#;
        let entries = parse_watch_history_json(json).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].video_id, "abc123_-X");
        assert_eq!(entries[0].title, "Lo-fi beats");
        assert_eq!(entries[0].channel, "Chill Channel");
        assert_eq!(entries[0].watched_at, "2024-05-01T12:00:00.000Z");
        assert_eq!(
            video_id_of("https://youtu.be/abc123_-X?t=9").as_deref(),
            Some("abc123_-X")
        );
    }

    #[test]
    fn takeout_html_entries_parse() {
        let html = r#"<div class="mdl-cell mdl-cell--12-col"><p class="mdl-typography--body-1"><a href="https://www.youtube.com/watch?v=vid001">A Video</a><br><a href="https://www.youtube.com/channel/UCx">Some Channel</a><br>May 1, 2024, 12:00:00 PM</p></div>
        <div><p><a href="https://www.youtube.com/watch?v=vid002">Second</a><br>May 2, 2024, 1:00:00 PM</p></div>"#;
        let entries = parse_watch_history_html(html);
        assert_eq!(entries.len(), 2, "{entries:?}");
        assert_eq!(entries[0].title, "A Video");
        assert_eq!(entries[0].channel, "Some Channel");
        assert!(
            entries[0].watched_at.contains("2024"),
            "{}",
            entries[0].watched_at
        );
        assert_eq!(entries[1].video_id, "vid002");
    }

    #[test]
    fn playlist_items_flatten() {
        let v: serde_json::Value = serde_json::from_str(
            r#"{"items":[{"snippet":{"resourceId":{"videoId":"v1"},"title":"T1","description":"D1","publishedAt":"2024-01-01T00:00:00Z","videoOwnerChannelTitle":"Chan"}}]}"#,
        )
        .unwrap();
        assert_eq!(uploads_playlist_id(&serde_json::json!({"items":[{"contentDetails":{"relatedPlaylists":{"uploads":"UU123"}}}]})).unwrap(), "UU123");
        let items = parse_playlist_items(&v, "Fallback");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].url, "https://www.youtube.com/watch?v=v1");
        let doc = upload_doc(&items[0], Some("spoken words"));
        assert!(doc.body.contains("spoken words"), "{}", doc.body);
        assert_eq!(doc.external_id, "youtube:v1");
    }
}
