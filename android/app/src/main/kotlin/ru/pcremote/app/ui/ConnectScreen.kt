package ru.pcremote.app.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Link
import androidx.compose.material.icons.filled.QrCodeScanner
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import ru.pcremote.app.R
import ru.pcremote.app.net.ConnectionState
import ru.pcremote.app.net.PairingInfo
import ru.pcremote.app.net.parsePairingUri

/** Asks for the PC address, then starts the connection with the saved pairing. */
@Composable
fun ConnectScreen(
    state: UiState,
    modifier: Modifier = Modifier,
    onConnect: (host: String, port: String) -> Unit,
    onPair: (PairingInfo) -> Unit,
) {
    var host by rememberSaveable(state.settings) { mutableStateOf(state.settings.host) }
    var port by rememberSaveable(state.settings) { mutableStateOf(state.settings.port.toString()) }
    var scanning by remember { mutableStateOf(false) }
    var invalidQr by remember { mutableStateOf(false) }
    val focusManager = LocalFocusManager.current
    val connecting = state.connection is ConnectionState.Connecting

    fun submit() {
        focusManager.clearFocus()
        onConnect(host, port)
    }

    Column(
        modifier = modifier
            .fillMaxWidth()
            .verticalScroll(rememberScrollState())
            .padding(horizontal = 24.dp, vertical = 32.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        Text(
            text = stringResource(R.string.connect_title),
            style = MaterialTheme.typography.headlineMedium,
        )
        Text(
            text = stringResource(R.string.connect_subtitle),
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )

        OutlinedButton(
            onClick = { scanning = true },
            modifier = Modifier
                .fillMaxWidth()
                .height(52.dp),
            enabled = !connecting && state.loaded,
        ) {
            Icon(
                imageVector = Icons.Default.QrCodeScanner,
                contentDescription = null,
            )
            Spacer(modifier = Modifier.width(8.dp))
            Text(stringResource(R.string.scan_button))
        }

        if (invalidQr) {
            ErrorCard(text = stringResource(R.string.error_invalid_qr))
        }

        OutlinedTextField(
            value = host,
            onValueChange = { host = it },
            modifier = Modifier.fillMaxWidth(),
            label = { Text(stringResource(R.string.host_label)) },
            placeholder = { Text(stringResource(R.string.host_placeholder)) },
            singleLine = true,
            enabled = !connecting,
            keyboardOptions = KeyboardOptions(
                keyboardType = KeyboardType.Uri,
                imeAction = ImeAction.Next,
            ),
        )

        Row(verticalAlignment = Alignment.CenterVertically) {
            OutlinedTextField(
                value = port,
                onValueChange = { port = it.filter(Char::isDigit).take(5) },
                modifier = Modifier.width(140.dp),
                label = { Text(stringResource(R.string.port_label)) },
                singleLine = true,
                enabled = !connecting,
                keyboardOptions = KeyboardOptions(
                    keyboardType = KeyboardType.Number,
                    imeAction = ImeAction.Done,
                ),
                keyboardActions = KeyboardActions(onDone = { submit() }),
            )
            Spacer(modifier = Modifier.width(16.dp))
            Text(
                text = stringResource(R.string.port_hint),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }

        if (state.connection is ConnectionState.Failed) {
            ErrorCard(
                text = connectionFailureText((state.connection as ConnectionState.Failed).reason),
            )
        }

        Button(
            onClick = ::submit,
            modifier = Modifier
                .fillMaxWidth()
                .height(52.dp),
            enabled = !connecting && state.loaded,
        ) {
            if (connecting) {
                CircularProgressIndicator(
                    modifier = Modifier.width(20.dp),
                    strokeWidth = 2.dp,
                    color = MaterialTheme.colorScheme.onPrimary,
                )
                Spacer(modifier = Modifier.width(12.dp))
                Text(stringResource(R.string.connecting))
            } else {
                Icon(
                    imageVector = Icons.Default.Link,
                    contentDescription = null,
                )
                Spacer(modifier = Modifier.width(8.dp))
                Text(stringResource(R.string.connect_button))
            }
        }

        Text(
            text = if (state.settings.fingerprint.isBlank()) {
                stringResource(R.string.host_hint)
            } else {
                stringResource(R.string.fingerprint_hint, state.settings.fingerprint.take(16))
            },
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )

        if (scanning) {
            QrScannerDialog(
                onResult = { value ->
                    scanning = false
                    val info = try {
                        parsePairingUri(value)
                    } catch (_: IllegalArgumentException) {
                        invalidQr = true
                        null
                    }
                    if (info != null) {
                        invalidQr = false
                        host = info.host
                        port = info.port.toString()
                        onPair(info)
                    }
                },
                onDismiss = { scanning = false },
            )
        }
    }
}

@Composable
private fun ErrorCard(text: String) {
    Card(
        modifier = Modifier.fillMaxWidth(),
        colors = CardDefaults.cardColors(
            containerColor = MaterialTheme.colorScheme.errorContainer,
            contentColor = MaterialTheme.colorScheme.onErrorContainer,
        ),
    ) {
        Text(
            text = text,
            modifier = Modifier.padding(16.dp),
            style = MaterialTheme.typography.bodyMedium,
        )
    }
}
