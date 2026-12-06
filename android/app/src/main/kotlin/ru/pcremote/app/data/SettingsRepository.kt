package ru.pcremote.app.data

import android.content.Context
import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.intPreferencesKey
import androidx.datastore.preferences.core.stringPreferencesKey
import androidx.datastore.preferences.preferencesDataStore
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import ru.pcremote.app.net.DEFAULT_PORT
import java.util.UUID

/** Connection parameters persisted between launches. */
data class ConnectionSettings(
    val host: String = "",
    val port: Int = DEFAULT_PORT,
    val token: String = "",
    /** Pinned SHA-256 certificate fingerprint learned from the pairing QR. */
    val fingerprint: String = "",
)

interface SettingsRepository {
    val settings: Flow<ConnectionSettings>

    suspend fun save(settings: ConnectionSettings)

    /** Returns the stable installation id, creating it on first use. */
    suspend fun deviceId(): String
}

private val Context.settingsDataStore: DataStore<Preferences> by preferencesDataStore(
    name = "pc_remote_settings",
)

class DataStoreSettingsRepository(private val context: Context) : SettingsRepository {
    private val deviceIdMutex = Mutex()

    override val settings: Flow<ConnectionSettings> = context.settingsDataStore.data.map { prefs ->
        ConnectionSettings(
            host = prefs[KEY_HOST].orEmpty(),
            port = prefs[KEY_PORT] ?: DEFAULT_PORT,
            token = prefs[KEY_TOKEN].orEmpty(),
            fingerprint = prefs[KEY_FINGERPRINT].orEmpty(),
        )
    }

    override suspend fun save(settings: ConnectionSettings) {
        context.settingsDataStore.edit { prefs ->
            prefs[KEY_HOST] = settings.host.trim()
            prefs[KEY_PORT] = settings.port
            prefs[KEY_TOKEN] = settings.token.trim()
            prefs[KEY_FINGERPRINT] = settings.fingerprint.trim().lowercase()
        }
    }

    override suspend fun deviceId(): String = deviceIdMutex.withLock {
        val existing = context.settingsDataStore.data.first()[KEY_DEVICE_ID]
        if (existing != null) {
            return@withLock existing
        }

        val created = UUID.randomUUID().toString()
        context.settingsDataStore.edit { prefs -> prefs[KEY_DEVICE_ID] = created }
        created
    }

    private companion object {
        val KEY_HOST = stringPreferencesKey("host")
        val KEY_PORT = intPreferencesKey("port")
        val KEY_TOKEN = stringPreferencesKey("token")
        val KEY_FINGERPRINT = stringPreferencesKey("fingerprint")
        val KEY_DEVICE_ID = stringPreferencesKey("device_id")
    }
}
