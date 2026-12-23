package dev.budgettracker.app

import android.app.Activity
import android.content.Intent
import android.net.Uri
import androidx.activity.result.ActivityResult
import androidx.activity.result.IntentSenderRequest
import app.tauri.annotation.ActivityCallback
import app.tauri.annotation.Command
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSArray
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import com.google.android.gms.common.moduleinstall.ModuleInstall
import com.google.android.gms.common.moduleinstall.ModuleInstallRequest
import com.google.mlkit.vision.common.InputImage
import com.google.mlkit.vision.documentscanner.GmsDocumentScannerOptions
import com.google.mlkit.vision.documentscanner.GmsDocumentScanning
import com.google.mlkit.vision.documentscanner.GmsDocumentScanningResult
import com.google.mlkit.vision.text.TextRecognition
import com.google.mlkit.vision.text.latin.TextRecognizerOptions
import java.io.File

/**
 * Receipt scanning (PLAN §9A.3): ML Kit's Document Scanner (camera or gallery import, edge
 * detection, crop) and Text Recognition v2 (bundled model, on-device, no network) read the
 * receipt into line boxes. The page image is copied into the app's cache so the vision
 * models can read it too; it never leaves the phone.
 *
 * `scan` opens the Document Scanner; `pick` opens the system photo picker instead (for
 * phones without Google Play services). Both resolve to
 * { boxes: [{text, x, y, w, h, conf}], image: "<cache path>", ms: <OCR ms> }, or
 * { cancelled: true }.
 */
@TauriPlugin
class ScannerPlugin(private val activity: Activity) : Plugin(activity) {
  private val recognizer by lazy { TextRecognition.getClient(TextRecognizerOptions.DEFAULT_OPTIONS) }

  @Command
  fun scan(invoke: Invoke) {
    val options = GmsDocumentScannerOptions.Builder()
      .setGalleryImportAllowed(true)
      .setPageLimit(1)
      .setResultFormats(GmsDocumentScannerOptions.RESULT_FORMAT_JPEG)
      .setScannerMode(GmsDocumentScannerOptions.SCANNER_MODE_BASE)
      .build()
    val scanner = GmsDocumentScanning.getClient(options)
    scanner.getStartScanIntent(activity)
      .addOnSuccessListener { sender ->
        startIntentSenderForResult(invoke, IntentSenderRequest.Builder(sender).build(), "scanDone")
      }
      .addOnFailureListener { e ->
        // Play services missing or too old: the page offers the photo picker instead.
        invoke.reject("scanner unavailable: ${e.message}", "unavailable")
      }
  }

  @ActivityCallback
  private fun scanDone(invoke: Invoke, result: ActivityResult) {
    if (result.resultCode != Activity.RESULT_OK) {
      invoke.resolve(JSObject().put("cancelled", true))
      return
    }
    val r = GmsDocumentScanningResult.fromActivityResultIntent(result.data)
    val uri = r?.pages?.firstOrNull()?.imageUri
    if (uri == null) {
      invoke.reject("no page scanned", "empty")
      return
    }
    recognise(invoke, uri)
  }

  @Command
  fun pick(invoke: Invoke) {
    val i = Intent(Intent.ACTION_GET_CONTENT).apply {
      type = "image/*"
      addCategory(Intent.CATEGORY_OPENABLE)
    }
    startActivityForResult(invoke, Intent.createChooser(i, "Receipt photo"), "pickDone")
  }

  @ActivityCallback
  private fun pickDone(invoke: Invoke, result: ActivityResult) {
    val uri = result.data?.data
    if (result.resultCode != Activity.RESULT_OK || uri == null) {
      invoke.resolve(JSObject().put("cancelled", true))
      return
    }
    recognise(invoke, uri)
  }

  /** Text Recognition v2 on the page: one box per line, with the line's mean confidence. */
  private fun recognise(invoke: Invoke, uri: Uri) {
    val dst = File(activity.cacheDir, "receipt-scan.jpg")
    try {
      activity.contentResolver.openInputStream(uri).use { input ->
        dst.outputStream().use { out -> input!!.copyTo(out) }
      }
    } catch (e: Exception) {
      invoke.reject("couldn't read the image: ${e.message}", "io")
      return
    }
    val image = try { InputImage.fromFilePath(activity, Uri.fromFile(dst)) } catch (e: Exception) {
      invoke.reject("couldn't open the image: ${e.message}", "io")
      return
    }
    val t0 = System.currentTimeMillis()
    recognizer.process(image)
      .addOnSuccessListener { text ->
        val boxes = JSArray()
        // The photo's lean: the median angle of the longer lines (Rust levels the rows with it).
        val angles = text.textBlocks.flatMap { it.lines }.filter { it.text.length >= 5 }.map { it.angle }.sorted()
        val angle = if (angles.isEmpty()) 0f else angles[angles.size / 2]
        for (block in text.textBlocks) {
          for (line in block.lines) {
            val b = line.boundingBox ?: continue
            val conf = line.elements.map { it.confidence }.let { if (it.isEmpty()) 0f else it.average().toFloat() }
            boxes.put(JSObject().put("text", line.text).put("x", b.left).put("y", b.top).put("w", b.width()).put("h", b.height()).put("conf", conf.toDouble()))
          }
        }
        invoke.resolve(JSObject().put("boxes", boxes).put("image", dst.absolutePath).put("ms", System.currentTimeMillis() - t0).put("angle", angle.toDouble())
          .put("width", image.width).put("height", image.height))
      }
      .addOnFailureListener { e -> invoke.reject("text recognition failed: ${e.message}", "ocr") }
  }

  /** Asks Play services to fetch the scanner module ahead of the first scan (optional). */
  @Command
  fun prepare(invoke: Invoke) {
    val scanner = GmsDocumentScanning.getClient(GmsDocumentScannerOptions.Builder().build())
    ModuleInstall.getClient(activity).installModules(ModuleInstallRequest.newBuilder().addApi(scanner).build())
      .addOnSuccessListener { invoke.resolve(JSObject().put("ready", true)) }
      .addOnFailureListener { e -> invoke.resolve(JSObject().put("ready", false).put("error", e.message)) }
  }
}
