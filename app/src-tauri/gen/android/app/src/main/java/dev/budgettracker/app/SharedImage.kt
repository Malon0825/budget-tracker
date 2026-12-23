package dev.budgettracker.app

import android.content.Context
import android.net.Uri
import com.google.mlkit.vision.common.InputImage
import com.google.mlkit.vision.text.Text
import com.google.mlkit.vision.text.TextRecognition
import com.google.mlkit.vision.text.latin.TextRecognizerOptions

/**
 * A screenshot shared to the app (PLAN §9B.1): read on the phone by the bundled Text
 * Recognition v2 and handed on as text. The picture itself is not kept.
 */
object SharedImage {
  fun read(ctx: Context, uri: Uri, done: (String) -> Unit) {
    val image = try { InputImage.fromFilePath(ctx, uri) } catch (e: Exception) {
      failed(ctx, e, done)
      return
    }
    val recognizer = TextRecognition.getClient(TextRecognizerOptions.DEFAULT_OPTIONS)
    recognizer.process(image)
      .addOnSuccessListener { done(rows(it).ifBlank { "(no text)" }) }
      .addOnFailureListener { failed(ctx, it, done) }
      .addOnCompleteListener { recognizer.close() }
  }

  /** Logged by kind only; the person is told that nothing was found. */
  private fun failed(ctx: Context, e: Exception, done: (String) -> Unit) {
    Diag.log(ctx, "capture", "shared_image", "error", data = org.json.JSONObject().put("kind", e.javaClass.simpleName))
    done("(no text)")
  }

  /** Lines at the same height become one row, so "Amount" stays next to its number. */
  private fun rows(text: Text): String {
    val lines = text.textBlocks.flatMap { it.lines }.filter { it.boundingBox != null }.sortedBy { it.boundingBox!!.centerY() }
    val rows = mutableListOf<MutableList<Text.Line>>()
    for (l in lines) {
      val b = l.boundingBox!!
      val last = rows.lastOrNull()?.first()?.boundingBox
      if (last != null && Math.abs(last.centerY() - b.centerY()) < minOf(last.height(), b.height()) / 2) rows.last().add(l)
      else rows.add(mutableListOf(l))
    }
    return rows.joinToString("\n") { r -> r.sortedBy { it.boundingBox!!.left }.joinToString(" ") { it.text } }
  }
}
