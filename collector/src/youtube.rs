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

/// Parse a Takeout `watch-history.json`: a bare array of history
/// entries, or the same array wrapped in `{"items": [...]}`. Individual
/// malformed items (missing/non-string `titleUrl`, no extractable video
/// id) are skipped, never fatal. Deleted/private videos are skipped
/// too: nothing can be captured or returned to, and importing them
/// would store dead links with no content. Repeated watches of one
/// video collapse to the first
/// (newest) entry — downstream identity is `youtube:{video_id}` anyway.
/// Returns `None` when the document has no usable entries at all
/// (sniffing for folder sources).
pub fn parse_watch_history_json(bytes: &[u8]) -> Option<Vec<WatchEntry>> {
    let value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let items = value
        .as_array()
        .or_else(|| value.get("items").and_then(|v| v.as_array()))?;
    let mut out = Vec::new();
    let mut seen_ids = std::collections::HashSet::new();
    for item in items {
        let Some(url) = item.get("titleUrl").and_then(|v| v.as_str()) else {
            continue;
        };
        let Some(video_id) = video_id_of(url) else {
            continue;
        };
        if !seen_ids.insert(video_id.clone()) {
            continue;
        }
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
        if is_unavailable_title(&title) {
            continue;
        }
        let channel = item
            .get("subtitles")
            .and_then(|s| s.as_array())
            .and_then(|a| a.first())
            .and_then(|s| s.get("name"))
            .and_then(|n| n.as_str())
            .unwrap_or("")
            .to_string();
        let title = if title.is_empty() {
            url.to_string()
        } else {
            title
        };
        out.push(WatchEntry {
            video_id,
            title,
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

/// Placeholder titles Takeout writes for videos that are gone or not
/// public ("a video that has been deleted", "a private video", …):
/// nothing can be captured or returned to, so callers skip these.
fn is_unavailable_title(title: &str) -> bool {
    let lower = title.to_ascii_lowercase();
    lower.contains("has been deleted")
        || lower.contains("has been removed")
        || lower.contains("private video")
        || lower.contains("video unavailable")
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
    fn takeout_json_skips_bad_items_and_dedupes() {
        let json = br#"[
        {"title":"Watched a video that has been deleted","titleUrl":"https://www.youtube.com/watch?v=deleted1","time":"2024-05-02T12:00:00.000Z","subtitles":[{"name":"Gone Channel"}]},
        {"title":"No URL at all","time":"2024-05-02T12:01:00.000Z"},
        {"title":"Numeric URL","titleUrl":123,"time":"2024-05-02T12:02:00.000Z"},
        {"title":"Watched Again","titleUrl":"https://www.youtube.com/watch?v=deleted1","time":"2024-05-01T12:00:00.000Z"},
        {"title":"Watched Something","titleUrl":"https://www.youtube.com/watch?v=ok123"}
        ]"#;
        let entries = parse_watch_history_json(json).unwrap();
        // Deleted video (and its rewatch), missing-URL and numeric-URL
        // items are all skipped; only the bare valid item remains.
        assert_eq!(entries.len(), 1, "{entries:?}");
        assert_eq!(entries[0].video_id, "ok123");
        assert_eq!(entries[0].title, "Something");
        assert_eq!(entries[0].channel, "");
        assert_eq!(entries[0].watched_at, "");

        // Wrapped {"items": [...]} form parses too.
        let wrapped = br#"{"items":[{"title":"Watched Wrapped","titleUrl":"https://youtu.be/wrap1","time":"2024-05-03T00:00:00.000Z"}]}"#;
        let entries = parse_watch_history_json(wrapped).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].video_id, "wrap1");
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
