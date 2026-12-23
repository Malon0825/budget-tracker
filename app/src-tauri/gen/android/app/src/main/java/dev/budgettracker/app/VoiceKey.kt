package dev.budgettracker.app

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import java.io.File
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * The Deepgram key on the phone (PLAN §9A.5): encrypted with a non-exportable Android Keystore
 * key and read only when a conversation starts. It is never handed back to the page or to Rust.
 */
object VoiceKey {
  private const val ALIAS = "budget_voice_wrap_v1"
  private const val FILE = "deepgram.key.enc"
  /** Debug builds only: scripts/push-deepgram-key.sh leaves the key here; it is wrapped and the file deleted. */
  private const val IMPORT = "deepgram.import"

  fun save(ctx: Context, key: String) {
    val c = Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.ENCRYPT_MODE, wrap()) }
    val ct = c.doFinal(key.trim().toByteArray())
    val tmp = File(ctx.filesDir, "$FILE.tmp")
    tmp.writeBytes(c.iv + ct)
    check(tmp.renameTo(File(ctx.filesDir, FILE))) { "could not store the key" }
  }

  fun load(ctx: Context): String? {
    if (BuildConfig.DEBUG) File(ctx.filesDir, IMPORT).takeIf { it.exists() }?.let { f ->
      val k = f.readText().trim()
      f.delete()
      if (k.isNotEmpty()) save(ctx, k)
    }
    val f = File(ctx.filesDir, FILE)
    if (!f.exists()) return null
    return try {
      val b = f.readBytes()
      val c = Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.DECRYPT_MODE, wrap(), GCMParameterSpec(128, b, 0, 12)) }
      String(c.doFinal(b, 12, b.size - 12))
    } catch (_: Exception) {
      null
    }
  }

  fun clear(ctx: Context) { File(ctx.filesDir, FILE).delete() }

  private fun wrap(): SecretKey {
    val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
    (ks.getKey(ALIAS, null) as? SecretKey)?.let { return it }
    return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore").run {
      init(
        KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
          .setBlockModes(KeyProperties.BLOCK_MODE_GCM).setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE).setKeySize(256).build()
      )
      generateKey()
    }
  }
}
