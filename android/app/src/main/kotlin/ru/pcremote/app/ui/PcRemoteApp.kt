package ru.pcremote.app.ui

import android.content.Context
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import ru.pcremote.app.R
import ru.pcremote.app.net.ConnectionFailure
import ru.pcremote.app.net.ConnectionState

/** Application root: picks the screen for the current connection state. */
@Composable
fun PcRemoteApp(viewModel: AppViewModel) {
    val state by viewModel.ui.collectAsStateWithLifecycle()
    val reconnecting = state.reconnecting
    val context = LocalContext.current
    val snackbarHostState = remember { SnackbarHostState() }

    LaunchedEffect(viewModel) {
        viewModel.events.collect { event ->
            snackbarHostState.showSnackbar(event.text(context))
        }
    }

    Surface(modifier = Modifier.fillMaxSize()) {
        Scaffold(snackbarHost = { SnackbarHost(snackbarHostState) }) { innerPadding ->
            val contentModifier = Modifier.padding(innerPadding)
            when {
                // A dropped pairing retries itself; the form stays hidden so
                // the address and token are not re-typed for a blink of Wi-Fi.
                !state.loaded -> LoadingScreen(contentModifier)

                reconnecting != null -> ReconnectingScreen(
                    attempt = reconnecting.attempt,
                    modifier = contentModifier,
                    onCancel = viewModel::cancelReconnect,
                )

                // With a saved pairing the app connects on its own, so the
                // connect form must not flash before the control screen.
                state.autoStarting -> LoadingScreen(contentModifier)

                state.connection is ConnectionState.Connected -> ControlScreen(
                    state = state,
                    modifier = contentModifier,
                    onDisconnect = viewModel::disconnect,
                    onVolumeChange = viewModel::setVolume,
                    onMuteChange = viewModel::setMuted,
                    onPower = viewModel::power,
                    onRefresh = viewModel::refreshState,
                    onMouseMove = viewModel::mouseMove,
                    onMouseButton = viewModel::mouseButton,
                    onMouseScroll = viewModel::mouseScroll,
                    onMediaKey = viewModel::mediaKey,
                    onClipboardSend = viewModel::sendClipboard,
                    onClipboardRequest = viewModel::requestClipboard,
                    onKeepAwake = viewModel::setKeepAwake,
                    onKeyboardText = viewModel::sendText,
                    onKeyboardKey = viewModel::pressKey,
                    onSendFile = viewModel::sendFile,
                )

                else -> ConnectScreen(
                    state = state,
                    modifier = contentModifier,
                    onConnect = viewModel::connect,
                    onPair = viewModel::pair,
                )
            }
        }
    }
}

/** Shown while a saved pairing is retried; the user can stop it at any time. */
@Composable
private fun ReconnectingScreen(
    attempt: Int,
    modifier: Modifier,
    onCancel: () -> Unit,
) {
    Box(modifier = modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
        Column(
            modifier = Modifier.padding(horizontal = 32.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            CircularProgressIndicator()
            Text(
                text = stringResource(R.string.reconnecting_title),
                style = MaterialTheme.typography.titleMedium,
                textAlign = TextAlign.Center,
            )
            Text(
                text = stringResource(R.string.reconnecting_attempt, attempt),
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                textAlign = TextAlign.Center,
            )
            TextButton(onClick = onCancel) {
                Text(stringResource(R.string.reconnect_cancel))
            }
        }
    }
}

@Composable
private fun LoadingScreen(modifier: Modifier) {
    Box(modifier = modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
        Column(
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            CircularProgressIndicator()
            Text(
                text = stringResource(R.string.loading),
                style = MaterialTheme.typography.bodyMedium,
                textAlign = TextAlign.Center,
            )
        }
    }
}

private fun UiEvent.text(context: Context): String = when (this) {
    is UiEvent.InvalidInput -> context.getString(
        when (error) {
            InputError.Host -> R.string.error_invalid_host
            InputError.Port -> R.string.error_invalid_port
            InputError.Fingerprint -> R.string.error_missing_fingerprint
        },
    )

    UiEvent.NotConnected -> context.getString(R.string.error_not_connected)

    is UiEvent.ServerError -> context.getString(
        R.string.error_server_message,
        message,
        code,
    )

    UiEvent.FileTooLarge -> context.getString(R.string.error_file_too_large)

    UiEvent.FileReadFailed -> context.getString(R.string.error_file_read)

    is UiEvent.FileSaved -> context.getString(R.string.file_saved, path)

    is UiEvent.FileReceived -> context.getString(R.string.file_received, location)
}

/** Human-readable text for a failed connection. */
@Composable
fun connectionFailureText(failure: ConnectionFailure): String = when (failure) {
    ConnectionFailure.Network -> stringResource(R.string.error_network)
    ConnectionFailure.Unauthorized -> stringResource(R.string.error_unauthorized)
    ConnectionFailure.PairingRejected -> stringResource(R.string.error_pairing_rejected)
    ConnectionFailure.UnsupportedVersion -> stringResource(R.string.error_unsupported_version)
    ConnectionFailure.RateLimited -> stringResource(R.string.error_rate_limited)
    ConnectionFailure.TooManySessions -> stringResource(R.string.error_too_many_sessions)
    ConnectionFailure.MessageTooLarge -> stringResource(R.string.error_message_too_large)
    ConnectionFailure.Closed -> stringResource(R.string.error_closed)
    ConnectionFailure.Certificate -> stringResource(R.string.error_certificate)
    ConnectionFailure.MissingFingerprint -> stringResource(R.string.error_missing_fingerprint)
    is ConnectionFailure.InvalidAddress -> stringResource(
        R.string.error_invalid_address,
        failure.detail,
    )

    is ConnectionFailure.Protocol -> stringResource(R.string.error_protocol, failure.detail)
    is ConnectionFailure.Server -> stringResource(
        R.string.error_server_message,
        failure.message,
        failure.code,
    )
}
