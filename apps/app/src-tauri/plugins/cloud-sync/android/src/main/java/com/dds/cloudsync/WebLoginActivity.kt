package com.dds.cloudsync

import android.app.Activity
import android.graphics.Color
import android.net.Uri
import android.os.Bundle
import android.util.TypedValue
import android.view.Gravity
import android.view.ViewGroup
import android.webkit.WebResourceRequest
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.Button
import android.widget.LinearLayout
import androidx.webkit.Profile
import androidx.webkit.ProfileStore
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import app.tauri.plugin.JSObject
import org.json.JSONArray
import org.json.JSONObject
import java.util.Locale

class WebLoginActivity : Activity() {
    private var webView: WebView? = null
    private var profile: Profile? = null
    private var attachedProfile: Boolean = false
    private var sessionId: String = ""
    private var callbackHost: String = ""
    private var initScript: String = ""
    private var loginHosts: Set<String> = emptySet()
    private var cookieNames: Set<String> = emptySet()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        sessionId = intent.getStringExtra(EXTRA_SESSION_ID).orEmpty()
        val initialUrl = intent.getStringExtra(EXTRA_URL).orEmpty()
        callbackHost = intent.getStringExtra(EXTRA_CALLBACK_HOST).orEmpty().lowercase(Locale.ROOT)
        initScript = intent.getStringExtra(EXTRA_INIT_SCRIPT).orEmpty()
        loginHosts = (intent.getStringArrayExtra(EXTRA_LOGIN_HOSTS) ?: emptyArray())
            .map { it.trim().lowercase(Locale.ROOT) }
            .filter { it.isNotEmpty() }
            .toSet()
        cookieNames = (intent.getStringArrayExtra(EXTRA_COOKIE_NAMES) ?: emptyArray())
            .map { it.trim() }
            .filter { it.isNotEmpty() }
            .toSet()

        if (
            sessionId.isEmpty() ||
            callbackHost.isEmpty() ||
            loginHosts.isEmpty() ||
            !isAllowedLoginUri(Uri.parse(initialUrl), loginHosts)
        ) {
            if (sessionId.isNotEmpty()) {
                WebLoginBridge.cancelIfWaiting(sessionId)
            }
            finish()
            return
        }

