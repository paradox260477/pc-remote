package ru.pcremote.app.ui

import android.content.Context
import android.os.Build
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.Channel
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
import kotlinx.coroutines.withContext
import ru.pcremote.app.data.ConnectionSettings
import ru.pcremote.app.data.DataStoreSettingsRepository
import ru.pcremote.app.data.DownloadsFileSink
import ru.pcremote.app.data.IncomingFileSink
import ru.pcremote.app.data.IncomingFileWriter
import ru.pcremote.app.data.SavedFile
import ru.pcremote.app.data.SettingsRepository
import ru.pcremote.app.net.ClientCommand
import ru.pcremote.app.net.ConnectionConfig
import ru.pcremote.app.net.ConnectionState
import ru.pcremote.app.net.FILE_CHUNK_BYTES
import ru.pcremote.app.net.MAX_DEVICE_NAME_LEN
import ru.pcremote.app.net.MAX_FILE_NAME_LEN
import ru.pcremote.app.net.MAX_FILE_SIZE
import ru.pcremote.app.net.MediaKey
import ru.pcremote.app.net.MouseAction
import ru.pcremote.app.net.MouseButton
import ru.pcremote.app.net.PairingInfo
import ru.pcremote.app.net.PowerAction
import ru.pcremote.app.net.ReconnectBackoff
import ru.pcremote.app.net.RemoteClient
import ru.pcremote.app.net.ServerMessage
import ru.pcremote.app.net.SpecialKey
import ru.pcremote.app.net.buildWebSocketUrl
import ru.pcremote.app.net.clipForClipboard
import ru.pcremote.app.net.isFingerprint
import ru.pcremote.app.net.normalizeFingerprint
import ru.pcremote.app.net.splitForKeyboard
import java.io.InputStream
import java.util.Base64
import kotlin.coroutines.coroutineContext
import kotlinx.coroutines.isActive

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
    /** Non-null while a saved pairing is retried automatically after a drop. */
    val reconnecting: ReconnectState? = null,
    /** Upload in progress; `null` when the phone is not sending a file. */
    val transfer: FileTransfer? = null,
    /** Path of the file the PC saved last, as reported by the server. */
    val lastSaved: String? = null,
    /** File the PC is sending to this phone; `null` when none is coming. */
    val incoming: FileTransfer? = null,
    /** Where the last file from the PC was saved on the phone. */
    val lastReceived: SavedFile? = null,
)

/** Progress of one file, in either direction. */
data class FileTransfer(val name: String, val sent: Long, val total: Long)

/** Automatic retry of a persisted pairing: which attempt is in flight. */
data class ReconnectState(val attempt: Int)

enum class InputError {
    Host,
    Port,
    Fingerprint,
}

sealed interface UiEvent {
    data class InvalidInput(val error: InputError) : UiEvent

    data object NotConnected : UiEvent

    data class ServerError(val code: String, val message: String) : UiEvent

    data object FileTooLarge : UiEvent

    data object FileReadFailed : UiEvent

    data class FileSaved(val path: String) : UiEvent

    /** The PC sent a file and it is now on the phone. */
    data class FileReceived(val name: String, val location: String) : UiEvent
}

/**
 * Owns the connection and exposes UI state. Manual dependency injection keeps
 * the class testable; [Factory] wires the production dependencies.
 */
