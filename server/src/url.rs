//! URL helpers for provenance and the `domain` filter.
//!
//! The server never fetches a URL: clients send the text they already captured.
//! A capture stores `url` as sent for provenance and derives `domain` when it
//! parses, so nothing here decides document identity. `canonicalize` is the
//! shape clients may mirror before sending a canonical URL as `external_id`.

use url::Url;

/// Parses and canonicalises a user-supplied URL.
///
/// Returns `None` for anything that is not http(s) with a host. Scheme and host
/// are lowercased, an explicit default port (`:80`, `:443`) is dropped, a
/// non-default port is kept, the query is kept (it usually carries the article
/// id), and a bare path `/` is normalised away. Fragment is dropped: two captures
/// of the same page reached from different anchors are the same memory.
pub fn canonicalize(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    // Accept "example.com/foo" as shorthand for a web capture.
    let candidate = if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    };

    let mut url = Url::parse(&candidate).ok()?;
    if url.scheme() != "http" && url.scheme() != "https" {
        return None;
    }
    if url.host_str().is_none_or(|h| h.is_empty()) {
        return None;
    }

    url.set_fragment(None);

    // The `url` crate already lowercases the scheme and host and drops an explicit
    // default port (`http://host:80/x` parses to `http://host/x`), while keeping a
    // non-default port, which is part of the site's identity. Nothing to do here
    // beyond the fragment; a hand-rolled `port_or_known_default` comparison would
    // strip *any* explicit port, including :8080.

    let text = url.as_str();
    // "https://example.com/" and "https://example.com" are one page.
    if url.path() == "/" {
        Some(text.trim_end_matches('/').to_string())
    } else {
        Some(text.to_string())
    }
}

/// The `domain` filter key: lowercase registrable host without a port.
///
/// This is an exact host match, not a domain-suffix match: `sub.example.com` and
/// `example.com` are different keys on purpose, because "everything from this
/// host" is the question you can answer without a public-suffix table.
pub fn domain_of(url: &str) -> Option<String> {
    let parsed = Url::parse(url).ok()?;
    // The domain filter is a web concept: a `chrome-extension://` or `file://`
    // provenance URL must not invent a host-shaped "domain" to filter on.
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return None;
    }
    let host = parsed.host_str()?;
    if host.is_empty() {
        return None;
    }
    Some(host.to_ascii_lowercase())
}

/// A loose validation for the `domain` search filter: lowercased, no scheme, no
/// path, no whitespace. Rejects the shapes that would otherwise read like a
/// silent "match nothing" query.
pub fn normalize_domain_filter(raw: &str) -> Option<String> {
    let v = raw.trim().to_ascii_lowercase();
    if v.is_empty() || v.len() > 253 {
        return None;
    }
    if v.contains('/') || v.contains(':') || v.contains(' ') || v.contains('@') {
        return None;
    }
    Some(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_scheme_host_and_trailing_slash() {
        // Scheme and host are case-folded; the path is not, because servers do treat
        // /Docs and /docs as different pages.
        assert_eq!(
            canonicalize("HTTPS://Example.COM/Docs/"),
            Some("https://example.com/Docs/".into())
        );
        assert_eq!(
            canonicalize("http://example.com"),
            Some("http://example.com".into())
        );
        assert_eq!(
            canonicalize("http://example.com/"),
            Some("http://example.com".into())
        );
        assert_eq!(
            canonicalize("  https://example.com/a/b?x=1#frag  "),
            Some("https://example.com/a/b?x=1".into())
        );
    }

    #[test]
    fn bare_host_gets_https() {
        assert_eq!(
            canonicalize("example.com/post/1"),
            Some("https://example.com/post/1".into())
        );
    }

    #[test]
    fn default_ports_are_dropped() {
        assert_eq!(
            canonicalize("https://example.com:443/x"),
            Some("https://example.com/x".into())
        );
        assert_eq!(
            canonicalize("http://example.com:80/x"),
            Some("http://example.com/x".into())
        );
        // A non-default port is part of the identity.
        assert_eq!(
            canonicalize("http://example.com:8080/x"),
            Some("http://example.com:8080/x".into())
        );
    }

    #[test]
    fn rejects_non_web_schemes_and_junk() {
        assert_eq!(canonicalize("file:///etc/passwd"), None);
        assert_eq!(canonicalize("javascript:alert(1)"), None);
        assert_eq!(canonicalize(""), None);
        assert_eq!(canonicalize("   "), None);
        assert_eq!(canonicalize("not a url at all"), None);
    }

    #[test]
    fn domain_is_lowercase_host() {
        assert_eq!(
            domain_of("https://Docs.Example.COM/a?b=1"),
            Some("docs.example.com".into())
        );
        assert_eq!(
            domain_of("http://example.com:8080/a"),
            Some("example.com".into())
        );
        assert_eq!(domain_of("mailto:x@y.com"), None);
    }

    #[test]
    fn domain_filter_rejects_query_shapes() {
        assert_eq!(
            normalize_domain_filter("Example.COM"),
            Some("example.com".into())
        );
        assert_eq!(normalize_domain_filter("example.com/a"), None);
        assert_eq!(normalize_domain_filter("https://example.com"), None);
        assert_eq!(normalize_domain_filter(""), None);
    }
}
