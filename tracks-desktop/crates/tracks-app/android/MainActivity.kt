// The Android activity for Tracks: Dioxus's own, plus a bridge that lets the page
// sign in to Google with Android's account system (Google Identity Services).
//
// Named in Dioxus.toml (`android_main_activity`). dx copies this file as it is,
// without filling in templates, so the application id below is written out.
package dev.dioxus.main

import android.webkit.JavascriptInterface
import android.webkit.WebView
import androidx.activity.result.IntentSenderRequest
import androidx.activity.result.contract.ActivityResultContracts
import com.google.android.gms.auth.api.identity.AuthorizationRequest
import com.google.android.gms.auth.api.identity.AuthorizationResult
import com.google.android.gms.auth.api.identity.Identity
import com.google.android.gms.common.api.Scope
import org.json.JSONObject

typealias BuildConfig = app.tracks.desktop.BuildConfig

class MainActivity : WryActivity() {
    private var webView: WebView? = null

    // Google's consent screen, when the user has not granted access yet.
    private val consent =
        registerForActivityResult(ActivityResultContracts.StartIntentSenderForResult()) { result ->
            try {
                val auth = Identity.getAuthorizationClient(this)
                    .getAuthorizationResultFromIntent(result.data)
                deliver(auth)
            } catch (e: Exception) {
                fail(e.message ?: "the sign-in was cancelled")
            }
        }

    override fun onWebViewCreate(webView: WebView) {
        this.webView = webView
        webView.addJavascriptInterface(GoogleBridge(), "TracksGoogle")
    }

    /// Called from the page. The answer comes back as a `tracks-google` event.
    inner class GoogleBridge {
        /// Ask for a Drive app-data token. `interactive` allows showing the
        /// account chooser and consent screen; without it, only a token that
        /// can be had silently is returned.
        @JavascriptInterface
        fun authorize(interactive: Boolean) {
            runOnUiThread { requestToken(interactive) }
        }
    }

    private fun requestToken(interactive: Boolean) {
        val request = AuthorizationRequest.builder()
            .setRequestedScopes(listOf(Scope(DRIVE_APPDATA)))
            .build()
        Identity.getAuthorizationClient(this)
            .authorize(request)
            .addOnSuccessListener { result ->
                val pending = result.pendingIntent
                when {
                    !result.hasResolution() -> deliver(result)
                    !interactive || pending == null -> fail("signed out")
                    else -> consent.launch(IntentSenderRequest.Builder(pending.intentSender).build())
                }
            }
            .addOnFailureListener { e -> fail(e.message ?: "Google sign-in failed") }
    }

    private fun deliver(result: AuthorizationResult) {
        val token = result.accessToken
        if (token == null) fail("Google sent no access token") else send(JSONObject().put("token", token))
    }

    private fun fail(reason: String) {
        send(JSONObject().put("error", reason))
    }

    private fun send(detail: JSONObject) {
        val view = webView ?: return
        val script = "window.dispatchEvent(new CustomEvent('tracks-google', { detail: $detail }));"
        view.post { view.evaluateJavascript(script, null) }
    }

    companion object {
        const val DRIVE_APPDATA = "https://www.googleapis.com/auth/drive.appdata"
    }
}
