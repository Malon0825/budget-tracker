package dev.budgettracker.app

import android.app.AlarmManager
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.os.Build
import androidx.core.app.NotificationCompat
import org.json.JSONArray
import org.json.JSONObject

/**
 * Stores and (re)schedules reminders. Inexact alarms: no exact-alarm permission needed.
 * The list (titles and short texts, never amounts) lives in device-protected storage, so
 * alarms come back right after a reboot, before the phone is first unlocked.
 */
object Reminders {
  data class Item(val id: Long, val atMillis: Long, val title: String, val body: String,
                  /** What a tap opens (null: the app), and whether to offer "Talk". */
                  val open: String? = null, val talk: Boolean = false)

  private const val PREFS = "reminders"
  private const val KEY = "list"
  const val CHANNEL = "reminders"

  private fun prefs(ctx: Context) =
    ctx.createDeviceProtectedStorageContext().getSharedPreferences(PREFS, Context.MODE_PRIVATE)

  fun replaceAll(ctx: Context, items: List<Item>) {
    cancelAll(ctx)
    val arr = JSONArray()
    items.forEach { arr.put(JSONObject().put("id", it.id).put("at", it.atMillis).put("t", it.title).put("b", it.body).put("o", it.open).put("k", it.talk)) }
    prefs(ctx).edit().putString(KEY, arr.toString()).apply()
    items.forEach { set(ctx, it) }
  }

  fun load(ctx: Context): List<Item> {
    val raw = prefs(ctx).getString(KEY, null) ?: return emptyList()
    val arr = JSONArray(raw)
    return (0 until arr.length()).map {
      val o = arr.getJSONObject(it)
      Item(o.getLong("id"), o.getLong("at"), o.getString("t"), o.getString("b"),
        if (o.has("o")) o.getString("o") else null, o.optBoolean("k"))
    }
  }

  /** After a reboot or app update: put back every reminder still in the future. */
  fun restore(ctx: Context) {
    val now = System.currentTimeMillis()
    load(ctx).filter { it.atMillis > now }.forEach { set(ctx, it) }
  }

  private fun pending(ctx: Context, item: Item): PendingIntent {
    val i = Intent(ctx, ReminderReceiver::class.java).apply {
      action = ReminderReceiver.ACTION_FIRE
      putExtra("id", item.id)
      putExtra("title", item.title)
      putExtra("body", item.body)
      putExtra("open", item.open)
      putExtra("talk", item.talk)
    }
    return PendingIntent.getBroadcast(ctx, (item.id % Int.MAX_VALUE).toInt(), i,
      PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
  }

  private fun set(ctx: Context, item: Item) {
    if (item.atMillis <= System.currentTimeMillis()) return
    val am = ctx.getSystemService(AlarmManager::class.java) ?: return
    am.setAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, item.atMillis, pending(ctx, item))
  }

  private fun cancelAll(ctx: Context) {
    val am = ctx.getSystemService(AlarmManager::class.java) ?: return
    load(ctx).forEach { am.cancel(pending(ctx, it)) }
  }

  fun ensureChannel(ctx: Context) {
    if (Build.VERSION.SDK_INT >= 26) {
      val nm = ctx.getSystemService(NotificationManager::class.java)
      if (nm.getNotificationChannel(CHANNEL) == null) {
        nm.createNotificationChannel(NotificationChannel(CHANNEL, "Reminders", NotificationManager.IMPORTANCE_DEFAULT))
      }
    }
  }
}

class ReminderReceiver : BroadcastReceiver() {
  companion object {
    const val ACTION_FIRE = "dev.budgettracker.app.REMINDER"
  }

  override fun onReceive(ctx: Context, intent: Intent) {
    when (intent.action) {
      Intent.ACTION_LOCKED_BOOT_COMPLETED, Intent.ACTION_BOOT_COMPLETED, Intent.ACTION_MY_PACKAGE_REPLACED, Intent.ACTION_TIME_CHANGED, Intent.ACTION_TIMEZONE_CHANGED ->
        Reminders.restore(ctx)
      ACTION_FIRE -> {
        Reminders.ensureChannel(ctx)
        val open = Shortcuts.pending(ctx, intent.getStringExtra("open"))
        val n = NotificationCompat.Builder(ctx, Reminders.CHANNEL)
          .setSmallIcon(R.drawable.ic_notification)
          .setColor(ctx.getColor(R.color.action))
          .setContentTitle(intent.getStringExtra("title") ?: "Budget")
          .setContentText(intent.getStringExtra("body") ?: "")
          .setAutoCancel(true)
          .setContentIntent(open)
          .apply { if (intent.getBooleanExtra("talk", false)) addAction(R.drawable.ic_talk, "Talk", Shortcuts.pending(ctx, "talk")) }
          .build()
        val nm = ctx.getSystemService(android.app.NotificationManager::class.java)
        try {
          nm.notify((intent.getLongExtra("id", 0) % Int.MAX_VALUE).toInt(), n)
        } catch (_: SecurityException) {
          // Notifications not allowed: nothing to show.
        }
      }
    }
  }
}
