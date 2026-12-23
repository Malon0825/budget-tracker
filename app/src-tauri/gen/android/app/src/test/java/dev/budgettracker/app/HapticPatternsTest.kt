package dev.budgettracker.app

import java.io.File
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class HapticPatternsTest {
  private val all = HapticPatterns.all

  @Test
  fun `the page and the phone know the same words`() {
    // Gradle runs unit tests from the module folder (gen/android/app).
    val ts = File("../../../../src/lib/haptics.ts").readText()
    val type = Regex("export type Feel =([^;]+);").find(ts)!!.groupValues[1]
    assertEquals(all.keys, Regex("'(\\w+)'").findAll(type).map { it.groupValues[1] }.toSet())
  }

  @Test
  fun `every beat is within what a motor takes, and patterns stay short`() {
    for ((name, beats) in all) {
      assertTrue(name, beats.all { it.scale > 0f && it.scale <= 1f && it.amp in 1..255 && it.ms in 5..40 && it.gap in 0..1000 })
      assertTrue(name, HapticPatterns.lasts(beats) <= if (name == "celebrate") 400 else 250)
    }
  }

  @Test
  fun `a key is the faintest thing the app does`() {
    val key = all.getValue("key").single()
    for ((name, beats) in all - "key") assertTrue(name, beats.maxOf { it.scale } > key.scale && beats.maxOf { it.amp } > key.amp)
  }

  @Test
  fun `the plain pattern alternates silence and pulse`() {
    val (timings, strengths) = HapticPatterns.wave(all.getValue("success"))
    assertArrayEquals(longArrayOf(0, 10, 80, 20), timings)
    assertArrayEquals(intArrayOf(0, 80, 0, 180), strengths)
  }
}
