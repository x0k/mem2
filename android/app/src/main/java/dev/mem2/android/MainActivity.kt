package dev.mem2.android

import android.app.SearchManager
import android.content.ActivityNotFoundException
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.Alignment
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.mem2.android.data.extractFirstUrl
import dev.mem2.android.ui.CaptureScreen
import dev.mem2.android.ui.DocumentScreen
import dev.mem2.android.ui.Mem2ViewModel
import dev.mem2.android.ui.SearchScreen
import dev.mem2.android.ui.SettingsScreen
import dev.mem2.android.ui.ShareDraft
import dev.mem2.android.ui.Tab

/**
 * Single-activity app: Search, Capture (text / share / dictation),
 * Settings, and a document detail view are Compose destinations
 * switched by state, so there is no navigation library to bundle.
 * The same activity is the share target (`ACTION_SEND` text/plain),
 * the selection-toolbar target (`ACTION_PROCESS_TEXT`), and the
 * `ACTION_WEB_SEARCH` voice-search target.
 */
class MainActivity : ComponentActivity() {

    private val viewModel: Mem2ViewModel by viewModels()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        handleIntent(intent)
        setContent {
            Mem2Theme {
                Mem2App(viewModel)
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        handleIntent(intent)
    }

    private fun handleIntent(intent: Intent?) {
        when (intent?.action) {
            Intent.ACTION_SEND,
            Intent.ACTION_SEND_MULTIPLE,
            Intent.ACTION_PROCESS_TEXT,
            -> {
                val body = sharedText(intent).trim()
                val subject = intent.getStringExtra(Intent.EXTRA_SUBJECT)?.trim()
                if (body.isBlank()) {
                    // e.g. a stream-only share: v1 captures text, so say so
                    // instead of opening an empty capture silently.
                    viewModel.setError(getString(R.string.error_share_no_text))
                    return
                }
                val url = extractFirstUrl(body)
                viewModel.applyShareDraft(
                    ShareDraft(
                        body = body,
                        title = subject?.takeIf { it.isNotBlank() },
                        url = url,
                        sourceType = if (url != null) "web" else "note",
                    ),
                )
            }

            Intent.ACTION_WEB_SEARCH -> {
                val query = intent.getStringExtra(SearchManager.QUERY) ?: return
                viewModel.selectTab(Tab.Search)
                viewModel.onQueryChange(query)
            }
        }
    }

    private fun sharedText(intent: Intent): String {
        val single = intent.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString()
        if (!single.isNullOrBlank()) return single
        val multi = intent.getStringArrayListExtra(Intent.EXTRA_TEXT)
            ?: intent.getCharSequenceArrayListExtra(Intent.EXTRA_TEXT)?.map { it.toString() }
        return multi?.joinToString("\n\n").orEmpty()
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun Mem2App(viewModel: Mem2ViewModel) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    val context = LocalContext.current
    val snackbarHostState = remember { SnackbarHostState() }

    // Network work (outbox flush + latest load) starts only after the
    // first composition, keeping cold start to process + first frame.
    LaunchedEffect(Unit) { viewModel.onFirstFrame() }

    LaunchedEffect(state.message, state.error) {
        val text = state.error ?: state.message
        if (text != null) {
            snackbarHostState.showSnackbar(text)
            if (state.error != null) viewModel.dismissError() else viewModel.dismissMessage()
        }
    }

    BackHandler(enabled = state.selectedDoc != null) {
        viewModel.closeDocument()
    }

    val docTitle = state.selectedDoc?.let { doc ->
        doc.title?.takeIf { it.isNotBlank() }
            ?: doc.domain?.takeIf { it.isNotBlank() }
            ?: doc.url?.takeIf { it.isNotBlank() }
            ?: stringResource(R.string.untitled)
    }

    Scaffold(
        topBar = {
            TopAppBar(
                title = {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(9.dp),
                    ) {
                        if (state.selectedDoc == null) {
                            Icon(
                                painter = painterResource(R.drawable.ic_launcher_foreground),
                                contentDescription = null,
                                tint = MaterialTheme.colorScheme.onSurface,
                                modifier = Modifier.size(28.dp),
                            )
                        }
                        Text(
                            text = docTitle ?: when (state.tab) {
                                Tab.Search -> stringResource(R.string.tab_search)
                                Tab.Capture -> stringResource(R.string.tab_capture)
                                Tab.Settings -> stringResource(R.string.tab_settings)
                            },
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                },
                navigationIcon = {
                    if (state.selectedDoc != null) {
                        IconButton(onClick = viewModel::closeDocument) {
                            Icon(
                                painter = painterResource(R.drawable.ic_arrow_back),
                                contentDescription = stringResource(R.string.doc_back),
                            )
                        }
                    }
                },
            )
        },
        bottomBar = {
            NavigationBar {
                Tab.entries.forEach { tab ->
                    NavigationBarItem(
                        selected = state.tab == tab && state.selectedDoc == null,
                        onClick = { viewModel.selectTab(tab) },
                        icon = {
                            // Hand-drawn vector glyphs instead of an icon
                            // library dependency (see res/drawable/ic_tab_*).
                            Icon(
                                painter = painterResource(
                                    when (tab) {
                                        Tab.Search -> R.drawable.ic_tab_search
                                        Tab.Capture -> R.drawable.ic_tab_capture
                                        Tab.Settings -> R.drawable.ic_tab_settings
                                    },
                                ),
                                contentDescription = null,
                            )
                        },
                        label = {
                            Text(
                                when (tab) {
                                    Tab.Capture ->
                                        if (state.pendingCount > 0) {
                                            stringResource(
                                                R.string.tab_capture_pending,
                                                stringResource(R.string.tab_capture),
                                                state.pendingCount,
                                            )
                                        } else {
                                            stringResource(R.string.tab_capture)
                                        }

                                    Tab.Search -> stringResource(R.string.tab_search)
                                    Tab.Settings -> stringResource(R.string.tab_settings)
                                },
                            )
                        },
                    )
                }
            }
        },
        snackbarHost = { SnackbarHost(snackbarHostState) },
    ) { padding ->
        val modifier = Modifier.padding(padding)
        when {
            state.selectedDoc != null -> DocumentScreen(
                state = state,
                viewModel = viewModel,
                onOpenUrl = { url ->
                    try {
                        context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)))
                    } catch (e: ActivityNotFoundException) {
                        viewModel.setError(context.getString(R.string.error_no_browser))
                    }
                },
                modifier = modifier,
            )

            state.tab == Tab.Search -> SearchScreen(state, viewModel, modifier)
            state.tab == Tab.Capture -> CaptureScreen(state, viewModel, modifier)
            state.tab == Tab.Settings -> SettingsScreen(state, viewModel, modifier)
        }
    }
}

