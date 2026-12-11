//! Chat-export and bookmark-export parsers.
//!
//! Telegram exports are `result.json` (one document per chat file);
//! WhatsApp exports are `_chat.txt` (one document per file). Bookmark
//! exports become one document per bookmark keyed by URL — the folder path
//! travels in the body so a re-export that moves a bookmark updates it in
//! place instead of duplicating it.

use anyhow::{Context as _, Result, bail};

use crate::client::{CapturedDoc, sha256_hex};
use crate::text::{decode_entity, html_to_text};

/// A parsed JSON export: Telegram chat or Firefox bookmarks.
pub enum JsonExport {
    Telegram(CapturedDoc),
    Bookmarks(Vec<CapturedDoc>),
}

pub fn parse_json_export(
    bytes: &[u8],
    external_id: &str,
    fallback_title: &str,
) -> Result<JsonExport> {
    let value: serde_json::Value = serde_json::from_slice(bytes).context("parse JSON export")?;
    if value.get("messages").is_some() {
        return Ok(JsonExport::Telegram(parse_telegram(
            &value,
            external_id,
            fallback_title,
        )));
    }
    if value.get("children").is_some() || value.get("type").is_some() {
        return Ok(JsonExport::Bookmarks(parse_firefox_bookmarks(&value)));
    }
    bail!("JSON file is neither a Telegram export nor a Firefox bookmark export");
}

