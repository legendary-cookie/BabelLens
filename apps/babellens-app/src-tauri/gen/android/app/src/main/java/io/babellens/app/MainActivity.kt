package io.babellens.app

import android.Manifest
import android.annotation.SuppressLint
import android.content.Intent
import android.content.pm.PackageManager
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import android.util.Base64
import android.webkit.JavascriptInterface
import android.webkit.WebView
import androidx.activity.enableEdgeToEdge
import androidx.core.app.ActivityCompat
import androidx.core.content.ContextCompat
import java.nio.ByteBuffer
import java.nio.ByteOrder

class MainActivity : TauriActivity() {

    companion object {
        private const val REQ_RECORD_AUDIO = 1001
        private const val SAMPLE_RATE = 16000
    }

    private var hostWebView: WebView? = null

    @Volatile
    private var recording = false
    private var captureThread: Thread? = null
    private var pendingStartMode: String? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
    }

    override fun onWebViewCreate(webView: WebView) {
        super.onWebViewCreate(webView)
        hostWebView = webView
        webView.addJavascriptInterface(BabelAndroidBridge(), "BabelAndroid")
    }

    override fun onDestroy() {
        stopMicInternal()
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
            pendingStartMode = null
            val granted = grantResults.isNotEmpty() &&
                grantResults[0] == PackageManager.PERMISSION_GRANTED
            if (granted && mode != null) {
                val ok = startMicInternal(mode)
                notifyJsMicState(if (ok) "started" else "error", mode)
            } else if (mode != null) {
                notifyJsMicState("denied", mode)
            }
        }
    }

    private fun hasRecordAudioPermission(): Boolean {
        return ContextCompat.checkSelfPermission(
            this,
            Manifest.permission.RECORD_AUDIO
        ) == PackageManager.PERMISSION_GRANTED
    }

    private fun notifyJsMicState(state: String, mode: String) {
        val wv = hostWebView ?: return
        wv.post {
            wv.evaluateJavascript(
                "window.__BABEL_ANDROID_MIC_STATE__ && window.__BABEL_ANDROID_MIC_STATE__('$state','$mode');",
                null
            )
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
        fun hasAudioPermission(): Boolean {
            return hasRecordAudioPermission()
        }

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
        fun startMicCapture(mode: String): String {
            if (!hasRecordAudioPermission()) {
                pendingStartMode = mode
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
        fun hasOverlayPermission(): Boolean {
            return Settings.canDrawOverlays(this@MainActivity)
        }

        @JavascriptInterface
        fun requestOverlayPermission() {
            if (!Settings.canDrawOverlays(this@MainActivity)) {
                val intent = Intent(
                    Settings.ACTION_MANAGE_OVERLAY_PERMISSION,
                    Uri.parse("package:$packageName")
                )
                startActivity(intent)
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
