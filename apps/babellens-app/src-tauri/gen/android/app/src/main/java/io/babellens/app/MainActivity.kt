package io.babellens.app

import android.Manifest
import android.annotation.SuppressLint
import android.app.Activity
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Matrix
import android.graphics.PixelFormat
import android.hardware.display.DisplayManager
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.ExifInterface
import android.media.ImageReader
import android.media.MediaRecorder
import android.media.projection.MediaProjection
import android.media.projection.MediaProjectionManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.provider.MediaStore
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
import androidx.core.content.FileProvider
import com.google.mlkit.common.model.DownloadConditions
import com.google.mlkit.nl.languageid.LanguageIdentification
import com.google.mlkit.nl.translate.TranslateLanguage
import com.google.mlkit.nl.translate.Translation
import com.google.mlkit.nl.translate.TranslatorOptions
import com.google.mlkit.vision.common.InputImage
import com.google.mlkit.vision.text.TextRecognition
import com.google.mlkit.vision.text.chinese.ChineseTextRecognizerOptions
import com.google.mlkit.vision.text.japanese.JapaneseTextRecognizerOptions
import com.google.mlkit.vision.text.korean.KoreanTextRecognizerOptions
import com.google.mlkit.vision.text.latin.TextRecognizerOptions
import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.io.File
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.Locale

class MainActivity : TauriActivity() {

