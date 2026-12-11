package dev.mem2.android.data

import kotlinx.serialization.Serializable

/** The server's closed `source_type` set (`server/src/capture.rs`). */
val SOURCE_TYPES = listOf("note", "web", "video", "document", "other")

@Serializable
data class Category(
    val kind: String,
    val label: String,
)

@Serializable
data class Hit(
    val document_id: String,
    val seq: Long,
    val title: String? = null,
    val url: String? = null,
    val domain: String? = null,
    val source_type: String,
    val captured_at: String,
    /** `text`, `semantic` or `both` — which search legs found it. */
    val matched: String,
    val score: Double,
    val snippet: String = "",
    val summary: String? = null,
    val categories: List<Category> = emptyList(),
    val distance: Double? = null,
)

@Serializable
data class SearchRequestBody(
    val q: String,
    val mode: String,
    val limit: Int,
    val offset: Int,
    val source_type: String? = null,
)

@Serializable
data class SearchResponse(
    val query: String = "",
    val mode: String = "",
    val limit: Int = 0,
    val offset: Int = 0,
    val took_ms: Long = 0,
    val degraded: Boolean = false,
    val total: Int = 0,
    val notes: List<String> = emptyList(),
    val results: List<Hit> = emptyList(),
)

@Serializable
data class DocSummary(
    val id: String,
    val seq: Long,
    val title: String? = null,
    val url: String? = null,
    val domain: String? = null,
    val source_type: String,
    val captured_at: String,
    val updated_at: String = "",
    val summary: String? = null,
    val word_count: Int = 0,
    val categories: List<Category> = emptyList(),
)

@Serializable
data class ListDocumentsResponse(
    val documents: List<DocSummary> = emptyList(),
    val limit: Int = 0,
    val offset: Int = 0,
)

@Serializable
data class DocBody(
    val id: String,
    val seq: Long,
    val title: String? = null,
    val url: String? = null,
    val domain: String? = null,
    val source_type: String,
    val captured_at: String,
    val summary: String? = null,
    /** Null once retention has retired the stored text. */
    val body: String? = null,
    val word_count: Int = 0,
    val categories: List<Category> = emptyList(),
)

@Serializable
data class CaptureInput(
    val body: String,
    val title: String? = null,
    val url: String? = null,
    val source_type: String = "note",
    val external_id: String? = null,
)

@Serializable
data class CaptureResult(
    val id: String,
    val seq: Long,
    val status: String,
    val duplicate: Boolean = false,
    val matched_by: String = "",
)

/** One queued capture in the outbox, exactly as the user wrote it. */
@Serializable
data class PendingCapture(
    val id: String,
    val body: String,
    val title: String? = null,
    val url: String? = null,
    val source_type: String = "note",
    val created_at_ms: Long,
)

private val URL_REGEX = Regex("""https?://[^\s<>"']+""")

/** First http(s) URL in shared text, with trailing sentence punctuation trimmed. */
fun extractFirstUrl(text: String): String? =
    URL_REGEX.find(text)?.value?.trimEnd('.', ',', ';', ':', ')', ']', '}', '"', '\'')

/**
 * Split an over-ceiling body into parts under [maxBytes] of UTF-8,
 * preferring paragraph, then line boundaries — the same scheme the
 * desktop collector uses (`collector/src/client.rs`), so a long
 * pasted page captures as `#p1`, `#p2`, … instead of failing on the
 * server's 1 MiB default ceiling.
 */
fun splitBody(body: String, maxBytes: Int = 700_000): List<String> {
    if (body.toByteArray(Charsets.UTF_8).size <= maxBytes) return listOf(body)
    val parts = mutableListOf<String>()
    var rest = body
    while (rest.toByteArray(Charsets.UTF_8).size > maxBytes) {
        // Largest char index whose UTF-8 encoding still fits the cap.
        var bytes = 0
        var limit = 0
        var i = 0
        while (i < rest.length) {
            val cp = rest.codePointAt(i)
            val size = when {
                cp < 0x80 -> 1
                cp < 0x800 -> 2
                cp < 0x10000 -> 3
                else -> 4
            }
            if (bytes + size > maxBytes) break
            bytes += size
            i += Character.charCount(cp)
            limit = i
        }
        val head = rest.substring(0, limit)
        val cut = head.lastIndexOf("\n\n").takeIf { it > maxBytes / 4 }?.plus(2)
            ?: head.lastIndexOf('\n').takeIf { it >= 0 }?.plus(1)
            ?: limit
        parts += rest.substring(0, cut.coerceAtLeast(1))
        rest = rest.substring(cut.coerceAtLeast(1))
    }
    if (rest.isNotEmpty()) parts += rest
    return parts
}
