package dev.budgettracker.app

import android.content.Context
import android.media.AudioAttributes
import android.os.Build
import android.os.SystemClock
import android.os.VibrationAttributes
import android.os.VibrationEffect
import android.os.VibrationEffect.Composition
import android.os.Vibrator
import android.os.VibratorManager
import android.provider.Settings
import android.webkit.JavascriptInterface

/**
 * One beat of a pattern: [gap] ms of silence, then a pulse. [primitive] at [scale] (0..1) is
 * the motor's own tuned pulse; [ms] at [amp] (1..255) is the plain one for motors without it.
 * A motor with no strength control plays [ms] alone, so stronger beats are also longer.
 */
class Beat(val primitive: Int, val scale: Float, val ms: Long, val amp: Int, val gap: Int = 0)

/**
 * The app's haptic words (PLAN §6B.3); the page's `Feel` type (lib/haptics.ts) lists the same
 * names. Strength follows how much the moment matters: a key is barely there, a save is a light beat
 * rising into a firm one, trouble is even and insistent. All but the celebration end within
 * a quarter of a second.
 */
object HapticPatterns {
  private const val CLICK = Composition.PRIMITIVE_CLICK
  private const val TICK = Composition.PRIMITIVE_TICK
  private const val FALL = Composition.PRIMITIVE_QUICK_FALL
  private const val THUD = Composition.PRIMITIVE_THUD

  val all: Map<String, List<Beat>> = mapOf(
    // A digit went in on the Quick add keypad.
    "key" to listOf(Beat(TICK, .3f, 8, 45)),
    // A switch: up is a little firmer than down.
    "on" to listOf(Beat(CLICK, .55f, 14, 120)),
    "off" to listOf(Beat(TICK, .55f, 10, 80)),
    // "Tap again to delete": held back, waiting for a second tap.
    "arm" to listOf(Beat(CLICK, .8f, 20, 170)),
    // Saved: light, then firm.
    "success" to listOf(Beat(TICK, .5f, 10, 80), Beat(CLICK, .85f, 20, 180, gap = 80)),
    // Deleted, undone or hidden: one beat that falls away.
    "remove" to listOf(Beat(FALL, .7f, 28, 120)),
    // Something you waited for is ready to look at: two light beats.
    "ready" to listOf(Beat(TICK, .6f, 10, 90), Beat(TICK, .6f, 10, 90, gap = 100)),
    // This spend takes today over: two slow, even beats.
    "warning" to listOf(Beat(CLICK, .7f, 28, 150), Beat(CLICK, .7f, 28, 150, gap = 130)),
    // It did not go through: three quick, firm beats.
    "error" to listOf(Beat(CLICK, .9f, 20, 200), Beat(CLICK, .9f, 20, 200, gap = 50), Beat(CLICK, .9f, 20, 200, gap = 50)),
    // The celebration's star lands, then its sparks fade.
    "celebrate" to listOf(
      Beat(THUD, 1f, 40, 230),
      Beat(TICK, .7f, 12, 110, gap = 110), Beat(TICK, .5f, 10, 80, gap = 90), Beat(TICK, .3f, 8, 50, gap = 90),
    ),
  )

  fun lasts(beats: List<Beat>): Long = beats.sumOf { it.gap + it.ms }

  /** Off/on timings and strengths for `createWaveform`. */
  fun wave(beats: List<Beat>): Pair<LongArray, IntArray> =
    beats.flatMap { listOf(it.gap.toLong(), it.ms) }.toLongArray() to beats.flatMap { listOf(0, it.amp) }.toIntArray()
}

/**
 * Plays [HapticPatterns] for the page (`window.AndroidHaptics`). Called straight from the
 * page rather than through a Tauri command, so the beat lands with the moment. Sent as touch
 * feedback: the phone's own touch-feedback switch and strength apply, and nothing plays
 * while the app is in the background.
 */
class Haptics(private val context: Context) {
  private val vibrator: Vibrator? =
    if (Build.VERSION.SDK_INT >= 31) context.getSystemService(VibratorManager::class.java)?.defaultVibrator
    else @Suppress("DEPRECATION") (context.getSystemService(Context.VIBRATOR_SERVICE) as? Vibrator)
  private val effects = HashMap<String, VibrationEffect>()
  private var quietUntil = 0L

  @JavascriptInterface
  @Synchronized
  fun play(feel: String) {
    val beats = HapticPatterns.all[feel] ?: return
    val v = vibrator?.takeIf { it.hasVibrator() } ?: return
    val now = SystemClock.uptimeMillis()
    // A new vibration cuts off the one playing: a key never cuts off a pattern that says something.
    if (feel == "key" && now < quietUntil) return
    if (feel != "key") quietUntil = now + HapticPatterns.lasts(beats)
    val effect = effects.getOrPut(feel) { effect(v, beats) }
    if (Build.VERSION.SDK_INT >= 33) {
      v.vibrate(effect, VibrationAttributes.createForUsage(VibrationAttributes.USAGE_TOUCH))
    } else {
      @Suppress("DEPRECATION")
      if (Settings.System.getInt(context.contentResolver, Settings.System.HAPTIC_FEEDBACK_ENABLED, 1) == 0) return
      @Suppress("DEPRECATION")
      v.vibrate(effect, AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_ASSISTANCE_SONIFICATION).build())
    }
  }

  private fun effect(v: Vibrator, beats: List<Beat>): VibrationEffect {
    if (Build.VERSION.SDK_INT >= 30 && v.areAllPrimitivesSupported(*beats.map { it.primitive }.toIntArray())) {
      val c = VibrationEffect.startComposition()
      beats.forEach { c.addPrimitive(it.primitive, it.scale, it.gap) }
      return c.compose()
    }
    val (timings, strengths) = HapticPatterns.wave(beats)
    return VibrationEffect.createWaveform(timings, strengths, -1)
  }
}