    companion object {
        private const val REQ_RECORD_AUDIO = 1001
        private const val REQ_MEDIA_PROJECTION = 1002
        private const val REQ_CAMERA_PERMISSION = 4202
        private const val REQ_CAMERA_CAPTURE = 4203
        private const val REQ_GALLERY_PICK = 4204
        private const val SAMPLE_RATE = 16000
        private const val LENS_OCR_MAX_DIM = 1440
        private const val LENS_DISPLAY_MAX_DIM = 1080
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
    private var pendingPhotoScript: String = "auto"
    private var pendingCameraFile: File? = null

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
            notifyJsAudioPerm(granted)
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
        } else if (requestCode == REQ_CAMERA_PERMISSION) {
            val granted = grantResults.isNotEmpty() &&
                grantResults[0] == PackageManager.PERMISSION_GRANTED
            if (granted) {
                launchCameraCapture()
            } else {
                notifyJsOcrError("Camera permission denied")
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
        } else if (requestCode == REQ_CAMERA_CAPTURE) {
            if (resultCode != Activity.RESULT_OK) {
                return
            }
            val photoFile = pendingCameraFile
            val script = pendingPhotoScript
            if (photoFile == null || !photoFile.exists()) {
                notifyJsOcrError("Captured photo file not found")
                return
            }
            Thread({
                try {
                    val bmp = decodeSampledBitmapFromFile(photoFile, LENS_OCR_MAX_DIM)
                    if (bmp == null) {
                        notifyJsOcrError("Could not decode captured photo")
                        return@Thread
                    }
                    processLensBitmap(bmp, script)
                } catch (t: Throwable) {
                    notifyJsOcrError("Camera photo OCR failed: ${t.message}")
                }
            }, "BabelCameraOcr").start()
        } else if (requestCode == REQ_GALLERY_PICK) {
            if (resultCode != Activity.RESULT_OK) {
                return
            }
            val uri = data?.data ?: return
            val script = pendingPhotoScript
            Thread({
                try {
                    val bmp = decodeSampledBitmapFromUri(uri, LENS_OCR_MAX_DIM)
                    if (bmp == null) {
                        notifyJsOcrError("Could not decode selected photo")
                        return@Thread
                    }
                    processLensBitmap(bmp, script)
                } catch (t: Throwable) {
                    notifyJsOcrError("Gallery photo OCR failed: ${t.message}")
                }
            }, "BabelGalleryOcr").start()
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

    private fun hasCameraPermission(): Boolean {
        return ContextCompat.checkSelfPermission(
            this,
            Manifest.permission.CAMERA
        ) == PackageManager.PERMISSION_GRANTED
    }

    @Suppress("DEPRECATION")
    private fun launchCameraCapture() {
        try {
            val lensDir = File(cacheDir, "lens").apply { mkdirs() }
            val photoFile = File(lensDir, "photo.jpg")
            pendingCameraFile = photoFile
            val uri = FileProvider.getUriForFile(this, "$packageName.fileprovider", photoFile)
            val intent = Intent(MediaStore.ACTION_IMAGE_CAPTURE).apply {
                putExtra(MediaStore.EXTRA_OUTPUT, uri)
                addFlags(Intent.FLAG_GRANT_WRITE_URI_PERMISSION or Intent.FLAG_GRANT_READ_URI_PERMISSION)
            }
            startActivityForResult(intent, REQ_CAMERA_CAPTURE)
        } catch (t: Throwable) {
            notifyJsOcrError("Could not launch camera: ${t.message}")
        }
    }

    private fun computeInSampleSize(srcWidth: Int, srcHeight: Int, maxDim: Int): Int {
        var inSampleSize = 1
        var longest = maxOf(srcWidth, srcHeight)
        while (longest / 2 >= maxDim) {
            inSampleSize *= 2
            longest /= 2
        }
        return inSampleSize
    }

    private fun applyExifAndScale(bitmap: Bitmap, orientation: Int, maxDim: Int): Bitmap {
        val matrix = Matrix()
        when (orientation) {
            ExifInterface.ORIENTATION_ROTATE_90 -> matrix.postRotate(90f)
            ExifInterface.ORIENTATION_ROTATE_180 -> matrix.postRotate(180f)
            ExifInterface.ORIENTATION_ROTATE_270 -> matrix.postRotate(270f)
            ExifInterface.ORIENTATION_FLIP_HORIZONTAL -> matrix.postScale(-1f, 1f)
            ExifInterface.ORIENTATION_FLIP_VERTICAL -> matrix.postScale(1f, -1f)
            ExifInterface.ORIENTATION_TRANSPOSE -> {
                matrix.postRotate(90f)
                matrix.postScale(-1f, 1f)
            }
            ExifInterface.ORIENTATION_TRANSVERSE -> {
                matrix.postRotate(270f)
                matrix.postScale(-1f, 1f)
            }
        }
        val oriented = if (!matrix.isIdentity) {
            val rotated = Bitmap.createBitmap(bitmap, 0, 0, bitmap.width, bitmap.height, matrix, true)
            if (rotated !== bitmap) bitmap.recycle()
            rotated
        } else {
            bitmap
        }
        return scaleDownBitmap(oriented, maxDim, recycleOriginal = true)
    }

    private fun scaleDownBitmap(bitmap: Bitmap, maxDim: Int, recycleOriginal: Boolean): Bitmap {
        val w = bitmap.width
        val h = bitmap.height
        val longest = maxOf(w, h)
        if (longest <= maxDim || w <= 0 || h <= 0) return bitmap
        val scale = maxDim.toFloat() / longest.toFloat()
        val targetW = (w * scale).toInt().coerceAtLeast(1)
        val targetH = (h * scale).toInt().coerceAtLeast(1)
        val scaled = Bitmap.createScaledBitmap(bitmap, targetW, targetH, true)
        if (recycleOriginal && scaled !== bitmap) {
            bitmap.recycle()
        }
        return scaled
    }

    private fun decodeSampledBitmapFromFile(file: File, maxDim: Int): Bitmap? {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeFile(file.absolutePath, bounds)
        if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return null

        val opts = BitmapFactory.Options().apply {
            inSampleSize = computeInSampleSize(bounds.outWidth, bounds.outHeight, maxDim)
            inPreferredConfig = Bitmap.Config.ARGB_8888
        }
        val decoded = BitmapFactory.decodeFile(file.absolutePath, opts) ?: return null
        val orientation = try {
            ExifInterface(file.absolutePath).getAttributeInt(
                ExifInterface.TAG_ORIENTATION,
                ExifInterface.ORIENTATION_NORMAL
            )
        } catch (_: Throwable) {
            ExifInterface.ORIENTATION_NORMAL
        }
        return applyExifAndScale(decoded, orientation, maxDim)
    }

    private fun decodeSampledBitmapFromUri(uri: Uri, maxDim: Int): Bitmap? {
        // Read the content URI in a single pass first so Android 14+ Photo Picker URIs never fail on re-open.
        val bytes = contentResolver.openInputStream(uri)?.use { it.readBytes() } ?: return null
        if (bytes.isEmpty()) return null

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            try {
                val src = android.graphics.ImageDecoder.createSource(java.nio.ByteBuffer.wrap(bytes))
                val bmp = android.graphics.ImageDecoder.decodeBitmap(src) { decoder, info, _ ->
                    decoder.allocator = android.graphics.ImageDecoder.ALLOCATOR_SOFTWARE
                    val w = info.size.width
                    val h = info.size.height
                    val longest = maxOf(w, h)
                    if (longest > maxDim) {
                        val scale = maxDim.toFloat() / longest.toFloat()
                        decoder.setTargetSize(
                            (w * scale).toInt().coerceAtLeast(1),
                            (h * scale).toInt().coerceAtLeast(1)
                        )
                    }
                }
                return bmp
            } catch (_: Throwable) {
                // Fall through to BitmapFactory
            }
        }

        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
        if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return null

        val opts = BitmapFactory.Options().apply {
            inSampleSize = computeInSampleSize(bounds.outWidth, bounds.outHeight, maxDim)
            inPreferredConfig = Bitmap.Config.ARGB_8888
        }
        val decoded = BitmapFactory.decodeByteArray(bytes, 0, bytes.size, opts) ?: return null
        val orientation = try {
            ExifInterface(java.io.ByteArrayInputStream(bytes)).getAttributeInt(
                ExifInterface.TAG_ORIENTATION,
                ExifInterface.ORIENTATION_NORMAL
            )
        } catch (_: Throwable) {
            ExifInterface.ORIENTATION_NORMAL
        }
        return applyExifAndScale(decoded, orientation, maxDim)
    }

    private fun decodeSampledBitmapFromBytes(bytes: ByteArray, maxDim: Int): Bitmap? {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
        if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return null

        val opts = BitmapFactory.Options().apply {
            inSampleSize = computeInSampleSize(bounds.outWidth, bounds.outHeight, maxDim)
            inPreferredConfig = Bitmap.Config.ARGB_8888
        }
        val decoded = BitmapFactory.decodeByteArray(bytes, 0, bytes.size, opts) ?: return null
        return scaleDownBitmap(decoded, maxDim, recycleOriginal = true)
    }

    private fun processLensBitmap(bitmap: Bitmap, script: String) {
        val norm = script.trim().lowercase()
        val recognizer = when {
            norm.isBlank() || norm == "auto" || norm.startsWith("zh") || norm == "chinese" || norm == "yue" || norm.startsWith("yue-") ->
                TextRecognition.getClient(ChineseTextRecognizerOptions.Builder().build())
            norm.startsWith("ja") || norm == "japanese" ->
                TextRecognition.getClient(JapaneseTextRecognizerOptions.Builder().build())
            norm.startsWith("ko") || norm == "korean" ->
                TextRecognition.getClient(KoreanTextRecognizerOptions.Builder().build())
            else ->
                TextRecognition.getClient(TextRecognizerOptions.DEFAULT_OPTIONS)
        }

        val ocrW = bitmap.width.toFloat().coerceAtLeast(1f)
        val ocrH = bitmap.height.toFloat().coerceAtLeast(1f)

        val displayBmp = scaleDownBitmap(bitmap, LENS_DISPLAY_MAX_DIM, recycleOriginal = false)
        val outW = displayBmp.width
        val outH = displayBmp.height
        val imageDataUrl = try {
            val baos = ByteArrayOutputStream()
            displayBmp.compress(Bitmap.CompressFormat.JPEG, 80, baos)
            val b64 = Base64.encodeToString(baos.toByteArray(), Base64.NO_WRAP)
            "data:image/jpeg;base64,$b64"
        } finally {
            if (displayBmp !== bitmap) {
                displayBmp.recycle()
            }
        }

        val inputImage = InputImage.fromBitmap(bitmap, 0)
        recognizer.process(inputImage)
            .addOnSuccessListener { visionText ->
                try {
                    val blocksArr = JSONArray()
                    for (block in visionText.textBlocks) {
                        val rect = block.boundingBox ?: continue
                        val nx = (rect.left / ocrW).coerceIn(0f, 1f)
                        val ny = (rect.top / ocrH).coerceIn(0f, 1f)
                        val nw = (rect.width() / ocrW).coerceIn(0f, 1f)
                        val nh = (rect.height() / ocrH).coerceIn(0f, 1f)
                        val obj = JSONObject()
                        obj.put("text", block.text)
                        obj.put("x", (nx * outW).toInt())
                        obj.put("y", (ny * outH).toInt())
                        obj.put("w", (nw * outW).toInt())
                        obj.put("h", (nh * outH).toInt())
                        obj.put("nx", nx.toDouble())
                        obj.put("ny", ny.toDouble())
                        obj.put("nw", nw.toDouble())
                        obj.put("nh", nh.toDouble())
                        blocksArr.put(obj)
                    }
                    val payload = JSONObject().apply {
                        put("imageDataUrl", imageDataUrl)
                        put("width", outW)
                        put("height", outH)
                        put("blocks", blocksArr)
                    }
                    notifyJsPhotoOcrResult(payload.toString())
                } catch (t: Throwable) {
                    notifyJsOcrError("Photo OCR serialization failed: ${t.message}")
                } finally {
                    try { recognizer.close() } catch (_: Throwable) {}
                    if (!bitmap.isRecycled) bitmap.recycle()
                }
            }
            .addOnFailureListener { e ->
                try { recognizer.close() } catch (_: Throwable) {}
                if (!bitmap.isRecycled) bitmap.recycle()
                notifyJsOcrError(e.message ?: "ML Kit photo OCR failed")
            }
    }

    private fun notifyJsPhotoOcrResult(json: String) {
        val wv = hostWebView ?: return
        val escaped = JSONObject.quote(json)
        wv.post {
            wv.evaluateJavascript(
                "window.__BABEL_ANDROID_PHOTO_OCR__ && window.__BABEL_ANDROID_PHOTO_OCR__($escaped);",
                null
            )
        }
    }

    private fun notifyJsAudioPerm(granted: Boolean) {
        val wv = hostWebView ?: return
        val valJs = if (granted) "true" else "false"
        wv.post {
            wv.evaluateJavascript(
                "window.__BABEL_ANDROID_AUDIO_PERM__ && window.__BABEL_ANDROID_AUDIO_PERM__($valJs);",
                null
            )
        }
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
            putExtra("android.speech.extra.MASK_OFFENSIVE_WORDS", false)
            putExtra("android.speech.extra.PROFANITY_FILTER", false)
            val rawLang = nativeSpeechLang.trim()
            if (rawLang.isNotBlank() && !rawLang.equals("auto", ignoreCase = true)) {
                val speechLocale = when (rawLang.lowercase().replace('_', '-')) {
                    "yue" -> "yue-Hant-HK"
                    "zh" -> "zh-CN"
                    else -> rawLang
                }
                putExtra(RecognizerIntent.EXTRA_LANGUAGE, speechLocale)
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

    private fun resolveMlKitLanguage(tag: String): String? {
        val norm = tag.trim().lowercase().replace('_', '-')
        if (norm.isEmpty() || norm == "auto" || norm == "und") return null
        val aliased = when {
            norm == "yue" || norm == "yue-hk" || norm == "yue-hant" || norm == "cmn" ||
                norm.startsWith("cmn-") || norm == "zh-cn" || norm == "zh-tw" ||
                norm == "zh-hk" || norm == "zh-hans" || norm == "zh-hant" ||
                norm.startsWith("zh") || norm.startsWith("yue") -> TranslateLanguage.CHINESE
            norm == "fil" || norm == "fil-ph" || norm.startsWith("fil-") -> TranslateLanguage.TAGALOG
            norm == "nb" || norm == "nn" || norm == "no-no" ||
                norm.startsWith("nb-") || norm.startsWith("nn-") -> TranslateLanguage.NORWEGIAN
            norm == "iw" || norm.startsWith("iw-") -> TranslateLanguage.HEBREW
            norm == "in" || norm.startsWith("in-") -> TranslateLanguage.INDONESIAN
            norm == "sr" || norm.startsWith("sr-") -> TranslateLanguage.CROATIAN
            else -> null
        }
        if (aliased != null) return aliased
        TranslateLanguage.fromLanguageTag(norm)?.let { return it }
        val base = norm.substringBefore('-')
        if (base != norm) {
            TranslateLanguage.fromLanguageTag(base)?.let { return it }
        }
        return null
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
            val dst = resolveMlKitLanguage(dstLang)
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
                        val resolvedSrc = resolveMlKitLanguage(identified)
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
                val resolvedSrc = resolveMlKitLanguage(trimmedSrc)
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
        fun captureCameraPhoto(script: String) {
            pendingPhotoScript = script.ifBlank { "auto" }
            runOnUiThread {
                if (!hasCameraPermission()) {
                    ActivityCompat.requestPermissions(
                        this@MainActivity,
                        arrayOf(Manifest.permission.CAMERA),
                        REQ_CAMERA_PERMISSION
                    )
                } else {
                    launchCameraCapture()
                }
            }
        }

        @JavascriptInterface
        @Suppress("DEPRECATION")
        fun pickGalleryPhoto(script: String) {
            pendingPhotoScript = script.ifBlank { "auto" }
            runOnUiThread {
                try {
                    val intent = Intent(Intent.ACTION_GET_CONTENT).apply {
                        type = "image/*"
                        addCategory(Intent.CATEGORY_OPENABLE)
                    }
                    startActivityForResult(intent, REQ_GALLERY_PICK)
                } catch (t: Throwable) {
                    notifyJsOcrError("Could not open gallery: ${t.message}")
                }
            }
        }

        @JavascriptInterface
        fun testPhotoOcrFromBase64(base64Jpeg: String, script: String) {
            val resolvedScript = script.ifBlank { "auto" }
            Thread({
                try {
                    val clean = base64Jpeg.substringAfter("base64,", base64Jpeg).trim()
                    val bytes = Base64.decode(clean, Base64.DEFAULT)
                    val bmp = decodeSampledBitmapFromBytes(bytes, LENS_OCR_MAX_DIM)
                    if (bmp == null) {
                        notifyJsOcrError("Could not decode base64 image")
                        return@Thread
                    }
                    processLensBitmap(bmp, resolvedScript)
                } catch (t: Throwable) {
                    notifyJsOcrError("Base64 photo OCR failed: ${t.message}")
                }
            }, "BabelBase64Ocr").start()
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
