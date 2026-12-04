package app.threestrands.mail

import android.content.res.Configuration
import android.os.Bundle
import android.view.View
import android.webkit.WebView
import android.widget.FrameLayout
import androidx.activity.enableEdgeToEdge
import androidx.core.graphics.Insets
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import java.lang.ref.WeakReference
import kotlin.math.roundToInt

class MainActivity : TauriActivity() {
    override val handleBackNavigation = true
    private var page = WeakReference<WebView>(null)
    private var pendingWidgetAction: android.content.Intent? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        // Capture widget deep link if launched via widget
        if (intent != null && intent.hasExtra("widget_action")) {
            pendingWidgetAction = intent
        }
    }

    override fun onNewIntent(intent: android.content.Intent) {
        super.onNewIntent(intent)
        if (intent.hasExtra("widget_action")) {
            pendingWidgetAction = intent
            // If webview is already ready, dispatch immediately
            dispatchWidgetIntent(intent)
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
        // If we were launched from widget, dispatch after page loads
        pendingWidgetAction?.let { intent ->
            // Small delay to let JS load
            webView.postDelayed({
                dispatchWidgetIntent(intent)
            }, 500)
            pendingWidgetAction = null
        }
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

    private fun dispatchWidgetIntent(intent: android.content.Intent) {
        val action = intent.getStringExtra("widget_action") ?: return
        val taskId = intent.getStringExtra("widget_task_id")
        val noteId = intent.getStringExtra("widget_note_id")
        val markerId = intent.getStringExtra("widget_marker_id")

        // Build JS payload
        val js = when (action) {
            "new_task" -> "window.dispatchEvent(new CustomEvent('threestrands-widget', {detail:{action:'new_task'}}))"
            "open_app" -> "window.dispatchEvent(new CustomEvent('threestrands-widget', {detail:{action:'open_app'}}))"
            "open_task" -> {
                if (noteId != null && markerId != null) {
                    "window.dispatchEvent(new CustomEvent('threestrands-widget', {detail:{action:'open_task', noteId:'$noteId', markerId:'$markerId'}}))"
                } else if (taskId != null) {
                    "window.dispatchEvent(new CustomEvent('threestrands-widget', {detail:{action:'open_task', taskId:'$taskId'}}))"
                } else {
                    "window.dispatchEvent(new CustomEvent('threestrands-widget', {detail:{action:'open_app'}}))"
                }
            }
            else -> "window.dispatchEvent(new CustomEvent('threestrands-widget', {detail:{action:'open_app'}}))"
        }
        page.get()?.evaluateJavascript(js, null)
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
