package dev.mem2.android.ui

import android.Manifest
import android.content.pm.PackageManager
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import dev.mem2.android.R
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat

@Composable
fun CaptureScreen(
    state: UiState,
    viewModel: Mem2ViewModel,
    modifier: Modifier = Modifier,
) {
    val context = LocalContext.current
    var dictating by remember { mutableStateOf(false) }
    var dictationBase by remember { mutableStateOf("") }

    val dictation = remember(context, state.settings.allowCloudSpeech, viewModel) {
        SpeechDictation(
            context = context,
            allowCloudSpeech = state.settings.allowCloudSpeech,
            onPartial = { text -> viewModel.setCaptureBody(dictationBase + text) },
            onFinal = { text ->
                viewModel.setCaptureBody(dictationBase + text)
                dictating = false
            },
            onError = { message ->
                dictating = false
                viewModel.setError(message)
            },
            onListeningChange = { active -> dictating = active },
        )
    }
    DisposableEffect(dictation) {
        onDispose { dictation.destroy() }
    }

    fun startDictation() {
        val current = state.captureBody
        dictationBase = when {
            current.isBlank() -> ""
            current.endsWith(" ") || current.endsWith("\n") -> current
            else -> "$current "
        }
        dictation.start()
    }

    val micPermissionError = stringResource(R.string.capture_mic_permission_error)
    val permissionLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestPermission(),
    ) { granted ->
        if (granted) {
            startDictation()
        } else {
            viewModel.setError(micPermissionError)
        }
    }

    Column(
        modifier = modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        if (state.pendingCount > 0) {
            Card(modifier = Modifier.fillMaxWidth()) {
                Row(
                    modifier = Modifier.padding(12.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    Text(
                        text = pluralStringResource(
                            R.plurals.capture_pending,
                            state.pendingCount,
                            state.pendingCount,
                        ),
                        style = MaterialTheme.typography.bodyMedium,
                        modifier = Modifier.weight(1f),
                    )
                    TextButton(
                        onClick = { viewModel.flushOutbox() },
                        enabled = !state.flushing && state.settings.configured,
                    ) {
                        Text(
                            stringResource(
                                if (state.flushing) R.string.capture_sending else R.string.capture_retry,
                            ),
                        )
                    }
                }
            }
        }

        OutlinedTextField(
            value = state.captureBody,
            onValueChange = viewModel::setCaptureBody,
            label = { Text(stringResource(R.string.capture_note_label)) },
            placeholder = { Text(stringResource(R.string.capture_note_placeholder)) },
            minLines = 6,
            modifier = Modifier.fillMaxWidth(),
        )

        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            if (dictating) {
                Button(onClick = { dictation.stop() }) {
                    Icon(
                        painter = painterResource(R.drawable.ic_stop),
                        contentDescription = null,
                    )
                    Spacer(Modifier.width(8.dp))
                    Text(stringResource(R.string.capture_stop))
                }
                Text(
                    text = stringResource(R.string.capture_listening),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.primary,
                    modifier = Modifier.padding(top = 10.dp),
                )
            } else {
                OutlinedButton(
                    onClick = {
                        val granted = ContextCompat.checkSelfPermission(
                            context,
                            Manifest.permission.RECORD_AUDIO,
                        ) == PackageManager.PERMISSION_GRANTED
                        if (granted) {
                            startDictation()
                        } else {
                            permissionLauncher.launch(Manifest.permission.RECORD_AUDIO)
                        }
                    },
                ) {
                    Icon(painter = painterResource(R.drawable.ic_mic), contentDescription = null)
                    Spacer(Modifier.width(8.dp))
                    Text(stringResource(R.string.capture_dictate))
                }
            }
        }
        Text(
            text = stringResource(R.string.capture_dictate_hint),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )

        OutlinedTextField(
            value = state.captureTitle,
            onValueChange = viewModel::setCaptureTitle,
            label = { Text(stringResource(R.string.capture_title_optional)) },
            singleLine = true,
            modifier = Modifier.fillMaxWidth(),
        )
        OutlinedTextField(
            value = state.captureUrl,
            onValueChange = viewModel::setCaptureUrl,
            label = { Text(stringResource(R.string.capture_link_optional)) },
            placeholder = { Text(stringResource(R.string.capture_url_placeholder)) },
            singleLine = true,
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri),
            modifier = Modifier.fillMaxWidth(),
        )

        Text(
            stringResource(R.string.capture_kind),
            style = MaterialTheme.typography.labelLarge,
        )
        SourceTypeChips(
            selected = state.captureSource,
            onSelect = { type -> viewModel.setCaptureSource(type ?: "note") },
            includeAll = false,
        )

        Button(
            onClick = viewModel::saveCapture,
            enabled = state.captureBody.isNotBlank(),
            modifier = Modifier.fillMaxWidth(),
        ) { Text(stringResource(R.string.capture_save)) }

        if (!state.settings.configured) {
            Text(
                text = stringResource(R.string.capture_not_connected_hint),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}
