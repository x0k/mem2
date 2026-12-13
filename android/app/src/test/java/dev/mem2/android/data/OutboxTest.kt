package dev.mem2.android.data

import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.Json
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import java.io.File

/**
 * [Outbox] on a real (Robolectric) `Context`: the queue is one JSON file in
 * app-private storage, so the interesting behaviour — roundtrip, a corrupt
 * file, the atomic tmp+rename — is only visible with a filesystem behind
 * `filesDir`.
 */
@RunWith(RobolectricTestRunner::class)
// Robolectric 4.15.1 has no API-36 (`android-all`) image yet, so the
// highest one it can emulate: the behaviour under test is API-independent.
@Config(sdk = [35])
class OutboxTest {

    private val json = Json { ignoreUnknownKeys = true }

    private lateinit var outbox: Outbox
    private lateinit var file: File

    @Before
    fun setUp() {
        val context = ApplicationProvider.getApplicationContext<android.app.Application>()
        outbox = Outbox(context)
        file = File(context.applicationContext.filesDir, "outbox.json")
        file.delete()
    }

    @After
    fun tearDown() {
        file.delete()
        File(file.parentFile, file.name + ".tmp").delete()
    }

    private fun item(id: String, body: String = "body of $id") = PendingCapture(
        id = id,
        body = body,
        title = "title-$id",
        url = "https://example.org/$id",
        source_type = "note",
        created_at_ms = 1_700_000_000_000L + id.hashCode().toLong(),
    )

    @Test
    fun aFreshOutboxIsEmptyAndWritesNothing() = runBlocking {
        assertEquals(emptyList<PendingCapture>(), outbox.all())
        assertFalse("no file until the first save", file.exists())
    }

    @Test
    fun enqueueThenAllReturnsTheQueueInOrder() = runBlocking {
        outbox.enqueue(item("a"))
        outbox.enqueue(item("b"))

        val queued = outbox.all()
        assertEquals(listOf("a", "b"), queued.map { it.id })
        assertEquals("body of a", queued[0].body)
        assertEquals("title-b", queued[1].title)
        assertEquals("https://example.org/b", queued[1].url)
        assertEquals("note", queued[1].source_type)
    }

    @Test
    fun theQueueSurvivesANewOutboxInstance() = runBlocking {
        outbox.enqueue(item("a"))
        outbox.enqueue(item("b"))

        // Same file, new instance: what a relaunch after a crash sees.
        val reread = Outbox(ApplicationProvider.getApplicationContext()).all()
        assertEquals(listOf("a", "b"), reread.map { it.id })
    }

    @Test
    fun removeTakesOneItemOutOfTheQueue() = runBlocking {
        outbox.enqueue(item("a"))
        outbox.enqueue(item("b"))
        outbox.remove("a")

        assertEquals(listOf("b"), outbox.all().map { it.id })
    }

    @Test
    fun removingAnUnknownIdIsHarmless() = runBlocking {
        outbox.enqueue(item("a"))
        outbox.remove("nope")
        assertEquals(listOf("a"), outbox.all().map { it.id })
    }

    @Test
    fun theFileIsOneJsonArrayOfTheCapturesExactlyAsWritten() = runBlocking {
        outbox.enqueue(item("a", "keep this text"))

        val onDisk = json.decodeFromString<List<PendingCapture>>(file.readText(Charsets.UTF_8))
        assertEquals(1, onDisk.size)
        assertEquals("a", onDisk[0].id)
        assertEquals("keep this text", onDisk[0].body)
        assertEquals("note", onDisk[0].source_type)
        // The item id doubles as the Idempotency-Key base, so it must be there.
        assertTrue(file.readText(Charsets.UTF_8).contains("\"id\":\"a\""))
        assertFalse("tmp file must not survive the rename", File(file.parentFile, file.name + ".tmp").exists())
    }

    @Test
    fun aCorruptQueueStartsEmptyInsteadOfBrickingCaptures() = runBlocking {
        file.writeText("{ this is not valid json")

        assertEquals(emptyList<PendingCapture>(), outbox.all())

        // And a save after that still works, replacing the corrupt file.
        outbox.enqueue(item("a"))
        assertEquals(listOf("a"), outbox.all().map { it.id })
    }

    @Test
    fun aTruncatedJsonArrayAlsoDegradesToEmpty() = runBlocking {
        file.writeText("""[{"id":"a","body":""")

        assertEquals(emptyList<PendingCapture>(), outbox.all())
    }

    @Test
    fun aWellFormedArrayOfOtherObjectsIsNotMistakenForCaptures() = runBlocking {
        // Valid JSON, wrong shape: the queue is unusable, so it is treated
        // as empty rather than crashing the caller.
        file.writeText("""[{"nonsense":1}]""")

        assertEquals(emptyList<PendingCapture>(), outbox.all())
    }
}
