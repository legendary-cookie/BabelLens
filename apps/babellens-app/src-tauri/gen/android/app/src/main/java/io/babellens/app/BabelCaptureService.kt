package io.babellens.app

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.Service
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.Color
import android.graphics.PixelFormat
import android.os.Build
import android.os.IBinder
import android.provider.Settings
import android.util.TypedValue
import android.view.Gravity
import android.view.WindowManager
import android.widget.TextView
import androidx.core.app.NotificationCompat
import com.google.mlkit.vision.common.InputImage
import com.google.mlkit.vision.text.TextRecognition
import com.google.mlkit.vision.text.chinese.ChineseTextRecognizerOptions
import com.google.mlkit.vision.text.japanese.JapaneseTextRecognizerOptions
import com.google.mlkit.vision.text.korean.KoreanTextRecognizerOptions
import com.google.mlkit.vision.text.latin.TextRecognizerOptions
import org.json.JSONArray
import org.json.JSONObject

/**
 * Foreground service powering BabelLens on Android:
 * - Click-through TYPE_APPLICATION_OVERLAY floating subtitle bar
 * - On-device Google ML Kit multi-script OCR (Latin / Chinese / Japanese / Korean)
 */
class BabelCaptureService : Service() {

    private var windowManager: WindowManager? = null
    private var overlayView: TextView? = null

    override fun onCreate() {
        super.onCreate()
        createNotificationChannel()
        startForeground(NOTIFICATION_ID, buildNotification("BabelLens active"))
        windowManager = getSystemService(Context.WINDOW_SERVICE) as WindowManager
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_UPDATE_OVERLAY -> {
                val text = intent.getStringExtra(EXTRA_TEXT).orEmpty()
                if (text.isBlank()) hideOverlay() else showOrUpdateOverlay(text)
            }
            ACTION_HIDE_OVERLAY -> hideOverlay()
            ACTION_STOP -> {
                hideOverlay()
                stopForeground(STOP_FOREGROUND_REMOVE)
                stopSelf()
            }
        }
        return START_STICKY
    }

    override fun onDestroy() {
        hideOverlay()
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    private fun showOrUpdateOverlay(text: String) {
        if (!Settings.canDrawOverlays(this)) return
        val wm = windowManager ?: return
        val tv = overlayView
        if (tv == null) {
            val created = TextView(this).apply {
                this.text = text
                setTextColor(Color.WHITE)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 16f)
                setPadding(28, 18, 28, 18)
                setBackgroundColor(Color.argb(220, 13, 17, 23))
                maxLines = 4
            }
            val layoutType = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY
            } else {
                @Suppress("DEPRECATION")
                WindowManager.LayoutParams.TYPE_PHONE
            }
            val params = WindowManager.LayoutParams(
                WindowManager.LayoutParams.WRAP_CONTENT,
                WindowManager.LayoutParams.WRAP_CONTENT,
                layoutType,
                WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or
                    WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE or
                    WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN,
                PixelFormat.TRANSLUCENT
            ).apply {
                gravity = Gravity.BOTTOM or Gravity.CENTER_HORIZONTAL
                y = 140
            }
            wm.addView(created, params)
            overlayView = created
        } else {
            tv.text = text
        }
    }

    private fun hideOverlay() {
        val tv = overlayView ?: return
        try {
            windowManager?.removeView(tv)
        } catch (_: Throwable) {
        }
        overlayView = null
    }

    private fun createNotificationChannel() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val channel = NotificationChannel(
                CHANNEL_ID,
                "BabelLens Live Capture",
                NotificationManager.IMPORTANCE_LOW
            )
            val nm = getSystemService(NotificationManager::class.java)
            nm?.createNotificationChannel(channel)
        }
    }

    private fun buildNotification(content: String): Notification {
        return NotificationCompat.Builder(this, CHANNEL_ID)
            .setContentTitle("BabelLens")
            .setContentText(content)
            .setSmallIcon(R.mipmap.ic_launcher)
            .setOngoing(true)
            .build()
    }

    companion object {
        const val CHANNEL_ID = "babellens_capture"
        const val NOTIFICATION_ID = 4201
        const val ACTION_UPDATE_OVERLAY = "io.babellens.app.UPDATE_OVERLAY"
        const val ACTION_HIDE_OVERLAY = "io.babellens.app.HIDE_OVERLAY"
        const val ACTION_STOP = "io.babellens.app.STOP"
        const val EXTRA_TEXT = "text"

        /**
         * Run on-device ML Kit OCR on a captured screen bitmap, returning normalized bounding boxes JSON.
         */
        fun recognizeBitmap(
            bitmap: Bitmap,
            script: String,
            onResult: (String) -> Unit,
            onError: (String) -> Unit
        ) {
            val norm = script.trim().lowercase()
            val recognizer = when {
                norm.startsWith("zh") || norm == "chinese" || norm == "yue" || norm.startsWith("yue-") ->
                    TextRecognition.getClient(ChineseTextRecognizerOptions.Builder().build())
                norm.startsWith("ja") || norm == "japanese" ->
                    TextRecognition.getClient(JapaneseTextRecognizerOptions.Builder().build())
                norm.startsWith("ko") || norm == "korean" ->
                    TextRecognition.getClient(KoreanTextRecognizerOptions.Builder().build())
                else ->
                    TextRecognition.getClient(TextRecognizerOptions.DEFAULT_OPTIONS)
            }
            val image = InputImage.fromBitmap(bitmap, 0)
            val w = bitmap.width.toFloat().coerceAtLeast(1f)
            val h = bitmap.height.toFloat().coerceAtLeast(1f)

            recognizer.process(image)
                .addOnSuccessListener { visionText ->
                    val arr = JSONArray()
                    for (block in visionText.textBlocks) {
                        val rect = block.boundingBox ?: continue
                        val obj = JSONObject()
                        obj.put("text", block.text)
                        obj.put("x", (rect.left / w).coerceIn(0f, 1f))
                        obj.put("y", (rect.top / h).coerceIn(0f, 1f))
                        obj.put("width", (rect.width() / w).coerceIn(0f, 1f))
                        obj.put("height", (rect.height() / h).coerceIn(0f, 1f))
                        arr.put(obj)
                    }
                    onResult(arr.toString())
                }
                .addOnFailureListener { e ->
                    onError(e.message ?: "ML Kit OCR failed")
                }
        }
    }
}
