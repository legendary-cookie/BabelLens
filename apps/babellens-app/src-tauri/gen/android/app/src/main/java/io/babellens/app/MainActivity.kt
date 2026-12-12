package io.babellens.app

import android.Manifest
import android.annotation.SuppressLint
import android.app.Activity
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.PixelFormat
import android.hardware.display.DisplayManager
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.ImageReader
import android.media.MediaRecorder
import android.media.projection.MediaProjection
import android.media.projection.MediaProjectionManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import android.speech.RecognitionListener
import android.speech.RecognizerIntent
import android.speech.SpeechRecognizer
import android.speech.tts.TextToSpeech
import android.util.Base64
import android.util.DisplayMetrics
import android.webkit.JavascriptInterface
import android.webkit.WebView
import androidx.activity.enableEdgeToEdge
import androidx.core.app.ActivityCompat
import androidx.core.content.ContextCompat
import com.google.mlkit.common.model.DownloadConditions
import com.google.mlkit.nl.languageid.LanguageIdentification
import com.google.mlkit.nl.translate.TranslateLanguage
import com.google.mlkit.nl.translate.Translation
import com.google.mlkit.nl.translate.TranslatorOptions
import org.json.JSONObject
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.Locale

class MainActivity : TauriActivity() {

    companion object {
        private const val REQ_RECORD_AUDIO = 1001
        private const val REQ_MEDIA_PROJECTION = 1002
        private const val SAMPLE_RATE = 16000
    }

    private var hostWebView: WebView? = null
    private val mainHandler = Handler(Looper.getMainLooper())

    @Volatile
    private var recording = false
    private var captureThread: Thread? = null
    private var pendingStartMode: String? = null
    private var pendingNativeSpeech = false
    private var pendingSpeechLang = "auto"
    private var pendingOcrScript: String = "latin"

    private var speechRecognizer: SpeechRecognizer? = null
    @Volatile
    private var nativeSpeechActive = false
    private var nativeSpeechMode = "listen"
    private var nativeSpeechLang = "auto"

