package dev.budgettracker.app

import kotlin.math.log10
import kotlin.math.max
import kotlin.math.min
import kotlin.math.sqrt

/**
 * Voice activity and turn taking for live voice (PLAN §9A.5). Plain Kotlin, no Android types,
 * so it is unit-tested on the JVM (VoiceTurnsTest). Works on 20 ms frames of 16 kHz mono PCM.
 *
 * Voice activity: a frame is voiced when it is clearly louder than the room. The room level is
 * the quietest moment of the last few seconds, so a fan or traffic doesn't count as speech.
 */
class VoiceActivity {
  private val recent = FloatArray(WINDOW) { SILENCE_DB }
  private var n = 0
  var db = SILENCE_DB; private set
  var floor = -60f; private set

  /** Feeds one frame; `margin` is how far above the room level speech must be, in dB. */
  fun voiced(pcm: ShortArray, len: Int, margin: Float): Boolean {
    var sum = 0.0
    for (i in 0 until len) { val s = pcm[i] / 32768.0; sum += s * s }
    val rms = sqrt(sum / max(1, len))
    db = max(SILENCE_DB, (20 * log10(rms + 1e-9)).toFloat())
    recent[n % WINDOW] = db
    n++
    var lo = 0f
    for (i in 0 until min(n, WINDOW)) lo = min(lo, recent[i])
    floor = lo.coerceIn(-70f, -32f)
    return db > floor + margin && db > MIN_SPEECH_DB
  }

  private companion object {
    const val WINDOW = 150 // 3 s
    const val SILENCE_DB = -90f
    const val MIN_SPEECH_DB = -50f
  }
}

/**
 * Turns frames into "started talking" and "finished". While the assistant speaks, the bar for
 * a start is higher (louder and longer), because some of its own voice leaks past the echo
 * canceller. A sentence that trails off ("tapos…", "and", "uhm") gets a longer pause before it
 * counts as finished.
 */
class TurnDetector {
  enum class Event { NONE, START, END }

  private val vad = VoiceActivity()
  private val hits = BooleanArray(STRICT_WINDOW)
  private var frames = 0L
  private var lastVoiced = 0L
  private var startedAt = 0L

  var inSpeech = false; private set
  /** The assistant is talking: a stricter start (barge-in). */
  @Volatile var strict = false
  /** The words so far end mid-thought. */
  @Volatile var trailing = false
  val levelDb: Float get() = vad.db
  val floorDb: Float get() = vad.floor
  /** Silence since the last voiced frame, in ms. */
  val silenceMs: Long get() = (frames - lastVoiced) * FRAME_MS
  var voicedMs = 0L; private set

  fun frame(pcm: ShortArray, len: Int = pcm.size): Event {
    val v = vad.voiced(pcm, len, if (strict && !inSpeech) STRICT_MARGIN else MARGIN)
    hits[(frames % STRICT_WINDOW).toInt()] = v
    frames++
    if (v) { lastVoiced = frames; if (inSpeech) voicedMs += FRAME_MS }
    if (!inSpeech) {
      val window = if (strict) STRICT_WINDOW else START_WINDOW
      val need = if (strict) STRICT_HITS else START_HITS
      var c = 0
      for (i in 1..min(window.toLong(), frames)) if (hits[((frames - i) % STRICT_WINDOW).toInt()]) c++
      if (c >= need) {
        inSpeech = true
        startedAt = frames
        voicedMs = c * FRAME_MS
        return Event.START
      }
      return Event.NONE
    }
    val wait = if (trailing) TRAILING_PAUSE_MS else PAUSE_MS
    if (silenceMs >= wait || (frames - startedAt) * FRAME_MS >= MAX_TURN_MS) {
      inSpeech = false
      hits.fill(false)
      return Event.END
    }
    return Event.NONE
  }

  fun reset() {
    inSpeech = false
    trailing = false
    hits.fill(false)
  }

  companion object {
    const val FRAME_MS = 20L
    const val FRAME = 320
    const val PAUSE_MS = 700L
    const val TRAILING_PAUSE_MS = 1600L
    const val MAX_TURN_MS = 30_000L
    private const val MARGIN = 10f
    private const val STRICT_MARGIN = 18f
    private const val START_WINDOW = 6
    private const val START_HITS = 4
    private const val STRICT_WINDOW = 14
    private const val STRICT_HITS = 11

    private val OPEN = setOf(
      "and", "or", "but", "then", "so", "the", "a", "my", "for", "on", "in", "to", "of", "with", "about", "um", "uh", "uhm", "hmm",
      "at", "tapos", "saka", "tsaka", "pati", "kasi", "sa", "ng", "nang", "yung", "ang", "para", "kung", "mga", "tas", "ano", "ay", "ko", "plus",
    )

    /** Whether the words so far sound unfinished (English and Tagalog connectors and fillers). */
    fun trailsOff(text: String): Boolean {
      val t = text.trim().lowercase()
      if (t.isEmpty()) return false
      if (t.endsWith("?")) return false
      if (t.endsWith(",") || t.endsWith("…") || t.endsWith("...") || t.endsWith("-")) return true
      return t.trimEnd('.', '!').split(Regex("[^\\p{L}\\p{N}'-]+")).lastOrNull { it.isNotEmpty() } in OPEN - "ko"
    }
  }
}
