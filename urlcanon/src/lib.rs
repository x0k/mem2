//! URL canonicalisation shared by the server and its browser clients.
//!
//! The server no longer canonicalises a capture's `url`: it is provenance and is
//! stored as sent. Clients still need one predictable key when they want the
//! same page to update the same document, so this crate is compiled twice — once
//! as an `rlib` for the server and once as a `cdylib`/WASM module for the
//! extension. Keeping a single implementation means a client cannot drift from
//! what the server considers the same URL.
//!
//! On `wasm32` the module also exports a small C ABI (no `wasm-bindgen`) that
//! `extension/src/urlcanon.ts` drives directly.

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

    // A string that parses as an absolute URL either is already a web URL or
    // uses a scheme we do not accept (`mailto:`, `javascript:`, `file:`). Only
    // when parsing fails is it the bare-host shorthand (`example.com/foo`).
    let mut url = match Url::parse(trimmed) {
        Ok(url) => url,
        Err(_) => Url::parse(&format!("https://{trimmed}")).ok()?,
    };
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

/// The WebAssembly surface, kept deliberately small.
///
/// There is no `wasm-bindgen` in the build: the extension writes a UTF-8 URL into
/// a linear-memory buffer, calls `urlcanon_canonicalize`, and reads back a packed
/// pointer/length. That keeps the extension build to plain `cargo build --target
/// wasm32-unknown-unknown` with no extra tooling.
#[cfg(target_arch = "wasm32")]
mod wasm {
    use super::canonicalize;

    /// Allocates `len` zeroed bytes for the caller to write a URL into.
    ///
    /// The returned buffer must be released with [`urlcanon_free`] and the same
    /// length.
    #[unsafe(no_mangle)]
    pub extern "C" fn urlcanon_alloc(len: usize) -> *mut u8 {
        let mut bytes = vec![0u8; len].into_boxed_slice();
        let ptr = bytes.as_mut_ptr();
        std::mem::forget(bytes);
        ptr
    }

    /// Releases a buffer allocated by this module.
    ///
    /// # Safety
    ///
    /// `ptr`/`len` must come from [`urlcanon_alloc`] or [`urlcanon_canonicalize`]
    /// and must not be freed twice.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn urlcanon_free(ptr: *mut u8, len: usize) {
        if ptr.is_null() {
            return;
        }
        let slice = std::ptr::slice_from_raw_parts_mut(ptr, len);
        // SAFETY: the caller supplied a pointer this module allocated as a
        // `Box<[u8]>` of exactly `len` bytes.
        drop(unsafe { Box::from_raw(slice) });
    }

    /// Canonicalises UTF-8 at `ptr`/`len`.
    ///
    /// Returns a packed pointer/length — the pointer in the high 32 bits and the
    /// length in the low 32 — for a newly allocated UTF-8 URL, or `0` when the
    /// input is not a web URL. The caller owns the result and releases it with
    /// [`urlcanon_free`].
    ///
    /// # Safety
    ///
    /// `ptr`/`len` must describe a readable buffer.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn urlcanon_canonicalize(ptr: *const u8, len: usize) -> u64 {
        // SAFETY: guaranteed by the caller.
        let slice = unsafe { std::slice::from_raw_parts(ptr, len) };
        let Ok(raw) = std::str::from_utf8(slice) else {
            return 0;
        };
        match canonicalize(raw) {
            Some(text) => {
                let mut bytes = text.into_bytes().into_boxed_slice();
                let out_len = bytes.len();
                let out_ptr = bytes.as_mut_ptr();
                std::mem::forget(bytes);
                (u64::from(out_ptr as u32) << 32) | u64::from(out_len as u32)
            }
            None => 0,
        }
    }
}

/// The JNI surface for the Android client (`dev.mem2.android.data.UrlCanon`),
/// built only by `scripts/build-android-urlcanon.sh` into the per-ABI
/// `liburlcanon.so` files committed under `android/app/src/main/jniLibs/`.
/// One function, mirroring the WASM entry point's contract: canonical form,
/// or null (an empty `JString`) for anything that is not a web URL.
#[cfg(feature = "jni")]
mod android_jni {
    use jni::JNIEnv;
    use jni::objects::{JObject, JString};

    use super::canonicalize;

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_dev_mem2_android_data_UrlCanon_canonicalizeNative<'local>(
        mut env: JNIEnv<'local>,
        _this: JObject<'local>,
        raw: JString<'local>,
    ) -> JString<'local> {
        let Ok(input) = env.get_string(&raw).map(String::from) else {
            return JString::default();
        };
        match canonicalize(&input) {
            Some(text) => env.new_string(text).unwrap_or_default(),
            None => JString::default(),
        }
    }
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
        assert_eq!(canonicalize("mailto:x@example.com"), None);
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
}
