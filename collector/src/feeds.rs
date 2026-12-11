//! RSS 2.0 / Atom / podcast feed parsing.
//!
//! Podcasts ride the same structures: an `<enclosure>` audio file plus,
//! increasingly, a `<podcast:transcript>` element pointing at a published
//! transcript — which the collector always prefers over transcribing the
//! audio locally.

use std::io::Cursor;

use anyhow::Result;
use quick_xml::Reader;
use quick_xml::events::Event;

#[derive(Debug, Default, Clone)]
pub struct FeedItem {
    /// `<guid>`/Atom `<id>`; may be empty, callers fall back to link/hash.
    pub guid: String,
    pub title: String,
    pub link: String,
    /// Raw summary/content HTML (or text); caller strips to text.
    pub body_html: String,
    pub enclosure_url: String,
    pub enclosure_type: String,
    /// Published transcript URL (`<podcast:transcript url=…>`), if any.
    pub transcript_url: String,
    pub transcript_type: String,
    pub published: String,
}

pub fn parse_feed(xml: &[u8]) -> Result<Vec<FeedItem>> {
    let mut reader = Reader::from_reader(Cursor::new(xml));
    reader.config_mut().trim_text(false);
    let mut items = Vec::new();
    let mut current: Option<FeedItem> = None;
    let mut capture: Option<(String, String)> = None; // (field, accumulated text)
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let name = e.name().as_ref().to_string();
                match name.as_str() {
                    "item" | "entry" => current = Some(FeedItem::default()),
                    "link" if current.is_some() => {
                        handle_atom_link(&e, current.as_mut().unwrap());
                        capture = Some((field_key(&name), String::new()));
                    }
                    "enclosure" if current.is_some() => {
                        let (url, ty) = (attr(&e, "url"), attr(&e, "type"));
                        assign_enclosure(current.as_mut().unwrap(), &url, &ty);
                    }
                    "podcast:transcript" if current.is_some() => {
                        let cur = current.as_mut().unwrap();
                        cur.transcript_url = attr(&e, "url");
                        cur.transcript_type = attr(&e, "type");
                        if cur.transcript_url.is_empty() {
                            cur.transcript_url = attr(&e, "href");
                        }
                    }
                    _ => {
                        if current.is_some() && is_field(&name) {
                            capture = Some((field_key(&name), String::new()));
                        }
                    }
                }
            }
            Ok(Event::Empty(e)) => {
                let name = e.name().as_ref().to_string();
                if name == "link" {
                    if let Some(cur) = current.as_mut() {
                        handle_atom_link(&e, cur);
                    }
                } else if name == "enclosure" {
                    if let Some(cur) = current.as_mut() {
                        let (url, ty) = (attr(&e, "url"), attr(&e, "type"));
                        assign_enclosure(cur, &url, &ty);
                    }
                } else if name == "podcast:transcript" {
                    if let Some(cur) = current.as_mut() {
                        cur.transcript_url = attr(&e, "url");
                        cur.transcript_type = attr(&e, "type");
                        if cur.transcript_url.is_empty() {
                            cur.transcript_url = attr(&e, "href");
                        }
                    }
                }
            }
            Ok(Event::Text(e)) => {
                if let Some((_, acc)) = capture.as_mut() {
                    acc.push_str(&e.xml10_content());
                }
            }
            Ok(Event::GeneralRef(e)) => {
                if let Some((_, acc)) = capture.as_mut() {
                    if let Some(resolved) = crate::text::resolve_entity_ref(e.as_ref()) {
                        acc.push_str(&resolved);
                    }
                }
            }
            Ok(Event::CData(e)) => {
                if let Some((_, acc)) = capture.as_mut() {
                    acc.push_str(&e.xml10_content());
                }
            }
            Ok(Event::End(e)) => {
                let name = e.name().as_ref().to_string();
                if (name == "item" || name == "entry") && current.is_some() {
                    items.push(current.take().unwrap());
                    capture = None;
                } else if let Some((field, acc)) = capture.take() {
                    if field_key(&name) == field {
                        if let Some(cur) = current.as_mut() {
                            assign(cur, &field, acc);
                        }
                    } else {
                        capture = Some((field, acc));
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(ebr(e)),
            _ => {}
        }
        buf.clear();
    }
    Ok(items)
}

fn ebr(e: quick_xml::Error) -> anyhow::Error {
    anyhow::anyhow!("parse feed XML: {e}")
}

fn is_field(name: &str) -> bool {
    matches!(
        field_key(name).as_str(),
        "title"
            | "link"
            | "guid"
            | "id"
            | "description"
            | "summary"
            | "content"
            | "encoded"
            | "pubdate"
            | "published"
            | "updated"
            | "enclosure"
            | "transcript"
    )
}

