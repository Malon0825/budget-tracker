package dev.budgettracker.app

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.provider.OpenableColumns
import androidx.activity.result.ActivityResult
import app.tauri.annotation.ActivityCallback
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.io.File

@InvokeArg
class SaveArgs {
  var path: String = ""
  var name: String = ""
  var mime: String = "application/octet-stream"
}

@InvokeArg
class OpenArgs {
  var path: String = ""
  var maxBytes: Long = 0
}

/**
 * Files the user saves or opens (PLAN §9 backup, §10 CSV) through Android's own file screen,
 * so the app needs no storage permission and sees only the file that was picked.
 * `save` copies a private file to the chosen place; `open` copies the chosen file in.
 */
@TauriPlugin
class FilesPlugin(private val activity: Activity) : Plugin(activity) {

  @Command
  fun save(invoke: Invoke) {
    val a = invoke.parseArgs(SaveArgs::class.java)
    val i = Intent(Intent.ACTION_CREATE_DOCUMENT).apply {
      addCategory(Intent.CATEGORY_OPENABLE)
      type = a.mime
      putExtra(Intent.EXTRA_TITLE, a.name)
    }
    startActivityForResult(invoke, i, "saveDone")
  }

  @ActivityCallback
  private fun saveDone(invoke: Invoke, result: ActivityResult) {
    val uri = chosen(invoke, result) ?: return
    val from = File(invoke.parseArgs(SaveArgs::class.java).path)
    Thread {
      try {
        // "wt": an existing file is replaced whole, not overwritten from the start.
        activity.contentResolver.openOutputStream(uri, "wt")!!.use { out -> from.inputStream().use { it.copyTo(out) } }
        invoke.resolve(JSObject().put("name", nameOf(uri)))
      } catch (e: Exception) {
        invoke.reject("The file couldn't be saved there: ${e.message}")
      }
    }.start()
  }

  @Command
  fun open(invoke: Invoke) {
    val i = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
      addCategory(Intent.CATEGORY_OPENABLE)
      // Files from other apps often carry no useful type, so every file is offered.
      type = "*/*"
    }
    startActivityForResult(invoke, i, "openDone")
  }

  @ActivityCallback
  private fun openDone(invoke: Invoke, result: ActivityResult) {
    val uri = chosen(invoke, result) ?: return
    val a = invoke.parseArgs(OpenArgs::class.java)
    val to = File(a.path)
    Thread {
      try {
        activity.contentResolver.openInputStream(uri)!!.use { input ->
          to.outputStream().use { out ->
            val buf = ByteArray(64 * 1024)
            var total = 0L
            while (true) {
              val n = input.read(buf)
              if (n < 0) break
              total += n
              if (a.maxBytes in 1 until total) throw IllegalStateException("it's too large")
              out.write(buf, 0, n)
            }
          }
        }
        invoke.resolve(JSObject().put("name", nameOf(uri)))
      } catch (e: Exception) {
        to.delete()
        invoke.reject("That file couldn't be opened: ${e.message}")
      }
    }.start()
  }

  private fun chosen(invoke: Invoke, result: ActivityResult): Uri? {
    val uri = result.data?.data
    if (result.resultCode != Activity.RESULT_OK || uri == null) {
      invoke.resolve(JSObject().put("cancelled", true))
      return null
    }
    return uri
  }

  private fun nameOf(uri: Uri): String = try {
    activity.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)
      ?.use { if (it.moveToFirst()) it.getString(0) else null }
  } catch (_: Exception) { null } ?: "the file"
}
