package com.dds.cloudsync

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import androidx.webkit.WebViewFeature
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.io.File
import java.lang.ref.WeakReference
import java.security.KeyStore
import java.util.Locale
import java.util.UUID
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

@InvokeArg
class SecretArgs {
    var slot: String? = null
    var value: String? = null
}

@InvokeArg
class WebLoginArgs {
    var url: String = ""
    var callbackHost: String = ""
    var initScript: String = ""
    var loginHosts: Array<String> = emptyArray()
    var cookieNames: Array<String> = emptyArray()
}

internal object WebLoginBridge {
    private val lock = Any()

    @Volatile
    private var state: String? = null

    private var payload: JSObject? = null
    private var currentSessionId: String? = null
    private var activeActivity: WeakReference<WebLoginActivity>? = null
    private var liveProfileWebViews: Int = 0

    fun beginSession(): String = synchronized(lock) {
        val id = UUID.randomUUID().toString()
        currentSessionId = id
        state = "waiting"
        payload = null
        id
    }

    fun setUnsupported() {
        synchronized(lock) {
            currentSessionId = null
            state = "unsupported"
            payload = null
        }
    }

    fun registerActivity(sessionId: String, activity: WebLoginActivity): Boolean = synchronized(lock) {
        if (currentSessionId != sessionId || state != "waiting") {
            return false
        }
        activeActivity = WeakReference(activity)
        true
    }

    fun unregisterActivity(activity: WebLoginActivity) {
        synchronized(lock) {
            if (activeActivity?.get() === activity) {
                activeActivity = null
            }
        }
    }

    fun onProfileAttached() {
        synchronized(lock) {
            liveProfileWebViews += 1
        }
    }

    fun onProfileDetached(): Boolean = synchronized(lock) {
        if (liveProfileWebViews > 0) {
            liveProfileWebViews -= 1
        }
        liveProfileWebViews == 0
    }

    fun complete(sessionId: String, resultPayload: JSObject): Boolean = synchronized(lock) {
        if (currentSessionId != sessionId || state != "waiting") {
            return false
        }
        state = "done"
        payload = resultPayload
        true
    }

    fun cancelIfWaiting(sessionId: String) {
        synchronized(lock) {
            if (currentSessionId == sessionId && state == "waiting") {
                state = "cancelled"
                payload = null
            }
        }
    }

    fun poll(): JSObject = synchronized(lock) {
        val out = JSObject()
        when (state) {
            "done" -> {
                out.put("state", "done")
                payload?.let { out.put("payload", it) }
                state = null
                payload = null
                currentSessionId = null
            }
            "cancelled" -> {
                out.put("state", "cancelled")
                state = null
                payload = null
                currentSessionId = null
            }
            "unsupported" -> {
                out.put("state", "unsupported")
                state = null
                payload = null
                currentSessionId = null
            }
            "waiting" -> {
                out.put("state", "waiting")
            }
            else -> {
                out.put("state", "cancelled")
            }
        }
        out
    }

    fun clearAndDetachActivity(): WebLoginActivity? = synchronized(lock) {
        state = null
        payload = null
        currentSessionId = null
        val previous = activeActivity?.get()
        activeActivity = null
        previous
    }

    fun clearIfSession(sessionId: String) {
        synchronized(lock) {
            if (currentSessionId == sessionId) {
                state = null
                payload = null
                currentSessionId = null
            }
        }
    }
}

