package dev.budgettracker.app

import android.app.Activity
import android.app.ActivityManager
import android.app.Application
import android.app.ApplicationExitInfo
import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.StatFs
import android.webkit.WebView
import androidx.core.content.FileProvider
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import org.json.JSONObject
import java.io.File
import java.io.PrintWriter
import java.io.StringWriter

/**
 * Diagnostics log, Kotlin side (PLAN §9C). Kotlin never touches the encrypted database:
 * events (crashes, ANRs, plugin decisions) are appended to a small private file, one JSON per
 * line, and Rust imports them when the database is open ([DiagPlugin.drainEvents]).
 * Uncaught exceptions are written there before the process dies; ANRs and native crashes are
 * read from the system's exit reasons (Android 11+) on the next launch. No secrets are
 * written here, and Rust redacts everything again before storing.
 */
object Diag {
  private const val MAX_BYTES = 2L * 1024 * 1024
  private val lock = Any()

  private fun file(ctx: Context) = File(File(ctx.filesDir, "diag").apply { mkdirs() }, "kotlin.jsonl")

  fun log(
    ctx: Context, feature: String, stage: String, status: String,
    message: String? = null, errorKind: String? = null, backtrace: String? = null, data: JSONObject? = null,
  ) {
    try {
      val o = JSONObject()
        .put("at_ms", System.currentTimeMillis())
        .put("feature", feature).put("stage", stage).put("status", status)
      message?.let { o.put("message", it.take(4000)) }
      errorKind?.let { o.put("error_kind", it) }
      backtrace?.let { o.put("backtrace", it.take(64000)) }
      data?.let { o.put("data", it) }
      synchronized(lock) {
        val f = file(ctx)
        if (f.length() > MAX_BYTES) f.delete() // Rust hasn't drained it for a long time.
        f.appendText(o.toString() + "\n")
      }
    } catch (_: Throwable) {
      // Logging never fails the caller.
    }
  }

  fun drain(ctx: Context): String {
    synchronized(lock) {
      val f = file(ctx)
      if (!f.exists()) return ""
      val s = try { f.readText() } catch (_: Throwable) { "" }
      f.delete()
      return s
    }
  }

  private fun stack(t: Throwable): String {
    val w = StringWriter()
    t.printStackTrace(PrintWriter(w))
    return w.toString()
  }

  /** Uncaught exceptions on any thread are logged, then the previous handler runs (crash). */
  fun installCrashHandler(app: Application) {
    val prev = Thread.getDefaultUncaughtExceptionHandler()
    if (prev is Handler) return
    Thread.setDefaultUncaughtExceptionHandler(Handler(app, prev))
  }

  private class Handler(val app: Application, val prev: Thread.UncaughtExceptionHandler?) : Thread.UncaughtExceptionHandler {
    override fun uncaughtException(t: Thread, e: Throwable) {
      log(app, "app", "crash", "error", "${e.message} (thread ${t.name})", e.javaClass.name, stack(e))
      prev?.uncaughtException(t, e)
    }
  }

  /** ANRs, native crashes (a Rust abort included) and low-memory kills since the last launch. */
  fun importExitReasons(ctx: Context) {
    if (Build.VERSION.SDK_INT < 30) return
    try {
      val prefs = ctx.getSharedPreferences("diag", Context.MODE_PRIVATE)
      val since = prefs.getLong("exit_seen", 0L)
      val am = ctx.getSystemService(Context.ACTIVITY_SERVICE) as ActivityManager
      val reasons = am.getHistoricalProcessExitReasons(ctx.packageName, 0, 10)
      var newest = since
      for (r in reasons.sortedBy { it.timestamp }) {
        if (r.timestamp <= since) continue
        newest = maxOf(newest, r.timestamp)
        val (kind, status) = when (r.reason) {
          ApplicationExitInfo.REASON_ANR -> "anr" to "timeout"
          ApplicationExitInfo.REASON_CRASH -> "crash" to "error"
          ApplicationExitInfo.REASON_CRASH_NATIVE -> "native_crash" to "error"
          ApplicationExitInfo.REASON_LOW_MEMORY -> "low_memory" to "oom"
          ApplicationExitInfo.REASON_EXCESSIVE_RESOURCE_USAGE -> "excessive_resources" to "error"
          ApplicationExitInfo.REASON_INITIALIZATION_FAILURE -> "init_failure" to "error"
          else -> continue
        }
        val trace = if (r.reason == ApplicationExitInfo.REASON_ANR) {
          try { r.traceInputStream?.bufferedReader()?.use { it.readText().take(64000) } } catch (_: Throwable) { null }
        } else null
        val o = JSONObject()
          .put("at_ms", r.timestamp)
          .put("feature", "app").put("stage", "exit").put("status", status)
          .put("error_kind", kind)
          .put("message", r.description ?: kind)
          .put("data", JSONObject().put("pss_kb", r.pss).put("rss_kb", r.rss).put("importance", r.importance).put("status", r.status))
        trace?.let { o.put("backtrace", it) }
        synchronized(lock) { file(ctx).appendText(o.toString() + "\n") }
      }
      prefs.edit().putLong("exit_seen", newest).apply()
    } catch (_: Throwable) {
    }
  }
}

