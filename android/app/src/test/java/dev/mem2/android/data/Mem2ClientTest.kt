package dev.mem2.android.data

import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.Json
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

/**
 * [Mem2Client] against a local MockWebServer: what actually goes on the
 * wire (method, path, query, headers, body) and how answers come back.
 *
 * MockWebServer rather than the JDK's `com.sun.net.httpserver`: AGP
 * compiles unit tests against the android.jar stubs, which do not export
 * that module. It is `testImplementation` only, so the APK still ships no
 * HTTP library (the client stays on `HttpURLConnection`).
 *
 * `Uri.encode` (in `latest`/`document`) is an android.jar stub that throws
 * off-device, so this class only takes the routes that encode nothing; the
 * escaped ones are in [Mem2ClientUriTest].
 */
class Mem2ClientTest {

    private lateinit var server: MockWebServer

    private val json = Json { ignoreUnknownKeys = true }

    @Before
    fun startServer() {
        server = MockWebServer()
        server.start()
    }

    @After
    fun stopServer() {
        server.shutdown()
    }

    private fun client(token: String = "test-token") = Mem2Client(server.url("/").toString(), token)

    private fun enqueue(status: Int, body: String) {
        server.enqueue(MockResponse().setResponseCode(status).setBody(body))
    }

    private fun ok(body: String) = enqueue(200, body)

    /** The next request the client made; MockWebServer hands them out in order. */
    private fun take(): RecordedRequest = server.takeRequest()

    // -- search ---------------------------------------------------------------

    @Test
    fun search_postsJsonToTheSearchEndpointWithTheBearerToken() {
        ok(
            """
            {
              "query": "keystore",
              "mode": "hybrid",
              "limit": 30,
              "offset": 0,
              "took_ms": 12,
              "degraded": true,
              "total": 2,
              "notes": ["semantic leg unavailable"],
              "results": [
                {
                  "document_id": "d1", "seq": 7, "title": "Android keystore",
                  "url": null, "domain": null, "source_type": "note",
                  "captured_at": "2026-01-02T10:00:00Z", "matched": "both",
                  "score": 0.91, "snippet": "…the keystore…", "summary": null,
                  "categories": [{"kind":"tech","label":"Tech"}], "distance": 0.11,
                  "a_field_the_app_does_not_know": 1
                },
                {
                  "document_id": "d2", "seq": 8, "title": null,
                  "source_type": "web", "captured_at": "2026-01-03T10:00:00Z",
                  "matched": "text", "score": 0.4
                }
              ]
            }
            """.trimIndent(),
        )

        val response = runBlocking { client().search("keystore", "hybrid", 30, 0) }

        val sent = take()
        assertEquals("POST", sent.method)
        assertEquals("/api/v1/search", sent.path)
        assertEquals("Bearer test-token", sent.headers["Authorization"])
        assertEquals("application/json", sent.headers["Accept"])
        assertEquals("application/json; charset=utf-8", sent.headers["Content-Type"])
        assertTrue((sent.headers["User-Agent"] ?: "").startsWith("mem2-android/"))
        assertNull(sent.headers["Idempotency-Key"])
        assertEquals(
            SearchRequestBody(q = "keystore", mode = "hybrid", limit = 30, offset = 0),
            json.decodeFromString<SearchRequestBody>(sent.body.readUtf8()),
        )

        assertEquals("keystore", response.query)
        assertEquals(2, response.total)
        assertTrue(response.degraded)
        assertEquals(listOf("semantic leg unavailable"), response.notes)
        assertEquals(2, response.results.size)
        val hit = response.results[0]
        assertEquals("d1", hit.document_id)
        assertEquals(7L, hit.seq)
        assertEquals("Android keystore", hit.title)
        assertEquals("both", hit.matched)
        assertEquals(0.91, hit.score, 1e-9)
        assertEquals(listOf(Category("tech", "Tech")), hit.categories)
        assertEquals(0.11, hit.distance!!, 1e-9)
        // Fields the hit omitted fall back to the data-class defaults.
        assertEquals("", response.results[1].snippet)
        assertNull(response.results[1].summary)
        assertEquals(0.0, response.results[1].distance ?: 0.0, 1e-9)
    }

    @Test
    fun search_bodyCarriesTheSourceFilterOnlyWhenOneIsSet() {
        ok("""{"total":0,"results":[]}""")
        runBlocking { client().search("q", "text", 10, 0, sourceType = "note") }
        assertEquals(
            SearchRequestBody(q = "q", mode = "text", limit = 10, offset = 0, source_type = "note"),
            json.decodeFromString<SearchRequestBody>(take().body.readUtf8()),
        )

        ok("""{"total":0,"results":[]}""")
        runBlocking { client().search("q", "text", 10, 0, sourceType = "   ") }
        assertNull(json.decodeFromString<SearchRequestBody>(take().body.readUtf8()).source_type)
    }

