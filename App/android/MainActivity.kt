package dev.dioxus.main

import android.content.ComponentCallbacks2
import android.content.res.Configuration
import android.os.Build
import android.os.Bundle
import android.webkit.WebView
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature

typealias BuildConfig = by.xopilot.app.BuildConfig

class MainActivity : WryActivity() {
    private var xopilotWebView: WebView? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        // Не восстанавливаем устаревший снимок WebView после смерти процесса в фоне:
        // WryActivity заново поднимает Rust-контекст и привязывает свежий IPC.
        super.onCreate(null)
    }

    override fun onWebViewCreate(webView: WebView) {
        super.onWebViewCreate(webView)
        xopilotWebView = webView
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
            webView.post {
                webView.evaluateJavascript("window.dispatchEvent(new Event('xopilot-resume'));", null)
            }
        }
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        xopilotWebView?.let { applySystemThemeColors(it) }
    }

    override fun onTrimMemory(level: Int) {
        super.onTrimMemory(level)
        if (level >= ComponentCallbacks2.TRIM_MEMORY_RUNNING_CRITICAL) {
            xopilotWebView?.clearCache(false)
        }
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
