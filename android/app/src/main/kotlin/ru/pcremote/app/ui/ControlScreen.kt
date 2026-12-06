package ru.pcremote.app.ui

import android.content.ClipData
import android.content.ClipboardManager
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Logout
import androidx.compose.material.icons.filled.Bedtime
import androidx.compose.material.icons.filled.ContentCopy
import androidx.compose.material.icons.filled.Download
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.Mouse
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.PowerSettingsNew
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.RestartAlt
import androidx.compose.material.icons.filled.Send
import androidx.compose.material.icons.filled.SkipNext
import androidx.compose.material.icons.filled.SkipPrevious
import androidx.compose.material.icons.filled.Stop
import androidx.compose.material.icons.filled.TouchApp
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material.icons.filled.TvOff
import androidx.compose.material.icons.filled.VolumeOff
import androidx.compose.material.icons.filled.VolumeUp
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilledTonalIconButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Slider
import androidx.compose.material3.Tab
import androidx.compose.material3.TabRow
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import ru.pcremote.app.R
import ru.pcremote.app.net.ConnectionState
import ru.pcremote.app.net.MediaKey
import ru.pcremote.app.net.MouseAction
import ru.pcremote.app.net.MouseButton
import ru.pcremote.app.net.PowerAction
import kotlin.math.roundToInt

/** Volume and power controls for a connected PC. */
@Composable
fun ControlScreen(
    state: UiState,
    modifier: Modifier = Modifier,
    onDisconnect: () -> Unit,
    onVolumeChange: (Int) -> Unit,
    onMuteChange: (Boolean) -> Unit,
    onPower: (PowerAction) -> Unit,
    onRefresh: () -> Unit,
    onMouseMove: (Int, Int) -> Unit,
    onMouseButton: (MouseButton, MouseAction) -> Unit,
    onMouseScroll: (Int) -> Unit,
    onMediaKey: (MediaKey) -> Unit,
    onClipboardSend: (String) -> Unit,
    onClipboardRequest: () -> Unit,
    onKeepAwake: (Boolean) -> Unit,
) {
    val connected = state.connection as? ConnectionState.Connected
    var pendingPower by remember { mutableStateOf<PowerAction?>(null) }
    var tab by rememberSaveable { mutableIntStateOf(0) }

    Column(modifier = modifier.fillMaxSize()) {
        Header(
            title = connected?.serverName ?: stringResource(R.string.control_title_fallback),
            subtitle = connected?.os,
            onRefresh = onRefresh,
            onDisconnect = onDisconnect,
        )

        TabRow(selectedTabIndex = tab) {
            Tab(
                selected = tab == 0,
                onClick = { tab = 0 },
                icon = { Icon(Icons.Default.Tune, contentDescription = null) },
                text = { Text(stringResource(R.string.tab_controls)) },
            )
            Tab(
                selected = tab == 1,
                onClick = { tab = 1 },
                icon = { Icon(Icons.Default.TouchApp, contentDescription = null) },
                text = { Text(stringResource(R.string.tab_touchpad)) },
            )
        }

        if (tab == 0) {
            ControlsTab(
                state = state,
                modifier = Modifier.weight(1f),
                onVolumeChange = onVolumeChange,
                onMuteChange = onMuteChange,
                onPower = { action ->
                    // Locking is harmless and instantly reversible, so it needs
                    // no confirmation dialog.
                    if (action == PowerAction.DisplayOff || action == PowerAction.Lock) {
                        onPower(action)
                    } else {
                        pendingPower = action
                    }
                },
                onMediaKey = onMediaKey,
                onClipboardSend = onClipboardSend,
                onClipboardRequest = onClipboardRequest,
                onKeepAwake = onKeepAwake,
            )
        } else {
            TouchpadTab(
                modifier = Modifier.weight(1f),
                onMouseMove = onMouseMove,
                onMouseButton = onMouseButton,
                onMouseScroll = onMouseScroll,
            )
        }
    }

    pendingPower?.let { action ->
        AlertDialog(
            onDismissRequest = { pendingPower = null },
            title = { Text(stringResource(R.string.power_confirm_title)) },
            text = {
                Text(
                    stringResource(
                        R.string.power_confirm_message,
                        stringResource(action.labelRes()),
                    ),
                )
            },
            confirmButton = {
                TextButton(
                    onClick = {
                        pendingPower = null
                        onPower(action)
                    },
                ) {
                    Text(stringResource(R.string.confirm))
                }
            },
            dismissButton = {
                TextButton(onClick = { pendingPower = null }) {
                    Text(stringResource(R.string.cancel))
                }
            },
        )
    }
}

