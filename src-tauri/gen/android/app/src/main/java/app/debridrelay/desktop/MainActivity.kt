package app.debridrelay.desktop

import android.content.Intent
import android.graphics.Color
import android.os.Bundle
import android.view.View
import android.webkit.WebSettings
import android.webkit.WebView
import androidx.activity.OnBackPressedCallback
import androidx.activity.SystemBarStyle
import androidx.activity.enableEdgeToEdge
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import java.lang.ref.WeakReference

class MainActivity : TauriActivity() {

    private var webViewRef: WeakReference<WebView>? = null
    private var isOledTheme: Boolean = false

    override fun onCreate(savedInstanceState: Bundle?) {
        AndroidBridge.currentActivity = WeakReference(this)

        enableEdgeToEdge(
            statusBarStyle = SystemBarStyle.dark(Color.TRANSPARENT),
            navigationBarStyle = SystemBarStyle.dark(Color.TRANSPARENT)
        )
        super.onCreate(savedInstanceState)

        DownloadForegroundService.ensureChannels(this)
        applyThemeBars(isOledTheme)
        AndroidBridge.handleIncomingIntent(this, intent)

        // Apply exact status-bar, punch-hole cutout, navigation-bar, and IME keyboard insets
        // on the root container so headers & bottom nav never overlap system chrome on any phone.
        val rootContent = findViewById<View>(android.R.id.content)
        ViewCompat.setOnApplyWindowInsetsListener(rootContent) { view, windowInsets ->
            val sysBars = windowInsets.getInsets(
                WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout()
            )
            val ime = windowInsets.getInsets(WindowInsetsCompat.Type.ime())
            val bottomInset = maxOf(sysBars.bottom, ime.bottom)
            view.setPadding(sysBars.left, sysBars.top, sysBars.right, bottomInset)
            WindowInsetsCompat.CONSUMED
        }

        // Hardware / gesture Back button: close open modal -> step back tab history -> background app
        // (preserving active downloads instead of killing the WebView/Activity).
        onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
            override fun handleOnBackPressed() {
                val wv = webViewRef?.get()
                if (wv == null) {
                    moveTaskToBack(true)
                    return
                }
                wv.evaluateJavascript(
                    "(function(){ return window.__debridrelayHandleBack ? Boolean(window.__debridrelayHandleBack()) : false; })()"
                ) { result ->
                    if (result != "true") {
                        moveTaskToBack(true)
                    }
                }
            }
        })
    }

    override fun onWebViewCreate(webView: WebView) {
        super.onWebViewCreate(webView)
        webViewRef = WeakReference(webView)
        webView.setBackgroundColor(if (isOledTheme) Color.BLACK else Color.parseColor("#1B1B1E"))
        webView.overScrollMode = View.OVER_SCROLL_NEVER
        webView.settings.apply {
            cacheMode = WebSettings.LOAD_DEFAULT
            setSupportZoom(false)
            builtInZoomControls = false
            displayZoomControls = false
        }
    }

    fun applyThemeBars(oled: Boolean) {
        isOledTheme = oled
        val barBg = if (oled) Color.BLACK else Color.parseColor("#151518")
        val pageBg = if (oled) Color.BLACK else Color.parseColor("#1B1B1E")
        window.decorView.setBackgroundColor(barBg)
        findViewById<View>(android.R.id.content)?.setBackgroundColor(barBg)
        webViewRef?.get()?.setBackgroundColor(pageBg)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        if (AndroidBridge.handleIncomingIntent(this, intent)) {
            webViewRef?.get()?.evaluateJavascript(
                "window.dispatchEvent(new CustomEvent('debridrelay:intake'));",
                null
            )
        }
    }

    override fun onResume() {
        super.onResume()
        AndroidBridge.currentActivity = WeakReference(this)
        AndroidBridge.onActivityForegroundChanged(true)
        // Notify WebView to refresh download snapshot & permission status immediately on return
        webViewRef?.get()?.evaluateJavascript(
            "window.dispatchEvent(new CustomEvent('debridrelay:resume'));",
            null
        )
    }

    override fun onPause() {
        AndroidBridge.onActivityForegroundChanged(false)
        super.onPause()
    }
}
