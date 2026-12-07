package ru.pcremote.app.ui

import io.mockk.every
import io.mockk.mockk
import io.mockk.verify
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.jupiter.api.AfterEach
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNotNull
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.BeforeEach
import org.junit.jupiter.api.Test
import ru.pcremote.app.data.ConnectionSettings
import ru.pcremote.app.data.SettingsRepository
import ru.pcremote.app.net.ConnectionFailure
import ru.pcremote.app.net.ConnectionState
import ru.pcremote.app.net.PairingInfo
import ru.pcremote.app.net.RemoteClient
import ru.pcremote.app.net.ServerMessage

private const val FINGERPRINT = "ab"

private val SAVED = ConnectionSettings(
    host = "192.168.1.10",
    port = 47800,
    token = "secret-token",
    fingerprint = FINGERPRINT.repeat(32),
)

private class FakeSettings(private val id: String = "device-1") : SettingsRepository {
    private val state = MutableStateFlow(SAVED)

    override val settings: StateFlow<ConnectionSettings> = state

    override suspend fun save(settings: ConnectionSettings) {
        state.value = settings
    }

    override suspend fun deviceId(): String = id
}

/**
 * Behaviour of the automatic reconnect loop. The transport is mocked, so the
 * test drives the connection state exactly as a real socket would.
 */
@OptIn(kotlinx.coroutines.ExperimentalCoroutinesApi::class)
class ReconnectTest {
    private val dispatcher = StandardTestDispatcher()

    private val states = MutableStateFlow<ConnectionState>(ConnectionState.Disconnected)
    private val events = MutableSharedFlow<ServerMessage>()

    private val remote = mockk<RemoteClient>(relaxed = true) {
        every { state } returns this@ReconnectTest.states
        every { events } returns this@ReconnectTest.events
        // A real client moves to Connecting as soon as a socket is opened.
        every { connect(any(), any()) } answers {
            this@ReconnectTest.states.value = ConnectionState.Connecting
        }
        every { disconnect() } answers {
            this@ReconnectTest.states.value = ConnectionState.Disconnected
        }
    }

    @BeforeEach
    fun setUp() {
        Dispatchers.setMain(dispatcher)
    }

    @AfterEach
    fun tearDown() {
        Dispatchers.resetMain()
    }

    @Test
    fun `a network drop is retried and the pairing is restored`() = runTest(dispatcher) {
        val vm = AppViewModel(FakeSettings(), remote)
        advanceUntilIdle()
        // The saved pairing connects as soon as the settings are loaded.
        verify(exactly = 1) { remote.connect(any(), "device-1") }

        states.value = ConnectionState.Failed(ConnectionFailure.Network)
        runCurrent()
        assertNotNull(vm.ui.value.reconnecting, "a network failure must schedule a retry")
        assertEquals(1, vm.ui.value.reconnecting?.attempt)

        advanceTimeBy(1_001)
        runCurrent()
        verify(exactly = 2) { remote.connect(any(), "device-1") }

        states.value = ConnectionState.Connected("PC", "windows")
        runCurrent()
        assertNull(vm.ui.value.reconnecting)
    }

    @Test
    fun `the delay grows with every failed attempt`() = runTest(dispatcher) {
        val vm = AppViewModel(FakeSettings(), remote)
        advanceUntilIdle()

        states.value = ConnectionState.Failed(ConnectionFailure.Network)
        runCurrent()
        assertEquals(1, vm.ui.value.reconnecting?.attempt)

        advanceTimeBy(1_001)
        runCurrent()
        states.value = ConnectionState.Failed(ConnectionFailure.Network)
        runCurrent()
        assertEquals(2, vm.ui.value.reconnecting?.attempt)

        // Second delay is 2 s: one second is not enough for another attempt.
        advanceTimeBy(1_001)
        runCurrent()
        verify(exactly = 2) { remote.connect(any(), "device-1") }

        advanceTimeBy(1_001)
        runCurrent()
        verify(exactly = 3) { remote.connect(any(), "device-1") }
    }

    @Test
    fun `a wrong token is not retried`() = runTest(dispatcher) {
        val vm = AppViewModel(FakeSettings(), remote)
        advanceUntilIdle()

        states.value = ConnectionState.Failed(ConnectionFailure.Unauthorized)
        advanceUntilIdle()

        assertNull(vm.ui.value.reconnecting)
        verify(exactly = 1) { remote.connect(any(), "device-1") }
    }

    @Test
    fun `a certificate mismatch is not retried`() = runTest(dispatcher) {
        val vm = AppViewModel(FakeSettings(), remote)
        advanceUntilIdle()

        states.value = ConnectionState.Failed(ConnectionFailure.Certificate)
        advanceUntilIdle()

        assertNull(vm.ui.value.reconnecting)
        verify(exactly = 1) { remote.connect(any(), "device-1") }
    }

    @Test
    fun `cancel stops the loop and shows the connect form`() = runTest(dispatcher) {
        val vm = AppViewModel(FakeSettings(), remote)
        advanceUntilIdle()

        states.value = ConnectionState.Failed(ConnectionFailure.Network)
        runCurrent()
        assertNotNull(vm.ui.value.reconnecting)

        vm.cancelReconnect()
        runCurrent()
        assertNull(vm.ui.value.reconnecting)

        advanceTimeBy(60_000)
        runCurrent()
        // Only the initial connect happened; the pending retry was cancelled.
        verify(exactly = 1) { remote.connect(any(), "device-1") }
        verify { remote.disconnect() }
    }

    @Test
    fun `a failed pairing keeps the saved token and address`() = runTest(dispatcher) {
        val repository = FakeSettings()
        val vm = AppViewModel(repository, remote)
        advanceUntilIdle()

        vm.pair(
            PairingInfo(
                host = "192.168.1.99",
                port = 47800,
                fingerprint = FINGERPRINT.repeat(32),
                code = "ABCD2345",
            ),
        )
        advanceUntilIdle()
        states.value = ConnectionState.Failed(ConnectionFailure.PairingRejected)
        advanceUntilIdle()

        assertEquals("secret-token", vm.ui.value.settings.token)
        assertEquals("192.168.1.10", vm.ui.value.settings.host)
        assertEquals("192.168.1.10", repository.settings.value.host)
    }

    @Test
    fun `a successful pairing stores the scanned address and token`() = runTest(dispatcher) {
        val repository = FakeSettings()
        val vm = AppViewModel(repository, remote)
        advanceUntilIdle()

        vm.pair(
            PairingInfo(
                host = "192.168.1.99",
                port = 47800,
                fingerprint = FINGERPRINT.repeat(32),
                code = "ABCD2345",
            ),
        )
        runCurrent()
        events.emit(ServerMessage.Paired("new-token"))
        advanceUntilIdle()

        assertEquals("new-token", vm.ui.value.settings.token)
        assertEquals("192.168.1.99", vm.ui.value.settings.host)
        assertEquals("new-token", repository.settings.value.token)
    }

    @Test
    fun `a pairing attempt never retries a spent code`() = runTest(dispatcher) {
        val vm = AppViewModel(FakeSettings(), remote)
        advanceUntilIdle()
        vm.pair(
            PairingInfo(
                host = "192.168.1.10",
                port = 47800,
                fingerprint = FINGERPRINT.repeat(32),
                code = "ABCD2345",
            ),
        )
        advanceUntilIdle()

        states.value = ConnectionState.Failed(ConnectionFailure.PairingRejected)
        advanceUntilIdle()

        assertNull(vm.ui.value.reconnecting)
    }
}