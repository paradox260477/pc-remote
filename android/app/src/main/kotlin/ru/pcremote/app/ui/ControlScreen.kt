package ru.pcremote.app.ui

import android.app.DownloadManager
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.DocumentsContract
import android.provider.OpenableColumns
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Logout
import androidx.compose.material.icons.automirrored.filled.Send
import androidx.compose.material.icons.automirrored.filled.VolumeOff
import androidx.compose.material.icons.automirrored.filled.VolumeUp
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Bedtime
import androidx.compose.material.icons.filled.ContentCopy
import androidx.compose.material.icons.filled.Download
import androidx.compose.material.icons.filled.Folder
import androidx.compose.material.icons.filled.Keyboard
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.Mouse
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.PowerSettingsNew
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Remove
import androidx.compose.material.icons.filled.RestartAlt
import androidx.compose.material.icons.filled.SkipNext
import androidx.compose.material.icons.filled.SkipPrevious
import androidx.compose.material.icons.filled.Stop
import androidx.compose.material.icons.filled.TouchApp
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material.icons.filled.TvOff
import androidx.compose.material.icons.filled.Upload
import androidx.compose.material.icons.filled.UploadFile
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilledTonalIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.NavigationBarItemDefaults
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Slider
import androidx.compose.material3.Switch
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
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import ru.pcremote.app.R
import ru.pcremote.app.data.SavedFile
import ru.pcremote.app.net.ConnectionState
import ru.pcremote.app.net.MediaKey
import ru.pcremote.app.net.MouseAction
import ru.pcremote.app.net.MouseButton
import ru.pcremote.app.net.PowerAction
import ru.pcremote.app.net.SpecialKey
import java.io.IOException
import java.io.InputStream
import kotlin.math.roundToInt

/** One entry of the bottom navigation. */
private data class NavItem(val label: Int, val icon: ImageVector)

private val NavItems = listOf(
    NavItem(R.string.tab_controls, Icons.Default.Tune),
    NavItem(R.string.tab_touchpad, Icons.Default.TouchApp),
    NavItem(R.string.tab_keyboard, Icons.Default.Keyboard),
    NavItem(R.string.tab_files, Icons.Default.Folder),
)

