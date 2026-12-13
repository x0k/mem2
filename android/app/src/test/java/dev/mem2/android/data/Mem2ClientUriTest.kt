package dev.mem2.android.data

import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.Json
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/**
 * The parts of [Mem2Client] that build a path with `android.net.Uri`:
 * [Mem2ClientTest] runs on plain JVM stubs, where `Uri.encode` throws, so
 * these need a Robolectric `Context`. What is asserted is the escaping on
 * the wire — ids and filters must not be able to break out of the path or
 * the query — plus the last two response shapes.
 */
@RunWith(RobolectricTestRunner::class)
// Robolectric 4.15.1 has no API-36 (`android-all`) image yet, so the
// highest one it can emulate: the behaviour under test is API-independent.
@Config(sdk = [35])
class Mem2ClientUriTest {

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

    private fun client() = Mem2Client(server.url("/").toString(), "test-token")

    private fun ok(body: String) {
        server.enqueue(MockResponse().setResponseCode(200).setBody(body))
    }

    @Test
    fun latest_urlEncodesASourceFilterThatNeedsIt() {
        ok("""{"documents":[],"limit":20,"offset":0}""")

        runBlocking { client().latest(limit = 20, offset = 0, sourceType = "web page") }

        val sent = server.takeRequest()
        assertEquals("/api/v1/documents?limit=20&offset=0&source_type=web%20page", sent.path)
        assertEquals("Bearer test-token", sent.headers["Authorization"])
    }

    @Test
    fun latest_omitsASourceFilterThatIsBlank() {
        ok("""{"documents":[],"limit":20,"offset":0}""")

        runBlocking { client().latest(limit = 20, offset = 0, sourceType = "   ") }

        assertEquals("/api/v1/documents?limit=20&offset=0", server.takeRequest().path)
    }

    @Test
    fun document_escapesTheIdAndParsesTheBody() {
        ok(
            """
            {
              "id": "d/1", "seq": 3, "title": "Keystore", "url": null,
              "source_type": "note", "captured_at": "2026-01-02T10:00:00Z",
              "body": "the stored text", "word_count": 3,
              "categories": [{"kind":"tech","label":"Tech"}]
            }
            """.trimIndent(),
        )

        val doc = runBlocking { client().document("d/1") }

        // The id is a path segment, so its slash must stay encoded.
        assertEquals("/api/v1/documents/d%2F1", server.takeRequest().path)
        assertEquals("d/1", doc.id)
        assertEquals(3L, doc.seq)
        assertEquals("the stored text", doc.body)
        assertEquals(3, doc.word_count)
        assertEquals(listOf(Category("tech", "Tech")), doc.categories)
    }

    @Test
    fun document_reportsRetainedBodiesAsNull() {
        // Retention has dropped the text: the field is present but null,
        // and the detail screen has to show that rather than fail.
        ok("""{"id":"d2","seq":4,"source_type":"web","captured_at":"x","body":null}""")

        val doc = runBlocking { client().document("d2") }

        server.takeRequest()
        assertNull(doc.body)
    }
}
