package dev.dioxus.main

import android.content.pm.PackageManager
import android.content.res.Configuration
import android.content.Intent
import android.graphics.Color
import android.graphics.drawable.ColorDrawable
import android.media.AudioManager
import android.os.Build
import android.os.Bundle
import android.net.Uri
import android.provider.Settings
import android.view.KeyEvent
import android.webkit.WebView
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature

typealias BuildConfig = by.xopilot.app.BuildConfig

class MainActivity : WryActivity() {
    private var xopilotWebView: WebView? = null
    private val appearance by lazy {
        @Suppress("DEPRECATION")
        val metadata = packageManager.getApplicationInfo(packageName, PackageManager.GET_META_DATA).metaData
        val name = if (metadata?.getBoolean("by.xopilot.DEV_TEST") == true) {
            "xopilot-dev-test-appearance"
        } else {
            "xopilot-appearance"
        }
        getSharedPreferences(name, MODE_PRIVATE)
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        // Не восстанавливаем устаревший снимок WebView после смерти процесса в фоне:
        // WryActivity заново поднимает Rust-контекст и привязывает свежий IPC.
        super.onCreate(null)
        window.setBackgroundDrawable(ColorDrawable(startupColor()))
    }

    override fun onWebViewCreate(webView: WebView) {
        super.onWebViewCreate(webView)
        xopilotWebView = webView
        webView.setBackgroundColor(startupColor())
        val script = buildSystemThemeScript()
        if (script != null && WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT)) {
            WebViewCompat.addDocumentStartJavaScript(webView, script, setOf("*"))
        }
        applySystemThemeColors(webView)
    }

    override fun onResume() {
        super.onResume()
        xopilotWebView?.let { webView ->
            webView.onResume()
            webView.resumeTimers()
            applySystemThemeColors(webView)
        }
    }

    override fun onPause() {
        xopilotWebView?.onPause()
        super.onPause()
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus) {
            xopilotWebView?.let { webView ->
                webView.post {
                    if (webView.isAttachedToWindow && hasWindowFocus()) {
                        webView.evaluateJavascript("window.dispatchEvent(new Event('xopilot-resume'));", null)
                    }
                }
            }
        }
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        xopilotWebView?.let { applySystemThemeColors(it) }
    }

    fun cacheStartupColor(rgb: Int) {
        if (appearance.getInt("startup_rgb", -1) != rgb) {
            appearance.edit().putInt("startup_rgb", rgb).apply()
        }
    }

    fun openPermissionSettings(notifications: Boolean) {
        val intent = if (notifications) {
            Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS)
                .putExtra(Settings.EXTRA_APP_PACKAGE, packageName)
        } else {
            Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", packageName, null))
        }
        startActivity(intent)
    }

    fun openNotificationAccess() {
        startActivity(Intent(Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS))
    }

    fun readPhoneNotifications(): String? = DeviceNotifications.snapshot()

    fun controlPhone(action: String, target: String): String? {
        if (action == "open_app") {
            val launcher = Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER)
            val apps = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                packageManager.queryIntentActivities(launcher, PackageManager.ResolveInfoFlags.of(0))
            } else {
                packageManager.queryIntentActivities(launcher, 0)
            }
            val matches = apps.asSequence().filter {
                it.activityInfo.packageName.equals(target, ignoreCase = true) ||
                    it.loadLabel(packageManager).toString().equals(target, ignoreCase = true)
            }.map { it.activityInfo.packageName }.distinct().toList()
            val app = matches.singleOrNull() ?: return null
            val intent = packageManager.getLaunchIntentForPackage(app) ?: return null
            startActivity(intent)
            return app
        }
        val key = when (action) {
            "play" -> KeyEvent.KEYCODE_MEDIA_PLAY
            "pause" -> KeyEvent.KEYCODE_MEDIA_PAUSE
            "next" -> KeyEvent.KEYCODE_MEDIA_NEXT
            "previous" -> KeyEvent.KEYCODE_MEDIA_PREVIOUS
            else -> return null
        }
        val audio = getSystemService(AudioManager::class.java) ?: return null
        audio.dispatchMediaKeyEvent(KeyEvent(KeyEvent.ACTION_DOWN, key))
        audio.dispatchMediaKeyEvent(KeyEvent(KeyEvent.ACTION_UP, key))
        return "requested"
    }

    private fun startupColor(): Int {
        val rgb = appearance.getInt("startup_rgb", -1)
        if (rgb in 0..0xFFFFFF) return rgb or Color.BLACK
        val dark = (resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES
        return if (dark) Color.rgb(32, 62, 68) else Color.WHITE
    }

    private fun applySystemThemeColors(webView: WebView) {
        val script = buildSystemThemeScript() ?: return
        webView.post {
            webView.evaluateJavascript(script, null)
        }
    }

    private fun buildSystemThemeScript(): String? {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) return null
        val isDark = (resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES
        fun hex(resId: Int): String = String.format("#%06X", 0xFFFFFF and resources.getColor(resId, theme))
        fun hexAlpha(resId: Int, alpha: String): String = String.format("#%06X%s", 0xFFFFFF and resources.getColor(resId, theme), alpha)

        val vars = if (isDark) {
            mapOf(
                "--sys-bg" to hex(android.R.color.system_neutral1_900),
                "--sys-surface" to hex(android.R.color.system_neutral1_900),
                "--sys-raised" to hex(android.R.color.system_neutral1_800),
                "--sys-white" to hex(android.R.color.system_neutral1_800),
                "--sys-outline" to hex(android.R.color.system_neutral2_700),
                "--sys-line" to hex(android.R.color.system_neutral2_700),
                "--sys-edge" to hex(android.R.color.system_neutral2_600),
                "--sys-text" to hex(android.R.color.system_neutral1_50),
                "--sys-body" to hex(android.R.color.system_neutral1_100),
                "--sys-muted" to hex(android.R.color.system_neutral2_200),
                "--sys-accent" to hex(android.R.color.system_accent1_200),
                "--sys-selection" to hex(android.R.color.system_accent1_800),
                "--sys-rail" to hexAlpha(android.R.color.system_neutral1_900, "E6"),
                "--sys-drawer" to hex(android.R.color.system_neutral1_900),
                "--sys-create-from" to hex(android.R.color.system_accent1_800),
                "--sys-create-to" to hex(android.R.color.system_accent1_900),
                "--sys-create-ink" to hex(android.R.color.system_accent1_100),
                "--sys-create-edge" to hex(android.R.color.system_accent1_700),
                "--sys-navigate-from" to hex(android.R.color.system_accent2_800),
                "--sys-navigate-to" to hex(android.R.color.system_accent2_900),
                "--sys-navigate-ink" to hex(android.R.color.system_accent2_100),
                "--sys-navigate-edge" to hex(android.R.color.system_accent2_700),
                "--sys-ai-from" to hex(android.R.color.system_accent3_800),
                "--sys-ai-to" to hex(android.R.color.system_accent3_900),
                "--sys-ai-ink" to hex(android.R.color.system_accent3_100),
                "--sys-ai-edge" to hex(android.R.color.system_accent3_700)
            )
        } else {
            mapOf(
                "--sys-bg" to hex(android.R.color.system_neutral1_10),
                "--sys-surface" to hex(android.R.color.system_neutral1_50),
                "--sys-raised" to hex(android.R.color.system_neutral1_0),
                "--sys-white" to hex(android.R.color.system_neutral1_0),
                "--sys-outline" to hex(android.R.color.system_neutral2_200),
                "--sys-line" to hex(android.R.color.system_neutral2_100),
                "--sys-edge" to hex(android.R.color.system_neutral2_300),
                "--sys-text" to hex(android.R.color.system_neutral1_900),
                "--sys-body" to hex(android.R.color.system_neutral1_800),
                "--sys-muted" to hex(android.R.color.system_neutral2_600),
                "--sys-accent" to hex(android.R.color.system_accent1_600),
                "--sys-selection" to hex(android.R.color.system_accent1_100),
                "--sys-rail" to hexAlpha(android.R.color.system_neutral1_50, "EB"),
                "--sys-drawer" to hex(android.R.color.system_neutral1_10),
                "--sys-create-from" to hex(android.R.color.system_accent1_100),
                "--sys-create-to" to hex(android.R.color.system_accent1_50),
                "--sys-create-ink" to hex(android.R.color.system_accent1_800),
                "--sys-create-edge" to hex(android.R.color.system_accent1_200),
                "--sys-navigate-from" to hex(android.R.color.system_accent2_100),
                "--sys-navigate-to" to hex(android.R.color.system_accent2_50),
                "--sys-navigate-ink" to hex(android.R.color.system_accent2_800),
                "--sys-navigate-edge" to hex(android.R.color.system_accent2_200),
                "--sys-ai-from" to hex(android.R.color.system_accent3_100),
                "--sys-ai-to" to hex(android.R.color.system_accent3_50),
                "--sys-ai-ink" to hex(android.R.color.system_accent3_800),
                "--sys-ai-edge" to hex(android.R.color.system_accent3_200)
            )
        }
        val body = vars.entries.joinToString("") { (k, v) -> "r.setProperty('$k','$v');" }
        return "(function(){var r=document.documentElement.style;$body})();"
    }
}
