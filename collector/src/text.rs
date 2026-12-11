//! Small text helpers shared by the extractors: HTML-to-text, entity
//! decoding, Markdown frontmatter, MIME word decoding. Deliberately
//! dependency-light: feeds and exports carry HTML fragments where a full
//! HTML parser's document model is more than the job needs.

/// Strip HTML tags to plain text: block elements become newlines, other
/// tags vanish, entities decode, whitespace collapses to at most one blank
/// line between paragraphs.
pub fn html_to_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let bytes = html.as_bytes();
    let mut i = 0;
    let mut in_tag = false;
    let mut tag = String::new();
    while i < bytes.len() {
        let b = bytes[i];
        if in_tag {
            if b == b'>' {
                in_tag = false;
                if is_block_tag(tag.trim()) && !out.is_empty() && !out.ends_with('\n') {
                    out.push('\n');
                }
                tag.clear();
            } else {
                tag.push(b as char);
            }
            i += 1;
            continue;
        }
        if b == b'<' && html[i..].starts_with("<!--") {
            match html[i..].find("-->") {
                Some(end) => {
                    i += end + 3;
                    continue;
                }
                None => break,
            }
        }
        if b == b'<' {
            in_tag = true;
            tag.clear();
            i += 1;
            continue;
        }
        if b == b'&' {
            if let Some(end) = html[i..].find(';').filter(|e| *e < 12) {
                let entity = &html[i + 1..i + end];
                if let Some(decoded) = decode_entity(entity) {
                    out.push_str(&decoded);
                    i += end + 1;
                    continue;
                }
            }
        }
        let ch_len = utf8_len(b);
        out.push_str(&html[i..(i + ch_len).min(html.len())]);
        i += ch_len;
    }
    normalize_lines(&out)
}

fn is_block_tag(tag: &str) -> bool {
    let name = tag
        .trim_start_matches('/')
        .trim()
        .split(|c: char| c.is_whitespace() || c == '/')
        .next()
        .unwrap_or("");
    matches!(
        name.to_ascii_lowercase().as_str(),
        "p" | "br"
            | "div"
            | "li"
            | "tr"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "blockquote"
            | "pre"
            | "section"
            | "article"
            | "ul"
            | "ol"
            | "table"
    )
}

/// Collapse horizontal whitespace per line, cap blank runs, trim ends.
pub fn normalize_lines(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut blank_run = 0usize;
    for line in s.lines() {
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if line.is_empty() {
            blank_run += 1;
            if blank_run <= 1 && !out.is_empty() {
                out.push('\n');
            }
            continue;
        }
        blank_run = 0;
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&line);
        out.push('\n');
    }
    out.trim().to_string()
}

/// Decode one named/numeric HTML entity (without the `&`/`;`).
pub fn decode_entity(entity: &str) -> Option<String> {
    if let Some(num) = entity.strip_prefix('#') {
        let code = if let Some(hex) = num.strip_prefix('x').or_else(|| num.strip_prefix('X')) {
            u32::from_str_radix(hex, 16).ok()?
        } else {
            num.parse().ok()?
        };
        return char::from_u32(code).map(|c| c.to_string());
    }
    let named = match entity {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "apos" => "'",
        "nbsp" => " ",
        "copy" => "©",
        "reg" => "®",
        "trade" => "™",
        "hellip" => "…",
        "mdash" => "—",
        "ndash" => "–",
        "lsquo" => "‘",
        "rsquo" => "’",
        "ldquo" => "“",
        "rdquo" => "”",
        "laquo" => "«",
        "raquo" => "»",
        "middot" => "·",
        "bull" => "•",
        _ => return None,
    };
    Some(named.to_string())
}

fn utf8_len(first: u8) -> usize {
    if first < 0x80 {
        1
    } else if first >= 0xF0 {
        4
    } else if first >= 0xE0 {
        3
    } else {
        2
    }
}

/// Split YAML frontmatter (`---\n…\n---`) off a Markdown document, returning
/// (`title` if the block names one, body without the block).
pub fn split_frontmatter(md: &str) -> (Option<String>, &str) {
    let Some(rest) = md
        .strip_prefix("---\n")
        .or_else(|| md.strip_prefix("---\r\n"))
    else {
        return (None, md);
    };
    let Some(end) = rest.find("\n---") else {
        return (None, md);
    };
    let block = &rest[..end];
    let after = &rest[end + 4..];
    let body = after.strip_prefix(['\n', '\r']).unwrap_or(after);
    let title = block.lines().find_map(|line| {
        let v = line.strip_prefix("title:")?;
        let v = v.trim().trim_matches('"').trim_matches('\'');
        (!v.is_empty()).then(|| v.to_string())
    });
    (title, body)
}

/// Title candidates for a Markdown note: frontmatter, first `# Heading`,
/// else the file stem.
pub fn markdown_title(md: &str, fallback: &str) -> (String, String) {
    let (fm_title, body) = split_frontmatter(md);
    if let Some(t) = fm_title {
        return (t, body.trim().to_string());
    }
    for line in body.lines() {
        if let Some(h) = line.trim().strip_prefix("# ") {
            let h = h.trim();
            if !h.is_empty() {
                return (h.to_string(), body.trim().to_string());
            }
        }
    }
    (fallback.to_string(), body.trim().to_string())
}

