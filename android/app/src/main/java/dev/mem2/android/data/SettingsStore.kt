package dev.mem2.android.data

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/** Everything the client needs to talk to one mem2 server. */
data class Settings(
    val serverUrl: String = "",
    /** Decrypted token; empty in the not-yet-decrypted startup snapshot. */
    val token: String = "",
    /**
     * Voice dictation may fall back to the system cloud recognizer
     * (usually Google) when no on-device recognizer is available.
     * Off by default: prefer keeping dictated audio on the device.
     */
    val allowCloudSpeech: Boolean = false,
    /** A token is stored (presence known without decrypting it yet). */
    val hasToken: Boolean = token.isNotBlank(),
) {
    val configured: Boolean get() = serverUrl.isNotBlank() && (token.isNotBlank() || hasToken)
}

/**
 * Server URL + API token in private preferences, with the token
 * encrypted under an AndroidKeyStore AES-GCM key. Ships no stored-
 * secret library, and `allowBackup=false` in the manifest keeps the
 * ciphertext out of cloud backups entirely.
 */
class SettingsStore(context: Context) {
    private val prefs =
        context.applicationContext.getSharedPreferences("mem2_settings", Context.MODE_PRIVATE)

    /**
     * Startup snapshot: deliberately does **not** decrypt the token
     * (Keystore IPC + crypto on the main thread during cold start).
     * Callers that need the secret use [loadToken] on a background
     * dispatcher, at first network use or when Settings is saved.
     */
    fun load(): Settings = Settings(
        serverUrl = prefs.getString(KEY_URL, "") ?: "",
        allowCloudSpeech = prefs.getBoolean(KEY_CLOUD_SPEECH, false),
        hasToken = prefs.contains(KEY_TOKEN),
    )

    /** Decrypt the stored token. Call off the main thread. */
    fun loadToken(): String = prefs.getString(KEY_TOKEN, null)?.let(::decrypt).orEmpty()

    fun save(settings: Settings) {
        val editor = prefs.edit()
            .putString(KEY_URL, settings.serverUrl.trim())
            .putBoolean(KEY_CLOUD_SPEECH, settings.allowCloudSpeech)
        if (settings.token.isBlank()) {
            editor.remove(KEY_TOKEN)
        } else {
            editor.putString(KEY_TOKEN, encrypt(settings.token))
        }
        editor.apply()
    }

    private fun encrypt(plain: String): String {
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.ENCRYPT_MODE, key())
        val packed = cipher.iv + cipher.doFinal(plain.toByteArray(Charsets.UTF_8))
        return Base64.encodeToString(packed, Base64.NO_WRAP)
    }

    private fun decrypt(stored: String): String = try {
        val packed = Base64.decode(stored, Base64.NO_WRAP)
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(
            Cipher.DECRYPT_MODE,
            key(),
            GCMParameterSpec(TAG_BITS, packed.sliceArray(0 until IV_BYTES)),
        )
        String(
            cipher.doFinal(packed.sliceArray(IV_BYTES until packed.size)),
            Charsets.UTF_8,
        )
    } catch (e: Exception) {
        // Key invalidated (e.g. lock-screen reset): the stored token is
        // unrecoverable by design. Drop it and let the user reconnect.
        prefs.edit().remove(KEY_TOKEN).apply()
        ""
    }

    private fun key(): SecretKey {
        val store = KeyStore.getInstance("AndroidKeyStore")
        store.load(null)
        (store.getEntry(ALIAS, null) as? KeyStore.SecretKeyEntry)?.let { return it.secretKey }
        val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
        generator.init(
            KeyGenParameterSpec.Builder(
                ALIAS,
                KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
            )
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build(),
        )
        return generator.generateKey()
    }

    private companion object {
        const val KEY_URL = "server_url"
        const val KEY_TOKEN = "token_enc"
        const val KEY_CLOUD_SPEECH = "allow_cloud_speech"
        const val ALIAS = "dev.mem2.android.token"
        const val TRANSFORMATION = "AES/GCM/NoPadding"
        const val IV_BYTES = 12
        const val TAG_BITS = 128
    }
}