@Composable
private fun Mem2Theme(content: @Composable () -> Unit) {
    val context = LocalContext.current
    val dark = isSystemInDarkTheme()
    val scheme = when {
        android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.S ->
            if (dark) dynamicDarkColorScheme(context) else dynamicLightColorScheme(context)

        // Pre-dynamic fallback schemes mirror the shared web palette
        // (ui/src/lib/tokens.css) instead of an unrelated teal, so the
        // app looks like the same product on older Android versions.
        dark -> darkColorScheme(
            primary = Color(0xFF7FB4FF),
            onPrimary = Color(0xFF101014),
            secondary = Color(0xFF9A9AA8),
            onSecondary = Color(0xFF101014),
            secondaryContainer = Color(0xFF243650),
            onSecondaryContainer = Color(0xFFE6E6EC),
            background = Color(0xFF101014),
            onBackground = Color(0xFFE6E6EC),
            surface = Color(0xFF17171D),
            onSurface = Color(0xFFE6E6EC),
            surfaceVariant = Color(0xFF1D1D26),
            onSurfaceVariant = Color(0xFF9A9AA8),
            outline = Color(0xFF26262F),
            outlineVariant = Color(0xFF26262F),
            error = Color(0xFFFF9A9A),
            onError = Color(0xFF101014),
        )

        else -> lightColorScheme(
            primary = Color(0xFF1C63D8),
            onPrimary = Color.White,
            secondary = Color(0xFF5D5D6E),
            onSecondary = Color.White,
            secondaryContainer = Color(0xFFD9E6FD),
            onSecondaryContainer = Color(0xFF17171D),
            background = Color(0xFFF4F4F6),
            onBackground = Color(0xFF17171D),
            surface = Color.White,
            onSurface = Color(0xFF17171D),
            surfaceVariant = Color(0xFFE9E9EF),
            onSurfaceVariant = Color(0xFF5D5D6E),
            outline = Color(0xFFD6D6DF),
            outlineVariant = Color(0xFFD6D6DF),
            error = Color(0xFFBB1D1D),
            onError = Color.White,
        )
    }
    MaterialTheme(colorScheme = scheme, content = content)
}
