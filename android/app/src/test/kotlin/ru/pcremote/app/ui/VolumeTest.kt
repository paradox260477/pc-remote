package ru.pcremote.app.ui

import io.mockk.every
import io.mockk.mockk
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
import org.junit.jupiter.api.BeforeEach
import org.junit.jupiter.api.Test
import ru.pcremote.app.data.ConnectionSettings
import ru.pcremote.app.data.SettingsRepository
import ru.pcremote.app.net.ClientCommand
import ru.pcremote.app.net.ConnectionFailure
import ru.pcremote.app.net.ConnectionState
import ru.pcremote.app.net.RemoteClient
import ru.pcremote.app.net.ServerMessage

private val SAVED = ConnectionSettings(
    host = "192.168.1.10",
    port = 47800,
    token = "secret-token",
    fingerprint = "ab".repeat(32),
)

private class VolumeSettings : SettingsRepository {
    private val state = MutableStateFlow(SAVED)

    override val settings: StateFlow<ConnectionSettings> = state

    override suspend fun save(settings: ConnectionSettings) {
        state.value = settings
    }

    override suspend fun deviceId(): String = "device-1"
}

/** Volume is streamed while the slider moves, not only when it is released. */
@OptIn(kotlinx.coroutines.ExperimentalCoroutinesApi::class)
class VolumeTest {
    private val dispatcher = StandardTestDispatcher()

    private val states = MutableStateFlow<ConnectionState>(ConnectionState.Connected("PC", "windows"))
    private val events = MutableSharedFlow<ServerMessage>()
    private val sent = mutableListOf<Int>()

    private val remote = mockk<RemoteClient>(relaxed = true) {
        every { state } returns this@VolumeTest.states
        every { events } returns this@VolumeTest.events
        every { send(any()) } answers {
            (firstArg<ClientCommand>() as? ClientCommand.VolumeSet)?.let { sent += it.value }
            1L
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
    fun `the first drag value is sent without waiting for release`() = runTest(dispatcher) {
        val vm = AppViewModel(VolumeSettings(), remote)
        advanceUntilIdle()

        vm.setVolume(10)
        runCurrent()

        assertEquals(listOf(10), sent, "a drag must reach the PC immediately")
        assertEquals(10, vm.ui.value.volume, "the label follows the finger")
    }

    @Test
    fun `rapid changes are coalesced and the newest value wins`() = runTest(dispatcher) {
        val vm = AppViewModel(VolumeSettings(), remote)
        advanceUntilIdle()

        vm.setVolume(10)
        runCurrent()
        vm.setVolume(20)
        vm.setVolume(30)
        advanceTimeBy(150)
        runCurrent()

        assertEquals(listOf(10, 30), sent)
        assertEquals(30, vm.ui.value.volume)
    }

    @Test
    fun `repeating the same value does not send twice`() = runTest(dispatcher) {
        val vm = AppViewModel(VolumeSettings(), remote)
        advanceUntilIdle()

        vm.setVolume(42)
        advanceUntilIdle()
        vm.setVolume(42)
        advanceUntilIdle()

        assertEquals(listOf(42), sent)
    }

    @Test
    fun `the same value is sent again after a reconnect`() = runTest(dispatcher) {
        val vm = AppViewModel(VolumeSettings(), remote)
        advanceUntilIdle()
        vm.setVolume(42)
        advanceUntilIdle()

        states.value = ConnectionState.Failed(ConnectionFailure.Network)
        runCurrent()
        advanceTimeBy(1_001)
        runCurrent()

        // The new socket has seen no value, so the first move to 42 matters.
        vm.setVolume(42)
        advanceUntilIdle()
        assertEquals(listOf(42, 42), sent)
    }

    @Test
    fun `an older server echo does not move the slider back`() = runTest(dispatcher) {
        val vm = AppViewModel(VolumeSettings(), remote)
        advanceUntilIdle()

        vm.setVolume(70)
        runCurrent()
        // The PC reports an intermediate level it applied earlier.
        events.tryEmit(ServerMessage.State(volume = 20, muted = false))
        runCurrent()

        assertEquals(70, vm.ui.value.volume)
    }
}