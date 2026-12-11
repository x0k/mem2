package dev.mem2.android.data

import android.content.Context
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import java.io.File

/**
 * On-disk queue of captures the server has not accepted yet, so a
 * share or dictation made with no network (or a restarting server)
 * is retried on the next launch instead of lost — the same contract
 * the browser extension gives queued captures. One small JSON file
 * in app-private storage; capture bodies are ordinary notes, and
 * the stable per-item id doubles as the `Idempotency-Key` base.
 */
class Outbox(context: Context) {
    private val file = File(context.applicationContext.filesDir, "outbox.json")
    private val lock = Any()
    private val json = Json { ignoreUnknownKeys = true }

    suspend fun all(): List<PendingCapture> = withContext(Dispatchers.IO) {
        synchronized(lock) { loadLocked() }
    }

    suspend fun enqueue(item: PendingCapture) = withContext(Dispatchers.IO) {
        synchronized(lock) {
            saveLocked(loadLocked() + item)
        }
        Unit
    }

    suspend fun remove(id: String) = withContext(Dispatchers.IO) {
        synchronized(lock) {
            saveLocked(loadLocked().filterNot { it.id == id })
        }
        Unit
    }

    private fun loadLocked(): List<PendingCapture> {
        if (!file.exists()) return emptyList()
        return try {
            json.decodeFromString<List<PendingCapture>>(file.readText(Charsets.UTF_8))
        } catch (e: Exception) {
            // A corrupt queue must not brick captures: start empty
            // rather than failing every save from here on.
            emptyList()
        }
    }

    private fun saveLocked(items: List<PendingCapture>) {
        val tmp = File(file.parentFile, file.name + ".tmp")
        tmp.writeText(json.encodeToString(items), Charsets.UTF_8)
        check(tmp.renameTo(file) || file.delete().also { tmp.renameTo(file) }) {
            "could not persist outbox"
        }
    }
}
