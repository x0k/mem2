package dev.mem2.android.data

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class UrlCanonTest {

    @Test
    fun externalIdFor_noneWhenNoUrl() {
        assertNull(UrlCanon.externalIdFor(null))
        assertNull(UrlCanon.externalIdFor("   "))
    }

    @Test
    fun externalIdFor_trimmedRawFallbackOnJvm() {
        // JVM unit tests have no liburlcanon.so (UnsatisfiedLinkError), so the
        // native canonicaliser answers null and the raw trimmed text is the
        // key — the same fallback the extension and GUI proxy use. The
        // canonicalisation cases themselves are covered by the Rust crate's
        // own tests (urlcanon/src/lib.rs), which this JNI entry forwards to.
        assertEquals(
            "HTTPS://Example.COM/Docs/#frag",
            UrlCanon.externalIdFor("  HTTPS://Example.COM/Docs/#frag  "),
        )
    }
}
