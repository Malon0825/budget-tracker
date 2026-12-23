package dev.budgettracker.app

import android.annotation.SuppressLint
import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.os.Build
import android.service.quicksettings.Tile
import android.service.quicksettings.TileService
import android.widget.RemoteViews
import java.util.Calendar

/** Ways into the app from outside it (PLAN §9A.5, §9B.2): "talk" and "add" open that screen. */
object Shortcuts {
  const val EXTRA = "open"

  /** Waits here until the page is unlocked and asks for it. */
  @Volatile private var waiting: String? = null

  fun received(intent: Intent?): Boolean {
    // Reopening from Recents replays the old intent; that isn't a new request.
    if (intent == null || intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY != 0) return false
    waiting = intent.getStringExtra(EXTRA) ?: return false
    return true
  }

  fun take(): String? = waiting.also { waiting = null }

  fun intent(ctx: Context, target: String?): Intent =
    Intent(ctx, MainActivity::class.java)
      .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
      .apply { target?.let { putExtra(EXTRA, it); action = "dev.budgettracker.app.OPEN_$it" } }

  fun pending(ctx: Context, target: String?): PendingIntent =
    PendingIntent.getActivity(ctx, (target ?: "").hashCode(), intent(ctx, target),
      PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
}

/** Quick-settings tile: starts a conversation (after the app lock). */
class TalkTile : TileService() {
  override fun onStartListening() {
    qsTile?.apply { state = Tile.STATE_INACTIVE; updateTile() }
  }

  @SuppressLint("StartActivityAndCollapseDeprecated")
  override fun onClick() {
    if (isLocked) unlockAndRun { go() } else go()
  }

  @SuppressLint("StartActivityAndCollapseDeprecated")
  private fun go() {
    if (Build.VERSION.SDK_INT >= 34) startActivityAndCollapse(Shortcuts.pending(this, "talk"))
    else @Suppress("DEPRECATION") startActivityAndCollapse(Shortcuts.intent(this, "talk"))
  }
}

/**
 * Home-screen widget: the pay period's status as a word and an icon, never an amount, because
 * anyone can see a home screen. Shows nothing old: a status from another day asks to open the app.
 */
class StatusWidget : AppWidgetProvider() {
  override fun onUpdate(ctx: Context, mgr: AppWidgetManager, ids: IntArray) {
    ids.forEach { mgr.updateAppWidget(it, views(ctx)) }
  }

  companion object {
    private const val PREFS = "widget"

    fun save(ctx: Context, status: String, icon: String, word: String, line: String) {
      ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit()
        .putString("status", status).putString("icon", icon).putString("word", word).putString("line", line)
        .putInt("day", today()).apply()
      val mgr = AppWidgetManager.getInstance(ctx) ?: return
      val ids = mgr.getAppWidgetIds(ComponentName(ctx, StatusWidget::class.java))
      ids.forEach { mgr.updateAppWidget(it, views(ctx)) }
    }

    private fun today(): Int = Calendar.getInstance().let { it.get(Calendar.YEAR) * 1000 + it.get(Calendar.DAY_OF_YEAR) }

    /** The fixed status colours (PLAN §6A.1). */
    private fun color(status: String): Int = when (status) {
      "ok" -> 0xFF34D399
      "win" -> 0xFFC8F27D
      "watch" -> 0xFFFFC046
      "over" -> 0xFFFF5C5C
      "act" -> 0xFFFF3B3B
      "set" -> 0xFF7AA2FF
      else -> 0xFFB4B4BE
    }.toInt()

    private fun views(ctx: Context): RemoteViews {
      val p = ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
      val fresh = p.getInt("day", 0) == today()
      val v = RemoteViews(ctx.packageName, R.layout.status_widget)
      v.setTextViewText(R.id.w_word, if (fresh) "${p.getString("icon", "")} ${p.getString("word", "")}".trim() else "Budget")
      v.setTextColor(R.id.w_word, if (fresh) color(p.getString("status", "") ?: "") else 0xFFF4F4F6.toInt())
      v.setTextViewText(R.id.w_line, if (fresh) p.getString("line", "") else "Open to update today's status")
      v.setOnClickPendingIntent(R.id.w_root, Shortcuts.pending(ctx, null))
      v.setOnClickPendingIntent(R.id.w_add, Shortcuts.pending(ctx, "add"))
      v.setOnClickPendingIntent(R.id.w_talk, Shortcuts.pending(ctx, "talk"))
      return v
    }
  }
}
