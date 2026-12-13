package dev.mem2.android.data

import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/**
 * [SettingsStore]'s preferences contract on a Robolectric `Context`.
 *
 * The API token itself is encrypted under an `AndroidKeyStore` AES-GCM key.
 * That keystore is a device service (keystore2): Robolectric has no provider
 * for it, so encrypt/decrypt — and therefore `save` with a non-blank token —
 * is `connectedAndroidTest` territory, not JVM territory. No production seam
 * was introduced to fake it here. What *is* testable off-device is everything
 * around it: the startup snapshot's rules, the plain settings roundtrip, and
 * the behaviour when a stored blob cannot be decrypted.
 */
@RunWith(RobolectricTestRunner::class)
// Robolectric 4.15.1 has no API-36 (`android-all`) image yet, so the
// highest one it can emulate: the behaviour under test is API-independent.
@Config(sdk = [35])
class SettingsStoreTest {

    private fun context() = ApplicationProvider.getApplicationContext<android.app.Application>()

    private fun store() = SettingsStore(context())

    private fun prefs() =
        context().getSharedPreferences("mem2_settings", android.content.Context.MODE_PRIVATE)

    @Test
    fun anEmptyStoreReportsNothingConfigured() {
        val settings = store().load()

        assertEquals("", settings.serverUrl)
        assertFalse(settings.allowCloudSpeech)
        assertFalse(settings.hasToken)
        assertFalse(settings.configured)
        assertEquals("", store().loadToken())
    }

    @Test
    fun urlAndCloudSpeechFlagSurviveAReload() {
        store().save(
            Settings(
                serverUrl = "  https://mem2.example.org/  ",
                token = "",
                allowCloudSpeech = true,
            ),
        )

        // Read back through a new instance: the same private prefs file.
        val settings = store().load()
        assertEquals("https://mem2.example.org/", settings.serverUrl)
        assertTrue(settings.allowCloudSpeech)
        assertFalse(settings.hasToken)
        assertFalse(settings.configured)
    }

    @Test
    fun aStoredTokenMakesTheAppConfiguredWithoutDecryptingIt() {
        prefs().edit()
            .putString("server_url", "https://mem2.example.org")
            .putString("token_enc", "not-a-real-keystore-blob")
            .apply()

        val settings = store().load()
        // `load()` deliberately skips Keystore IPC during cold start: it
        // reports presence only, and the UI can then route to Search.
        assertEquals("", settings.token)
        assertTrue(settings.hasToken)
        assertTrue(settings.configured)
    }

    @Test
    fun aBlobThatCannotBeDecryptedIsDroppedInsteadOfCrashing() {
        prefs().edit().putString("token_enc", "not-a-real-keystore-blob").apply()

        // On a device this is the lock-screen-reset case (the key is gone);
        // off-device it is the missing AndroidKeyStore provider. Either way
        // the store must swallow it, clear the secret, and stay usable.
        assertEquals("", store().loadToken())
        assertFalse(store().load().hasToken)
        assertEquals("", store().loadToken())

        store().save(Settings(serverUrl = "http://192.168.1.10:8799", token = ""))
        assertEquals("http://192.168.1.10:8799", store().load().serverUrl)
        assertFalse(store().load().hasToken)
    }

    @Test
    fun savingWithoutATokenRemovesWhateverWasStored() {
        prefs().edit()
            .putString("server_url", "https://old.example.org")
            .putString("token_enc", "stale-blob")
            .putBoolean("allow_cloud_speech", true)
            .apply()

        store().save(Settings(serverUrl = "https://new.example.org", token = "", allowCloudSpeech = false))

        val settings = store().load()
        assertEquals("https://new.example.org", settings.serverUrl)
        assertFalse(settings.hasToken)
        // `save` writes every field it owns, so nothing stale survives.
        assertFalse(settings.allowCloudSpeech)
    }
}