/** Main remote control for a connected PC. */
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
    onKeyboardText: (String) -> Unit,
    onKeyboardKey: (SpecialKey) -> Unit,
    onSendFile: (String, Long, () -> InputStream) -> Unit,
) {
    val connected = state.connection as? ConnectionState.Connected
    var pendingPower by remember { mutableStateOf<PowerAction?>(null) }
    var tab by rememberSaveable { mutableIntStateOf(0) }

    Column(modifier = modifier.fillMaxSize()) {
        Header(
            title = connected?.serverName ?: stringResource(R.string.control_title_fallback),
            subtitle = connected?.os?.replaceFirstChar { it.uppercase() },
            onRefresh = onRefresh,
            onDisconnect = onDisconnect,
        )

        Box(modifier = Modifier.weight(1f)) {
            when (tab) {
                0 -> ControlsTab(
                    state = state,
                    modifier = Modifier.fillMaxSize(),
                    onVolumeChange = onVolumeChange,
                    onMuteChange = onMuteChange,
                    onPower = { action ->
                        // Locking is harmless and instantly reversible, so it
                        // needs no confirmation dialog.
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

                1 -> TouchpadTab(
                    modifier = Modifier.fillMaxSize(),
                    onMouseMove = onMouseMove,
                    onMouseButton = onMouseButton,
                    onMouseScroll = onMouseScroll,
                )

                2 -> KeyboardTab(
                    modifier = Modifier.fillMaxSize(),
                    onText = onKeyboardText,
                    onKey = onKeyboardKey,
                )

                else -> FilesTab(
                    transfer = state.transfer,
                    lastSaved = state.lastSaved,
                    incoming = state.incoming,
                    lastReceived = state.lastReceived,
                    modifier = Modifier.fillMaxSize(),
                    onSendFile = onSendFile,
                )
            }
        }

        BottomNav(selected = tab, onSelect = { tab = it })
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

/** Server name, connection state and the two global actions. */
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
            .padding(start = 20.dp, end = 12.dp, top = 16.dp, bottom = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(modifier = Modifier.weight(1f)) {
            Text(
                text = title,
                style = MaterialTheme.typography.titleLarge,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Box(
                    modifier = Modifier
                        .size(7.dp)
                        .clip(CircleShape)
                        .background(MaterialTheme.colorScheme.primary),
                )
                Text(
                    text = if (subtitle.isNullOrBlank()) {
                        stringResource(R.string.connected_status)
                    } else {
                        stringResource(R.string.connected_status_with, subtitle)
                    },
                    style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
        IconButton(onClick = onRefresh) {
            Icon(
                imageVector = Icons.Default.Refresh,
                contentDescription = stringResource(R.string.refresh),
                tint = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        IconButton(onClick = onDisconnect) {
            Icon(
                imageVector = Icons.AutoMirrored.Filled.Logout,
                contentDescription = stringResource(R.string.disconnect),
                tint = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

/** Four sections always within thumb reach, as in the design. */
@Composable
private fun BottomNav(selected: Int, onSelect: (Int) -> Unit) {
    NavigationBar(
        containerColor = MaterialTheme.colorScheme.surfaceContainer,
        tonalElevation = 0.dp,
    ) {
        NavItems.forEachIndexed { index, item ->
            NavigationBarItem(
                selected = selected == index,
                onClick = { onSelect(index) },
                icon = { Icon(imageVector = item.icon, contentDescription = null) },
                label = {
                    Text(
                        text = stringResource(item.label),
                        style = MaterialTheme.typography.labelMedium,
                    )
                },
                colors = NavigationBarItemDefaults.colors(
                    selectedIconColor = MaterialTheme.colorScheme.primary,
                    selectedTextColor = MaterialTheme.colorScheme.primary,
                    indicatorColor = MaterialTheme.colorScheme.primaryContainer,
                    unselectedIconColor = MaterialTheme.colorScheme.onSurfaceVariant,
                    unselectedTextColor = MaterialTheme.colorScheme.onSurfaceVariant,
                ),
            )
        }
    }
}

/** Uppercase caption that opens a block, like "ГРОМКОСТЬ" in the design. */
@Composable
private fun Section(title: Int, content: @Composable ColumnScope.() -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Text(
            text = stringResource(title).uppercase(),
            style = MaterialTheme.typography.labelMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(start = 4.dp),
        )
        content()
    }
}

/** Rounded panel that groups the controls of one section. */
@Composable
private fun GroupCard(content: @Composable ColumnScope.() -> Unit) {
    Card(
        modifier = Modifier.fillMaxWidth(),
        shape = MaterialTheme.shapes.large,
        colors = CardDefaults.cardColors(
            containerColor = MaterialTheme.colorScheme.surfaceContainer,
        ),
        border = BorderStroke(1.dp, MaterialTheme.colorScheme.outline),
    ) {
        Column(
            modifier = Modifier.padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
            content = content,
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
            .padding(horizontal = 20.dp, vertical = 16.dp),
        verticalArrangement = Arrangement.spacedBy(24.dp),
    ) {
        VolumeSection(
            volume = state.volume,
            muted = state.muted,
            onVolumeChange = onVolumeChange,
            onMuteChange = onMuteChange,
        )
        MediaSection(onMediaKey = onMediaKey)
        PowerSection(
            keepAwake = state.keepAwake,
            onPower = onPower,
            onKeepAwake = onKeepAwake,
        )
        ClipboardSection(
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
private fun VolumeSection(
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

    Section(R.string.volume_title) {
        GroupCard {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(
                    text = stringResource(R.string.volume_percent, volume),
                    style = MaterialTheme.typography.headlineSmall,
                    color = MaterialTheme.colorScheme.primary,
                    modifier = Modifier.weight(1f),
                )
                if (muted) {
                    Text(
                        text = stringResource(R.string.muted_state),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }

            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                IconButton(onClick = { onVolumeChange((volume - 5).coerceAtLeast(0)) }) {
                    Icon(Icons.Default.Remove, stringResource(R.string.volume_down))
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
                    modifier = Modifier.weight(1f),
                )
                IconButton(onClick = { onVolumeChange((volume + 5).coerceAtMost(100)) }) {
                    Icon(Icons.Default.Add, stringResource(R.string.volume_up))
                }
            }

            OutlinedButton(
                onClick = { onMuteChange(!muted) },
                modifier = Modifier
                    .fillMaxWidth()
                    .height(44.dp),
            ) {
                Icon(
                    imageVector = if (muted) {
                        Icons.AutoMirrored.Filled.VolumeOff
                    } else {
                        Icons.AutoMirrored.Filled.VolumeUp
                    },
                    contentDescription = null,
                )
                Spacer(modifier = Modifier.width(8.dp))
                Text(stringResource(if (muted) R.string.unmute else R.string.mute))
            }
        }
    }
}

@Composable
private fun MediaSection(onMediaKey: (MediaKey) -> Unit) {
    Section(R.string.media_title) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            MediaKey.entries.forEach { key ->
                FilledTonalButton(
                    onClick = { onMediaKey(key) },
                    modifier = Modifier
                        .weight(1f)
                        .height(48.dp),
                    contentPadding = PaddingValues(horizontal = 4.dp),
                ) {
                    Icon(
                        imageVector = key.icon(),
                        contentDescription = stringResource(key.labelRes()),
                    )
                }
            }
        }
    }
}

@Composable
private fun PowerSection(
    keepAwake: Boolean,
    onPower: (PowerAction) -> Unit,
    onKeepAwake: (Boolean) -> Unit,
) {
    Section(R.string.power_title) {
        GroupCard {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                PowerButton(
                    label = R.string.power_display_off,
                    icon = Icons.Default.TvOff,
                    modifier = Modifier.weight(1f),
                ) { onPower(PowerAction.DisplayOff) }
                PowerButton(
                    label = R.string.power_sleep,
                    icon = Icons.Default.Bedtime,
                    modifier = Modifier.weight(1f),
                ) { onPower(PowerAction.Sleep) }
                PowerButton(
                    label = R.string.power_lock,
                    icon = Icons.Default.Lock,
                    modifier = Modifier.weight(1f),
                ) { onPower(PowerAction.Lock) }
            }

            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                PowerButton(
                    label = R.string.power_reboot,
                    icon = Icons.Default.RestartAlt,
                    danger = true,
                    modifier = Modifier.weight(1f),
                ) { onPower(PowerAction.Reboot) }
                PowerButton(
                    label = R.string.power_shutdown,
                    icon = Icons.Default.PowerSettingsNew,
                    danger = true,
                    modifier = Modifier.weight(1f),
                ) { onPower(PowerAction.Shutdown) }
            }

            Row(verticalAlignment = Alignment.CenterVertically) {
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = stringResource(R.string.keep_awake),
                        style = MaterialTheme.typography.bodyMedium,
                    )
                    if (keepAwake) {
                        Text(
                            text = stringResource(R.string.keep_awake_hint),
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
                Switch(checked = keepAwake, onCheckedChange = onKeepAwake)
            }
        }
    }
}

@Composable
private fun PowerButton(
    label: Int,
    icon: ImageVector,
    modifier: Modifier = Modifier,
    danger: Boolean = false,
    onClick: () -> Unit,
) {
    val colors = if (danger) {
        ButtonDefaults.filledTonalButtonColors(
            containerColor = MaterialTheme.colorScheme.errorContainer,
            contentColor = MaterialTheme.colorScheme.onErrorContainer,
        )
    } else {
        ButtonDefaults.filledTonalButtonColors()
    }
    FilledTonalButton(
        onClick = onClick,
        modifier = modifier.height(56.dp),
        colors = colors,
        contentPadding = PaddingValues(horizontal = 4.dp),
    ) {
        Column(horizontalAlignment = Alignment.CenterHorizontally) {
            Icon(imageVector = icon, contentDescription = null)
            Text(
                text = stringResource(label),
                style = MaterialTheme.typography.labelSmall,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

@Composable
private fun ClipboardSection(
    text: String?,
    onSend: (String) -> Unit,
    onRequest: () -> Unit,
) {
    val context = LocalContext.current
    val clipboard = remember(context) {
        context.getSystemService(ClipboardManager::class.java)
    }

    Section(R.string.clipboard_title) {
        GroupCard {
            Button(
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
                    .height(44.dp),
            ) {
                Icon(Icons.AutoMirrored.Filled.Send, contentDescription = null)
                Spacer(modifier = Modifier.width(8.dp))
                Text(stringResource(R.string.clipboard_send))
            }

            OutlinedButton(
                onClick = onRequest,
                modifier = Modifier
                    .fillMaxWidth()
                    .height(44.dp),
            ) {
                Icon(Icons.Default.Download, contentDescription = null)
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
                            .height(44.dp),
                    ) {
                        Icon(Icons.Default.ContentCopy, contentDescription = null)
                        Spacer(modifier = Modifier.width(8.dp))
                        Text(stringResource(R.string.clipboard_copy))
                    }
                }
            }
        }
    }
}

@Composable
private fun TouchpadTab(
    modifier: Modifier,
    onMouseMove: (Int, Int) -> Unit,
    onMouseButton: (MouseButton, MouseAction) -> Unit,
    onMouseScroll: (Int) -> Unit,
) {
    var speed by rememberSaveable { mutableFloatStateOf(1.5f) }

    Column(
        modifier = modifier.padding(horizontal = 20.dp, vertical = 16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(
                text = stringResource(R.string.touchpad_speed),
                style = MaterialTheme.typography.labelLarge,
                modifier = Modifier.weight(1f),
            )
            Text(
                text = "x%.1f".format(speed),
                style = MaterialTheme.typography.labelLarge,
                color = MaterialTheme.colorScheme.primary,
            )
        }
        Slider(
            value = speed,
            onValueChange = { speed = it },
            valueRange = 0.5f..3f,
            modifier = Modifier.fillMaxWidth(),
        )

        Touchpad(
            onMove = { dx, dy ->
                onMouseMove(
                    (dx * speed).roundToInt(),
                    (dy * speed).roundToInt(),
                )
            },
            onButton = onMouseButton,
            onScroll = onMouseScroll,
            modifier = Modifier
                .fillMaxWidth()
                .weight(1f),
        )

        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            MouseButton.entries.forEach { button ->
                FilledTonalButton(
                    onClick = { onMouseButton(button, MouseAction.Click) },
                    modifier = Modifier
                        .weight(1f)
                        .height(52.dp),
                    contentPadding = PaddingValues(horizontal = 4.dp),
                ) {
                    Icon(imageVector = button.icon(), contentDescription = null)
                    Spacer(modifier = Modifier.width(6.dp))
                    Text(
                        text = stringResource(button.labelRes()),
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
    }
}

/** Types text and presses non-text keys in the focused PC window. */
@Composable
private fun KeyboardTab(
    modifier: Modifier,
    onText: (String) -> Unit,
    onKey: (SpecialKey) -> Unit,
) {
    var text by rememberSaveable { mutableStateOf("") }

    Column(
        modifier = modifier
            .verticalScroll(rememberScrollState())
            .padding(horizontal = 20.dp, vertical = 16.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        OutlinedTextField(
            value = text,
            onValueChange = { text = it },
            modifier = Modifier.fillMaxWidth(),
            minLines = 3,
            maxLines = 6,
            shape = MaterialTheme.shapes.medium,
            label = { Text(stringResource(R.string.keyboard_text_label)) },
            supportingText = { Text(stringResource(R.string.keyboard_hint)) },
        )

        Button(
            onClick = {
                onText(text)
                text = ""
            },
            enabled = text.isNotEmpty(),
            modifier = Modifier
                .fillMaxWidth()
                .height(52.dp),
        ) {
            Icon(Icons.AutoMirrored.Filled.Send, contentDescription = null)
            Spacer(modifier = Modifier.width(8.dp))
            Text(stringResource(R.string.keyboard_send))
        }

        Section(R.string.keyboard_keys_title) {
            GroupCard {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    KeyButton(stringResource(R.string.key_enter)) { onKey(SpecialKey.Enter) }
                    KeyButton(stringResource(R.string.key_backspace)) { onKey(SpecialKey.Backspace) }
                    KeyButton(stringResource(R.string.key_tab)) { onKey(SpecialKey.Tab) }
                    KeyButton(stringResource(R.string.key_escape)) { onKey(SpecialKey.Escape) }
                }

                // Arrows as the inverted T of the design.
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Spacer(modifier = Modifier.weight(1f))
                    KeyButton("↑") { onKey(SpecialKey.Up) }
                    Spacer(modifier = Modifier.weight(1f))
                }
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    KeyButton("←") { onKey(SpecialKey.Left) }
                    KeyButton("↓") { onKey(SpecialKey.Down) }
                    KeyButton("→") { onKey(SpecialKey.Right) }
                }

                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    KeyButton(stringResource(R.string.key_home)) { onKey(SpecialKey.Home) }
                    KeyButton(stringResource(R.string.key_end)) { onKey(SpecialKey.End) }
                    KeyButton(stringResource(R.string.key_page_up)) { onKey(SpecialKey.PageUp) }
                    KeyButton(stringResource(R.string.key_page_down)) { onKey(SpecialKey.PageDown) }
                    KeyButton(stringResource(R.string.key_delete)) { onKey(SpecialKey.Delete) }
                }
            }
        }
    }
}

@Composable
private fun RowScope.KeyButton(label: String, onClick: () -> Unit) {
    OutlinedButton(
        onClick = onClick,
        modifier = Modifier
            .weight(1f)
            .height(48.dp),
        contentPadding = PaddingValues(horizontal = 2.dp),
        shape = MaterialTheme.shapes.small,
    ) {
        Text(text = label, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

/** Picks a file or a photo and sends it to the PC; lists recent transfers. */
@Composable
private fun FilesTab(
    transfer: FileTransfer?,
    lastSaved: String?,
    incoming: FileTransfer?,
    lastReceived: SavedFile?,
    modifier: Modifier,
    onSendFile: (String, Long, () -> InputStream) -> Unit,
) {
    val context = LocalContext.current
    val pickFile = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        uri?.let { onSendFile.picked(context, it, "file") }
    }

    Column(
        modifier = modifier
            .verticalScroll(rememberScrollState())
            .padding(horizontal = 20.dp, vertical = 16.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        Button(
            onClick = { pickFile.launch(arrayOf("*/*")) },
            enabled = transfer == null,
            modifier = Modifier
                .fillMaxWidth()
                .height(72.dp),
            shape = MaterialTheme.shapes.large,
        ) {
            Icon(Icons.Default.UploadFile, contentDescription = null)
            Spacer(modifier = Modifier.width(12.dp))
            Column(horizontalAlignment = Alignment.Start) {
                Text(
                    text = stringResource(R.string.file_send_to_pc),
                    style = MaterialTheme.typography.titleSmall,
                )
                Text(
                    text = stringResource(R.string.file_size_limit),
                    style = MaterialTheme.typography.labelSmall,
                )
            }
        }

        transfer?.let { current ->
            TransferCard(
                label = stringResource(R.string.file_sending, current.name),
                transfer = current,
            )
        }

        incoming?.let { current ->
            TransferCard(
                label = stringResource(R.string.file_incoming, current.name),
                transfer = current,
            )
        }

        if (lastSaved != null || lastReceived != null) {
            Section(R.string.file_recent) {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    lastSaved?.let { path ->
                        RecentRow(
                            name = path.substringAfterLast('\\'),
                            detail = path,
                            received = false,
                        )
                    }
                    lastReceived?.let { saved ->
                        RecentRow(
                            name = saved.name,
                            detail = saved.location,
                            received = true,
                            saved = saved,
                        )
                    }
                }
            }
        }

        Text(
            text = stringResource(R.string.file_hint),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(horizontal = 4.dp),
        )
    }
}

/** One file moving in either direction, with its progress bar. */
@Composable
private fun TransferCard(label: String, transfer: FileTransfer) {
    GroupCard {
        Text(
            text = label,
            style = MaterialTheme.typography.bodyMedium,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        if (transfer.total > 0) {
            val fraction = (transfer.sent.toFloat() / transfer.total).coerceIn(0f, 1f)
            LinearProgressIndicator(
                progress = { fraction },
                modifier = Modifier
                    .fillMaxWidth()
                    .height(6.dp)
                    .clip(CircleShape),
            )
            Text(
                text = stringResource(
                    R.string.file_progress,
                    transfer.sent.toMegabytes(),
                    transfer.total.toMegabytes(),
                    (fraction * 100).roundToInt(),
                ),
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        } else {
            LinearProgressIndicator(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(6.dp)
                    .clip(CircleShape),
            )
        }
    }
}

private fun Long.toMegabytes(): String = "%.1f".format(this / (1024.0 * 1024.0))

/** A recently sent or received file, with open actions for a received one. */
@Composable
private fun RecentRow(
    name: String,
    detail: String,
    received: Boolean,
    saved: SavedFile? = null,
) {
    val context = LocalContext.current
    Card(
        modifier = Modifier.fillMaxWidth(),
        shape = MaterialTheme.shapes.medium,
        colors = CardDefaults.cardColors(
            containerColor = MaterialTheme.colorScheme.surfaceContainer,
        ),
        border = BorderStroke(1.dp, MaterialTheme.colorScheme.outline),
    ) {
        Column(
            modifier = Modifier.padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Box(
                    modifier = Modifier
                        .size(36.dp)
                        .clip(CircleShape)
                        .background(MaterialTheme.colorScheme.primaryContainer),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(
                        imageVector = if (received) Icons.Default.Download else Icons.Default.Upload,
                        contentDescription = null,
                        tint = MaterialTheme.colorScheme.primary,
                        modifier = Modifier.size(18.dp),
                    )
                }
                Spacer(modifier = Modifier.width(12.dp))
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = name,
                        style = MaterialTheme.typography.titleSmall,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Text(
                        text = stringResource(
                            if (received) R.string.file_received_status else R.string.file_sent_status,
                        ) + " · " + detail,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            if (saved != null && (saved.uri != null || saved.folder != null)) {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    saved.uri?.let { uri ->
                        OutlinedButton(
                            onClick = { openFile(context, uri) },
                            modifier = Modifier
                                .weight(1f)
                                .height(40.dp),
                            contentPadding = PaddingValues(horizontal = 4.dp),
                        ) {
                            Text(stringResource(R.string.file_open), maxLines = 1)
                        }
                    }
                    saved.folder?.let { folder ->
                        OutlinedButton(
                            onClick = { openFolder(context, folder) },
                            modifier = Modifier
                                .weight(1f)
                                .height(40.dp),
                            contentPadding = PaddingValues(horizontal = 4.dp),
                        ) {
                            Text(stringResource(R.string.file_open_folder), maxLines = 1)
                        }
                    }
                }
            }
        }
    }
}

/** Reads the display name and size of a picked document, then hands it over. */
private fun ((String, Long, () -> InputStream) -> Unit).picked(
    context: Context,
    uri: Uri,
    fallbackName: String,
) {
    val resolver = context.contentResolver
    var name = fallbackName
    var size = -1L
    resolver.query(
        uri,
        arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE),
        null,
        null,
        null,
    )?.use { cursor ->
        if (cursor.moveToFirst()) {
            val nameIndex = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME)
            if (nameIndex >= 0 && !cursor.isNull(nameIndex)) {
                name = cursor.getString(nameIndex)
            }
            val sizeIndex = cursor.getColumnIndex(OpenableColumns.SIZE)
            if (sizeIndex >= 0 && !cursor.isNull(sizeIndex)) {
                size = cursor.getLong(sizeIndex)
            }
        }
    }
    invoke(name, size) {
        resolver.openInputStream(uri) ?: throw IOException("cannot open $uri")
    }
}

/** Opens a received file in whatever app handles its type. */
private fun openFile(context: Context, uri: Uri) {
    val mime = context.contentResolver.getType(uri) ?: "*/*"
    val intent = Intent(Intent.ACTION_VIEW)
        .setDataAndType(uri, mime)
        .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
    runCatching { context.startActivity(intent) }
}

/** Shows the folder received files land in; falls back to the Downloads app. */
private fun openFolder(context: Context, folder: String) {
    val document = DocumentsContract.buildDocumentUri(
        "com.android.externalstorage.documents",
        "primary:$folder",
    )
    val intent = Intent(Intent.ACTION_VIEW)
        .setDataAndType(document, DocumentsContract.Document.MIME_TYPE_DIR)
    val opened = runCatching { context.startActivity(intent) }.isSuccess
    if (!opened) {
        runCatching { context.startActivity(Intent(DownloadManager.ACTION_VIEW_DOWNLOADS)) }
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

private fun PowerAction.labelRes(): Int = when (this) {
    PowerAction.DisplayOff -> R.string.power_display_off
    PowerAction.Sleep -> R.string.power_sleep
    PowerAction.Lock -> R.string.power_lock
    PowerAction.Reboot -> R.string.power_reboot
    PowerAction.Shutdown -> R.string.power_shutdown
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
