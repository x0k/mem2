package dev.mem2.android.ui

import android.app.Application
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import dev.mem2.android.data.ApiException
import dev.mem2.android.data.DocBody
import dev.mem2.android.data.DocSummary
import dev.mem2.android.data.Hit
import dev.mem2.android.data.Mem2Client
import dev.mem2.android.data.Outbox
import dev.mem2.android.R
import dev.mem2.android.data.PendingCapture
import dev.mem2.android.data.Settings
import dev.mem2.android.data.SettingsStore
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.IOException
import java.util.UUID
import java.util.concurrent.atomic.AtomicBoolean

enum class Tab { Search, Capture, Settings }

/** Text handed to the app by a share / process-text intent. */
data class ShareDraft(
    val body: String,
    val title: String? = null,
    val url: String? = null,
    val sourceType: String = "note",
)

data class UiState(
    val settings: Settings = Settings(),
    val tab: Tab = Tab.Search,
    val query: String = "",
    val mode: String = "hybrid",
    val sourceFilter: String? = null,
    val loadingResults: Boolean = false,
    /** Search hits by query; latest docs when the query is blank. */
    val hits: List<Hit> = emptyList(),
    val latest: List<DocSummary> = emptyList(),
    val showingLatest: Boolean = true,
    val total: Int = 0,
    val endReached: Boolean = true,
    val degraded: Boolean = false,
    val notes: List<String> = emptyList(),
    val selectedDoc: DocBody? = null,
    val loadingDoc: Boolean = false,
    val captureBody: String = "",
    val captureTitle: String = "",
    val captureUrl: String = "",
    val captureSource: String = "note",
    val pendingCount: Int = 0,
    val flushing: Boolean = false,
    val savingSettings: Boolean = false,
    val message: String? = null,
    val error: String? = null,
)

class Mem2ViewModel(application: Application) : AndroidViewModel(application) {

    private val settingsStore = SettingsStore(application)
    private val outbox = Outbox(application)

    // Loaded once, without decrypting the token (see SettingsStore.load):
    // cold start must not pay Keystore IPC/crypto on the main thread.
    private val initialSettings = settingsStore.load()

    private val _state = MutableStateFlow(
        UiState(settings = initialSettings).copy(
            tab = if (initialSettings.configured) Tab.Search else Tab.Settings,
        ),
    )
    val state: StateFlow<UiState> = _state.asStateFlow()

    private var searchJob: Job? = null
    private val firstFrameStarted = AtomicBoolean(false)

    init {
        // Only the (small, IO) outbox read here; network work is deferred
        // to onFirstFrame() so it does not compete with the first frame.
        viewModelScope.launch { refreshPendingCount() }
    }

    /** Called by the UI after the first composition settles. */
    fun onFirstFrame() {
        if (!firstFrameStarted.compareAndSet(false, true)) return
        if (!_state.value.settings.configured) return
        viewModelScope.launch {
            flushOutboxSuspend()
            loadLatest(reset = true)
        }
    }

    // -- navigation -----------------------------------------------------

    fun selectTab(tab: Tab) = _state.update { it.copy(tab = tab, selectedDoc = null) }

    fun dismissMessage() = _state.update { it.copy(message = null) }

    fun dismissError() = _state.update { it.copy(error = null) }

    fun setError(text: String) = _state.update { it.copy(error = text) }

    // -- search ----------------------------------------------------------

    fun onQueryChange(query: String) {
        _state.update { it.copy(query = query) }
        searchJob?.cancel()
        searchJob = viewModelScope.launch {
            delay(400)
            runQuery(reset = true)
        }
    }

    fun setMode(mode: String) {
        _state.update { it.copy(mode = mode) }
        runQuery(reset = true)
    }

    fun setSourceFilter(source: String?) {
        _state.update { it.copy(sourceFilter = source) }
        runQuery(reset = true)
    }

    fun loadMore() {
        val s = _state.value
        if (s.loadingResults || s.endReached) return
        if (s.showingLatest) {
            loadLatest(reset = false)
        } else {
            runQuery(reset = false)
        }
    }

    private fun runQuery(reset: Boolean) {
        val s = _state.value
        if (s.query.isBlank()) {
            loadLatest(reset = reset)
            return
        }
        val offset = if (reset) 0 else s.hits.size
        _state.update { it.copy(loadingResults = true, error = null) }
        viewModelScope.launch {
            val client = client() ?: run {
                _state.update {
                    it.copy(
                        loadingResults = false,
                        error = str(R.string.error_connect_first),
                    )
                }
                return@launch
            }
            try {
                val response = client.search(
                    query = s.query.trim(),
                    mode = s.mode,
                    limit = PAGE_SIZE,
                    offset = offset,
                    sourceType = s.sourceFilter,
                )
                _state.update { current ->
                    val merged = if (reset) {
                        response.results
                    } else {
                        val seen = current.hits.map { it.document_id }.toSet()
                        current.hits + response.results.filterNot { it.document_id in seen }
                    }
                    current.copy(
                        loadingResults = false,
                        showingLatest = false,
                        hits = merged,
                        total = response.total,
                        endReached = merged.size >= response.total,
                        degraded = response.degraded,
                        notes = response.notes,
                        latest = emptyList(),
                    )
                }
            } catch (e: Exception) {
                _state.update {
                    it.copy(
                        loadingResults = false,
                        error = describe(e, str(R.string.error_search_failed)),
                    )
                }
            }
        }
    }

