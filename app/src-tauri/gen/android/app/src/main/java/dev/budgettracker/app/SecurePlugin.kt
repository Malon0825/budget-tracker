package dev.budgettracker.app

import android.app.Activity
import android.os.Build
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import androidx.biometric.BiometricManager
import androidx.biometric.BiometricManager.Authenticators.BIOMETRIC_STRONG
import androidx.biometric.BiometricManager.Authenticators.BIOMETRIC_WEAK
import androidx.biometric.BiometricManager.Authenticators.DEVICE_CREDENTIAL
import androidx.biometric.BiometricPrompt
import androidx.core.content.ContextCompat
import androidx.fragment.app.FragmentActivity
import app.tauri.annotation.Command
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.io.File
import java.security.KeyStore
import java.security.SecureRandom
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * Database key and app lock (PLAN §9, §12.4 M1).
 *
 * - `dbKey`: a random 256-bit SQLCipher key, created once, stored only wrapped (AES-GCM)
 *   by a non-exportable Android Keystore key. The wrapping key does not require user
 *   authentication, so background work (reminders, notification capture) can still open
 *   the database; the app lock below guards the UI.
 * - `authenticate`: BiometricPrompt with the device PIN/pattern/password as fallback.
 */
@TauriPlugin
class SecurePlugin(private val activity: Activity) : Plugin(activity) {

  @Command
  fun dbKey(invoke: Invoke) {
    try {
      val raw = loadOrCreateKey()
      val hex = raw.joinToString("") { "%02x".format(it) }
      raw.fill(0)
      invoke.resolve(JSObject().put("key", hex))
    } catch (e: Exception) {
      invoke.reject("Could not unwrap the database key", e)
    }
  }

  @Command
  fun lockStatus(invoke: Invoke) {
    val bm = BiometricManager.from(activity)
    val biometric = bm.canAuthenticate(BIOMETRIC_WEAK) == BiometricManager.BIOMETRIC_SUCCESS
    val credential = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
      bm.canAuthenticate(DEVICE_CREDENTIAL) == BiometricManager.BIOMETRIC_SUCCESS
    } else {
      val km = activity.getSystemService(android.app.KeyguardManager::class.java)
      km?.isDeviceSecure == true
    }
    invoke.resolve(JSObject().put("biometric", biometric).put("deviceCredential", credential))
  }

  @Command
  fun authenticate(invoke: Invoke) {
    val fa = activity as? FragmentActivity
    if (fa == null) {
      invoke.reject("Activity can't show a prompt")
      return
    }
    activity.runOnUiThread {
      val allowed = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
        BIOMETRIC_STRONG or BIOMETRIC_WEAK or DEVICE_CREDENTIAL
      } else {
        BIOMETRIC_WEAK or DEVICE_CREDENTIAL
      }
      val bm = BiometricManager.from(activity)
      if (bm.canAuthenticate(allowed) != BiometricManager.BIOMETRIC_SUCCESS) {
        // No screen lock at all: there is nothing to check against, so let the user in.
        invoke.resolve(JSObject().put("ok", true).put("method", "none"))
        return@runOnUiThread
      }
      val prompt = BiometricPrompt(fa, ContextCompat.getMainExecutor(activity),
        object : BiometricPrompt.AuthenticationCallback() {
          override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
            val method = if (result.authenticationType == BiometricPrompt.AUTHENTICATION_RESULT_TYPE_DEVICE_CREDENTIAL) "pin" else "biometric"
            invoke.resolve(JSObject().put("ok", true).put("method", method))
          }
          override fun onAuthenticationError(errorCode: Int, errString: CharSequence) {
            invoke.resolve(JSObject().put("ok", false).put("error", errString.toString()))
          }
        })
      val info = BiometricPrompt.PromptInfo.Builder()
        .setTitle("Unlock Budget")
        .setSubtitle("Use your fingerprint, face or screen lock")
        .setAllowedAuthenticators(allowed)
        .build()
      prompt.authenticate(info)
    }
  }

  private fun loadOrCreateKey(): ByteArray {
    val file = File(activity.filesDir, KEY_FILE)
    val wrapKey = wrappingKey()
    if (file.exists()) {
      val blob = file.readBytes()
      val iv = blob.copyOfRange(0, IV_LEN)
      val ct = blob.copyOfRange(IV_LEN, blob.size)
      val c = Cipher.getInstance(TRANSFORM)
      c.init(Cipher.DECRYPT_MODE, wrapKey, GCMParameterSpec(128, iv))
      return c.doFinal(ct)
    }
    val raw = ByteArray(32).also { SecureRandom().nextBytes(it) }
    val c = Cipher.getInstance(TRANSFORM)
    c.init(Cipher.ENCRYPT_MODE, wrapKey)
    val ct = c.doFinal(raw)
    val tmp = File(activity.filesDir, "$KEY_FILE.tmp")
    tmp.writeBytes(c.iv + ct)
    if (!tmp.renameTo(file)) throw IllegalStateException("Could not store the wrapped key")
    return raw
  }

  private fun wrappingKey(): SecretKey {
    val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
    (ks.getKey(ALIAS, null) as? SecretKey)?.let { return it }
    val gen = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
    gen.init(
      KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
        .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
        .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
        .setKeySize(256)
        .build()
    )
    return gen.generateKey()
  }

  private companion object {
    const val ALIAS = "budget_db_wrap_v1"
    const val KEY_FILE = "db.key.enc"
    const val TRANSFORM = "AES/GCM/NoPadding"
    const val IV_LEN = 12
  }
}
