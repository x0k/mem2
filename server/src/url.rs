//! URL helpers for provenance and the `domain` filter.
//!
//! The server never fetches a URL: clients send the text they already captured.
//! A capture stores `url` as sent for provenance and derives `domain` when it
//! parses. On the public API nothing here decides document identity; the
//! internal HTTP handler derives identity from the canonical URL instead
//! (see `http::create_document_internal`). The canonicalisation lives in the
//! `urlcanon` crate (and is compiled to WebAssembly for the extension), so
//! there is only one implementation.

pub use urlcanon::canonicalize;
pub use urlcanon::domain_of;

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
