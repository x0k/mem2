//! RFC 822 message parsing for maildir files, IMAP fetches and `.eml`
//! files: headers (with encoded-word decoding), multipart bodies
//! (plain preferred over HTML), and document attachments extracted through
//! the same extractors as loose files.

use anyhow::Result;
use base64::Engine as _;

use crate::text::{decode_header_words, html_to_text};
use crate::tools::Tools;

#[derive(Debug, Default, Clone)]
pub struct ParsedMail {
    pub message_id: Option<String>,
    pub from: Option<String>,
    pub subject: Option<String>,
    pub body: String,
    /// `(filename, mime, bytes)` for non-text parts.
    pub attachments: Vec<(String, String, Vec<u8>)>,
}

impl ParsedMail {
    pub fn title(&self) -> Option<String> {
        self.subject.clone().filter(|s| !s.trim().is_empty())
    }

    /// Full capture text: headers, body, then extracted attachment text.
    /// `passwords_for` selects PDF passwords per attachment filename.
    pub async fn body_text(
        &self,
        tools: &Tools,
        passwords_for: &dyn Fn(&str) -> Vec<String>,
    ) -> Result<String> {
        let mut out = self.body.clone();
        for (name, mime, bytes) in &self.attachments {
            if mime.starts_with("audio/") || mime.starts_with("video/") {
                out.push_str(&format!(
                    "\n\n--- Attachment: {name} (media, not transcribed) ---"
                ));
                continue;
            }
            let passwords = passwords_for(name);
            match Box::pin(crate::extract::extract_bytes(
                name, bytes, tools, &passwords,
            ))
            .await
            {
                Ok(text) if !text.trim().is_empty() => {
                    out.push_str(&format!("\n\n--- Attachment: {name} ---\n{}", text.trim()));
                }
                Ok(_) => {}
                Err(e) => {
                    tracing::debug!(attachment = %name, error = %e, "attachment not extracted");
                }
            }
        }
        Ok(out)
    }
}

struct Part {
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Part {
    fn get(&self, name: &str) -> Option<String> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.trim().to_string())
    }
}

pub fn parse_message(raw: &[u8]) -> ParsedMail {
    let part = split_head_body(raw);
    let message_id = part
        .get("Message-ID")
        .or_else(|| part.get("Message-Id"))
        .map(|v| {
            v.trim()
                .trim_matches(|c| c == '<' || c == '>')
                .trim()
                .to_string()
        })
        .filter(|v| !v.is_empty());

    let from = part.get("From").map(|v| decode_header_words(&v));
    let subject = part.get("Subject").map(|v| decode_header_words(&v));

    let mut plains: Vec<String> = Vec::new();
    let mut htmls: Vec<String> = Vec::new();
    let mut attachments = Vec::new();
    walk_part(&part, &mut plains, &mut htmls, &mut attachments);

    let body_text = if plains.iter().any(|p| !p.trim().is_empty()) {
        plains.join("\n\n")
    } else {
        htmls
            .iter()
            .map(|h| html_to_text(h))
            .collect::<Vec<_>>()
            .join("\n\n")
    };

    let mut header_lines: Vec<String> = Vec::new();
    for field in ["From", "To", "Cc", "Date", "Subject"] {
        if let Some(v) = part.get(field) {
            header_lines.push(format!("{field}: {}", decode_header_words(&v)));
        }
    }
    let mut full = header_lines.join("\n");
    if !full.is_empty() {
        full.push_str("\n\n");
    }
    full.push_str(body_text.trim());
    ParsedMail {
        message_id,
        from,
        subject,
        body: full.trim().to_string(),
        attachments,
    }
}

fn walk_part(
    part: &Part,
    plains: &mut Vec<String>,
    htmls: &mut Vec<String>,
    attachments: &mut Vec<(String, String, Vec<u8>)>,
) {
    let ctype_full = part
        .get("Content-Type")
        .unwrap_or_else(|| "text/plain".into());
    let ctype = ctype_full
        .split(';')
        .next()
        .unwrap_or("text/plain")
        .trim()
        .to_ascii_lowercase();
    let decoded = decode_transfer(part);

    if ctype.starts_with("multipart/") {
        if let Some(boundary) = ctype_param(&ctype_full, "boundary") {
            for sub in split_multipart(&decoded_text_bytes(part), &boundary) {
                walk_part(&split_head_body(&sub), plains, htmls, attachments);
            }
            return;
        }
    }

    let disposition = part.get("Content-Disposition").unwrap_or_default();
    let filename =
        ctype_param(&ctype_full, "name").or_else(|| ctype_param(&disposition, "filename"));
    let is_attachment = disposition.to_ascii_lowercase().contains("attachment")
        || !(ctype.starts_with("text/") || ctype == "application/json");

    if is_attachment {
        if let Some(name) = filename {
            if !decoded.is_empty() {
                attachments.push((name, ctype.clone(), decoded));
            }
        }
        return;
    }
    let text = decode_charset(&decoded, &ctype_full);
    if ctype.contains("html") {
        htmls.push(text);
    } else {
        plains.push(text);
    }
}

fn decoded_text_bytes(part: &Part) -> Vec<u8> {
    part.body.clone()
}

fn split_multipart(body: &[u8], boundary: &str) -> Vec<Vec<u8>> {
    let text = String::from_utf8_lossy(body);
    let marker = format!("--{boundary}");
    let mut parts = Vec::new();
    for chunk in text.split(&marker) {
        let chunk = chunk.trim_start_matches(['\r', '\n']);
        if chunk.starts_with("--") || chunk.trim().is_empty() {
            continue;
        }
        parts.push(chunk.as_bytes().to_vec());
        let _ = &parts;
    }
    parts
}