    private var tts: TextToSpeech? = null
    @Volatile
    private var ttsReady = false

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)

        // Proactively ask for Microphone permission on first launch so users never have to hunt for it.
        if (!hasRecordAudioPermission()) {
            mainHandler.postDelayed({
                if (!hasRecordAudioPermission()) {
                    ActivityCompat.requestPermissions(
                        this,
                        arrayOf(Manifest.permission.RECORD_AUDIO),
                        REQ_RECORD_AUDIO
                    )
                }
            }, 600)
        }

        // Initialize optional built-in Android TTS engine lazily.
        tts = TextToSpeech(this) { status ->
            ttsReady = (status == TextToSpeech.SUCCESS)
        }
    }

    override fun onWebViewCreate(webView: WebView) {
        super.onWebViewCreate(webView)
        hostWebView = webView
        webView.addJavascriptInterface(BabelAndroidBridge(), "BabelAndroid")
    }

    override fun onDestroy() {
        stopMicInternal()
        stopNativeSpeechInternal()
        try {
            tts?.stop()
            tts?.shutdown()
        } catch (_: Throwable) {}
        tts = null
        super.onDestroy()
    }

    override fun onRequestPermissionsResult(
        requestCode: Int,
        permissions: Array<out String>,
        grantResults: IntArray
    ) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (requestCode == REQ_RECORD_AUDIO) {
            val mode = pendingStartMode
            val useNative = pendingNativeSpeech
            val lang = pendingSpeechLang
            pendingStartMode = null
            pendingNativeSpeech = false
            val granted = grantResults.isNotEmpty() &&
                grantResults[0] == PackageManager.PERMISSION_GRANTED
            if (granted && mode != null) {
                if (useNative) {
                    val ok = startNativeSpeechInternal(lang, mode)
                    notifyJsMicState(if (ok) "started_native" else "error", mode)
                } else {
                    val ok = startMicInternal(mode)
                    notifyJsMicState(if (ok) "started" else "error", mode)
                }
            } else if (mode != null) {
                notifyJsMicState("denied", mode)
            }
        }
    }

    @Suppress("DEPRECATION")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode == REQ_MEDIA_PROJECTION) {
            if (resultCode != Activity.RESULT_OK || data == null) {
                notifyJsOcrError("Screen capture permission denied")
                return
            }
            val svcIntent = Intent(this, BabelCaptureService::class.java)
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                startForegroundService(svcIntent)
            } else {
                startService(svcIntent)
            }
            mainHandler.postDelayed({
                captureOneFrameWithProjection(resultCode, data, pendingOcrScript)
            }, 250)
        }
    }

    private fun captureOneFrameWithProjection(resultCode: Int, data: Intent, script: String) {
        val mgr = getSystemService(Context.MEDIA_PROJECTION_SERVICE) as MediaProjectionManager
        val projection: MediaProjection = try {
            mgr.getMediaProjection(resultCode, data)
        } catch (t: Throwable) {
            notifyJsOcrError("Could not start MediaProjection: ${t.message}")
            return
        } ?: run {
            notifyJsOcrError("MediaProjection returned null")
            return
        }

        val dm = DisplayMetrics()
        @Suppress("DEPRECATION")
        windowManager.defaultDisplay.getRealMetrics(dm)
        val width = dm.widthPixels.coerceAtLeast(320)
        val height = dm.heightPixels.coerceAtLeast(320)
        val density = dm.densityDpi.coerceAtLeast(160)

        val reader = ImageReader.newInstance(width, height, PixelFormat.RGBA_8888, 2)
        val vdisplay = projection.createVirtualDisplay(
            "BabelLensCapture",
            width,
            height,
            density,
            DisplayManager.VIRTUAL_DISPLAY_FLAG_AUTO_MIRROR,
            reader.surface,
            null,
            null
        )

        mainHandler.postDelayed({
            try {
                val image = reader.acquireLatestImage()
                if (image == null) {
                    notifyJsOcrError("No screen frame available yet")
                    return@postDelayed
                }
                val plane = image.planes[0]
                val buffer = plane.buffer
                val pixelStride = plane.pixelStride
                val rowStride = plane.rowStride
                val rowPadding = rowStride - pixelStride * width
                val padded = Bitmap.createBitmap(
                    width + rowPadding / pixelStride,
                    height,
                    Bitmap.Config.ARGB_8888
                )
                padded.copyPixelsFromBuffer(buffer)
                image.close()

                val cropped = Bitmap.createBitmap(padded, 0, 0, width, height)
                if (cropped !== padded) padded.recycle()

                BabelCaptureService.recognizeBitmap(
                    cropped,
                    script,
                    onResult = { json ->
                        cropped.recycle()
                        notifyJsOcrResult(json, width, height)
                    },
                    onError = { err ->
                        cropped.recycle()
                        notifyJsOcrError(err)
                    }
                )
            } catch (t: Throwable) {
                notifyJsOcrError("Screen capture error: ${t.message}")
            } finally {
                try { vdisplay?.release() } catch (_: Throwable) {}
                try { reader.close() } catch (_: Throwable) {}
                try { projection.stop() } catch (_: Throwable) {}
            }
        }, 300)
    }

    private fun hasRecordAudioPermission(): Boolean {
        return ContextCompat.checkSelfPermission(
            this,
            Manifest.permission.RECORD_AUDIO
        ) == PackageManager.PERMISSION_GRANTED
    }

    private fun notifyJsMicState(state: String, mode: String) {
        val wv = hostWebView ?: return
        val stateQ = JSONObject.quote(state)
        val modeQ = JSONObject.quote(mode)
        wv.post {
            wv.evaluateJavascript(
                "window.__BABEL_ANDROID_MIC_STATE__ && window.__BABEL_ANDROID_MIC_STATE__($stateQ,$modeQ);",
                null
            )
        }
    }

    private fun notifyJsTranscript(text: String, mode: String) {
        val wv = hostWebView ?: return
        val escaped = JSONObject.quote(text)
        val modeQ = JSONObject.quote(mode)
        wv.post {
            wv.evaluateJavascript(
                "window.__BABEL_ANDROID_TRANSCRIPT__ && window.__BABEL_ANDROID_TRANSCRIPT__($escaped,$modeQ);",
                null
            )
        }
    }

    private fun notifyJsOcrResult(json: String, width: Int, height: Int) {
        val wv = hostWebView ?: return
        val escaped = JSONObject.quote(json)
        wv.post {
            wv.evaluateJavascript(
                "window.__BABEL_ANDROID_OCR__ && window.__BABEL_ANDROID_OCR__($escaped,$width,$height);",
                null
            )
        }
    }

    private fun notifyJsOcrError(err: String) {
        val wv = hostWebView ?: return
        val escaped = JSONObject.quote(err)
        wv.post {
            wv.evaluateJavascript(
                "window.__BABEL_ANDROID_OCR_ERR__ && window.__BABEL_ANDROID_OCR_ERR__($escaped);",
                null
            )
        }
    }

    private fun notifyJsTranslateRes(reqId: String, translated: String?, err: String?) {
        val wv = hostWebView ?: return
        val idQ = JSONObject.quote(reqId)
        val trQ = if (translated != null) JSONObject.quote(translated) else "null"
        val erQ = if (err != null) JSONObject.quote(err) else "null"
        wv.post {
            wv.evaluateJavascript(
                "window.__BABEL_ANDROID_TRANSLATE_RES__ && window.__BABEL_ANDROID_TRANSLATE_RES__($idQ,$trQ,$erQ);",
                null
            )
        }
    }

    private fun startNativeSpeechInternal(langTag: String, mode: String): Boolean {
        if (!hasRecordAudioPermission()) return false
        if (!SpeechRecognizer.isRecognitionAvailable(this)) return false
        nativeSpeechActive = true
        nativeSpeechMode = mode
        nativeSpeechLang = langTag
        mainHandler.post { launchSpeechRecognizerCycle() }
        return true
    }

    private fun launchSpeechRecognizerCycle() {
        if (!nativeSpeechActive) return
        try {
            speechRecognizer?.destroy()
        } catch (_: Throwable) {}
        val sr = SpeechRecognizer.createSpeechRecognizer(this)
        speechRecognizer = sr
        sr.setRecognitionListener(object : RecognitionListener {
            override fun onReadyForSpeech(params: Bundle?) {}
            override fun onBeginningOfSpeech() {}
            override fun onRmsChanged(rmsdB: Float) {}
            override fun onBufferReceived(buffer: ByteArray?) {}
            override fun onEndOfSpeech() {}
            override fun onError(error: Int) {
                if (nativeSpeechActive) {
                    mainHandler.postDelayed({ launchSpeechRecognizerCycle() }, 350)
                }
            }
            override fun onResults(results: Bundle?) {
                val matches = results?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)
                val best = matches?.firstOrNull()?.trim().orEmpty()
                if (best.isNotEmpty()) {
                    notifyJsTranscript(best, nativeSpeechMode)
                }
                if (nativeSpeechActive) {
                    mainHandler.postDelayed({ launchSpeechRecognizerCycle() }, 180)
                }
            }
            override fun onPartialResults(partialResults: Bundle?) {}
            override fun onEvent(eventType: Int, params: Bundle?) {}
        })

        val intent = Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH).apply {
            putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
            putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, false)
            if (nativeSpeechLang.isNotBlank() && nativeSpeechLang != "auto") {
                putExtra(RecognizerIntent.EXTRA_LANGUAGE, nativeSpeechLang)
            }
        }
        try {
            sr.startListening(intent)
        } catch (_: Throwable) {
            if (nativeSpeechActive) {
                mainHandler.postDelayed({ launchSpeechRecognizerCycle() }, 600)
            }
        }
    }

    private fun stopNativeSpeechInternal() {
        nativeSpeechActive = false
        mainHandler.post {
            try {
                speechRecognizer?.stopListening()
                speechRecognizer?.destroy()
            } catch (_: Throwable) {}
            speechRecognizer = null
        }
    }

    @SuppressLint("MissingPermission")
    private fun startMicInternal(mode: String): Boolean {
        stopMicInternal()
        if (!hasRecordAudioPermission()) return false

        val minBuf = AudioRecord.getMinBufferSize(
            SAMPLE_RATE,
            AudioFormat.CHANNEL_IN_MONO,
            AudioFormat.ENCODING_PCM_16BIT
        )
        if (minBuf <= 0) return false

        val frameSamples = 1600 // 100 ms @ 16 kHz
        val bufBytes = maxOf(minBuf * 2, frameSamples * 4)

        val recorder = try {
            AudioRecord(
                MediaRecorder.AudioSource.VOICE_RECOGNITION,
                SAMPLE_RATE,
                AudioFormat.CHANNEL_IN_MONO,
                AudioFormat.ENCODING_PCM_16BIT,
                bufBytes
            )
        } catch (_: Throwable) {
            return false
        }

        if (recorder.state != AudioRecord.STATE_INITIALIZED) {
            recorder.release()
            return false
        }

        recording = true
        try {
            recorder.startRecording()
        } catch (_: Throwable) {
            recording = false
            recorder.release()
            return false
        }

        captureThread = Thread({
            val pcmShorts = ShortArray(frameSamples)
            val byteBuf = ByteBuffer.allocate(frameSamples * 2).order(ByteOrder.LITTLE_ENDIAN)
            try {
                while (recording) {
                    val read = recorder.read(pcmShorts, 0, pcmShorts.size)
                    if (read > 0) {
                        byteBuf.clear()
                        for (i in 0 until read) {
                            byteBuf.putShort(pcmShorts[i])
                        }
                        val b64 = Base64.encodeToString(byteBuf.array(), 0, read * 2, Base64.NO_WRAP)
                        val wv = hostWebView
                        wv?.post {
                            wv.evaluateJavascript(
                                "window.__BABEL_ANDROID_PCM__ && window.__BABEL_ANDROID_PCM__('$b64');",
                                null
                            )
                        }
                    }
                }
            } finally {
                try {
                    recorder.stop()
                } catch (_: Throwable) {
                }
                recorder.release()
            }
        }, "BabelMicCapture").apply { start() }

        return true
    }

    private fun stopMicInternal() {
        recording = false
        try {
            captureThread?.join(400)
        } catch (_: InterruptedException) {
        }
        captureThread = null
    }

    inner class BabelAndroidBridge {
        @JavascriptInterface
        fun hasAudioPermission(): Boolean = hasRecordAudioPermission()

        @JavascriptInterface
        fun requestAudioPermission() {
            runOnUiThread {
                ActivityCompat.requestPermissions(
                    this@MainActivity,
                    arrayOf(Manifest.permission.RECORD_AUDIO),
                    REQ_RECORD_AUDIO
                )
            }
        }

        @JavascriptInterface
        fun openAppSettings() {
            runOnUiThread {
                val intent = Intent(
                    Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                    Uri.parse("package:$packageName")
                )
                startActivity(intent)
            }
        }

        @JavascriptInterface
        fun speak(text: String, langCode: String, rate: Float) {
            if (!ttsReady || text.isBlank()) return
            runOnUiThread {
                try {
                    val engine = tts ?: return@runOnUiThread
                    if (langCode.isNotBlank() && langCode != "auto") {
                        engine.language = Locale.forLanguageTag(langCode)
                    }
                    engine.setSpeechRate(rate.coerceIn(0.6f, 1.6f))
                    engine.speak(text, TextToSpeech.QUEUE_FLUSH, null, "babellens_tts")
                } catch (_: Throwable) {}
            }
        }

        @JavascriptInterface
        fun stopSpeaking() {
            runOnUiThread {
                try { tts?.stop() } catch (_: Throwable) {}
            }
        }

        private fun runMlKitTranslate(reqId: String, text: String, src: String, dst: String) {
            if (src == dst || text.isBlank()) {
                notifyJsTranslateRes(reqId, text, null)
                return
            }
            val opts = TranslatorOptions.Builder()
                .setSourceLanguage(src)
                .setTargetLanguage(dst)
                .build()
            val client = Translation.getClient(opts)
            val conds = DownloadConditions.Builder().build()
            client.downloadModelIfNeeded(conds)
                .addOnSuccessListener {
                    client.translate(text)
                        .addOnSuccessListener { translated ->
                            notifyJsTranslateRes(reqId, translated, null)
                            client.close()
                        }
                        .addOnFailureListener { e ->
                            notifyJsTranslateRes(reqId, null, e.message ?: "ML Kit translate failed")
                            client.close()
                        }
                }
                .addOnFailureListener { e ->
                    notifyJsTranslateRes(reqId, null, e.message ?: "ML Kit model download failed")
                    client.close()
                }
        }

        @JavascriptInterface
        fun translateOnDevice(reqId: String, text: String, srcLang: String, dstLang: String) {
            if (text.isBlank()) {
                notifyJsTranslateRes(reqId, text, null)
                return
            }
            val dst = TranslateLanguage.fromLanguageTag(dstLang.trim())
            if (dst == null) {
                notifyJsTranslateRes(reqId, null, "Unsupported ML Kit language: $dstLang")
                return
            }
            val trimmedSrc = srcLang.trim()
            if (trimmedSrc.isBlank() || trimmedSrc.equals("auto", ignoreCase = true)) {
                val identifier = LanguageIdentification.getClient()
                identifier.identifyLanguage(text)
                    .addOnSuccessListener { identified ->
                        identifier.close()
                        if (identified.isBlank() || identified == "und") {
                            notifyJsTranslateRes(reqId, null, "Unsupported ML Kit language: undetermined")
                            return@addOnSuccessListener
                        }
                        val resolvedSrc = TranslateLanguage.fromLanguageTag(identified)
                        if (resolvedSrc == null) {
                            notifyJsTranslateRes(reqId, null, "Unsupported ML Kit language: $identified")
                            return@addOnSuccessListener
                        }
                        runMlKitTranslate(reqId, text, resolvedSrc, dst)
                    }
                    .addOnFailureListener { e ->
                        identifier.close()
                        notifyJsTranslateRes(reqId, null, e.message ?: "ML Kit language identification failed")
                    }
            } else {
                val resolvedSrc = TranslateLanguage.fromLanguageTag(trimmedSrc)
                if (resolvedSrc == null) {
                    notifyJsTranslateRes(reqId, null, "Unsupported ML Kit language: $srcLang")
                    return
                }
                runMlKitTranslate(reqId, text, resolvedSrc, dst)
            }
        }

        @JavascriptInterface
        fun startNativeSpeech(langTag: String, mode: String): String {
            if (!hasRecordAudioPermission()) {
                pendingStartMode = mode
                pendingNativeSpeech = true
                pendingSpeechLang = langTag
                runOnUiThread {
                    ActivityCompat.requestPermissions(
                        this@MainActivity,
                        arrayOf(Manifest.permission.RECORD_AUDIO),
                        REQ_RECORD_AUDIO
                    )
                }
                return "permission_requested"
            }
            if (!SpeechRecognizer.isRecognitionAvailable(this@MainActivity)) {
                return if (startMicInternal(mode)) "fallback_pcm" else "error"
            }
            return if (startNativeSpeechInternal(langTag, mode)) "started" else "error"
        }

        @JavascriptInterface
        fun stopNativeSpeech() {
            stopNativeSpeechInternal()
        }

        @JavascriptInterface
        fun startMicCapture(mode: String): String {
            if (!hasRecordAudioPermission()) {
                pendingStartMode = mode
                pendingNativeSpeech = false
                runOnUiThread {
                    ActivityCompat.requestPermissions(
                        this@MainActivity,
                        arrayOf(Manifest.permission.RECORD_AUDIO),
                        REQ_RECORD_AUDIO
                    )
                }
                return "permission_requested"
            }
            return if (startMicInternal(mode)) "started" else "error"
        }

        @JavascriptInterface
        fun stopMicCapture() {
            stopMicInternal()
        }

        @JavascriptInterface
        @Suppress("DEPRECATION")
        fun captureScreenOnce(script: String) {
            pendingOcrScript = script.ifBlank { "latin" }
            runOnUiThread {
                val mgr = getSystemService(Context.MEDIA_PROJECTION_SERVICE) as MediaProjectionManager
                startActivityForResult(mgr.createScreenCaptureIntent(), REQ_MEDIA_PROJECTION)
            }
        }

        @JavascriptInterface
        fun hasOverlayPermission(): Boolean = Settings.canDrawOverlays(this@MainActivity)

        @JavascriptInterface
        fun requestOverlayPermission() {
            if (!Settings.canDrawOverlays(this@MainActivity)) {
                runOnUiThread {
                    val intent = Intent(
                        Settings.ACTION_MANAGE_OVERLAY_PERMISSION,
                        Uri.parse("package:$packageName")
                    )
                    startActivity(intent)
                }
            }
        }

        @JavascriptInterface
        fun showOverlaySubtitle(text: String) {
            val intent = Intent(this@MainActivity, BabelCaptureService::class.java).apply {
                action = BabelCaptureService.ACTION_UPDATE_OVERLAY
                putExtra(BabelCaptureService.EXTRA_TEXT, text)
            }
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                startForegroundService(intent)
            } else {
                startService(intent)
            }
        }

        @JavascriptInterface
        fun hideOverlay() {
            val intent = Intent(this@MainActivity, BabelCaptureService::class.java).apply {
                action = BabelCaptureService.ACTION_HIDE_OVERLAY
            }
            startService(intent)
        }
    }
}