@Composable
private fun ControlsTab(
    state: UiState,
    modifier: Modifier,
    onVolumeChange: (Int) -> Unit,
    onMuteChange: (Boolean) -> Unit,
    onPower: (PowerAction) -> Unit,
    onMediaKey: (MediaKey) -> Unit,
    onClipboardSend: (String) -> Unit,
    onClipboardRequest: () -> Unit,
    onKeepAwake: (Boolean) -> Unit,
) {
    Column(
        modifier = modifier
            .verticalScroll(rememberScrollState())
            .padding(horizontal = 16.dp, vertical = 8.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        VolumeCard(
            volume = state.volume,
            muted = state.muted,
            onVolumeChange = onVolumeChange,
            onMuteChange = onMuteChange,
        )
        PowerCard(onPower = onPower)
        MediaCard(onMediaKey = onMediaKey, keepAwake = state.keepAwake, onKeepAwake = onKeepAwake)
        ClipboardCard(
            text = state.clipboard,
            onSend = onClipboardSend,
            onRequest = onClipboardRequest,
        )
        Text(
            text = stringResource(R.string.power_hint),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(horizontal = 4.dp),
        )
    }
}

@Composable
private fun TouchpadTab(
    modifier: Modifier,
    onMouseMove: (Int, Int) -> Unit,
    onMouseButton: (MouseButton, MouseAction) -> Unit,
    onMouseScroll: (Int) -> Unit,
) {
    Column(
        modifier = modifier
            .fillMaxSize()
            .padding(horizontal = 16.dp, vertical = 12.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Touchpad(
            onMove = onMouseMove,
            onButton = onMouseButton,
            onScroll = onMouseScroll,
            modifier = Modifier
                .fillMaxWidth()
                .weight(1f),
        )

        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            MouseButton.entries.forEach { button ->
                OutlinedButton(
                    onClick = { onMouseButton(button, MouseAction.Click) },
                    modifier = Modifier
                        .weight(1f)
                        .height(52.dp),
                ) {
                    Icon(
                        imageVector = button.icon(),
                        contentDescription = null,
                    )
                    Spacer(modifier = Modifier.width(6.dp))
                    Text(stringResource(button.labelRes()))
                }
            }
        }
    }
}

private fun MouseButton.labelRes(): Int = when (this) {
    MouseButton.Left -> R.string.mouse_left
    MouseButton.Right -> R.string.mouse_right
    MouseButton.Middle -> R.string.mouse_middle
}

private fun MouseButton.icon(): ImageVector = when (this) {
    MouseButton.Left -> Icons.Default.Mouse
    MouseButton.Middle -> Icons.Default.TouchApp
    MouseButton.Right -> Icons.Default.Mouse
}

@Composable
private fun Header(
    title: String,
    subtitle: String?,
    onRefresh: () -> Unit,
    onDisconnect: () -> Unit,
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(start = 20.dp, end = 8.dp, top = 16.dp, bottom = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(modifier = Modifier.weight(1f)) {
            Text(
                text = title,
                style = MaterialTheme.typography.titleLarge,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            if (!subtitle.isNullOrBlank()) {
                Text(
                    text = subtitle,
                    style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
        IconButton(onClick = onRefresh) {
            Icon(
                imageVector = Icons.Default.Refresh,
                contentDescription = stringResource(R.string.refresh),
            )
        }
        IconButton(onClick = onDisconnect) {
            Icon(
                imageVector = Icons.AutoMirrored.Filled.Logout,
                contentDescription = stringResource(R.string.disconnect),
            )
        }
    }
}

@Composable
private fun VolumeCard(
    volume: Int,
    muted: Boolean,
    onVolumeChange: (Int) -> Unit,
    onMuteChange: (Boolean) -> Unit,
) {
    var sliderValue by rememberSaveable { mutableFloatStateOf(volume.toFloat()) }
    var dragging by remember { mutableStateOf(false) }

    LaunchedEffect(volume, dragging) {
        if (!dragging) {
            sliderValue = volume.toFloat()
        }
    }

    Card(
        modifier = Modifier.fillMaxWidth(),
        colors = CardDefaults.cardColors(
            containerColor = MaterialTheme.colorScheme.surfaceContainer,
        ),
    ) {
        Column(
            modifier = Modifier.padding(20.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(
                    text = stringResource(R.string.volume_title),
                    style = MaterialTheme.typography.titleMedium,
                    modifier = Modifier.weight(1f),
                )
                Text(
                    text = stringResource(R.string.volume_percent, volume),
                    style = MaterialTheme.typography.titleMedium,
                    color = MaterialTheme.colorScheme.primary,
                )
            }

            Slider(
                value = sliderValue,
                onValueChange = { value ->
                    sliderValue = value
                    dragging = true
                    onVolumeChange(value.roundToInt())
                },
                onValueChangeFinished = { dragging = false },
                valueRange = 0f..100f,
            )

            Row(verticalAlignment = Alignment.CenterVertically) {
                FilterChip(
                    selected = muted,
                    onClick = { onMuteChange(!muted) },
                    leadingIcon = {
                        Icon(
                            imageVector = if (muted) Icons.Default.VolumeOff else Icons.Default.VolumeUp,
                            contentDescription = null,
                        )
                    },
                    label = {
                        Text(
                            stringResource(if (muted) R.string.unmute else R.string.mute),
                        )
                    },
                )
                if (muted) {
                    Spacer(modifier = Modifier.width(12.dp))
                    Text(
                        text = stringResource(R.string.muted_state),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
        }
    }
}

@Composable
private fun PowerCard(onPower: (PowerAction) -> Unit) {
    Card(
        modifier = Modifier.fillMaxWidth(),
        colors = CardDefaults.cardColors(
            containerColor = MaterialTheme.colorScheme.surfaceContainer,
        ),
    ) {
        Column(
            modifier = Modifier.padding(20.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(
                text = stringResource(R.string.power_title),
                style = MaterialTheme.typography.titleMedium,
            )

            FilledTonalButton(
                onClick = { onPower(PowerAction.DisplayOff) },
                modifier = Modifier
                    .fillMaxWidth()
                    .height(52.dp),
            ) {
                Icon(
                    imageVector = Icons.Default.TvOff,
                    contentDescription = null,
                )
                Spacer(modifier = Modifier.width(8.dp))
                Text(stringResource(R.string.power_display_off))
            }

            FilledTonalButton(
                onClick = { onPower(PowerAction.Sleep) },
                modifier = Modifier
                    .fillMaxWidth()
                    .height(52.dp),
            ) {
                Icon(
                    imageVector = Icons.Default.Bedtime,
                    contentDescription = null,
                )
                Spacer(modifier = Modifier.width(8.dp))
                Text(stringResource(R.string.power_sleep))
            }

            FilledTonalButton(
                onClick = { onPower(PowerAction.Lock) },
                modifier = Modifier
                    .fillMaxWidth()
                    .height(52.dp),
            ) {
                Icon(
                    imageVector = Icons.Default.Lock,
                    contentDescription = null,
                )
                Spacer(modifier = Modifier.width(8.dp))
                Text(stringResource(R.string.power_lock))
            }

            Button(
                onClick = { onPower(PowerAction.Reboot) },
                modifier = Modifier
                    .fillMaxWidth()
                    .height(52.dp),
                colors = ButtonDefaults.buttonColors(
                    containerColor = MaterialTheme.colorScheme.error,
                    contentColor = MaterialTheme.colorScheme.onError,
                ),
            ) {
                Icon(
                    imageVector = Icons.Default.RestartAlt,
                    contentDescription = null,
                )
                Spacer(modifier = Modifier.width(8.dp))
                Text(stringResource(R.string.power_reboot))
            }

            Button(
                onClick = { onPower(PowerAction.Shutdown) },
                modifier = Modifier
                    .fillMaxWidth()
                    .height(52.dp),
                colors = ButtonDefaults.buttonColors(
                    containerColor = MaterialTheme.colorScheme.error,
                    contentColor = MaterialTheme.colorScheme.onError,
                ),
            ) {
                Icon(
                    imageVector = Icons.Default.PowerSettingsNew,
                    contentDescription = null,
                )
                Spacer(modifier = Modifier.width(8.dp))
                Text(stringResource(R.string.power_shutdown))
            }
        }
    }
}

private fun PowerAction.labelRes(): Int = when (this) {
    PowerAction.DisplayOff -> R.string.power_display_off
    PowerAction.Sleep -> R.string.power_sleep
    PowerAction.Lock -> R.string.power_lock
    PowerAction.Reboot -> R.string.power_reboot
    PowerAction.Shutdown -> R.string.power_shutdown
}

/** Media transport keys plus the "do not sleep" switch. */
@Composable
private fun MediaCard(
    onMediaKey: (MediaKey) -> Unit,
    keepAwake: Boolean,
    onKeepAwake: (Boolean) -> Unit,
) {
    Card(
        modifier = Modifier.fillMaxWidth(),
        colors = CardDefaults.cardColors(
            containerColor = MaterialTheme.colorScheme.surfaceContainer,
        ),
    ) {
        Column(
            modifier = Modifier.padding(20.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(
                text = stringResource(R.string.media_title),
                style = MaterialTheme.typography.titleMedium,
            )

            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                MediaKey.entries.forEach { key ->
                    FilledTonalIconButton(
                        onClick = { onMediaKey(key) },
                        modifier = Modifier
                            .weight(1f)
                            .height(48.dp),
                    ) {
                        Icon(
                            imageVector = key.icon(),
                            contentDescription = stringResource(key.labelRes()),
                        )
                    }
                }
            }

            FilterChip(
                selected = keepAwake,
                onClick = { onKeepAwake(!keepAwake) },
                label = { Text(stringResource(R.string.keep_awake)) },
            )
            if (keepAwake) {
                Text(
                    text = stringResource(R.string.keep_awake_hint),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
    }
}

private fun MediaKey.icon(): ImageVector = when (this) {
    MediaKey.Prev -> Icons.Default.SkipPrevious
    MediaKey.PlayPause -> Icons.Default.PlayArrow
    MediaKey.Next -> Icons.Default.SkipNext
    MediaKey.Stop -> Icons.Default.Stop
}

private fun MediaKey.labelRes(): Int = when (this) {
    MediaKey.Prev -> R.string.media_prev
    MediaKey.PlayPause -> R.string.media_play_pause
    MediaKey.Next -> R.string.media_next
    MediaKey.Stop -> R.string.media_stop
}

/** Moves plain text between the phone clipboard and the PC clipboard. */
@Composable
private fun ClipboardCard(
    text: String?,
    onSend: (String) -> Unit,
    onRequest: () -> Unit,
) {
    val context = LocalContext.current
    val clipboard = remember(context) {
        context.getSystemService(ClipboardManager::class.java)
    }

    Card(
        modifier = Modifier.fillMaxWidth(),
        colors = CardDefaults.cardColors(
            containerColor = MaterialTheme.colorScheme.surfaceContainer,
        ),
    ) {
        Column(
            modifier = Modifier.padding(20.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(
                text = stringResource(R.string.clipboard_title),
                style = MaterialTheme.typography.titleMedium,
            )

            FilledTonalButton(
                onClick = {
                    val phoneText = clipboard?.primaryClip
                        ?.takeIf { it.itemCount > 0 }
                        ?.getItemAt(0)
                        ?.coerceToText(context)
                        ?.toString()
                    if (!phoneText.isNullOrBlank()) {
                        onSend(phoneText)
                    }
                },
                modifier = Modifier
                    .fillMaxWidth()
                    .height(48.dp),
            ) {
                Icon(
                    imageVector = Icons.Default.Send,
                    contentDescription = null,
                )
                Spacer(modifier = Modifier.width(8.dp))
                Text(stringResource(R.string.clipboard_send))
            }

            OutlinedButton(
                onClick = onRequest,
                modifier = Modifier
                    .fillMaxWidth()
                    .height(48.dp),
            ) {
                Icon(
                    imageVector = Icons.Default.Download,
                    contentDescription = null,
                )
                Spacer(modifier = Modifier.width(8.dp))
                Text(stringResource(R.string.clipboard_get))
            }

            if (text != null) {
                Text(
                    text = if (text.isEmpty()) {
                        stringResource(R.string.clipboard_empty)
                    } else {
                        text
                    },
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 3,
                    overflow = TextOverflow.Ellipsis,
                )
                if (text.isNotEmpty()) {
                    OutlinedButton(
                        onClick = {
                            clipboard?.setPrimaryClip(ClipData.newPlainText("PC Remote", text))
                        },
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(48.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Default.ContentCopy,
                            contentDescription = null,
                        )
                        Spacer(modifier = Modifier.width(8.dp))
                        Text(stringResource(R.string.clipboard_copy))
                    }
                }
            }
        }
    }
}