class AppViewModel(
    private val settingsRepository: SettingsRepository,
    private val remote: RemoteClient = RemoteClient(),
    /** Where files from the PC land; `null` when the phone cannot save them. */
    private val incomingFiles: IncomingFileSink? = null,
) : ViewModel() {

    private val _ui = MutableStateFlow(UiState())
    val ui: StateFlow<UiState> = _ui.asStateFlow()

    private val _events = MutableSharedFlow<UiEvent>(extraBufferCapacity = 16)
    val events: SharedFlow<UiEvent> = _events.asSharedFlow()

    private var deviceId: String? = null

    /** Volume values to send; conflation keeps only the newest while busy. */
    private val volumeTargets = Channel<Int>(Channel.CONFLATED)

    /** Last value handed to the socket; reset when a new connection starts. */
    private var lastSentVolume: Int? = null

    /** When the last volume command went out; older echoes must not move the slider. */
    private var lastVolumeSentAt = 0L

    /** Connection a retry loop may reopen; `null` while pairing or after cancel. */
    private var session: Session? = null

    /** Host/fingerprint of a scan that has not produced a token yet. The saved
     * pairing stays untouched until `paired`, so a wrong or expired QR cannot
     * wipe a working token. */
    private var pendingPairing: ConnectionSettings? = null
    private var reconnectJob: Job? = null
    private var reconnectAttempt = 0

    /** Chunks of the file the PC is sending, and the task that writes them. */
    private var incomingChunks: Channel<ByteArray>? = null
    private var incomingJob: Job? = null
    private val backoff = ReconnectBackoff()

    /** Everything a reconnect needs; the token comes from the saved pairing. */
    private data class Session(val config: ConnectionConfig, val deviceId: String)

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
                startSession(saved, id, auto = true)
            }
        }
        viewModelScope.launch {
            remote.state.collect { connection ->
                when (connection) {
                    is ConnectionState.Connected -> {
                        reconnectAttempt = 0
                        reconnectJob?.cancel()
                        reconnectJob = null
                        _ui.update {
                            it.copy(
                                connection = connection,
                                autoStarting = false,
                                reconnecting = null,
                            )
                        }
                    }

                    is ConnectionState.Failed -> onFailure(connection)

                    else -> _ui.update {
                        it.copy(
                            connection = connection,
                            autoStarting = it.autoStarting &&
                                connection is ConnectionState.Connecting,
                        )
                    }
                }
            }
        }
        viewModelScope.launch {
            remote.events.collect(::onServerMessage)
        }
        // Volume pump: one command per interval, newest value wins.
        viewModelScope.launch {
            for (value in volumeTargets) {
                if (value != lastSentVolume) {
                    lastSentVolume = value
                    lastVolumeSentAt = System.currentTimeMillis()
                    if (remote.send(ClientCommand.VolumeSet(value)) == null) {
                        _events.tryEmit(UiEvent.NotConnected)
                    }
                }
                delay(VOLUME_INTERVAL_MS)
            }
        }
    }

    /**
     * Validates the address, then reconnects with the token and certificate
     * fingerprint saved by QR pairing.
     */
    fun connect(host: String, portText: String) {
        val port = portText.trim().toIntOrNull()
        val saved = _ui.value.settings
        val fingerprint = normalizeFingerprint(saved.fingerprint)
        val token = saved.token
        val inputError = when {
            host.isBlank() -> InputError.Host
            port == null || port !in 1..65535 -> InputError.Port
            // Both come from the pairing QR: without them the user has to scan it.
            token.isBlank() || !isFingerprint(fingerprint) -> InputError.Fingerprint
            else -> null
        }
        if (inputError != null) {
            _events.tryEmit(UiEvent.InvalidInput(inputError))
            return
        }

        val settings = saved.copy(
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

        lastSentVolume = null
        pendingPairing = null
        _ui.update { it.copy(settings = settings) }
        viewModelScope.launch {
            settingsRepository.save(settings)
            val id = deviceId ?: settingsRepository.deviceId().also { deviceId = it }
            startSession(settings, id, auto = false)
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

        lastSentVolume = null
        // A one-time code cannot be replayed, so pairing never retries itself.
        stopSession()
        val settings = ConnectionSettings(
            host = info.host.trim(),
            port = info.port,
            token = "",
            fingerprint = fingerprint,
        )
        // Keep the old settings until the server confirms the scan.
        pendingPairing = settings
        viewModelScope.launch {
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
        lastSentVolume = null
        pendingPairing = null
        cancelIncoming()
        stopSession()
        remote.disconnect()
    }

    /** Stops the automatic reconnect and returns to the address form. */
    fun cancelReconnect() {
        stopSession()
        remote.disconnect()
    }

    /** Opens a connection the retry loop may reopen, and reset its attempt count. */
    private fun startSession(settings: ConnectionSettings, deviceId: String, auto: Boolean) {
        val config = ConnectionConfig(
            host = settings.host,
            port = settings.port,
            token = settings.token,
            fingerprint = normalizeFingerprint(settings.fingerprint),
        )
        reconnectJob?.cancel()
        reconnectJob = null
        reconnectAttempt = 0
        pendingPairing = null
        // The new socket has not seen a volume value yet; without this reset
        // the first slider move to the same value would not be sent.
        lastSentVolume = null
        session = Session(config, deviceId)
        _ui.update { it.copy(autoStarting = auto, reconnecting = null) }
        remote.connect(config, deviceId)
    }

    /** Cancels any retry loop and forgets the connection it would reopen. */
    private fun stopSession() {
        reconnectJob?.cancel()
        reconnectJob = null
        session = null
        reconnectAttempt = 0
        _ui.update { it.copy(autoStarting = false, reconnecting = null) }
    }

    /**
     * Decides what a failed connection means: a retry with a growing delay, or
     * a visible error the user has to resolve.
     */
    private fun onFailure(connection: ConnectionState.Failed) {
        // A dropped link cannot finish an incoming file.
        cancelIncoming()
        val retry = session != null && backoff.shouldRetry(connection.reason)
        if (retry) {
            reconnectAttempt += 1
        } else {
            reconnectAttempt = 0
            // A failed pairing must not leave a half-applied QR around.
            pendingPairing = null
        }
        _ui.update {
            it.copy(
                connection = connection,
                autoStarting = false,
                reconnecting = if (retry) ReconnectState(reconnectAttempt) else null,
            )
        }
        if (retry) {
            scheduleReconnect()
        }
    }

    /** Waits out the backoff delay, then reopens the saved pairing. */
    private fun scheduleReconnect() {
        val active = session ?: return
        reconnectJob?.cancel()
        val attempt = reconnectAttempt
        reconnectJob = viewModelScope.launch {
            delay(backoff.delayMs(attempt))
            // A manual connect or a cancel during the wait replaces the session
            // and must win over this pending retry.
            if (session !== active) return@launch
            lastSentVolume = null
            remote.connect(active.config, active.deviceId)
        }
    }

    /**
     * Updates the local volume and sends it while the slider is still moving.
     *
     * A conflated queue plus a fixed interval keeps the PC in step with the
     * finger without flooding the socket: the first value goes out at once and
     * any later ones replace each other, so the value the user lets go at is
     * always the last one sent.
     */
    fun setVolume(value: Int) {
        _ui.update { it.copy(volume = value.coerceIn(0, 100)) }
        volumeTargets.trySend(value.coerceIn(0, 100))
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

    /**
     * Types [text] on the PC. Long text is split into frames the server
     * accepts, in order.
     */
    fun sendText(text: String) {
        if (text.isEmpty()) return
        var sent = false
        for (frame in splitForKeyboard(text)) {
            if (remote.send(ClientCommand.KeyboardText(frame)) != null) {
                sent = true
            }
        }
        if (!sent) {
            _events.tryEmit(UiEvent.NotConnected)
        }
    }

    fun pressKey(key: SpecialKey) {
        if (remote.send(ClientCommand.KeyboardKey(key)) == null) {
            _events.tryEmit(UiEvent.NotConnected)
        }
    }

    /**
     * Sends one file to the PC. The stream is read in chunks on an IO thread;
     * [size] is the byte count from the picker, or -1 when it is unknown.
     */
    fun sendFile(name: String, size: Long, open: () -> InputStream) {
        if (_ui.value.transfer != null) return
        if (size > MAX_FILE_SIZE) {
            _events.tryEmit(UiEvent.FileTooLarge)
            return
        }
        val safeName = safeFileName(name)
        viewModelScope.launch {
            _ui.update { it.copy(transfer = FileTransfer(safeName, 0, size.coerceAtLeast(0))) }
            try {
                upload(safeName, size, open)
            } catch (_: Exception) {
                _events.tryEmit(UiEvent.FileReadFailed)
            } finally {
                _ui.update { it.copy(transfer = null) }
            }
        }
    }

    private suspend fun upload(name: String, size: Long, open: () -> InputStream) {
        val input = withContext(Dispatchers.IO) { open() }
        input.use { stream ->
            if (size >= 0) {
                if (!beginUpload(name, size)) return
                copyChunks(stream)
            } else {
                // Without a size the whole file has to be measured first.
                val bytes = withContext(Dispatchers.IO) { stream.readBytes() }
                if (bytes.size > MAX_FILE_SIZE) {
                    _events.tryEmit(UiEvent.FileTooLarge)
                    return
                }
                if (!beginUpload(name, bytes.size.toLong())) return
                var offset = 0
                while (offset < bytes.size) {
                    val end = minOf(offset + FILE_CHUNK_BYTES, bytes.size)
                    if (!sendChunk(bytes, offset, end)) return
                    offset = end
                }
                reportProgress(bytes.size.toLong())
            }
            if (remote.send(ClientCommand.FileEnd) == null) {
                _events.tryEmit(UiEvent.NotConnected)
            }
        }
    }

    private fun beginUpload(name: String, size: Long): Boolean {
        if (remote.send(ClientCommand.FileBegin(name, size)) != null) return true
        _events.tryEmit(UiEvent.NotConnected)
        return false
    }

    private suspend fun copyChunks(input: InputStream) {
        val buffer = ByteArray(FILE_CHUNK_BYTES)
        var sent = 0L
        var frames = 0
        while (coroutineContext.isActive) {
            val read = withContext(Dispatchers.IO) { input.read(buffer) }
            if (read <= 0) break
            if (!sendChunk(buffer, 0, read)) return
            sent += read
            if (++frames % PROGRESS_EVERY == 0) reportProgress(sent)
            // Stay under the server's chunk budget; a burst would drop bytes
            // and leave the file incomplete.
            delay(CHUNK_DELAY_MS)
        }
        reportProgress(sent)
    }

    private fun sendChunk(bytes: ByteArray, from: Int, until: Int): Boolean {
        val part = if (from == 0 && until == bytes.size) bytes else bytes.copyOfRange(from, until)
        val frame = Base64.getEncoder().encodeToString(part)
        if (remote.sendChunk(frame)) return true
        _events.tryEmit(UiEvent.NotConnected)
        return false
    }

    private fun reportProgress(sent: Long) {
        _ui.update { it.copy(transfer = it.transfer?.copy(sent = sent)) }
    }

    /** Keeps the name to one safe component the server will accept. */
    private fun safeFileName(name: String): String {
        val base = name.substringAfterLast('/').substringAfterLast('\\')
        val cleaned = base
            .map { c -> if (c.isISOControl() || c in "<>:\"|?*") '_' else c }
            .joinToString("")
            .trim()
            .trimEnd('.')
            .take(MAX_FILE_NAME_LEN)
        return cleaned.ifEmpty { "file" }
    }

    /**
     * The PC started sending a file. Chunks follow in order and are written to
     * Downloads by one task, so a fast link cannot mix the bytes up.
     */
    private fun startIncoming(name: String, size: Long) {
        val sink = incomingFiles
        if (sink == null) {
            _events.tryEmit(UiEvent.ServerError("not_supported", "phone cannot save files"))
            return
        }
        cancelIncoming()
        val safeName = safeFileName(name)
        val chunks = Channel<ByteArray>(Channel.UNLIMITED)
        incomingChunks = chunks
        _ui.update { it.copy(incoming = FileTransfer(safeName, 0, size)) }
        incomingJob = viewModelScope.launch(Dispatchers.IO) {
            var writer: IncomingFileWriter? = null
            try {
                val target = sink.create(safeName)
                writer = target
                var received = 0L
                for (bytes in chunks) {
                    target.write(bytes, bytes.size)
                    received += bytes.size
                    _ui.update { it.copy(incoming = it.incoming?.copy(sent = received)) }
                }
                // A short file is not a file: the PC dropped the link or the
                // file changed, so keep nothing and tell the user.
                if (received != size) {
                    error("received $received of $size bytes")
                }
                val saved = target.finish()
                writer = null
                _ui.update { it.copy(incoming = null, lastReceived = saved) }
                _events.tryEmit(UiEvent.FileReceived(safeName, saved.location))
            } catch (err: Exception) {
                // A failed or replaced transfer must not touch the state of the
                // file that is arriving now, and its chunks must stop piling up
                // in a channel that nobody reads.
                if (incomingChunks === chunks) {
                    incomingChunks = null
                    incomingJob = null
                    _ui.update { it.copy(incoming = null) }
                    _events.tryEmit(
                        UiEvent.ServerError("internal", err.message ?: "file write failed"),
                    )
                }
            } finally {
                writer?.discard()
            }
        }
    }

    private fun onIncomingChunk(base64: String) {
        val chunks = incomingChunks ?: return
        val bytes = try {
            Base64.getDecoder().decode(base64)
        } catch (_: IllegalArgumentException) {
            return
        }
        chunks.trySend(bytes)
    }

    /** Ends the receive loop; the writer flushes and publishes the file. */
    private fun endIncoming() {
        incomingChunks?.close()
        incomingChunks = null
        incomingJob = null
    }

    /** Stops a transfer that will never finish and removes its partial file. */
    private fun cancelIncoming() {
        incomingChunks?.close()
        incomingChunks = null
        incomingJob?.cancel()
        incomingJob = null
        if (_ui.value.incoming != null) {
            _ui.update { it.copy(incoming = null) }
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
                // While the user drags, the PC reports every step it applied;
                // letting those echoes through would fight the finger.
                val settled = System.currentTimeMillis() - lastVolumeSentAt > VOLUME_ECHO_WINDOW_MS
                it.copy(
                    volume = if (settled) message.volume else it.volume,
                    muted = message.muted,
                )
            }

            is ServerMessage.Paired -> {
                val settings = (pendingPairing ?: _ui.value.settings)
                    .copy(token = message.token)
                pendingPairing = null
                _ui.update { it.copy(settings = settings) }
                // The token is now durable, so a dropped socket can be reopened.
                deviceId?.let { id ->
                    session = Session(
                        ConnectionConfig(
                            host = settings.host,
                            port = settings.port,
                            token = settings.token,
                            fingerprint = normalizeFingerprint(settings.fingerprint),
                        ),
                        id,
                    )
                }
                viewModelScope.launch { settingsRepository.save(settings) }
            }

            is ServerMessage.Clipboard -> _ui.update { it.copy(clipboard = message.text) }

            is ServerMessage.FileSaved -> {
                _ui.update { it.copy(lastSaved = message.path) }
                _events.tryEmit(UiEvent.FileSaved(message.path))
            }

            is ServerMessage.FileSendBegin -> startIncoming(message.name, message.size)

            is ServerMessage.FileSendChunk -> onIncomingChunk(message.base64)

            is ServerMessage.FileSendEnd -> endIncoming()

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
        /** ~10 updates per second: smooth, and well under the server's cap. */
        private const val VOLUME_INTERVAL_MS = 100L

        /** Delay after which a server echo may move the slider again. */
        private const val VOLUME_ECHO_WINDOW_MS = 500L

        /** Pause between chunks: about 250 per second, under the server cap. */
        private const val CHUNK_DELAY_MS = 4L

        /** Chunks between progress updates: 32 KiB. */
        private const val PROGRESS_EVERY = 16

        fun factory(context: Context): ViewModelProvider.Factory = viewModelFactory {
            initializer {
                val appContext = context.applicationContext
                AppViewModel(
                    settingsRepository = DataStoreSettingsRepository(appContext),
                    remote = RemoteClient(),
                    incomingFiles = DownloadsFileSink(appContext),
                )
            }
        }
    }
}
