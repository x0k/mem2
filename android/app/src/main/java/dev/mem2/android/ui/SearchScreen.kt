package dev.mem2.android.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.Badge
import androidx.compose.material3.BadgedBox
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.mem2.android.R
import dev.mem2.android.data.DocSummary
import dev.mem2.android.data.Hit

private val MODES = listOf(
    "hybrid" to R.string.mode_hybrid,
    "text" to R.string.mode_text,
    "semantic" to R.string.mode_semantic,
)

/**
 * Search is docked at the bottom, above the tab bar, like the omnibox
 * in mobile browsers: results fill the space above it, and the IME
 * pushes the field up instead of covering the newest results.
 */
@Composable
fun SearchScreen(
    state: UiState,
    viewModel: Mem2ViewModel,
    modifier: Modifier = Modifier,
) {
    val keyboard = LocalSoftwareKeyboardController.current
    val density = LocalDensity.current
    // The capture button's height is measured from the field itself
    // (see the row below) rather than guessed: neither layout
    // constraints nor intrinsic sizing line the two up reliably.
    // The initial value is the field's laid-out height with a label
    // (56dp visual border + the 8dp M3 label inset above it).
    var fieldHeight by remember { mutableStateOf(64.dp) }
    Column(
        modifier = modifier
            .fillMaxSize()
            .padding(horizontal = 16.dp)
            .imePadding(),
    ) {
        Box(modifier = Modifier.weight(1f).fillMaxWidth()) {
            when {
                !state.settings.configured -> Column(
                    modifier = Modifier.align(Alignment.Center).padding(24.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    Icon(
                        painter = painterResource(R.drawable.ic_tab_search),
                        contentDescription = null,
                        tint = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.45f),
                        modifier = Modifier.size(44.dp),
                    )
                    Text(
                        text = stringResource(R.string.search_connect_prompt),
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        textAlign = TextAlign.Center,
                    )
                    Button(onClick = { viewModel.selectTab(Tab.Settings) }) {
                        Text(stringResource(R.string.search_open_settings))
                    }
                }

                state.loadingResults && state.hits.isEmpty() && state.latest.isEmpty() ->
                    CircularProgressIndicator(modifier = Modifier.align(Alignment.Center))

                state.showingLatest && state.latest.isEmpty() && state.query.isBlank() ->
                    EmptyState(
                        text = stringResource(R.string.search_empty_latest),
                        modifier = Modifier.align(Alignment.Center),
                    )

                state.query.isNotBlank() && !state.showingLatest && state.hits.isEmpty() ->
                    EmptyState(
                        text = stringResource(R.string.search_no_matches, state.query),
                        modifier = Modifier.align(Alignment.Center),
                    )

                state.showingLatest -> LazyColumn(
                    verticalArrangement = Arrangement.spacedBy(10.dp),
                    modifier = Modifier.fillMaxSize().padding(top = 12.dp),
                ) {
                    items(state.latest, key = { it.id }) { doc ->
                        DocCard(doc) { viewModel.openDocument(doc.id) }
                    }
                    if (!state.endReached) {
                        item {
                            TextButton(
                                onClick = viewModel::loadMore,
                                enabled = !state.loadingResults,
                                modifier = Modifier.fillMaxWidth(),
                            ) { Text(stringResource(R.string.load_more)) }
                        }
                    }
                }

                else -> LazyColumn(
                    verticalArrangement = Arrangement.spacedBy(10.dp),
                    modifier = Modifier.fillMaxSize().padding(top = 12.dp),
                ) {
                    items(state.hits, key = { it.document_id }) { hit ->
                        HitCard(hit) { viewModel.openDocument(hit.document_id) }
                    }
                    if (!state.endReached) {
                        item {
                            TextButton(
                                onClick = viewModel::loadMore,
                                enabled = !state.loadingResults,
                                modifier = Modifier.fillMaxWidth(),
                            ) { Text(stringResource(R.string.load_more)) }
                        }
                    }
                }
            }
            if (state.loadingResults && (state.hits.isNotEmpty() || state.latest.isNotEmpty())) {
                CircularProgressIndicator(modifier = Modifier.align(Alignment.Center))
            }
        }

        if (state.settings.configured && state.degraded) {
            Text(
                text = buildString {
                    append(stringResource(R.string.search_degraded))
                    state.notes.forEach { note ->
                        append("\n"); append(note)
                    }
                },
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.error,
                modifier = Modifier.padding(top = 8.dp),
            )
        }

        Row(
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            modifier = Modifier.padding(top = 8.dp, bottom = 8.dp),
        ) {
            MODES.forEach { (value, label) ->
                FilterChip(
                    selected = state.mode == value,
                    onClick = { viewModel.setMode(value) },
                    label = { Text(stringResource(label)) },
                )
            }
        }

        SourceTypeChips(
            selected = state.sourceFilter,
            onSelect = viewModel::setSourceFilter,
            modifier = Modifier.padding(bottom = 8.dp),
        )

        Row(
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.Top,
            modifier = Modifier.fillMaxWidth().padding(bottom = 12.dp),
        ) {
        OutlinedTextField(
            value = state.query,
            onValueChange = viewModel::onQueryChange,
            label = { Text(stringResource(R.string.search_label)) },
            placeholder = {
                Text(
                    text = stringResource(R.string.search_placeholder),
                    style = MaterialTheme.typography.bodySmall,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            },
            leadingIcon = {
                Icon(
                    painter = painterResource(R.drawable.ic_tab_search),
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            },
            trailingIcon = {
                if (state.query.isNotBlank()) {
                    IconButton(onClick = { viewModel.onQueryChange("") }) {
                        Icon(
                            painter = painterResource(R.drawable.ic_close),
                            contentDescription = stringResource(R.string.search_clear),
                        )
                    }
                }
            },
            singleLine = true,
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
            keyboardActions = KeyboardActions(
                onSearch = { keyboard?.hide() },
            ),
            modifier = Modifier
                .weight(1f)
                .onSizeChanged { fieldHeight = with(density) { it.height.toDp() } },
        )

        // Plain box button (no Button/IconButton min-size layout
        // wrappers to offset it), sized to the field's *visual*
        // border rather than its layout box: the M3 text field
        // reserves an 8dp inset above the border for the floating
        // label (measured from a device screenshot: the layout is
        // 64dp, the border 56dp, bottoms flush), so the box starts
        // 8dp down and is 8dp shorter than the measured layout.
        Box(
            modifier = Modifier
                .width(56.dp)
                .padding(top = 8.dp)
                .height((fieldHeight - 8.dp).coerceAtLeast(0.dp))
                .clip(MaterialTheme.shapes.extraSmall)
                .background(MaterialTheme.colorScheme.primary)
                .clickable(role = Role.Button) { viewModel.selectTab(Tab.Capture) },
            contentAlignment = Alignment.Center,
        ) {
            BadgedBox(
                badge = {
                    if (state.pendingCount > 0) {
                        Badge { Text(state.pendingCount.toString()) }
                    }
                },
            ) {
                Icon(
                    painter = painterResource(R.drawable.ic_tab_capture),
                    contentDescription = stringResource(R.string.tab_capture),
                    tint = MaterialTheme.colorScheme.onPrimary,
                )
            }
        }
        }
    }
}

@Composable
private fun EmptyState(text: String, modifier: Modifier = Modifier) {
    Column(
        modifier = modifier.padding(24.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Icon(
            painter = painterResource(R.drawable.ic_tab_search),
            contentDescription = null,
            tint = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.45f),
            modifier = Modifier.size(44.dp),
        )
        Spacer(Modifier.height(12.dp))
        Text(
            text = text,
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            textAlign = TextAlign.Center,
        )
    }
}

@Composable
private fun HitCard(hit: Hit, onClick: () -> Unit) {
    Card(modifier = Modifier.fillMaxWidth().clickable(onClick = onClick)) {
        Column(modifier = Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Row(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.Top,
            ) {
                Text(
                    text = hit.title?.takeIf { it.isNotBlank() }
                        ?: hit.domain?.takeIf { it.isNotBlank() }
                        ?: hit.url?.takeIf { it.isNotBlank() }
                        ?: stringResource(R.string.untitled),
                    style = MaterialTheme.typography.titleSmall,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                MatchBadge(hit.matched)
            }
            MetaLine(
                listOfNotNull(
                    hit.domain,
                    hit.source_type,
                    displayDate(hit.captured_at),
                ).joinToString(" · "),
            )
            val preview = hit.snippet.takeIf { it.isNotBlank() } ?: hit.summary
            if (!preview.isNullOrBlank()) {
                Text(
                    text = preview,
                    style = MaterialTheme.typography.bodyMedium,
                    maxLines = 4,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            CategoryChips(hit.categories)
        }
    }
}

@Composable
private fun DocCard(doc: DocSummary, onClick: () -> Unit) {
    Card(modifier = Modifier.fillMaxWidth().clickable(onClick = onClick)) {
        Column(modifier = Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Text(
                text = doc.title?.takeIf { it.isNotBlank() }
                    ?: doc.domain?.takeIf { it.isNotBlank() }
                    ?: doc.url?.takeIf { it.isNotBlank() }
                    ?: stringResource(R.string.untitled),
                style = MaterialTheme.typography.titleSmall,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
            MetaLine(
                listOfNotNull(
                    doc.domain,
                    doc.source_type,
                    displayDate(doc.captured_at),
                ).joinToString(" · "),
            )
            if (!doc.summary.isNullOrBlank()) {
                Text(
                    text = doc.summary,
                    style = MaterialTheme.typography.bodyMedium,
                    maxLines = 3,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            CategoryChips(doc.categories)
        }
    }
}
