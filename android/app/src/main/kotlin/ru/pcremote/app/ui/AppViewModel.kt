package ru.pcremote.app.ui

import android.content.Context
import android.os.Build
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import ru.pcremote.app.data.ConnectionSettings
import ru.pcremote.app.data.DataStoreSettingsRepository
import ru.pcremote.app.data.SettingsRepository
import ru.pcremote.app.net.ClientCommand
import ru.pcremote.app.net.ConnectionConfig
import ru.pcremote.app.net.ConnectionState
import ru.pcremote.app.net.MAX_DEVICE_NAME_LEN
import ru.pcremote.app.net.MediaKey
import ru.pcremote.app.net.MouseAction
import ru.pcremote.app.net.MouseButton
import ru.pcremote.app.net.PairingInfo
import ru.pcremote.app.net.PowerAction
import ru.pcremote.app.net.RemoteClient
import ru.pcremote.app.net.ServerMessage
import ru.pcremote.app.net.buildWebSocketUrl
import ru.pcremote.app.net.clipForClipboard
import ru.pcremote.app.net.isFingerprint
import ru.pcremote.app.net.normalizeFingerprint

data class UiState(
    val loaded: Boolean = false,
    val settings: ConnectionSettings = ConnectionSettings(),
    val connection: ConnectionState = ConnectionState.Disconnected,
    val volume: Int = 0,
    val muted: Boolean = false,
    /** Last text read from the PC clipboard; `null` until the first read. */
    val clipboard: String? = null,
    /** Whether the PC was asked to stay awake. */
    val keepAwake: Boolean = false,
    /** The saved pairing is connecting right after launch, before any screen. */
    val autoStarting: Boolean = false,
)

enum class InputError {
    Host,
    Port,
    Token,
    Fingerprint,
}

sealed interface UiEvent {
    data class InvalidInput(val error: InputError) : UiEvent

    data object NotConnected : UiEvent

    data class ServerError(val code: String, val message: String) : UiEvent
}

/**
 * Owns the connection and exposes UI state. Manual dependency injection keeps
 * the class testable; [Factory] wires the production dependencies.
 */