    // -- latest ---------------------------------------------------------------

    @Test
    fun latest_getsLimitAndOffsetAsQueryAndParsesTheDocumentList() {
        ok(
            """
            {
              "documents": [
                {"id":"d1","seq":7,"title":"Note","source_type":"note",
                 "captured_at":"2026-01-02T10:00:00Z","word_count":12,
                 "categories":[{"kind":"tech","label":"Tech"}]},
                {"id":"d2","seq":8,"title":null,"source_type":"web","domain":"example.org",
                 "captured_at":"2026-01-03T10:00:00Z","updated_at":"2026-01-04T10:00:00Z"}
              ],
              "limit": 20,
              "offset": 40
            }
            """.trimIndent(),
        )

        val response = runBlocking { client().latest(limit = 20, offset = 40) }

        val sent = take()
        assertEquals("GET", sent.method)
        assertEquals("/api/v1/documents?limit=20&offset=40", sent.path)
        assertEquals("", sent.body.readUtf8())
        assertEquals("Bearer test-token", sent.headers["Authorization"])

        assertEquals(2, response.documents.size)
        assertEquals("d1", response.documents[0].id)
        assertEquals(12, response.documents[0].word_count)
        assertEquals("", response.documents[0].updated_at) // key absent -> default
        assertEquals(listOf(Category("tech", "Tech")), response.documents[0].categories)
        assertEquals("example.org", response.documents[1].domain)
        assertNull(response.documents[1].title)
        assertEquals(20, response.limit)
        assertEquals(40, response.offset)
    }

    // -- capture --------------------------------------------------------------

    @Test
    fun capture_postsOnePartWithThePendingIdAsIdempotencyKeyBase() {
        ok("""{"id":"d9","seq":9,"status":"stored","duplicate":false,"matched_by":"external_id"}""")
        val pending = PendingCapture(
            id = "cap-1",
            body = "a short note",
            title = "Short",
            url = null,
            source_type = "note",
            created_at_ms = 1_700_000_000_000,
        )

        runBlocking { client().capture(pending) }

        val sent = take()
        assertEquals("POST", sent.method)
        assertEquals("/api/v1/documents", sent.path)
        assertEquals("cap-1#p1", sent.headers["Idempotency-Key"])
        assertEquals("Bearer test-token", sent.headers["Authorization"])
        val input = json.decodeFromString<CaptureInput>(sent.body.readUtf8())
        assertEquals("a short note", input.body)
        assertEquals("Short", input.title)
        assertEquals("note", input.source_type)
        // No URL to key on: the server falls back to a body hash.
        assertNull(input.external_id)
    }

    @Test
    fun capture_keysASinglePartOnTheTrimmedUrlSoAnEditUpdatesTheSameMemory() {
        ok("""{"id":"d10","seq":10,"status":"updated","duplicate":true,"matched_by":"external_id"}""")
        val pending = PendingCapture(
            id = "cap-2",
            body = "clipped page",
            title = "Page",
            url = "  https://example.org/page  ",
            source_type = "web",
            created_at_ms = 1,
        )

        runBlocking { client().capture(pending) }

        val sent = take()
        assertEquals("cap-2#p1", sent.headers["Idempotency-Key"])
        val input = json.decodeFromString<CaptureInput>(sent.body.readUtf8())
        // No liburlcanon.so on the JVM, so this is the raw trimmed fallback
        // (see UrlCanonTest); canonicalisation itself is covered by the
        // Rust crate's tests.
        assertEquals("https://example.org/page", input.external_id)
        assertEquals("web", input.source_type)
    }

