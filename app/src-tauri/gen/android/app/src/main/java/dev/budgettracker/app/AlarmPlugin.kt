package dev.budgettracker.app

import android.Manifest
import android.app.Activity
import android.content.pm.PackageManager
import android.os.Build
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin

@InvokeArg
class ReminderArg {
  var id: Long = 0
  var atMillis: Long = 0
  var title: String = ""
  var body: String = ""
  var open: String? = null
  var talk: Boolean = false
}

@InvokeArg
class StatusArgs {
  var status: String = ""
  var icon: String = ""
  var word: String = ""
  var line: String = ""
}

@InvokeArg
class ScheduleArgs {
  var reminders: Array<ReminderArg> = arrayOf()
}

/**
 * Local reminders (PLAN §10 Phase 2). Rust works out what to remind and when; this plugin
 * hands the list to AlarmManager and keeps a copy (texts only, no amounts) so
 * [ReminderReceiver] can put the alarms back after a reboot.
 */
@TauriPlugin
class AlarmPlugin(private val activity: Activity) : Plugin(activity) {

  @Command
  fun schedule(invoke: Invoke) {
    try {
      val args = invoke.parseArgs(ScheduleArgs::class.java)
      val list = args.reminders.map { Reminders.Item(it.id, it.atMillis, it.title, it.body, it.open, it.talk) }
      Reminders.replaceAll(activity.applicationContext, list)
      invoke.resolve(JSObject().put("scheduled", list.size))
    } catch (e: Exception) {
      invoke.reject("Could not schedule reminders", e)
    }
  }

  /** Today's status word for the home-screen widget; never an amount. */
  @Command
  fun status(invoke: Invoke) {
    val a = invoke.parseArgs(StatusArgs::class.java)
    StatusWidget.save(activity.applicationContext, a.status, a.icon, a.word, a.line)
    invoke.resolve()
  }

  /** What a tile, the widget or a notification asked to open; handed over once. */
  @Command
  fun takeOpen(invoke: Invoke) {
    invoke.resolve(JSObject().put("open", Shortcuts.take()))
  }

  /** Android 13+ needs the notification permission; asks once, at a moment the user chose. */
  @Command
  fun requestPermission(invoke: Invoke) {
    if (Build.VERSION.SDK_INT >= 33 &&
      activity.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
      activity.requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), 7101)
      invoke.resolve(JSObject().put("granted", false).put("asked", true))
    } else {
      invoke.resolve(JSObject().put("granted", true).put("asked", false))
    }
  }
}