/** The process-wide crash handler is installed before any activity or receiver runs. */
class BudgetApp : Application() {
  override fun onCreate() {
    super.onCreate()
    Diag.installCrashHandler(this)
  }
}

@InvokeArg
class ShareArgs {
  var path: String = ""
}

@TauriPlugin
class DiagPlugin(private val activity: Activity) : Plugin(activity) {
  private var exitsImported = false

  /** Once per session (§9C): phone model, Android version, RAM, ABI, WebView, free storage. */
  @Command
  fun deviceInfo(invoke: Invoke) {
    val ctx = activity.applicationContext
    val am = ctx.getSystemService(Context.ACTIVITY_SERVICE) as ActivityManager
    val mi = ActivityManager.MemoryInfo().also { am.getMemoryInfo(it) }
    val stat = StatFs(ctx.filesDir.absolutePath)
    val webview = try { WebView.getCurrentWebViewPackage()?.let { "${it.packageName} ${it.versionName}" } } catch (_: Throwable) { null }
    val pkg = try { ctx.packageManager.getPackageInfo(ctx.packageName, 0) } catch (_: Throwable) { null }
    val o = JSObject()
    o.put("model", "${Build.MANUFACTURER} ${Build.MODEL}")
    o.put("device", Build.DEVICE)
    o.put("soc", if (Build.VERSION.SDK_INT >= 31) "${Build.SOC_MANUFACTURER} ${Build.SOC_MODEL}" else Build.HARDWARE)
    o.put("android", "${Build.VERSION.RELEASE} (API ${Build.VERSION.SDK_INT})")
    o.put("abi", Build.SUPPORTED_ABIS.joinToString(","))
    o.put("ram_mb", mi.totalMem / (1024 * 1024))
    o.put("avail_ram_mb", mi.availMem / (1024 * 1024))
    o.put("low_ram", am.isLowRamDevice)
    o.put("free_storage_mb", stat.availableBytes / (1024 * 1024))
    o.put("webview", webview ?: "unknown")
    o.put("app_version_name", pkg?.versionName ?: "")
    o.put("debugDir", File(ctx.getExternalFilesDir(null), "diag").absolutePath)
    if (!exitsImported) {
      exitsImported = true
      Diag.importExitReasons(ctx)
    }
    invoke.resolve(o)
  }

  /** Everything Kotlin queued, as JSON lines; the file is emptied. */
  @Command
  fun drainEvents(invoke: Invoke) {
    val o = JSObject()
    o.put("lines", Diag.drain(activity.applicationContext))
    invoke.resolve(o)
  }

  /** Debug builds: an uncaught exception on a background thread (checks crash capture). */
  @Command
  fun selftestCrash(invoke: Invoke) {
    if (!BuildConfig.DEBUG) {
      invoke.reject("debug builds only")
      return
    }
    invoke.resolve(JSObject())
    Thread({ throw IllegalStateException("diagnostics self-test crash") }, "diag-selftest").start()
  }

  /** The export zip through the share sheet: the owner picks where it goes (§9C). */
  @Command
  fun share(invoke: Invoke) {
    val path = try { invoke.parseArgs(ShareArgs::class.java).path } catch (e: Exception) { "" }
    val f = File(path)
    if (!f.exists()) {
      invoke.reject("export file missing")
      return
    }
    try {
      val uri = FileProvider.getUriForFile(activity, "${activity.packageName}.fileprovider", f)
      val send = Intent(Intent.ACTION_SEND).apply {
        type = "application/zip"
        putExtra(Intent.EXTRA_STREAM, uri)
        putExtra(Intent.EXTRA_SUBJECT, f.name)
        addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
      }
      activity.startActivity(Intent.createChooser(send, "Export logs").addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION))
      invoke.resolve(JSObject())
    } catch (e: Exception) {
      invoke.reject(e.message ?: "share failed")
    }
  }
}
