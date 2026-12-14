package dev.mem2.android.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import dev.mem2.android.R
import dev.mem2.android.data.Category
import dev.mem2.android.data.SOURCE_TYPES

@Composable
fun SourceTypeChips(
    selected: String?,
    onSelect: (String?) -> Unit,
    modifier: Modifier = Modifier,
    includeAll: Boolean = true,
) {
    LazyRow(
        modifier = modifier,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        if (includeAll) {
            item(key = "all") {
                FilterChip(
                    selected = selected == null,
                    onClick = { onSelect(null) },
                    label = { Text(stringResource(R.string.source_all)) },
                )
            }
        }
        items(SOURCE_TYPES, key = { it }) { type ->
            FilterChip(
                selected = selected == type,
                onClick = { onSelect(type) },
                label = { Text(sourceTypeLabel(type)) },
            )
        }
    }
}

/** Localized display label for a wire `source_type` value. */
@Composable
fun sourceTypeLabel(type: String): String = when (type) {
    "note" -> stringResource(R.string.source_note)
    "web" -> stringResource(R.string.source_web)
    "video" -> stringResource(R.string.source_video)
    "document" -> stringResource(R.string.source_document)
    "other" -> stringResource(R.string.source_other)
    else -> type
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun CategoryChips(categories: List<Category>, modifier: Modifier = Modifier) {
    if (categories.isEmpty()) return
    FlowRow(
        modifier = modifier,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        categories.forEach { category ->
            // Labels, not actions: chips that look tappable but do
            // nothing read as unfinished, so render them inert.
            Surface(
                shape = MaterialTheme.shapes.small,
                color = MaterialTheme.colorScheme.surfaceVariant,
            ) {
                Text(
                    text = category.label,
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp),
                )
            }
        }
    }
}

@Composable
fun MetaLine(text: String, modifier: Modifier = Modifier) {
    Text(
        text = text,
        style = MaterialTheme.typography.labelSmall,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = modifier,
    )
}

@Composable
fun MatchBadge(matched: String, modifier: Modifier = Modifier) {
    val label = when (matched) {
        "text" -> stringResource(R.string.match_text)
        "semantic" -> stringResource(R.string.match_semantic)
        "both" -> stringResource(R.string.match_both)
        else -> matched
    }
    Surface(
        shape = MaterialTheme.shapes.extraSmall,
        color = MaterialTheme.colorScheme.secondaryContainer,
        modifier = modifier,
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.labelSmall,
            color = MaterialTheme.colorScheme.onSecondaryContainer,
            modifier = Modifier.padding(horizontal = 6.dp, vertical = 2.dp),
        )
    }
}

/** `2026-12-11T09:31:00…` → `2026-12-11`; already-displayable strings pass through. */
fun displayDate(iso: String): String = iso.take(10)
