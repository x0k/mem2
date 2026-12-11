package dev.mem2.android.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import dev.mem2.android.R

@Composable
fun DocumentScreen(
    state: UiState,
    viewModel: Mem2ViewModel,
    onOpenUrl: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val doc = state.selectedDoc ?: return
    Column(
        modifier = modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        TextButton(onClick = viewModel::closeDocument) {
            Text(stringResource(R.string.doc_back))
        }

        Text(
            text = doc.title?.takeIf { it.isNotBlank() }
                ?: doc.domain?.takeIf { it.isNotBlank() }
                ?: doc.url?.takeIf { it.isNotBlank() }
                ?: stringResource(R.string.untitled),
            style = MaterialTheme.typography.headlineSmall,
        )
        MetaLine(
            listOfNotNull(
                doc.domain,
                doc.source_type,
                displayDate(doc.captured_at),
                if (doc.word_count > 0) {
                    pluralStringResource(R.plurals.words_count, doc.word_count, doc.word_count)
                } else {
                    null
                },
            ).joinToString(" · "),
        )
        CategoryChips(doc.categories)

        val url = doc.url?.takeIf { it.isNotBlank() }
        if (url != null) {
            Button(
                onClick = { onOpenUrl(url) },
                modifier = Modifier.fillMaxWidth(),
            ) { Text(stringResource(R.string.doc_open_original)) }
            MetaLine(url)
        }

        if (!doc.summary.isNullOrBlank()) {
            Text(
                text = doc.summary,
                style = MaterialTheme.typography.bodyLarge,
            )
        }
        SelectionContainer {
            val body = doc.body
            Text(
                text = when {
                    !body.isNullOrBlank() -> body
                    !doc.summary.isNullOrBlank() -> body.orEmpty()
                    else -> stringResource(R.string.doc_retired)
                },
                style = MaterialTheme.typography.bodyLarge,
            )
        }
    }
}
