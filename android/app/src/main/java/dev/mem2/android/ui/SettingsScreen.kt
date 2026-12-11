package dev.mem2.android.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.PasswordVisualTransformation
import dev.mem2.android.R
import androidx.compose.ui.unit.dp

@Composable
fun SettingsScreen(
    state: UiState,
    viewModel: Mem2ViewModel,
    modifier: Modifier = Modifier,
) {
    var serverUrl by remember(state.settings.serverUrl) {
        mutableStateOf(state.settings.serverUrl)
    }
    var token by remember(state.settings.token) {
        mutableStateOf(state.settings.token)
    }
    var allowCloudSpeech by remember(state.settings.allowCloudSpeech) {
        mutableStateOf(state.settings.allowCloudSpeech)
    }

    Column(
        modifier = modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Text(
            stringResource(R.string.settings_connection),
            style = MaterialTheme.typography.titleMedium,
        )
        Text(
            text = if (state.settings.configured) {
                stringResource(R.string.settings_connected_to, state.settings.serverUrl)
            } else {
                stringResource(R.string.settings_not_connected)
            },
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )

        OutlinedTextField(
            value = serverUrl,
            onValueChange = { serverUrl = it },
            label = { Text(stringResource(R.string.settings_server_address)) },
            placeholder = { Text(stringResource(R.string.settings_server_placeholder)) },
            singleLine = true,
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri),
            modifier = Modifier.fillMaxWidth(),
        )
        OutlinedTextField(
            value = token,
            onValueChange = { token = it },
            label = { Text(stringResource(R.string.settings_api_key)) },
            placeholder = {
                Text(
                    stringResource(
                        if (state.settings.hasToken) {
                            R.string.settings_token_saved
                        } else {
                            R.string.settings_token_placeholder
                        },
                    ),
                )
            },
            singleLine = true,
            visualTransformation = PasswordVisualTransformation(),
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
            modifier = Modifier.fillMaxWidth(),
        )
        Text(
            text = stringResource(R.string.settings_api_key_hint),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )

        val normalized = normalizeServerUrl(serverUrl)
        if (normalized.startsWith("http://") && !isLocalOrPrivateUrl(normalized)) {
            Card(modifier = Modifier.fillMaxWidth()) {
                Text(
                    text = stringResource(R.string.settings_http_warning),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.error,
                    modifier = Modifier.padding(12.dp),
                )
            }
        }

        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Column(modifier = Modifier.weight(1f).padding(end = 12.dp)) {
                Text(
                    stringResource(R.string.settings_allow_cloud),
                    style = MaterialTheme.typography.bodyMedium,
                )
                Text(
                    text = stringResource(R.string.settings_allow_cloud_desc),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            Switch(
                checked = allowCloudSpeech,
                onCheckedChange = { allowCloudSpeech = it },
            )
        }

        Button(
            onClick = { viewModel.saveSettings(serverUrl, token, allowCloudSpeech, test = true) },
            enabled = !state.savingSettings,
            modifier = Modifier.fillMaxWidth(),
        ) {
            if (state.savingSettings) {
                CircularProgressIndicator(modifier = Modifier.padding(end = 8.dp))
            }
            Text(stringResource(R.string.settings_test_save))
        }
        OutlinedButton(
            onClick = { viewModel.saveSettings(serverUrl, token, allowCloudSpeech, test = false) },
            enabled = !state.savingSettings,
            modifier = Modifier.fillMaxWidth(),
        ) { Text(stringResource(R.string.settings_save_no_test)) }

        if (state.settings.configured) {
            TextButton(
                onClick = {
                    token = ""
                    viewModel.forgetToken()
                },
                modifier = Modifier.fillMaxWidth(),
            ) { Text(stringResource(R.string.settings_forget_token)) }
        }

        Text(
            text = stringResource(R.string.settings_https_tip),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}