@TauriPlugin
class CloudSyncPlugin(private val activity: Activity): Plugin(activity) {
    private val alias = "little-days-cloud-v1"
    private fun key(): SecretKey {
        val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (store.getKey(alias, null) as? SecretKey)?.let { return it }
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore").apply {
            init(KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM).setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE).build())
        }.generateKey()
    }
    private fun file(slot: String?): File {
        val resolved = slot ?: "alipan"
        if (resolved !in setOf("alipan", "alipan_web", "vault_key")) {
            throw IllegalArgumentException("Invalid secret slot")
        }
        return File(activity.noBackupFilesDir, "$resolved-credential")
    }
    @Command
    fun readSecret(invoke: Invoke) {
        try {
            val args = invoke.parseArgs(SecretArgs::class.java)
            val file = file(args.slot)
            if (!file.exists()) { invoke.resolve(JSObject()); return }
            val data = file.readBytes()
            require(data.size in 29..65536)
            val cipher = Cipher.getInstance("AES/GCM/NoPadding")
            cipher.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, data.copyOfRange(0, 12)))
            invoke.resolve(JSObject().put("value", String(cipher.doFinal(data.copyOfRange(12, data.size)), Charsets.UTF_8)))
        } catch (e: IllegalArgumentException) {
            invoke.reject(if (e.message == "Invalid secret slot") "Invalid secret slot" else "Secure storage is unavailable")
        } catch (_: Exception) { invoke.reject("Secure storage is unavailable") }
    }
    @Command
    fun writeSecret(invoke: Invoke) {
        try {
            val args = invoke.parseArgs(SecretArgs::class.java)
            val file = file(args.slot)
            val value = args.value
            if (value == null) {
                if (file.exists() && !file.delete()) throw IllegalStateException()
            } else {
                require(value.toByteArray().size < 60000)
                val cipher = Cipher.getInstance("AES/GCM/NoPadding")
                cipher.init(Cipher.ENCRYPT_MODE, key())
                val temporary = File(file.parentFile, file.name + ".tmp")
                temporary.outputStream().use { it.write(cipher.iv + cipher.doFinal(value.toByteArray(Charsets.UTF_8))); it.fd.sync() }
                if (!temporary.renameTo(file)) throw IllegalStateException()
            }
            invoke.resolve()
        } catch (e: IllegalArgumentException) {
            invoke.reject(if (e.message == "Invalid secret slot") "Invalid secret slot" else "Could not save secure credentials")
        } catch (_: Exception) { invoke.reject("Could not save secure credentials") }
    }
    private fun closeActiveWebLogin() {
        val previous = WebLoginBridge.clearAndDetachActivity()
        if (previous != null) {
            activity.runOnUiThread {
                if (!previous.isFinishing && !previous.isDestroyed) {
                    previous.finish()
                }
            }
        }
    }
    @Command
    fun openWebLogin(invoke: Invoke) {
        try {
            val args = invoke.parseArgs(WebLoginArgs::class.java)
            closeActiveWebLogin()

            if (!WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE)) {
                WebLoginBridge.setUnsupported()
                invoke.resolve()
                return
            }

            val normalizedLoginHosts = args.loginHosts
                .map { it.trim().lowercase(Locale.ROOT) }
                .filter { it.isNotEmpty() }
            val normalizedCallbackHost = args.callbackHost.trim().lowercase(Locale.ROOT)
            val normalizedCookieNames = args.cookieNames
                .map { it.trim() }
                .filter { it.isNotEmpty() }

            if (normalizedLoginHosts.isEmpty() || normalizedCallbackHost.isEmpty()) {
                invoke.reject("Invalid web login arguments")
                return
            }

            if (!WebLoginActivity.isAllowedLoginUri(Uri.parse(args.url), normalizedLoginHosts.toSet())) {
                invoke.reject("Invalid web login URL")
                return
            }

            val sessionId = WebLoginBridge.beginSession()
            val intent = Intent(activity, WebLoginActivity::class.java).apply {
                putExtra(WebLoginActivity.EXTRA_SESSION_ID, sessionId)
                putExtra(WebLoginActivity.EXTRA_URL, args.url)
                putExtra(WebLoginActivity.EXTRA_CALLBACK_HOST, normalizedCallbackHost)
                putExtra(WebLoginActivity.EXTRA_INIT_SCRIPT, args.initScript)
                putExtra(WebLoginActivity.EXTRA_LOGIN_HOSTS, normalizedLoginHosts.toTypedArray())
                putExtra(WebLoginActivity.EXTRA_COOKIE_NAMES, normalizedCookieNames.toTypedArray())
            }

            activity.runOnUiThread {
                try {
                    activity.startActivity(intent)
                    invoke.resolve()
                } catch (_: Exception) {
                    WebLoginBridge.clearIfSession(sessionId)
                    invoke.reject("Could not open Alipan web login")
                }
            }
        } catch (_: Exception) {
            invoke.reject("Could not open Alipan web login")
        }
    }
    @Command
    fun pollWebLogin(invoke: Invoke) {
        invoke.resolve(WebLoginBridge.poll())
    }
    @Command
    fun closeWebLogin(invoke: Invoke) {
        closeActiveWebLogin()
        invoke.resolve()
    }
}
