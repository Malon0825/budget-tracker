package dev.budgettracker.app

import java.io.File
import kotlin.math.PI
import kotlin.math.sin
import kotlin.random.Random
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class VoiceTurnsTest {
  private val rnd = Random(7)

  private fun noise(ms: Int, amp: Int) = ShortArray(16 * ms) { (rnd.nextInt(2 * amp + 1) - amp).toShort() }

  /** Speech-like: syllables of a buzzing tone with short dips between them. */
  private fun speech(ms: Int, amp: Int) = ShortArray(16 * ms) { i ->
    val env = 0.25 + 0.75 * sin(PI * ((i / 16) % 200) / 200.0)
    (amp * env * (sin(2 * PI * 160 * i / 16000) + 0.5 * sin(2 * PI * 640 * i / 16000)) / 1.5 + rnd.nextInt(41) - 20).toInt().toShort()
  }

  private fun run(d: TurnDetector, pcm: ShortArray): List<Pair<Int, TurnDetector.Event>> {
    val out = ArrayList<Pair<Int, TurnDetector.Event>>()
    var i = 0
    while (i + 320 <= pcm.size) {
      val e = d.frame(pcm.copyOfRange(i, i + 320))
      if (e != TurnDetector.Event.NONE) out.add(i / 16 to e)
      i += 320
    }
    return out
  }

  @Test fun one_turn_starts_fast_and_ends_after_the_pause() {
    val d = TurnDetector()
    val e = run(d, noise(1000, 30) + speech(1500, 6000) + noise(1500, 30))
    assertEquals(listOf(TurnDetector.Event.START, TurnDetector.Event.END), e.map { it.second })
    assertTrue("start ${e[0].first}", e[0].first in 1000..1200)
    assertTrue("end ${e[1].first}", e[1].first in 3100..3400)
  }

  @Test fun a_short_breath_does_not_end_the_turn() {
    val d = TurnDetector()
    val e = run(d, noise(500, 30) + speech(800, 6000) + noise(450, 30) + speech(800, 6000) + noise(1000, 30))
    assertEquals(2, e.size)
  }

  @Test fun trailing_off_waits_longer() {
    val d = TurnDetector()
    run(d, noise(500, 30) + speech(800, 6000))
    d.trailing = true
    assertEquals(emptyList<Any>(), run(d, noise(1200, 30)))
    assertEquals(1, run(d, noise(600, 30)).size)
  }

  @Test fun steady_noise_and_a_click_are_not_speech() {
    assertEquals(emptyList<Any>(), run(TurnDetector(), noise(4000, 900)))
    val click = noise(1000, 30) + noise(40, 20000) + noise(1000, 30)
    assertEquals(emptyList<Any>(), run(TurnDetector(), click))
  }

  @Test fun speech_over_a_fan_is_still_heard() {
    val fan = noise(5000, 400)
    val s = speech(1200, 7000)
    for (i in s.indices) fan[32000 + i] = (fan[32000 + i] + s[i]).coerceIn(-32768, 32767).toShort()
    assertEquals(listOf(TurnDetector.Event.START, TurnDetector.Event.END), run(TurnDetector(), fan).map { it.second })
  }

  @Test fun while_the_assistant_speaks_its_echo_does_not_interrupt_but_a_voice_does() {
    val d = TurnDetector()
    run(d, noise(1000, 30))
    d.strict = true
    // What leaks past the echo canceller: quiet speech.
    assertEquals(emptyList<Any>(), run(d, speech(2000, 160)))
    val e = run(d, speech(1000, 7000))
    assertEquals(TurnDetector.Event.START, e.first().second)
    assertTrue("barge-in after ${e.first().first} ms", e.first().first <= 420)
  }

  @Test fun recorded_clips_give_one_turn_each() {
    val dir = File("../../../../../fixtures/voice")
    val clips = dir.listFiles { f -> f.extension == "wav" }!!
    assertTrue(clips.size >= 4)
    for (f in clips) {
      val b = f.readBytes()
      val pcm = ShortArray((b.size - 44) / 2) { i -> ((b[44 + 2 * i].toInt() and 0xff) or (b[45 + 2 * i].toInt() shl 8)).toShort() }
      val e = run(TurnDetector(), noise(600, 20) + pcm + noise(1200, 20))
      assertEquals(f.name, listOf(TurnDetector.Event.START, TurnDetector.Event.END), e.map { it.second })
    }
  }

  @Test fun unfinished_sentences() {
    for (t in listOf("nag-gas ako 300, tapos", "how much on food and", "magkano sa", "300 sa gas,", "uhm")) assertTrue(t, TurnDetector.trailsOff(t))
    for (t in listOf("", "Magkano na nagastos ko sa gas this month?", "nag-gas ako 300", "Oo, sige.", "how much did I spend today")) assertFalse(t, TurnDetector.trailsOff(t))
  }
}