fn telegram_text(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Array(items) => {
            let mut out = String::new();
            for item in items {
                match item {
                    serde_json::Value::String(s) => out.push_str(s),
                    serde_json::Value::Object(map) => {
                        if let Some(t) = map.get("text").and_then(|t| t.as_str()) {
                            out.push_str(t);
                            if let Some(href) = map.get("href").and_then(|h| h.as_str()) {
                                if !href.is_empty() && href != t {
                                    out.push_str(&format!(" ({href})"));
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            out
        }
        _ => String::new(),
    }
}

fn parse_telegram(
    root: &serde_json::Value,
    external_id: &str,
    fallback_title: &str,
) -> CapturedDoc {
    let chat_name = root
        .get("name")
        .and_then(|n| n.as_str())
        .unwrap_or(fallback_title);
    let mut body = String::new();
    if let Some(messages) = root.get("messages").and_then(|m| m.as_array()) {
        for msg in messages {
            let text = telegram_text(msg.get("text").unwrap_or(&serde_json::Value::Null))
                .trim()
                .to_string();
            if text.is_empty() {
                continue;
            }
            let from = msg.get("from").and_then(|f| f.as_str()).unwrap_or("");
            let date = msg.get("date").and_then(|d| d.as_str()).unwrap_or("");
            body.push_str(&format!("[{date}] {from}: {text}\n"));
        }
    }
    CapturedDoc {
        title: Some(format!("{chat_name} — Telegram")),
        url: None,
        source_type: "other",
        external_id: external_id.to_string(),
        body: body.trim().to_string(),
    }
}

/// WhatsApp `_chat.txt`: `[07/01/2024, 12:03:22] Sender: message`, with
/// continuation lines belonging to the previous message. The older
/// `07/01/2024, 12:03 - Sender: message` shape is recognised too.
pub fn parse_whatsapp(text: &str, external_id: &str, title: &str) -> CapturedDoc {
    let mut body = String::new();
    for line in text.lines() {
        if is_whatsapp_header(line) {
            if !body.is_empty() && !body.ends_with('\n') {
                body.push('\n');
            }
            body.push_str(line);
        } else if !body.is_empty() {
            body.push('\n');
            body.push_str(line);
        } else {
            body.push_str(line);
        }
    }
    CapturedDoc {
        title: Some(title.to_string()),
        url: None,
        source_type: "other",
        external_id: external_id.to_string(),
        body: body.trim().to_string(),
    }
}

/// Sniffing entry point for `.txt` files: does the first line look like a
/// WhatsApp export message header?
pub fn first_line_is_whatsapp(line: &str) -> bool {
    is_whatsapp_header(line)
}

fn is_whatsapp_header(line: &str) -> bool {
    if let Some(rest) = line.strip_prefix('[') {
        if let Some(end) = rest.find("] ") {
            let stamp = &rest[..end];
            return stamp.chars().filter(|c| c.is_ascii_digit()).count() >= 6
                && stamp.contains('/');
        }
        return false;
    }
    let digits_prefix: String = line.chars().take_while(|c| !c.is_alphabetic()).collect();
    digits_prefix.len() >= 10
        && digits_prefix.contains('/')
        && digits_prefix.contains(',')
        && line.contains(" - ")
}

/// Firefox bookmark export (`bookplaces`/`menu` roots with nested
/// `children`, `typecode` 2 = folder, 1 = bookmark).
fn parse_firefox_bookmarks(root: &serde_json::Value) -> Vec<CapturedDoc> {
    let mut out = Vec::new();
    walk_bookmark_node(root, &[], &mut out);
    out
}

fn walk_bookmark_node(
    node: &serde_json::Value,
    folder_path: &[String],
    out: &mut Vec<CapturedDoc>,
) {
    let typecode = node.get("typecode").and_then(|t| t.as_i64()).unwrap_or(1);
    if typecode == 2 {
        let name = node
            .get("title")
            .and_then(|t| t.as_str())
            .unwrap_or("folder")
            .to_string();
        let mut path = folder_path.to_vec();
        if !name.is_empty() && name != "PlacesRoot" {
            path.push(name);
        }
        if let Some(children) = node.get("children").and_then(|c| c.as_array()) {
            for child in children {
                walk_bookmark_node(child, &path, out);
            }
        }
        return;
    }
    if let Some(uri) = node.get("uri").and_then(|u| u.as_str()) {
        if uri.is_empty() || uri.starts_with("place:") {
            return;
        }
        let title = node
            .get("title")
            .and_then(|t| t.as_str())
            .filter(|t| !t.trim().is_empty())
            .unwrap_or(uri);
        out.push(bookmark_doc(title, uri, folder_path));
    }
    if let Some(children) = node.get("children").and_then(|c| c.as_array()) {
        for child in children {
            walk_bookmark_node(child, folder_path, out);
        }
    }
}

/// Netscape bookmark export (Chrome/Firefox `bookmarks.html`): `<H3>` folder
/// headings nest `<DL>` lists of `<A HREF>` entries. Folder nesting is
/// tracked with a DL stack, flattened into a `A / B / C` breadcrumb.
pub fn parse_netscape_bookmarks(html: &str) -> Vec<CapturedDoc> {
    let mut out = Vec::new();
    let mut folder_stack: Vec<String> = Vec::new();
    let mut pending_folder: Option<String> = None;
    let mut rest = html;
    while let Some(lt) = rest.find('<') {
        let after = &rest[lt..];
        let Some(gt) = after.find('>') else { break };
        let tag_raw = &after[1..gt];
        let tag = tag_raw.trim().to_ascii_lowercase();
        let inner = &after[gt + 1..];
        if tag.starts_with("dl") && !tag.starts_with('/') {
            if let Some(folder) = pending_folder.take() {
                folder_stack.push(folder);
            }
        } else if tag == "/dl" {
            folder_stack.pop();
        } else if tag.starts_with("h3") {
            if let Some(end) = inner.to_ascii_lowercase().find("</h3>") {
                let name = html_to_text(&inner[..end]);
                if !name.is_empty() {
                    pending_folder = Some(name);
                }
            }
        } else if tag.starts_with('a')
            && (tag.len() == 1
                || tag
                    .as_bytes()
                    .get(1)
                    .is_some_and(|b| b.is_ascii_whitespace()))
        {
            if let Some(href) = attr_value(tag_raw, "href") {
                let title_end = inner
                    .to_ascii_lowercase()
                    .find("</a>")
                    .unwrap_or(inner.len());
                let title = html_to_text(&inner[..title_end]);
                let t = if title.is_empty() {
                    href.clone()
                } else {
                    title
                };
                out.push(bookmark_doc(&t, &decode(&href), &folder_stack));
            }
        }
        rest = inner;
    }
    out
}

fn attr_value(tag: &str, attr: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let needle = format!("{attr}=");
    let start = lower.find(&needle)? + needle.len();
    let rest = &tag[start..];
    let quote = rest.chars().next()?;
    if quote == '"' || quote == '\'' {
        let body = &rest[1..];
        body.find(quote).map(|e| body[..e].to_string())
    } else {
        Some(rest.split_whitespace().next().unwrap_or("").to_string())
    }
}

fn decode(s: &str) -> String {
    s.replace("&amp;", "&")
}

fn bookmark_doc(title: &str, url: &str, folder_path: &[String]) -> CapturedDoc {
    let mut body = String::new();
    if !folder_path.is_empty() {
        body.push_str(&format!("Folders: {}\n", folder_path.join(" / ")));
    }
    body.push_str(url);
    let external_id = if url.len() <= 1900 {
        url.to_string()
    } else {
        format!("bookmark:{}", sha256_hex(url.as_bytes()))
    };
    CapturedDoc {
        title: Some(crate::text::normalize_lines(title)),
        url: Some(url.to_string()),
        source_type: "web",
        external_id,
        body: body.trim().to_string(),
    }
}

/// Decode the handful of entities that appear in exported titles before
/// `html_to_text` runs its own pass (titles come pre-stripped there).
fn _unused(_: &str) -> Option<String> {
    decode_entity("amp")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn telegram_messages_join_with_senders() {
        let json = br#"{"name":"Family","type":"personal_chat","messages":[
            {"id":1,"date":"2024-01-01T10:00:00","from":"Ana","text":"hello"},
            {"id":2,"date":"2024-01-01T10:01:00","from":"Bo","text":[{"type":"text","text":"see "},{"type":"link","text":"mem2","href":"https://mem2.example"}]},
            {"id":3,"type":"service","action":"pin_message","text":""}
        ]}"#;
        match parse_json_export(json, "telegram:fam:result.json", "result").unwrap() {
            JsonExport::Telegram(doc) => {
                assert_eq!(doc.title.as_deref(), Some("Family — Telegram"));
                assert!(
                    doc.body.contains("[2024-01-01T10:00:00] Ana: hello"),
                    "{}",
                    doc.body
                );
                assert!(
                    doc.body.contains("see mem2 (https://mem2.example)"),
                    "{}",
                    doc.body
                );
                assert!(!doc.body.contains("pin"), "{}", doc.body);
            }
            _ => panic!("expected telegram"),
        }
    }

    #[test]
    fn whatsapp_continuation_lines_stay_attached() {
        let text = "[07/01/2024, 12:03:22] Ana: first line\nsecond line of same message\n\
                    [07/01/2024, 12:04:01] Bo: reply";
        let doc = parse_whatsapp(text, "whatsapp:x:_chat.txt", "x");
        assert!(doc.body.contains("first line\nsecond line"), "{}", doc.body);
        assert!(doc.body.contains("Bo: reply"), "{}", doc.body);
    }

    #[test]
    fn netscape_bookmarks_keep_folder_breadcrumbs() {
        let html = "<!DOCTYPE NETSCAPE-Bookmark-file-1><DL><p>\
            <DT><H3>Dev</H3><DL><p><DT><A HREF=\"https://rust.example/\" ADD_DATE=\"1\">Rust</A></DL><p>\
            <DT><A HREF=\"https://example.org/?a=1&amp;b=2\">Plain</A></DL><p>";
        let docs = parse_netscape_bookmarks(html);
        assert_eq!(docs.len(), 2, "{docs:?}");
        assert_eq!(docs[0].external_id, "https://rust.example/");
        assert!(docs[0].body.contains("Folders: Dev"), "{}", docs[0].body);
        assert_eq!(docs[1].external_id, "https://example.org/?a=1&b=2");
        assert_eq!(docs[1].title.as_deref(), Some("Plain"));
    }

    #[test]
    fn firefox_json_bookmarks_walk_folders() {
        let json = br#"{"title":"placesRoot","typecode":2,"children":[
            {"title":"menu","typecode":2,"children":[
                {"title":"Rust","typecode":1,"uri":"https://rust.example/"},
                {"title":"","typecode":1,"uri":"place:sort=8"}]}]}"#;
        match parse_json_export(json, "x", "x").unwrap() {
            JsonExport::Bookmarks(docs) => {
                assert_eq!(docs.len(), 1);
                assert_eq!(docs[0].title.as_deref(), Some("Rust"));
                assert!(docs[0].body.contains("menu"), "{}", docs[0].body);
            }
            _ => panic!("expected bookmarks"),
        }
    }
}