        if (!WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE)) {
            WebLoginBridge.setUnsupported()
            finish()
            return
        }

        if (!WebLoginBridge.registerActivity(sessionId, this)) {
            finish()
            return
        }

        val view = WebView(this)
        val isolatedProfile = try {
            val created = ProfileStore.getInstance().getOrCreateProfile(PROFILE_NAME)
            WebViewCompat.setProfile(view, PROFILE_NAME)
            WebLoginBridge.onProfileAttached()
            attachedProfile = true
            created
        } catch (_: Exception) {
            try {
                view.destroy()
            } catch (_: Exception) {
            }
            WebLoginBridge.cancelIfWaiting(sessionId)
            finish()
            return
        }

        webView = view
        profile = isolatedProfile

        view.settings.apply {
            javaScriptEnabled = true
            domStorageEnabled = true
            allowFileAccess = false
            allowContentAccess = false
            javaScriptCanOpenWindowsAutomatically = false
            setSupportMultipleWindows(false)
        }

        val allowedOrigins = loginHosts.map { "https://$it" }.toSet()
        val useDocumentStartScript =
            initScript.isNotEmpty() &&
                WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT)
        if (useDocumentStartScript) {
            WebViewCompat.addDocumentStartJavaScript(view, initScript, allowedOrigins)
        }

        view.webViewClient = object : WebViewClient() {
            override fun shouldOverrideUrlLoading(
                view: WebView?,
                request: WebResourceRequest?,
            ): Boolean {
                val req = request ?: return true
                val uri = req.url ?: return true
                if (!isValidHttpsUri(uri)) {
                    return true
                }
                val host = uri.host?.lowercase(Locale.ROOT) ?: return true
                if (host == callbackHost) {
                    if (req.isForMainFrame) {
                        handleCallback(uri)
                    }
                    return true
                }
                return host !in loginHosts
            }

            override fun onPageFinished(view: WebView?, url: String?) {
                super.onPageFinished(view, url)
                if (!useDocumentStartScript && initScript.isNotEmpty() && view != null && url != null) {
                    if (isAllowedLoginUri(Uri.parse(url), loginHosts)) {
                        view.evaluateJavascript(initScript, null)
                    }
                }
            }
        }

        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            fitsSystemWindows = true
            setBackgroundColor(Color.WHITE)
        }

        val topBar = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.END or Gravity.CENTER_VERTICAL
            val padH = dp(12)
            val padV = dp(6)
            setPadding(padH, padV, padH, padV)
            setBackgroundColor(Color.WHITE)
        }

        val closeButton = Button(this).apply {
            text = getString(android.R.string.cancel)
            isAllCaps = false
            setOnClickListener { cancelAndFinish() }
        }
        topBar.addView(
            closeButton,
            LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT,
                ViewGroup.LayoutParams.WRAP_CONTENT,
            ),
        )

        root.addView(
            topBar,
            LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT,
            ),
        )
        root.addView(
            view,
            LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                0,
                1f,
            ),
        )
        setContentView(root)

        view.loadUrl(initialUrl)
    }

    private fun handleCallback(uri: Uri) {
        val rawFragment = uri.encodedFragment ?: return
        if (rawFragment.isEmpty() || rawFragment.toByteArray(Charsets.UTF_8).size > MAX_CALLBACK_FRAGMENT_BYTES) {
            return
        }
        val decodedText = Uri.decode(rawFragment) ?: return
        val root = try {
            JSONObject(decodedText)
        } catch (_: Exception) {
            return
        }
        val token = root.optJSONObject("token") ?: return

        val cookies = JSONArray()
        val cookieHeader = try {
            profile?.cookieManager?.getCookie(MAIN_SITE_ORIGIN)
        } catch (_: Exception) {
            null
        }
        if (!cookieHeader.isNullOrEmpty() && cookieNames.isNotEmpty()) {
            val seen = HashSet<String>()
            for (part in cookieHeader.split(";")) {
                val trimmed = part.trim()
                val eq = trimmed.indexOf('=')
                if (eq <= 0) continue
                val name = trimmed.substring(0, eq).trim()
                val value = trimmed.substring(eq + 1).trim()
                if (name !in cookieNames || value.isEmpty() || !seen.add(name)) continue
                cookies.put(
                    JSONObject()
                        .put("name", name)
                        .put("value", value)
                        .put("domain", ".alipan.com"),
                )
            }
        }

        val payload = JSObject()
        payload.put("token", token)
        payload.put("cookies", cookies)

        if (WebLoginBridge.complete(sessionId, payload)) {
            finish()
        }
    }

    private fun cancelAndFinish() {
        WebLoginBridge.cancelIfWaiting(sessionId)
        finish()
    }

    @Deprecated("Deprecated in Java")
    @Suppress("DEPRECATION")
    override fun onBackPressed() {
        cancelAndFinish()
    }

    override fun onDestroy() {
        val currentWebView = webView
        webView = null
        profile = null

        if (!isChangingConfigurations) {
            WebLoginBridge.cancelIfWaiting(sessionId)
        }
        WebLoginBridge.unregisterActivity(this)

        if (currentWebView != null) {
            try {
                (currentWebView.parent as? ViewGroup)?.removeView(currentWebView)
                currentWebView.stopLoading()
                currentWebView.loadUrl("about:blank")
                currentWebView.webViewClient = WebViewClient()
                currentWebView.destroy()
            } catch (_: Exception) {
            }
        }

        if (attachedProfile) {
            attachedProfile = false
            val shouldDeleteProfile = WebLoginBridge.onProfileDetached()
            if (shouldDeleteProfile) {
                try {
                    if (WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE)) {
                        ProfileStore.getInstance().deleteProfile(PROFILE_NAME)
                    }
                } catch (_: Exception) {
                }
            }
        }

        super.onDestroy()
    }

    private fun dp(value: Int): Int =
        TypedValue.applyDimension(
            TypedValue.COMPLEX_UNIT_DIP,
            value.toFloat(),
            resources.displayMetrics,
        ).toInt()

    companion object {
        internal const val PROFILE_NAME = "little-days-alipan-web"
        private const val MAIN_SITE_ORIGIN = "https://www.alipan.com"
        private const val MAX_CALLBACK_FRAGMENT_BYTES = 16 * 1024

        internal const val EXTRA_SESSION_ID = "com.dds.cloudsync.SESSION_ID"
        internal const val EXTRA_URL = "com.dds.cloudsync.URL"
        internal const val EXTRA_CALLBACK_HOST = "com.dds.cloudsync.CALLBACK_HOST"
        internal const val EXTRA_INIT_SCRIPT = "com.dds.cloudsync.INIT_SCRIPT"
        internal const val EXTRA_LOGIN_HOSTS = "com.dds.cloudsync.LOGIN_HOSTS"
        internal const val EXTRA_COOKIE_NAMES = "com.dds.cloudsync.COOKIE_NAMES"

        internal fun isValidHttpsUri(uri: Uri?): Boolean {
            if (uri == null || uri.isOpaque || !uri.isHierarchical) return false
            val scheme = uri.scheme?.lowercase(Locale.ROOT) ?: return false
            if (scheme != "https") return false
            if (uri.port != -1) return false
            if (uri.userInfo != null || uri.encodedUserInfo != null) return false
            if (uri.encodedAuthority?.contains('@') == true) return false
            val host = uri.host?.lowercase(Locale.ROOT) ?: return false
            if (host.isEmpty() || host.startsWith("[") || host.contains(":")) return false
            return true
        }

        internal fun isAllowedLoginUri(uri: Uri?, loginHosts: Set<String>): Boolean {
            if (!isValidHttpsUri(uri)) return false
            val host = uri?.host?.lowercase(Locale.ROOT) ?: return false
            return host in loginHosts
        }
    }
}
