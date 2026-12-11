package dev.mem2.android.data

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ModelsTest {

    @Test
    fun extractFirstUrl_trimsSentencePunctuation() {
        assertEquals(
            "https://example.org/post",
            extractFirstUrl("wow, see https://example.org/post."),
        )
    }

    @Test
    fun extractFirstUrl_noneWhenAbsent() {
        assertNull(extractFirstUrl("no links here"))
    }

    @Test
    fun splitBody_shortBodyIsOnePart() {
        assertEquals(listOf("hello"), splitBody("hello", maxBytes = 700_000))
    }

    @Test
    fun splitBody_prefersParagraphsAndKeepsEveryByte() {
        val body = (1..12).joinToString("\n\n") { "paragraph-$it " + "word ".repeat(20) }
        val parts = splitBody(body, maxBytes = 500)
        assertTrue(parts.size > 1)
        assertTrue(parts.all { it.toByteArray(Charsets.UTF_8).size <= 500 })
        assertEquals(body, parts.joinToString(""))
    }

    @Test
    fun splitBody_neverSplitsMultiByteRune() {
        val body = "é".repeat(100)
        val parts = splitBody(body, maxBytes = 7)
        assertTrue(parts.all { it.toByteArray(Charsets.UTF_8).size <= 7 })
        assertEquals(body, parts.joinToString(""))
    }
}
