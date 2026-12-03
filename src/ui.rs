//! The bundled single-page UI.
//!
//! Both files live in `web/` and are compiled into the binary, so the deploy is one
//! executable: no asset directory to install, no nginx to configure, no path to get
//! wrong on a VPS. `cargo dev` and the Nix package serve exactly the same bytes.
//!
//! `INDEX_HTML` contains one placeholder, `__TOKEN_REQUIRED__`, replaced per request
//! because whether a token is needed changes what the page must tell the user before
//! their first request 401s.

/// The page. `text/html; charset=utf-8`.
pub const INDEX_HTML: &str = include_str!("../web/index.html");

/// Its script. `text/javascript; charset=utf-8`.
pub const APP_JS: &str = include_str!("../web/app.js");

/// The placeholder [`INDEX_HTML`] is written with.
pub const TOKEN_PLACEHOLDER: &str = "__TOKEN_REQUIRED__";

/// Fills in whether the instance requires a bearer token.
pub fn render_index(token_required: bool) -> String {
    INDEX_HTML.replace(
        TOKEN_PLACEHOLDER,
        if token_required { "true" } else { "false" },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_placeholder_is_replaced_and_nothing_of_it_survives() {
        for value in [true, false] {
            let html = render_index(value);
            assert!(!html.contains(TOKEN_PLACEHOLDER), "{html}");
            assert!(html.contains(&format!("window.MEM2_TOKEN_REQUIRED = {value};")));
        }
    }

    #[test]
    fn the_page_is_self_contained() {
        // No external assets: everything the UI needs is either inlined in the page
        // or served by this same binary.
        let html = INDEX_HTML;
        assert!(
            !html.contains("http://"),
            "no absolute http links in the page"
        );
        assert!(!html.contains("cdn."), "no CDN dependencies");
        assert!(html.contains("src=\"/app.js\""), "the script is local");
        assert!(
            APP_JS.contains("/capture"),
            "the script calls the capture route"
        );
        assert!(
            APP_JS.contains("/search"),
            "the script calls the search route"
        );
    }

    #[test]
    fn the_page_escapes_nothing_it_injects() {
        // The page is static apart from the boolean, so a token value can never end
        // up inside it.
        let html = render_index(true);
        assert!(!html.contains("Bearer "), "{html}");
        assert_eq!(html.matches("window.MEM2_TOKEN_REQUIRED").count(), 1);
    }
}
