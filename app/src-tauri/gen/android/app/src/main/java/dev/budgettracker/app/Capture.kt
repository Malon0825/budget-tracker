package dev.budgettracker.app

import android.app.Activity
import android.content.BroadcastReceiver
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.provider.Settings
import android.provider.Telephony
import android.service.notification.NotificationListenerService
import android.service.notification.StatusBarNotification
import app.tauri.annotation.Command
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSArray
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import org.json.JSONArray
import org.json.JSONObject

/**
 * Payment capture (PLAN §9B.1, M5). Notifications from known payment apps, SMS from known
 * senders and texts shared to the app are queued here, on the phone only, and handed to
 * Rust (which parses, merges duplicates and auto-logs) the next time the app is open.
 * Only messages from the senders below are ever kept; everything else is dropped at once.
 */
object CaptureQueue {
  private const val PREFS = "capture"
  private const val KEY = "queue"
  private const val MAX = 200

  /** Set while the app is open, so a payment shows at once instead of on the next return. */
  @Volatile var onQueued: (() -> Unit)? = null

  /** Payment apps whose notifications are read. */
  val PACKAGES = setOf(
    "com.globe.gcash.android", "com.paymaya", "com.shopee.ph", "com.bpi.ng.mobilebanking", "com.rcbc.digital", "ph.com.rcbc.mobile"
  )
  /** Words that mark a known SMS sender id. */
  private val SMS_SENDERS = listOf("gcash", "maya", "rcbc", "bankard", "bpi", "shopee")

  fun knownSms(sender: String?): Boolean = sender != null && SMS_SENDERS.any { sender.lowercase().contains(it) }

  @Synchronized
  fun add(ctx: Context, source: String, sender: String, text: String) {
    if (text.isBlank()) return
    val prefs = ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
    val arr = JSONArray(prefs.getString(KEY, "[]"))
    val start = if (arr.length() >= MAX) arr.length() - MAX + 1 else 0
    val out = JSONArray()
    for (i in start until arr.length()) out.put(arr.getJSONObject(i))
    out.put(JSONObject().put("source", source).put("sender", sender).put("text", text).put("at", System.currentTimeMillis()))
    prefs.edit().putString(KEY, out.toString()).apply()
    // Diagnostics (PLAN §9C): that it was queued and from whom; the text goes with the parse.
    Diag.log(ctx, "capture", "queued", "ok", data = JSONObject().put("source", source).put("sender", sender).put("dropped_oldest", start > 0))
    onQueued?.invoke()
  }

  @Synchronized
  fun drain(ctx: Context): JSONArray {
    val prefs = ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
    val arr = JSONArray(prefs.getString(KEY, "[]"))
    prefs.edit().putString(KEY, "[]").apply()
    return arr
  }
}

class PaymentListener : NotificationListenerService() {
  override fun onNotificationPosted(sbn: StatusBarNotification) {
    if (sbn.packageName !in CaptureQueue.PACKAGES) return
    val extras = sbn.notification.extras
    val title = extras.getCharSequence("android.title")?.toString().orEmpty()
    val text = (extras.getCharSequence("android.bigText") ?: extras.getCharSequence("android.text"))?.toString().orEmpty()
    CaptureQueue.add(applicationContext, "notification", sbn.packageName, if (title.isBlank()) text else "$title. $text")
  }
}

class SmsCaptureReceiver : BroadcastReceiver() {
  override fun onReceive(ctx: Context, intent: Intent) {
    if (intent.action != Telephony.Sms.Intents.SMS_RECEIVED_ACTION) return
    val parts = Telephony.Sms.Intents.getMessagesFromIntent(intent) ?: return
    val sender = parts.firstOrNull()?.originatingAddress
    if (!CaptureQueue.knownSms(sender)) return
    CaptureQueue.add(ctx, "sms", sender ?: "", parts.joinToString("") { it.messageBody ?: "" })
  }
}

@TauriPlugin
class CapturePlugin(private val activity: Activity) : Plugin(activity) {

  /** Everything queued since the app was last open (oldest first). */
  @Command
  fun drain(invoke: Invoke) {
    val arr = CaptureQueue.drain(activity.applicationContext)
    val items = JSArray()
    for (i in 0 until arr.length()) items.put(arr.getJSONObject(i))
    invoke.resolve(JSObject().put("items", items))
  }

  /** Whether notification access and SMS reading are on for this app. */
  @Command
  fun status(invoke: Invoke) {
    val flat = Settings.Secure.getString(activity.contentResolver, "enabled_notification_listeners").orEmpty()
    val me = ComponentName(activity, PaymentListener::class.java).flattenToString()
    val sms = activity.checkSelfPermission(android.Manifest.permission.RECEIVE_SMS) == android.content.pm.PackageManager.PERMISSION_GRANTED
    invoke.resolve(JSObject().put("notifications", flat.split(":").contains(me)).put("sms", sms))
  }

  /** Asks for SMS reading (bank card SMS); only known senders are kept. */
  @Command
  fun requestSms(invoke: Invoke) {
    activity.requestPermissions(arrayOf(android.Manifest.permission.RECEIVE_SMS), 7102)
    invoke.resolve()
  }

  /** Opens the system screen where the user turns notification access on. */
  @Command
  fun openSettings(invoke: Invoke) {
    activity.startActivity(Intent(Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS))
    invoke.resolve()
  }
}
