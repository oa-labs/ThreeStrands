package app.threestrands.mail

import android.content.Intent
import android.content.res.Configuration
import android.os.Bundle
import android.view.View
import android.webkit.WebView
import android.widget.FrameLayout
import androidx.activity.enableEdgeToEdge
import androidx.core.graphics.Insets
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import org.json.JSONObject
import java.lang.ref.WeakReference
import kotlin.math.roundToInt

class MainActivity : TauriActivity() {
    override val handleBackNavigation = true
    private var page = WeakReference<WebView>(null)

    companion object {
        private val allowedActions = setOf("new_task", "open_task", "open_app")
        private var pendingAction: JSONObject? = null

        @Synchronized
        fun setPendingWidgetAction(payload: JSONObject) {
            pendingAction = payload
        }

        @Synchronized
        fun takePendingWidgetAction(): JSONObject? {
            val current = pendingAction
            pendingAction = null
            return current
        }

        fun extractWidgetAction(intent: Intent?): JSONObject? {
            val action = intent?.getStringExtra("widget_action") ?: return null
            if (action !in allowedActions) return null
            val payload = JSONObject().put("action", action)
            if (action == "open_task") {
                val noteId = intent.getStringExtra("widget_note_id")?.takeIf { it.isNotBlank() }
                val markerId = intent.getStringExtra("widget_marker_id")?.takeIf { it.isNotBlank() }
                val taskId = intent.getStringExtra("widget_task_id")?.takeIf { it.isNotBlank() }
                if (noteId != null && markerId != null) {
                    payload.put("noteId", noteId)
                    payload.put("markerId", markerId)
                } else if (taskId != null) {
                    payload.put("taskId", taskId)
                } else {
                    payload.put("action", "open_app")
                }
            }
            return payload
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        extractWidgetAction(intent)?.let { setPendingWidgetAction(it) }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        val payload = extractWidgetAction(intent) ?: return
        val webView = page.get()
        if (webView != null) {
            dispatchWidgetPayload(webView, payload)
        } else {
            setPendingWidgetAction(payload)
        }
    }

    override fun setContentView(view: View?) {
        // Wry sets the WebView as the activity content. Inset its actual
        // bounds by putting it inside a native layout that owns the padding.
        if (view is WebView) {
            val layout = WebViewLayout(view)
            super.setContentView(layout)
            ViewCompat.requestApplyInsets(layout)
        } else {
            super.setContentView(view)
        }
    }

    override fun onWebViewCreate(webView: WebView) {
        page = WeakReference(webView)
        webView.settings.textZoom = (resources.configuration.fontScale * 100).roundToInt()
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        page.get()?.settings?.textZoom = (newConfig.fontScale * 100).roundToInt()
    }

    override fun onResume() {
        super.onResume()
        page.get()?.evaluateJavascript("window.dispatchEvent(new Event('threestrands-resume'))", null)
        // Also refresh widget when app comes to foreground (data may have changed)
        TaskWidgetProvider.refreshAll(this)
    }

    private fun dispatchWidgetPayload(webView: WebView, payload: JSONObject) {
        val quoted = JSONObject.quote(payload.toString())
            .replace("\u2028", "\\u2028")
            .replace("\u2029", "\\u2029")
        webView.evaluateJavascript(
            "window.dispatchEvent(new CustomEvent('threestrands-widget', { detail: JSON.parse($quoted) }))",
            null
        )
    }
}

internal class WebViewLayout(content: View) : FrameLayout(content.context) {
    init {
        setBackgroundResource(R.color.mobile_paper)
        addView(content, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT))
        ViewCompat.setOnApplyWindowInsetsListener(this) { view, windowInsets ->
            val types = WindowInsetsCompat.Type.systemBars() or
                WindowInsetsCompat.Type.displayCutout() or WindowInsetsCompat.Type.ime()
            val insets = windowInsets.getInsets(types)
            view.setPadding(insets.left, insets.top, insets.right, insets.bottom)
            // Forward each update, including keyboard dismissal, with the
            // types already applied by the native layout cleared.
            WindowInsetsCompat.Builder(windowInsets).setInsets(types, Insets.NONE).build()
        }
    }
}
