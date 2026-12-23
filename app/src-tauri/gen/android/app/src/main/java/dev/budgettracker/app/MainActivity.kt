package dev.budgettracker.app

import android.content.Intent
import android.graphics.Color
import android.net.Uri
import android.os.Bundle
import android.view.ViewGroup
import android.webkit.JavascriptInterface
import android.webkit.WebView
import androidx.activity.BackEventCompat
import androidx.activity.OnBackPressedCallback
import androidx.activity.SystemBarStyle
import androidx.activity.enableEdgeToEdge
import androidx.core.content.IntentCompat
import androidx.core.graphics.Insets
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat

/**
 * Edge to edge (PLAN §6C): the app background runs under transparent system bars with light
 * icons. The system-bar and cutout insets are handed to the page as CSS pixels:
 *  - pulled once at startup through `window.AndroidInsets.get()`,
 *  - pushed on every change as a `insets` CustomEvent.
 * The insets are never consumed here, so the WebView's own env(safe-area-inset-*) still works.
 */
class MainActivity : TauriActivity() {
  @Volatile private var insetsJson: String = """{"top":0,"right":0,"bottom":0,"left":0}"""
  private var web: WebView? = null

  /**
   * Predictive back (PLAN §6B.2): while a detail screen, a sheet or another tab is open the
   * page enables this callback, gets the gesture's progress as `predictiveback` events
   * (start, progress 0–1, cancel, commit) and scrubs its own back animation. With nothing
   * to go back to it stays disabled and [leave] puts the app in the background.
   */
  private val back = object : OnBackPressedCallback(false) {
    override fun handleOnBackStarted(e: BackEventCompat) = send("start", 0f)
    override fun handleOnBackProgressed(e: BackEventCompat) = send("progress", e.progress)
    override fun handleOnBackCancelled() = send("cancel", 0f)
    override fun handleOnBackPressed() = send("commit", 1f)
  }

  /**
   * Back on Home. Finishing the activity ends the whole Tauri process, and with it a model
   * download or a reply being written, so the app only goes to the background.
   */
  private val leave = object : OnBackPressedCallback(true) {
    override fun handleOnBackPressed() { moveTaskToBack(true) }
  }

  private fun send(phase: String, progress: Float) {
    web?.evaluateJavascript(
      "window.dispatchEvent(new CustomEvent('predictiveback',{detail:{phase:'$phase',progress:$progress}}))", null
    )
  }

  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge(
      statusBarStyle = SystemBarStyle.dark(Color.TRANSPARENT),
      navigationBarStyle = SystemBarStyle.dark(Color.TRANSPARENT),
    )
    super.onCreate(savedInstanceState)
    onBackPressedDispatcher.addCallback(this, leave)
    onBackPressedDispatcher.addCallback(this, back)
    CaptureQueue.onQueued = { notifyPage("shared") }
    if (savedInstanceState == null) incoming(intent)
  }

  override fun onDestroy() {
    CaptureQueue.onQueued = null
    super.onDestroy()
  }

  override fun onNewIntent(intent: Intent) {
    super.onNewIntent(intent)
    incoming(intent)
  }

  /** A request from outside: open a screen, or take in shared text or a screenshot. */
  private fun incoming(intent: Intent?) {
    if (Shortcuts.received(intent)) notifyPage("openrequest")
    if (intent?.action != Intent.ACTION_SEND) return
    if (intent.type == "text/plain") {
      val text = intent.getStringExtra(Intent.EXTRA_TEXT) ?: return
      queueShared(text)
    } else if (intent.type?.startsWith("image/") == true) {
      val uri = IntentCompat.getParcelableExtra(intent, Intent.EXTRA_STREAM, Uri::class.java) ?: return
      SharedImage.read(this, uri) { queueShared(it) }
    }
  }

  /** Waits in the capture queue until the page drains it. */
  private fun queueShared(text: String) {
    CaptureQueue.add(applicationContext, "share", text, text)
  }

  private fun notifyPage(event: String) {
    runOnUiThread { web?.evaluateJavascript("window.dispatchEvent(new CustomEvent('$event'))", null) }
  }

  override fun onWebViewCreate(webView: WebView) {
    // Paint the app ground colour before the first frame, so there is no white flash.
    webView.setBackgroundColor(BG)
    webView.addJavascriptInterface(InsetsBridge(), "AndroidInsets")
    webView.addJavascriptInterface(BackBridge(), "AndroidBack")
    webView.addJavascriptInterface(Haptics(this), "AndroidHaptics")
    // The WebView buzzes hard whenever a press lasts a little long, on buttons too, where a long
    // press does nothing. Only [Haptics] speaks.
    webView.isHapticFeedbackEnabled = false
    web = webView

    ViewCompat.setOnApplyWindowInsetsListener(webView) { view, insets ->
      val bars = insets.getInsets(
        WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout()
      )
      // Edge to edge, Android lays the keyboard over the window. End the page above it: left to
      // itself the WebView only shrinks the visual viewport, and a swipe then pans the whole app.
      val ime = insets.getInsets(WindowInsetsCompat.Type.ime()).bottom
      (view.layoutParams as? ViewGroup.MarginLayoutParams)?.let {
        if (it.bottomMargin != ime) {
          it.bottomMargin = ime
          view.layoutParams = it
        }
      }
      val density = resources.displayMetrics.density
      fun css(px: Int) = Math.round(px / density)
      val json = """{"top":${css(bars.top)},"right":${css(bars.right)},"bottom":${css(bars.bottom)},"left":${css(bars.left)}}"""
      if (json != insetsJson) {
        insetsJson = json
        view.post {
          (view as WebView).evaluateJavascript(
            "window.dispatchEvent(new CustomEvent('insets',{detail:$json}))", null
          )
        }
      }
      // The bars pass through untouched (consuming them would give the WebView zeros); the
      // keyboard is already dealt with.
      val rest = WindowInsetsCompat.Builder(insets).setInsets(WindowInsetsCompat.Type.ime(), Insets.NONE).build()
      ViewCompat.onApplyWindowInsets(view, rest)
    }
    ViewCompat.requestApplyInsets(webView)
  }

  private inner class InsetsBridge {
    @JavascriptInterface
    fun get(): String = insetsJson
  }

  private inner class BackBridge {
    /** The page says whether back has somewhere to go inside the app. */
    @JavascriptInterface
    fun setEnabled(on: Boolean) {
      runOnUiThread { back.isEnabled = on }
    }
  }

  private companion object {
    const val BG = 0xFF07070A.toInt()
  }
}