fn field_key(name: &str) -> String {
    match name {
        "content:encoded" => "encoded".to_string(),
        "podcast:transcript" => "transcript".to_string(),
        _ => name.rsplit(':').next().unwrap_or(name).to_ascii_lowercase(),
    }
}

fn assign(cur: &mut FeedItem, field: &str, value: String) {
    let value = value.trim().to_string();
    match field {
        "title" => cur.title = value,
        "link" if cur.link.is_empty() => {
            cur.link = value;
        }
        "guid" | "id" => cur.guid = value,
        "encoded" | "content" => cur.body_html = value,
        "description" | "summary" if cur.body_html.is_empty() => {
            cur.body_html = value;
        }
        "pubdate" | "published" | "updated" => cur.published = value,
        "enclosure" => {
            let _ = value;
        }
        "transcript" if cur.transcript_url.is_empty() => {
            cur.transcript_url = value;
        }
        _ => {}
    }
}

fn handle_atom_link(e: &quick_xml::events::BytesStart<'_>, cur: &mut FeedItem) {
    let href = attr(e, "href");
    if href.is_empty() {
        return;
    }
    let rel = attr(e, "rel");
    let ty = attr(e, "type");
    match rel.as_str() {
        "enclosure" => {
            cur.enclosure_url = href;
            cur.enclosure_type = ty;
        }
        "alternate" | "" if cur.link.is_empty() && !ty.contains("audio") => {
            cur.link = href;
        }
        _ => {}
    }
}

pub fn attr(e: &quick_xml::events::BytesStart<'_>, name: &str) -> String {
    for a in e.attributes().flatten() {
        if a.key.as_ref() == name {
            return a.value.into_owned();
        }
    }
    String::new()
}

/// RSS `<enclosure>` elements: Start events named "enclosure" carry
/// `url`/`type` attributes. Parsed in a second pass by `parse_feed`'s
/// caller is fragile, so enclosure attributes are picked up in
/// `assign_enclosure` from the raw start tag — see the Start arm: the
/// generic field machinery also fires for "enclosure", and its (empty)
/// text is ignored in `assign`.
pub fn assign_enclosure(cur: &mut FeedItem, url: &str, ty: &str) {
    if !url.is_empty() {
        cur.enclosure_url = url.to_string();
        cur.enclosure_type = ty.to_string();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rss_items_and_podcast_enclosures() {
        let xml = br#"<?xml version="1.0"?>
        <rss version="2.0" xmlns:content="http://purl.org/rss/1.0/modules/content/"
             xmlns:podcast="https://podcastindex.org/namespace/1.0">
          <channel><title>Example Pod</title>
            <item>
              <title>Episode 1</title>
              <link>https://example.org/ep1</link>
              <guid isPermaLink="false">urn:ep-1</guid>
              <pubDate>Mon, 01 Jan 2024 10:00:00 GMT</pubDate>
              <description>Shownotes &lt;b&gt;one&lt;/b&gt;</description>
              <enclosure url="https://example.org/ep1.mp3" type="audio/mpeg" length="123"/>
              <podcast:transcript url="https://example.org/ep1.txt" type="text/plain"/>
            </item>
            <item>
              <title>Episode 2</title>
              <link>https://example.org/ep2</link>
              <content:encoded><![CDATA[<p>Full text two</p>]]></content:encoded>
            </item>
          </channel>
        </rss>"#;
        let items = parse_feed(xml).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].guid, "urn:ep-1");
        assert_eq!(items[0].link, "https://example.org/ep1");
        assert_eq!(items[0].enclosure_url, "https://example.org/ep1.mp3");
        assert_eq!(items[0].transcript_url, "https://example.org/ep1.txt");
        assert!(
            items[1].body_html.contains("Full text two"),
            "{}",
            items[1].body_html
        );
    }

    #[test]
    fn atom_entries() {
        let xml = br#"<feed xmlns="http://www.w3.org/2005/Atom">
          <entry><id>tag:x,2024:1</id><title>Post</title>
          <link rel="alternate" href="https://example.org/p"/>
          <link rel="enclosure" href="https://example.org/p.mp3" type="audio/mpeg"/>
          <summary>Hi</summary></entry></feed>"#;
        let items = parse_feed(xml).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].guid, "tag:x,2024:1");
        assert_eq!(items[0].link, "https://example.org/p");
        assert_eq!(items[0].enclosure_url, "https://example.org/p.mp3");
    }
}