/// Decode an RFC 2047 encoded-word header value (`=?utf-8?b?…?=`,
/// `=?utf-8?q?…?=`); other text passes through. Only UTF-8/ASCII charsets
/// decode — anything else is left as-is rather than mangled.
pub fn decode_header_words(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find("=?") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find("?=") else {
            out.push_str(&rest[start..]);
            return out;
        };
        let inner = &after[..end];
        let mut parts = inner.splitn(3, '?');
        let charset = parts.next().unwrap_or("");
        let encoding = parts.next().unwrap_or("");
        let text = parts.next().unwrap_or("");
        match decode_word(charset, encoding, text) {
            Some(decoded) => out.push_str(&decoded),
            None => out.push_str(&rest[start..start + 2 + end + 2]),
        }
        rest = &after[end + 2..];
        if rest.trim_start().starts_with("=?") {
            rest = rest.trim_start();
        }
    }
    out.push_str(rest);
    out
}

fn decode_word(charset: &str, encoding: &str, text: &str) -> Option<String> {
    if !charset.eq_ignore_ascii_case("utf-8") && !charset.eq_ignore_ascii_case("us-ascii") {
        return None;
    }
    match encoding.to_ascii_lowercase().as_str() {
        "b" => {
            use base64::Engine as _;
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(text)
                .ok()?;
            String::from_utf8(bytes).ok()
        }
        "q" => {
            let mut bytes = Vec::with_capacity(text.len());
            let raw = text.as_bytes();
            let mut i = 0;
            while i < raw.len() {
                match raw[i] {
                    b'_' => {
                        bytes.push(b' ');
                        i += 1;
                    }
                    b'=' if i + 2 < raw.len() => {
                        let hexpart = std::str::from_utf8(&raw[i + 1..i + 3]).ok()?;
                        bytes.push(u8::from_str_radix(hexpart, 16).ok()?);
                        i += 3;
                    }
                    b => {
                        bytes.push(b);
                        i += 1;
                    }
                }
            }
            String::from_utf8(bytes).ok()
        }
        _ => None,
    }
}

/// Drop VTT/SRT cue identifiers and timing lines, keep the spoken lines.
pub fn strip_cue_timings(text: &str) -> String {
    let mut out = String::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty()
            || line == "WEBVTT"
            || line.contains(" --> ")
            || line.parse::<u64>().is_ok()
        {
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    out.trim().to_string()
}

/// Resolve an XML entity reference name (`amp`, `#38`, `#x26`) for
/// quick-xml 0.42's `GeneralRef` events. Unknown entities resolve to None.
pub fn resolve_entity_ref(name: &str) -> Option<String> {
    if let Some(s) = quick_xml::escape::resolve_predefined_entity(name) {
        return Some(s.to_string());
    }
    let num = name.strip_prefix('#')?;
    let code = if let Some(hex) = num.strip_prefix('x').or_else(|| num.strip_prefix('X')) {
        u32::from_str_radix(hex, 16).ok()?
    } else {
        num.parse().ok()?
    };
    char::from_u32(code).map(|c| c.to_string())
}

/// Wildcard match: `*` = any run of characters, `?` = any single character.
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    glob_rec(&p, 0, &t, 0)
}

fn glob_rec(p: &[char], mut pi: usize, t: &[char], mut ti: usize) -> bool {
    while pi < p.len() {
        match p[pi] {
            '*' => {
                while pi + 1 < p.len() && p[pi + 1] == '*' {
                    pi += 1;
                }
                if pi + 1 == p.len() {
                    return true;
                }
                for skip in ti..=t.len() {
                    if glob_rec(p, pi + 1, t, skip) {
                        return true;
                    }
                }
                return false;
            }
            '?' => {
                if ti >= t.len() {
                    return false;
                }
                pi += 1;
                ti += 1;
            }
            c => {
                if ti >= t.len() || t[ti] != c {
                    return false;
                }
                pi += 1;
                ti += 1;
            }
        }
    }
    ti == t.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_blocks_become_paragraphs_and_entities_decode() {
        let html = "<p>Tom &amp; Jerry &mdash; &quot;cats&#39; &#x41;OK&quot;</p>\
                    <ul><li>one</li><li>two&nbsp;words</li></ul><!-- secret -->after";
        let text = html_to_text(html);
        assert!(text.contains("Tom & Jerry — \"cats' AOK\""), "{text}");
        assert!(text.contains("one\ntwo words"), "{text}");
        assert!(text.ends_with("after"), "{text}");
        assert!(!text.contains("secret"), "{text}");
    }

    #[test]
    fn frontmatter_title_and_h1() {
        let (t, body) = markdown_title(
            "---\ntitle: My Note\ntags: [x]\n---\n# Heading\nbody",
            "file",
        );
        assert_eq!(t, "My Note");
        assert!(body.starts_with("# Heading"), "{body}");

        let (t, _) = markdown_title("# Heading\nbody", "file");
        assert_eq!(t, "Heading");

        let (t, _) = markdown_title("plain body", "file-stem");
        assert_eq!(t, "file-stem");
    }

    #[test]
    fn encoded_words_decode() {
        assert_eq!(decode_header_words("=?utf-8?b?Y2Fmw6k=?="), "café");
        assert_eq!(
            decode_header_words("=?utf-8?q?caf=C3=A9?= menu"),
            "café menu"
        );
        assert_eq!(decode_header_words("plain"), "plain");
        assert_eq!(
            decode_header_words("=?iso-8859-1?q?caf=E9?="),
            "=?iso-8859-1?q?caf=E9?="
        );
    }
}