    @Test
    fun capture_splitsAnOverCeilingBodyIntoOneRequestPerPart() {
        val pending = PendingCapture(
            id = "cap-3",
            body = buildString {
                while (toString().toByteArray(Charsets.UTF_8).size <= 700_000) {
                    append("x".repeat(10_000))
                    append("\n\n")
                }
            },
            title = "Long",
            url = "https://example.org/long",
            source_type = "web",
            created_at_ms = 1,
        )
        // splitBody's own arithmetic is ModelsTest's job; here the client
        // just has to make one request per part, in order. Enqueue enough
        // answers for any plausible split (the body is ~700 KB, so ~2 parts).
        repeat(10) {
            ok("""{"id":"d11","seq":11,"status":"stored","duplicate":false,"matched_by":"external_id"}""")
        }

        runBlocking { client().capture(pending) }

        val parts = splitBody(pending.body)
        assertEquals(parts.size, server.requestCount)
        assertTrue("expected several parts", parts.size > 1)

        val requests = (0 until server.requestCount).map { take() }
        val inputs = requests.mapIndexed { index, request ->
            assertEquals("POST", request.method)
            assertEquals("/api/v1/documents", request.path)
            assertEquals("cap-3#p${index + 1}", request.headers["Idempotency-Key"])
            json.decodeFromString<CaptureInput>(request.body.readUtf8()).also { input ->
                assertEquals("Long", input.title)
                assertEquals("web", input.source_type)
                assertEquals(parts[index], input.body)
                // Multi-part captures key on the outbox item, not the URL, and
                // each part gets its own deterministic idempotency key.
                assertEquals("android:cap-3#p${index + 1}", input.external_id)
            }
        }
        // Nothing lost or reordered between the queue and the wire.
        assertEquals(pending.body, inputs.joinToString(separator = "") { it.body })
    }

    // -- checkConnection ------------------------------------------------------

    @Test
    fun checkConnection_probesHealthWithoutAuthThenMeWithAuth() {
        ok("""{"status":"ok"}""")
        ok("""{"key":"test-token","scopes":["capture","search"]}""")

        runBlocking { client().checkConnection() }

        assertEquals(2, server.requestCount)
        val health = server.takeRequest()
        assertEquals("GET", health.method)
        assertEquals("/health", health.path)
        // Unauthenticated on purpose: reachability must not need a key.
        assertNull(health.headers["Authorization"])
        val me = server.takeRequest()
        assertEquals("GET", me.method)
        assertEquals("/api/v1/me", me.path)
        assertEquals("Bearer test-token", me.headers["Authorization"])
    }

    @Test
    fun checkConnection_stopsAtAFailingHealthProbe() {
        enqueue(503, """{"error":"warming up"}""")

        val failure = captureApiException { runBlocking { client().checkConnection() } }
        assertEquals(503, failure.status)
        assertTrue(failure.retryable)
        assertTrue(failure.message.orEmpty().contains("warming up"))
        assertEquals(1, server.requestCount) // /api/v1/me is never asked
    }

    @Test
    fun aBlankTokenSendsNoAuthorizationHeaderAtAll() {
        ok("""{"status":"ok"}""")
        ok("""{"key":""}""")

        runBlocking { client(token = "").checkConnection() }

        server.takeRequest()
        assertNull(server.takeRequest().headers["Authorization"])
    }

    // -- error mapping --------------------------------------------------------

    @Test
    fun nonJsonErrorBodiesBecomeApiExceptionsWithStatusAndServerDetail() {
        enqueue(401, """{"error":"invalid api key"}""")

        val failure = captureApiException { runBlocking { client().search("q", "hybrid", 10, 0) } }
        assertEquals(401, failure.status)
        assertFalse(failure.retryable)
        assertTrue(failure.message.orEmpty().contains("invalid api key"))
    }

    @Test
    fun errorDetailUnquotesAndCapsALongServerBody() {
        enqueue(404, """  "document not found"  """)
        val missing = captureApiException { runBlocking { client().latest(limit = 1, offset = 0) } }
        assertEquals(404, missing.status)
        assertFalse(missing.retryable)
        assertEquals("document not found", missing.message)

        enqueue(500, "e".repeat(1000))
        val boom = captureApiException { runBlocking { client().latest(limit = 1, offset = 0) } }
        assertEquals(500, boom.status)
        assertTrue(boom.retryable)
        assertEquals(300, boom.message.orEmpty().length)
    }

    @Test
    fun throttlingWithAnEmptyBodyIsRetryableAndDoesNotCrash() {
        enqueue(429, "")

        val limited = captureApiException { runBlocking { client().search("q", "hybrid", 10, 0) } }
        assertEquals(429, limited.status)
        assertEquals("", limited.message)
        assertTrue(limited.retryable)
    }

    @Test
    fun aServerUrlWithTrailingSlashesStillResolvesTheApiPaths() {
        ok("""{"status":"ok"}""")
        ok("""{"key":"test-token"}""")

        runBlocking { Mem2Client(server.url("/").toString() + "///", "test-token").checkConnection() }

        assertEquals(2, server.requestCount)
        assertEquals("/health", server.takeRequest().path)
        assertEquals("/api/v1/me", server.takeRequest().path)
    }

    private inline fun captureApiException(block: () -> Unit): ApiException {
        try {
            block()
        } catch (e: ApiException) {
            return e
        }
        throw AssertionError("expected an ApiException, none thrown")
    }
}
