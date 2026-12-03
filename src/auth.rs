//! Constant-time token comparison.
//!
//! Split from the HTTP layer so it can be tested directly, and so the rule "a
//! token check is never a plain `==`" lives in one place with its reason.
//!
//! A personal service is not a timing-attack target in the dramatic sense, but the
//! token is the only thing between a random scanner and a database of everything a
//! person has read, and the fix costs nothing: `subtle` compares byte-for-byte in
//! the same number of steps whatever differs.

use subtle::ConstantTimeEq;

/// True when `presented` is exactly `expected`.
///
/// Lengths differ, this returns false without looking at the contents; `subtle`
/// already handles that, and both branches take the same time for a given pair.
pub fn matches(expected: &str, presented: &str) -> bool {
    expected.as_bytes().ct_eq(presented.as_bytes()).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_exact_token_matches() {
        assert!(matches("0f4a9c1b2d3e4f50", "0f4a9c1b2d3e4f50"));
    }

    #[test]
    fn a_prefix_or_suffix_of_the_token_does_not_match() {
        assert!(!matches("0f4a9c1b2d3e4f50", "0f4a9c1b2d3e4f5"));
        assert!(!matches("0f4a9c1b2d3e4f50", "0f4a9c1b2d3e4f500"));
        assert!(!matches("0f4a9c1b2d3e4f50", ""));
    }

    #[test]
    fn comparison_is_exact_in_case_and_whitespace() {
        assert!(!matches("Abc123", "abc123"));
        assert!(!matches("abc123", " abc123"));
        assert!(!matches("abc123", "abc123 "));
    }

    #[test]
    fn an_empty_expected_token_matches_nothing_useful() {
        // The configuration layer refuses an empty token; if that ever changes,
        // this keeps the behaviour explicit rather than accidental.
        assert!(matches("", ""));
        assert!(!matches("", "x"));
    }
}