    private fun loadLatest(reset: Boolean) {
        val s = _state.value
        val offset = if (reset) 0 else s.latest.size
        _state.update { it.copy(loadingResults = true, error = null) }
        viewModelScope.launch {
            val client = client() ?: run {
                _state.update { it.copy(loadingResults = false) }
                return@launch
            }
            try {
                val response = client.latest(
                    limit = PAGE_SIZE,
                    offset = offset,
                    sourceType = s.sourceFilter,
                )
                _state.update { current ->
                    val merged = if (reset) {
                        response.documents
                    } else {
                        val seen = current.latest.map { it.id }.toSet()
                        current.latest + response.documents.filterNot { it.id in seen }
                    }
                    current.copy(
                        loadingResults = false,
                        showingLatest = true,
                        latest = merged,
                        hits = emptyList(),
                        degraded = false,
                        notes = emptyList(),
                        endReached = response.documents.size < PAGE_SIZE,
                    )
                }
            } catch (e: Exception) {
                _state.update {
                    it.copy(
                        loadingResults = false,
                        error = describe(e, str(R.string.error_latest_failed)),
                    )
                }
            }
        }
    }

    // -- document detail ---------------------------------------------------

    fun openDocument(id: String) {
        _state.update { it.copy(loadingDoc = true, error = null) }
        viewModelScope.launch {
            val client = client() ?: run {
                _state.update {
                    it.copy(
                        loadingDoc = false,
                        error = str(R.string.error_connect_first),
                    )
                }
                return@launch
            }
            try {
                val doc = client.document(id)
                _state.update { it.copy(loadingDoc = false, selectedDoc = doc) }
            } catch (e: Exception) {
                _state.update {
                    it.copy(loadingDoc = false, error = describe(e, str(R.string.error_open_failed)))
                }
            }
        }
    }

    fun closeDocument() = _state.update { it.copy(selectedDoc = null) }

    // -- capture -----------------------------------------------------------

    fun applyShareDraft(draft: ShareDraft) {
        _state.update {
            it.copy(
                tab = Tab.Capture,
                selectedDoc = null,
                captureBody = draft.body,
                captureTitle = draft.title.orEmpty(),
                captureUrl = draft.url.orEmpty(),
                captureSource = draft.sourceType,
                error = null,
            )
        }
    }

    fun setCaptureBody(value: String) = _state.update { it.copy(captureBody = value) }

    fun setCaptureTitle(value: String) = _state.update { it.copy(captureTitle = value) }

    fun setCaptureUrl(value: String) = _state.update { it.copy(captureUrl = value) }

    fun setCaptureSource(value: String) = _state.update { it.copy(captureSource = value) }

    /** Queue the draft locally first, then try to send it right away. */
    fun saveCapture() {
        val s = _state.value
        if (s.captureBody.isBlank()) {
            _state.update { it.copy(error = str(R.string.error_empty_capture)) }
            return
        }
        val pending = PendingCapture(
            id = UUID.randomUUID().toString(),
            body = s.captureBody.trim(),
            title = s.captureTitle.trim().ifBlank { null },
            url = s.captureUrl.trim().ifBlank { null },
            source_type = s.captureSource,
            created_at_ms = System.currentTimeMillis(),
        )
        viewModelScope.launch {
            outbox.enqueue(pending)
            _state.update {
                it.copy(
                    captureBody = "",
                    captureTitle = "",
                    captureUrl = "",
                    error = null,
                )
            }
            refreshPendingCount()
            val sent = flushOutboxSuspend()
            _state.update {
                it.copy(
                    message = if (sent > 0) {
                        str(R.string.msg_saved)
                    } else {
                        str(R.string.msg_saved_queued)
                    },
                )
            }
        }
    }

    /**
     * Send queued captures in order. Stops at the first failure so
     * ordering is preserved; returns how many the server accepted.
     */
    fun flushOutbox() {
        viewModelScope.launch { flushOutboxSuspend() }
    }