fn split_head_body(raw: &[u8]) -> Part {
    let sep = if raw.windows(4).any(|w| w == b"\r\n\r\n") {
        b"\r\n\r\n".as_slice()
    } else {
        b"\n\n".as_slice()
    };
    let mut head_end = raw.len();
    let mut body_start = raw.len();
    if raw.len() >= sep.len() {
        for i in 0..=raw.len() - sep.len() {
            if &raw[i..i + sep.len()] == sep {
                head_end = i;
                body_start = i + sep.len();
                break;
            }
        }
    }
    let head = String::from_utf8_lossy(&raw[..head_end]).into_owned();
    let mut headers: Vec<(String, String)> = Vec::new();
    for line in head.lines() {
        if (line.starts_with(' ') || line.starts_with('\t')) && !headers.is_empty() {
            let last = headers.last_mut().unwrap();
            last.1.push(' ');
            last.1.push_str(line.trim());
            continue;
        }
        if let Some((name, value)) = line.split_once(':') {
            headers.push((name.trim().to_string(), value.trim().to_string()));
        }
    }
    Part {
        headers,
        body: raw[body_start.min(raw.len())..].to_vec(),
    }
}

fn ctype_param(header_value: &str, param: &str) -> Option<String> {
    for segment in header_value.split(';').skip(1) {
        let segment = segment.trim();
        if let Some((k, v)) = segment.split_once('=') {
            if k.trim().eq_ignore_ascii_case(param) {
                return Some(v.trim().trim_matches('"').trim().to_string());
            }
        }
    }
    None
}

fn decode_transfer(part: &Part) -> Vec<u8> {
    let encoding = part
        .get("Content-Transfer-Encoding")
        .unwrap_or_default()
        .to_ascii_lowercase();
    match encoding.trim() {
        "base64" => {
            let cleaned: String = part
                .body
                .iter()
                .filter(|b| !b.is_ascii_whitespace())
                .map(|b| *b as char)
                .collect();
            base64::engine::general_purpose::STANDARD
                .decode(cleaned.as_bytes())
                .unwrap_or_else(|_| part.body.clone())
        }
        "quoted-printable" => decode_qp(&part.body),
        _ => part.body.clone(),
    }
}

fn decode_qp(body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len());
    let mut i = 0;
    while i < body.len() {
        match body[i] {
            b'=' if i + 2 < body.len() && body[i + 1] == b'\r' && body[i + 2] == b'\n' => {
                i += 3; // soft line break
            }
            b'=' if i + 2 < body.len() => match (body.get(i + 1), body.get(i + 2)) {
                (Some(a), Some(b)) => {
                    let pair = [*a as char, *b as char];
                    let hexs: String = pair.iter().collect();
                    match u8::from_str_radix(&hexs, 16) {
                        Ok(v) => {
                            out.push(v);
                            i += 3;
                        }
                        Err(_) => {
                            out.push(body[i]);
                            i += 1;
                        }
                    }
                }
                _ => {
                    out.push(body[i]);
                    i += 1;
                }
            },
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    out
}

fn decode_charset(bytes: &[u8], content_type: &str) -> String {
    let charset = ctype_param(content_type, "charset").unwrap_or_default();
    if charset.eq_ignore_ascii_case("iso-8859-1") || charset.eq_ignore_ascii_case("latin1") {
        return bytes.iter().map(|b| *b as char).collect();
    }
    String::from_utf8_lossy(bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIMPLE: &str = "From: Alice <alice@example.com>\r\nTo: bob@example.com\r\n\
        Subject: =?utf-8?q?Lunch_on_Friday?=\r\nMessage-ID: <msg-1@example.com>\r\n\
        Content-Type: text/plain; charset=utf-8\r\n\r\nSee you at noon.\r\nBring the report.\r\n";

    #[test]
    fn parses_headers_and_body() {
        let mail = parse_message(SIMPLE.as_bytes());
        assert_eq!(mail.message_id.as_deref(), Some("msg-1@example.com"));
        assert_eq!(mail.title().as_deref(), Some("Lunch on Friday"));
        assert!(mail.body.contains("From: Alice"), "{}", mail.body);
        assert!(mail.body.contains("See you at noon"), "{}", mail.body);
    }

    #[test]
    fn multipart_prefers_plain_and_keeps_attachments() {
        let raw = "From: a@x\r\nSubject: Docs\r\nMessage-ID: <m2@x>\r\n\
            Content-Type: multipart/mixed; boundary=\"BB\"\r\n\r\n\
            --BB\r\nContent-Type: text/plain\r\n\r\nplain body text\r\n\
            --BB\r\nContent-Type: text/html\r\n\r\n<p>html body</p>\r\n\
            --BB\r\nContent-Type: application/pdf; name=\"report.pdf\"\r\n\
            Content-Disposition: attachment; filename=\"report.pdf\"\r\n\
            Content-Transfer-Encoding: base64\r\n\r\nJVBERi0xLjQK\r\n\
            --BB--\r\n";
        let mail = parse_message(raw.as_bytes());
        assert!(mail.body.contains("plain body text"), "{}", mail.body);
        assert!(!mail.body.contains("html body"), "{}", mail.body);
        assert_eq!(mail.attachments.len(), 1);
        assert_eq!(mail.attachments[0].0, "report.pdf");
        assert!(mail.attachments[0].2.starts_with(b"%PDF-"));
    }

    #[test]
    fn quoted_printable_and_html_only() {
        let raw = "Content-Type: text/html; charset=utf-8\r\n\
            Content-Transfer-Encoding: quoted-printable\r\n\r\n\
            <p>Caf=C3=A9 society</p>";
        let mail = parse_message(raw.as_bytes());
        assert!(mail.body.contains("Café society"), "{}", mail.body);
    }
}
