package dev.mem2.android.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.res.stringResource
import dev.mem2.android.R
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.mem2.android.data.DocSummary
import dev.mem2.android.data.Hit

private val MODES = listOf(
    "hybrid" to R.string.mode_hybrid,
    "text" to R.string.mode_text,
    "semantic" to R.string.mode_semantic,
)

@Composable
fun SearchScreen(
    state: UiState,
    viewModel: Mem2ViewModel,
    modifier: Modifier = Modifier,
) {
    val keyboard = LocalSoftwareKeyboardController.current
    Column(modifier = modifier.fillMaxSize().padding(horizontal = 16.dp)) {
        OutlinedTextField(
            value = state.query,
            onValueChange = viewModel::onQueryChange,
            label = { Text(stringResource(R.string.search_label)) },
            placeholder = { Text(stringResource(R.string.search_placeholder)) },
            singleLine = true,
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
            keyboardActions = KeyboardActions(
                onSearch = { keyboard?.hide() },
            ),
            modifier = Modifier.fillMaxWidth().padding(top = 12.dp),
        )

        Row(
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            modifier = Modifier.padding(vertical = 8.dp),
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

        if (!state.settings.configured) {
            Column(
                modifier = Modifier.padding(vertical = 24.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Text(
                    text = stringResource(R.string.search_connect_prompt),
                    style = MaterialTheme.typography.bodyMedium,
                )
                Button(onClick = { viewModel.selectTab(Tab.Settings) }) {
                    Text(stringResource(R.string.search_open_settings))
                }
            }
            return@Column
        }

        if (state.degraded) {
            Text(
                text = buildString {
                    append(stringResource(R.string.search_degraded))
                    state.notes.forEach { note ->
                        append("\n"); append(note)
                    }
                },
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.error,
                modifier = Modifier.padding(bottom = 8.dp),
            )
        }

        Box(modifier = Modifier.fillMaxSize()) {
            when {
                state.loadingResults && state.hits.isEmpty() && state.latest.isEmpty() ->
                    CircularProgressIndicator(modifier = Modifier.align(Alignment.Center))

                state.showingLatest && state.latest.isEmpty() && state.query.isBlank() ->
                    Text(
                        text = stringResource(R.string.search_empty_latest),
                        style = MaterialTheme.typography.bodyMedium,
                        modifier = Modifier.align(Alignment.Center).padding(24.dp),
                    )

                state.query.isNotBlank() && !state.showingLatest && state.hits.isEmpty() ->
                    Text(
                        text = stringResource(R.string.search_no_matches, state.query),
                        style = MaterialTheme.typography.bodyMedium,
                        modifier = Modifier.align(Alignment.Center).padding(24.dp),
                    )

                state.showingLatest -> LazyColumn(
                    verticalArrangement = Arrangement.spacedBy(10.dp),
                    modifier = Modifier.fillMaxSize(),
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
                    modifier = Modifier.fillMaxSize(),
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
