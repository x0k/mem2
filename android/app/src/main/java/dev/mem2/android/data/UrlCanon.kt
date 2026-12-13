package dev.mem2.android.data

/**
 * The shared `urlcanon` crate (the one Rust implementation behind the
 * extension's WASM and the desktop GUI's rlib), loaded via JNI from the
 * per-ABI `liburlcanon.so` built by `scripts/build-android-urlcanon.sh`.
 *
 * Loading is best-effort: on JVM unit tests (and any runtime without the
 * native library) [canonicalize] returns null and callers fall back to the
 * raw URL text — the same fallback the extension and the GUI proxy use.
 */
object UrlCanon {
    private val available: Boolean = try {
        System.loadLibrary("urlcanon")
        true
    } catch (_: UnsatisfiedLinkError) {
        false
    }

    private external fun canonicalizeNative(raw: String): String?

    /** The canonical URL, or null for anything that is not an http(s) web URL. */
    fun canonicalize(raw: String): String? =
        if (available) canonicalizeNative(raw) else null

    /**
     * The `external_id` a single-part capture posts with the public create:
     * the canonical URL when one can be derived from [url], else the raw
     * trimmed URL text, else null (body-hash identity on the server).
     */
    fun externalIdFor(url: String?): String? {
        val trimmed = url?.trim()?.takeIf { it.isNotEmpty() } ?: return null
        return canonicalize(trimmed) ?: trimmed
    }
}
