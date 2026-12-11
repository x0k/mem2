package dev.mem2.android.ui

import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.speech.RecognitionListener
import android.speech.RecognizerIntent
import android.speech.SpeechRecognizer
import dev.mem2.android.R
import java.util.Locale

/**
 * One-shot voice dictation through the system `SpeechRecognizer`.
 *
 * Prefers the on-device recognizer (API 31+, `createOnDeviceSpeechRecognizer`)
 * so dictated audio never leaves the phone. When the device has no
 * on-device service, it falls back to the default (cloud) recognizer
 * only if the user opted in via [allowCloudSpeech] in Settings —
 * otherwise it reports why, and the keyboard's own microphone key
 * remains available as the always-present alternative.
 *
 * All methods must be called on the main thread, like the platform API.
 */
class SpeechDictation(
    context: Context,
    private val allowCloudSpeech: Boolean,
    private val onPartial: (String) -> Unit,
    private val onFinal: (String) -> Unit,
    private val onError: (String) -> Unit,
    private val onListeningChange: (Boolean) -> Unit,
) {
    private val appContext = context.applicationContext
    private var recognizer: SpeechRecognizer? = null

    var listening: Boolean = false
        private set

    fun start() {
        if (listening) return
        if (!SpeechRecognizer.isRecognitionAvailable(appContext)) {
            onError(appContext.getString(R.string.speech_unavailable))
            return
        }
        val created = createRecognizer() ?: run {
            onError(appContext.getString(R.string.speech_ondevice_unavailable))
            return
        }
        recognizer = created
        created.setRecognitionListener(object : RecognitionListener {
            override fun onReadyForSpeech(params: Bundle?) = setListening(true)
            override fun onBeginningOfSpeech() = setListening(true)
            override fun onRmsChanged(rmsdB: Float) = Unit
            override fun onBufferReceived(buffer: ByteArray?) = Unit
            override fun onEndOfSpeech() = setListening(false)
            override fun onError(error: Int) {
                setListening(false)
                onError(describeError(error))
            }

            override fun onResults(results: Bundle?) {
                setListening(false)
                val text = results
                    ?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)
                    ?.firstOrNull()
                    .orEmpty()
                if (text.isBlank()) {
                    onError(appContext.getString(R.string.speech_did_not_catch))
                } else {
                    onFinal(text)
                }
            }

            override fun onPartialResults(partialResults: Bundle?) {
                val text = partialResults
                    ?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)
                    ?.firstOrNull()
                    .orEmpty()
                if (text.isNotBlank()) onPartial(text)
            }

            override fun onEvent(eventType: Int, params: Bundle?) = Unit
        })
        val intent = Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH).apply {
            putExtra(
                RecognizerIntent.EXTRA_LANGUAGE_MODEL,
                RecognizerIntent.LANGUAGE_MODEL_FREE_FORM,
            )
            putExtra(RecognizerIntent.EXTRA_LANGUAGE, Locale.getDefault().toLanguageTag())
            putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, true)
            putExtra(RecognizerIntent.EXTRA_MAX_RESULTS, 1)
        }
        try {
            created.startListening(intent)
            setListening(true)
        } catch (e: SecurityException) {
            onError(appContext.getString(R.string.speech_permission_denied))
            destroy()
        } catch (e: Exception) {
            onError(
                appContext.getString(
                    R.string.speech_start_failed,
                    e.message?.take(120) ?: appContext.getString(R.string.speech_unknown_error),
                ),
            )
            destroy()
        }
    }

    fun stop() {
        recognizer?.stopListening()
        setListening(false)
    }

    fun destroy() {
        try {
            recognizer?.destroy()
        } catch (e: Exception) {
            // Already released; destroying twice is a platform no-op we
            // still guard so composable disposal can never crash.
        }
        recognizer = null
        setListening(false)
    }

    private fun setListening(value: Boolean) {
        listening = value
        onListeningChange(value)
    }

    private fun createRecognizer(): SpeechRecognizer? {
        val onDeviceAvailable = Build.VERSION.SDK_INT >= Build.VERSION_CODES.S &&
            try {
                SpeechRecognizer.isOnDeviceRecognitionAvailable(appContext)
            } catch (e: Exception) {
                false
            }
        return when {
            onDeviceAvailable -> try {
                SpeechRecognizer.createOnDeviceSpeechRecognizer(appContext)
            } catch (e: Exception) {
                if (allowCloudSpeech) SpeechRecognizer.createSpeechRecognizer(appContext) else null
            }

            allowCloudSpeech -> SpeechRecognizer.createSpeechRecognizer(appContext)
            else -> null
        }
    }

    private fun describeError(error: Int): String = when (error) {
        SpeechRecognizer.ERROR_NETWORK,
        SpeechRecognizer.ERROR_NETWORK_TIMEOUT,
        -> appContext.getString(R.string.speech_error_network)

        SpeechRecognizer.ERROR_NO_MATCH -> appContext.getString(R.string.speech_did_not_catch)
        SpeechRecognizer.ERROR_SPEECH_TIMEOUT -> appContext.getString(R.string.speech_error_timeout)
        SpeechRecognizer.ERROR_AUDIO -> appContext.getString(R.string.speech_error_audio)
        SpeechRecognizer.ERROR_INSUFFICIENT_PERMISSIONS -> appContext.getString(R.string.speech_permission_denied)
        SpeechRecognizer.ERROR_LANGUAGE_UNAVAILABLE,
        SpeechRecognizer.ERROR_LANGUAGE_NOT_SUPPORTED,
        -> appContext.getString(R.string.speech_error_language)

        SpeechRecognizer.ERROR_SERVER,
        SpeechRecognizer.ERROR_SERVER_DISCONNECTED,
        -> appContext.getString(R.string.speech_error_service)

        else -> appContext.getString(R.string.speech_error_generic, error)
    }
}
