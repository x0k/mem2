package dev.mem2.android.data

import android.net.Uri
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL

/** An HTTP error answer from the server (as opposed to a network failure). */
class ApiException(val status: Int, message: String) : Exception(message) {
    /** Worth retrying later: throttling or a server-side problem. */
    val retryable: Boolean get() = status == 429 || status >= 500
}

/**
 * Minimal client for the mem2 HTTP API, on the platform stack only
 * (`HttpURLConnection`) to keep the APK free of an HTTP library.
 * All calls are bearer-token authenticated, like the collector and
 * the browser extension; API keys can capture/search but cannot mint
 * other keys, which stays a web-app operation.
 */
class Mem2Client(
    serverUrl: String,
    private val token: String,
) {
    private val base = serverUrl.trimEnd('/')

    private val json = Json {
        ignoreUnknownKeys = true
        encodeDefaults = true
    }

    suspend fun search(
        query: String,
        mode: String,
        limit: Int,
        offset: Int,
        sourceType: String? = null,
    ): SearchResponse {
        val body = json.encodeToString(
            SearchRequestBody(
                q = query,
                mode = mode,
                limit = limit,
                offset = offset,
                source_type = sourceType?.takeIf { it.isNotBlank() },
            ),
        )
        return json.decodeFromString(request("POST", "/api/v1/search", body))
    }

    suspend fun latest(limit: Int, offset: Int, sourceType: String? = null): ListDocumentsResponse {
        val filter = sourceType?.takeIf { it.isNotBlank() }
            ?.let { "&source_type=${Uri.encode(it)}" }
            .orEmpty()
        val text = request("GET", "/api/v1/documents?limit=$limit&offset=$offset$filter")
        return json.decodeFromString(text)
    }

    suspend fun document(id: String): DocBody {
        val text = request("GET", "/api/v1/documents/${Uri.encode(id)}")
        return json.decodeFromString(text)
    }

    /**
     * Post one queued capture. Oversized bodies split into part
     * documents under one `external_id`, each with a deterministic
     * per-part `Idempotency-Key`, so a retry after a lost response
     * replays instead of duplicating — the collector's contract.
     *
     * Single-part captures derive `external_id` client-side from the
     * canonical URL (the shared `urlcanon` crate via JNI, see [UrlCanon]),
     * so re-sharing an edited page updates the same memory.
     */
    suspend fun capture(pending: PendingCapture) {
        val parts = splitBody(pending.body)
        val multi = parts.size > 1
        parts.forEachIndexed { index, part ->
            val payload = json.encodeToString(
                CaptureInput(
                    body = part,
                    title = pending.title,
                    url = pending.url,
                    source_type = pending.source_type,
                    external_id = if (multi) {
                        "android:${pending.id}#p${index + 1}"
                    } else {
                        UrlCanon.externalIdFor(pending.url)
                    },
                ),
            )
            request(
                method = "POST",
                path = "/api/v1/documents",
                body = payload,
                idempotencyKey = "${pending.id}#p${index + 1}",
            )
        }
    }

    /** Probe both reachability (health, unauthenticated) and the token (me). */
    suspend fun checkConnection() {
        request("GET", "/health", authenticated = false)
        request("GET", "/api/v1/me")
    }

    private suspend fun request(
        method: String,
        path: String,
        body: String? = null,
        authenticated: Boolean = true,
        idempotencyKey: String? = null,
    ): String = withContext(Dispatchers.IO) {
        val conn = (URL(base + path).openConnection() as HttpURLConnection).apply {
            requestMethod = method
            connectTimeout = 10_000
            readTimeout = 60_000
            setRequestProperty("Accept", "application/json")
            setRequestProperty("User-Agent", "mem2-android/0.1.0")
            if (authenticated && token.isNotBlank()) {
                setRequestProperty("Authorization", "Bearer $token")
            }
            if (idempotencyKey != null) {
                setRequestProperty("Idempotency-Key", idempotencyKey)
            }
            if (body != null) {
                doOutput = true
                setRequestProperty("Content-Type", "application/json; charset=utf-8")
                outputStream.use { it.write(body.toByteArray(Charsets.UTF_8)) }
            }
        }
        try {
            val status = conn.responseCode
            val text = (if (status in 200..299) conn.inputStream else conn.errorStream)
                ?.bufferedReader(Charsets.UTF_8)?.use { it.readText() }
                ?: ""
            if (status !in 200..299) {
                throw ApiException(status, errorDetail(text))
            }
            text
        } catch (e: IOException) {
            // Unreachable server, DNS, TLS: callers treat this as retryable.
            throw e
        } finally {
            conn.disconnect()
        }
    }

    /** Server error body, trimmed for display; the UI localizes by status. */
    private fun errorDetail(body: String): String =
        body.trim().trim('"').take(300)
}