    private suspend fun flushOutboxSuspend(): Int {
        val s = _state.value
        if (s.flushing || !s.settings.configured) return 0
        val client = client() ?: return 0
        _state.update { it.copy(flushing = true) }
        var sent = 0
        try {
            for (pending in outbox.all()) {
                try {
                    client.capture(pending)
                    outbox.remove(pending.id)
                    sent += 1
                } catch (e: ApiException) {
                    if (!e.retryable) {
                        _state.update {
                            it.copy(error = describe(e, str(R.string.error_capture_failed)))
                        }
                    } else {
                        _state.update {
                            it.copy(error = str(R.string.error_server_not_answering))
                        }
                    }
                    break
                } catch (e: IOException) {
                    _state.update {
                        it.copy(error = str(R.string.error_server_unreachable_queued))
                    }
                    break
                }
            }
        } finally {
            _state.update { it.copy(flushing = false) }
            refreshPendingCount()
        }
        return sent
    }

    private suspend fun refreshPendingCount() {
        val count = outbox.all().size
        _state.update { it.copy(pendingCount = count) }
    }

    // -- settings ----------------------------------------------------------

    fun saveSettings(serverUrl: String, token: String, allowCloudSpeech: Boolean, test: Boolean) {
        val url = normalizeServerUrl(serverUrl)
        if (url.isBlank()) {
            _state.update { it.copy(error = str(R.string.error_enter_server)) }
            return
        }
        if (token.isBlank() && !_state.value.settings.hasToken) {
            _state.update { it.copy(error = str(R.string.error_enter_token)) }
            return
        }
        _state.update { it.copy(savingSettings = true, error = null) }
        viewModelScope.launch {
            // Blank field + a saved token = keep it (decrypt off-thread here,
            // at save time — never during cold start).
            val resolved = token.trim().ifBlank {
                withContext(Dispatchers.IO) { settingsStore.loadToken() }
            }
            if (resolved.isBlank()) {
                _state.update {
                    it.copy(
                        savingSettings = false,
                        error = str(R.string.error_enter_token),
                    )
                }
                return@launch
            }
            val settings = Settings(url, resolved, allowCloudSpeech)
            try {
                if (test) Mem2Client(url, settings.token).checkConnection()
                settingsStore.save(settings)
                _state.update {
                    it.copy(
                        savingSettings = false,
                        settings = settings,
                        tab = Tab.Search,
                        message = str(R.string.settings_connected_to, settings.serverUrl),
                    )
                }
                flushOutboxSuspend()
                loadLatest(reset = true)
            } catch (e: Exception) {
                _state.update {
                    it.copy(
                        savingSettings = false,
                        error = describe(e, str(R.string.error_connect_failed)),
                    )
                }
            }
        }
    }

    fun forgetToken() {
        viewModelScope.launch {
            val kept = _state.value.settings.copy(token = "", hasToken = false)
            settingsStore.save(kept)
            _state.update {
                it.copy(settings = kept, message = str(R.string.msg_token_removed))
            }
        }
    }

    // -- helpers -------------------------------------------------------------

    /**
     * Build a client, decrypting the stored token on the IO dispatcher
     * at first network use (the startup snapshot carries no secret).
     */
    private suspend fun client(): Mem2Client? {
        val s = _state.value.settings
        if (!s.configured) return null
        val token = s.token.ifBlank {
            withContext(Dispatchers.IO) { settingsStore.loadToken() }
        }
        return if (token.isNotBlank()) Mem2Client(s.serverUrl, token) else null
    }

    private fun str(resId: Int, vararg args: Any): String =
        getApplication<Application>().getString(resId, *args)

    private fun describe(e: Exception, fallback: String): String = when (e) {
        is ApiException -> {
            val detail = e.message.orEmpty()
            when (e.status) {
                401, 403 -> str(R.string.error_token_rejected, e.status, detail)
                404 -> str(R.string.error_not_found, e.status, detail)
                else -> str(R.string.error_http, e.status, detail)
            }
        }

        is IOException -> str(R.string.error_cannot_reach)
        else -> e.message?.takeIf { it.isNotBlank() } ?: fallback
    }

    private companion object {
        const val PAGE_SIZE = 30
    }
}

/** Accept a bare host (`mem2.example`, `192.168.1.10:8799`) by assuming https. */
fun normalizeServerUrl(raw: String): String {
    val trimmed = raw.trim().trimEnd('/')
    if (trimmed.isBlank()) return ""
    return if (trimmed.startsWith("http://") || trimmed.startsWith("https://")) {
        trimmed
    } else {
        "https://$trimmed"
    }
}

/** True for loopback / home-LAN / tailnet hosts where plain HTTP is a deliberate choice. */
fun isLocalOrPrivateUrl(raw: String): Boolean {
    val host = raw.substringAfter("://").substringBefore('/').substringBefore(':').lowercase()
    return host == "localhost" ||
        host.endsWith(".local") ||
        host.endsWith(".lan") ||
        host.endsWith(".ts.net") ||
        host.startsWith("192.168.") ||
        host.startsWith("10.") ||
        host.startsWith("100.") ||
        host.matches(Regex("""172\.(1[6-9]|2\d|3[01])\..*"""))
}