class AppViewModel(
    private val settingsRepository: SettingsRepository,
    private val remote: RemoteClient = RemoteClient(),
) : ViewModel() {

    private val _ui = MutableStateFlow(UiState())
    val ui: StateFlow<UiState> = _ui.asStateFlow()

    private val _events = MutableSharedFlow<UiEvent>(extraBufferCapacity = 16)
    val events: SharedFlow<UiEvent> = _events.asSharedFlow()

    private var deviceId: String? = null
    private var volumeJob: Job? = null

    init {
        viewModelScope.launch {
            val saved = settingsRepository.settings.first()
            val id = settingsRepository.deviceId()
            deviceId = id
            val paired = isPaired(saved)
            _ui.update { it.copy(settings = saved, loaded = true, autoStarting = paired) }
            if (paired) {
                // A paired phone reconnects by itself, so it lands straight on
                // the control screen instead of the address/token form.
                remote.connect(
                    ConnectionConfig(
                        host = saved.host,
                        port = saved.port,
                        token = saved.token,
                        fingerprint = normalizeFingerprint(saved.fingerprint),
                    ),
                    id,
                )
            }
        }
        viewModelScope.launch {
            remote.state.collect { state ->
                _ui.update {
                    it.copy(
                        connection = state,
                        autoStarting = it.autoStarting && state is ConnectionState.Connecting,
                    )
                }
            }
        }
        viewModelScope.launch {
            remote.events.collect(::onServerMessage)
        }
    }

    /** Validates the form, persists it and starts the connection. */
    fun connect(host: String, portText: String, token: String) {
        val port = portText.trim().toIntOrNull()
        val fingerprint = normalizeFingerprint(_ui.value.settings.fingerprint)
        val inputError = when {
            host.isBlank() -> InputError.Host
            port == null || port !in 1..65535 -> InputError.Port
            token.isBlank() -> InputError.Token
            !isFingerprint(fingerprint) -> InputError.Fingerprint
            else -> null
        }
        if (inputError != null) {
            _events.tryEmit(UiEvent.InvalidInput(inputError))
            return
        }

        val settings = ConnectionSettings(
            host = host.trim(),
            port = port!!,
            token = token.trim(),
            fingerprint = fingerprint,
        )
        try {
            buildWebSocketUrl(settings.host, settings.port)
        } catch (_: IllegalArgumentException) {
            _events.tryEmit(UiEvent.InvalidInput(InputError.Host))
            return
        }

        volumeJob?.cancel()
        _ui.update { it.copy(settings = settings) }
        viewModelScope.launch {
            settingsRepository.save(settings)
            val id = deviceId ?: settingsRepository.deviceId().also { deviceId = it }
            remote.connect(
                ConnectionConfig(
                    host = settings.host,
                    port = settings.port,
                    token = settings.token,
                    fingerprint = settings.fingerprint,
                ),
                id,
            )
        }
    }

    /**
     * Redeems a pairing QR: remembers host/fingerprint, sends `pair`, and
     * stores the permanent token when the server replies with `paired`.
     */
    fun pair(info: PairingInfo) {
        val fingerprint = normalizeFingerprint(info.fingerprint)
        if (!isFingerprint(fingerprint)) {
            _events.tryEmit(UiEvent.InvalidInput(InputError.Fingerprint))
            return
        }

        volumeJob?.cancel()
        val settings = ConnectionSettings(
            host = info.host.trim(),
            port = info.port,
            token = "",
            fingerprint = fingerprint,
        )
        _ui.update { it.copy(settings = settings) }
        viewModelScope.launch {
            // Host and fingerprint are persisted only once `paired` arrives, so
            // a failed scan does not wipe the token of a working pairing.
            val id = deviceId ?: settingsRepository.deviceId().also { deviceId = it }
            remote.pair(
                ConnectionConfig(
                    host = settings.host,
                    port = settings.port,
                    fingerprint = fingerprint,
                    pairingCode = info.code,
                ),
                id,
                deviceName(),
            )
        }
    }

    fun disconnect() {
        volumeJob?.cancel()
        remote.disconnect()
    }

    /**
     * Updates the local volume immediately and sends a throttled command, so
     * dragging the slider does not flood the socket.
     */
    fun setVolume(value: Int) {
        val volume = value.coerceIn(0, 100)
        _ui.update { it.copy(volume = volume) }
        volumeJob?.cancel()
        volumeJob = viewModelScope.launch {
            delay(VOLUME_THROTTLE_MS)
            if (remote.send(ClientCommand.VolumeSet(volume)) == null) {
                _events.tryEmit(UiEvent.NotConnected)
            }
        }
    }

    fun setMuted(muted: Boolean) {
        _ui.update { it.copy(muted = muted) }
        if (remote.send(ClientCommand.Mute(muted)) == null) {
            _events.tryEmit(UiEvent.NotConnected)
        }
    }

    fun power(action: PowerAction) {
        if (remote.send(ClientCommand.Power(action)) == null) {
            _events.tryEmit(UiEvent.NotConnected)
        }
    }

    /** Fire-and-forget media transport keys. */
    fun mediaKey(key: MediaKey) {
        if (remote.send(ClientCommand.MediaControl(key)) == null) {
            _events.tryEmit(UiEvent.NotConnected)
        }
    }

    fun sendClipboard(text: String) {
        if (text.isBlank()) return
        // The server caps the frame in bytes, so cut on a character boundary.
        val clipped = clipForClipboard(text)
        if (clipped.isEmpty()) return
        if (remote.send(ClientCommand.ClipboardSet(clipped)) == null) {
            _events.tryEmit(UiEvent.NotConnected)
        }
    }

    fun requestClipboard() {
        if (remote.send(ClientCommand.ClipboardGet) == null) {
            _events.tryEmit(UiEvent.NotConnected)
        }
    }

    fun setKeepAwake(on: Boolean) {
        _ui.update { it.copy(keepAwake = on) }
        if (remote.send(ClientCommand.KeepAwake(on)) == null) {
            _events.tryEmit(UiEvent.NotConnected)
        }
    }

    fun refreshState() {
        if (remote.send(ClientCommand.GetState) == null) {
            _events.tryEmit(UiEvent.NotConnected)
        }
    }

    /**
     * Mouse commands are fire-and-forget. Failures stay silent: showing a
     * snackbar for every pointer event would flood the screen.
     */
    fun mouseMove(dx: Int, dy: Int) {
        if (dx == 0 && dy == 0) return
        remote.send(ClientCommand.MouseMove(dx, dy))
    }

    fun mouseButton(button: MouseButton, action: MouseAction = MouseAction.Click) {
        remote.send(ClientCommand.MousePress(button, action))
    }

    fun mouseScroll(dy: Int) {
        if (dy == 0) return
        remote.send(ClientCommand.MouseScroll(0, dy))
    }

    private fun onServerMessage(message: ServerMessage) {
        when (message) {
            is ServerMessage.State -> _ui.update {
                it.copy(volume = message.volume, muted = message.muted)
            }

            is ServerMessage.Paired -> {
                val settings = _ui.value.settings.copy(token = message.token)
                _ui.update { it.copy(settings = settings) }
                viewModelScope.launch { settingsRepository.save(settings) }
            }

            is ServerMessage.Clipboard -> _ui.update { it.copy(clipboard = message.text) }

            is ServerMessage.Error -> _events.tryEmit(
                UiEvent.ServerError(message.code, message.message),
            )

            else -> Unit
        }
    }

    private fun deviceName(): String {
        val model = Build.MODEL?.trim().orEmpty()
        return (model.ifEmpty { "Android" }).take(MAX_DEVICE_NAME_LEN)
    }

    /** Whether the saved settings hold everything a connection needs. */
    private fun isPaired(settings: ConnectionSettings): Boolean =
        settings.host.isNotBlank() &&
            settings.port in 1..65535 &&
            settings.token.isNotBlank() &&
            isFingerprint(normalizeFingerprint(settings.fingerprint))

    override fun onCleared() {
        remote.disconnect()
        super.onCleared()
    }

    companion object {
        private const val VOLUME_THROTTLE_MS = 70L

        fun factory(context: Context): ViewModelProvider.Factory = viewModelFactory {
            initializer {
                val appContext = context.applicationContext
                AppViewModel(
                    settingsRepository = DataStoreSettingsRepository(appContext),
                    remote = RemoteClient(),
                )
            }
        }
    }
}
