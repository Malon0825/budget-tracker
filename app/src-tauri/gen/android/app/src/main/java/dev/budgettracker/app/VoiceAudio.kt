package dev.budgettracker.app

import android.annotation.SuppressLint
import android.content.Context
import android.media.AudioAttributes
import android.media.AudioDeviceInfo
import android.media.AudioFocusRequest
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioRecord
import android.media.AudioTrack
import android.media.MediaRecorder
import android.media.audiofx.AcousticEchoCanceler
import android.media.audiofx.NoiseSuppressor
import android.os.Build
import java.io.File
import java.util.concurrent.LinkedBlockingQueue

/** Where frames come from: the microphone, or recorded clips in debug builds. */
interface Mic {
  /** Fills one 20 ms frame, blocking until it is there; false when the source ended. */
  fun read(frame: ShortArray): Boolean
  fun close()
  val echoCancelled: Boolean
}

/** The phone's microphone with Android's echo canceller (it cancels what [Speaker] plays). */
@SuppressLint("MissingPermission") // VoicePlugin asks before starting.
class PhoneMic : Mic {
  private val rec: AudioRecord
  private val aec: AcousticEchoCanceler?
  private val ns: NoiseSuppressor?
  override val echoCancelled: Boolean

  init {
    val minBuf = AudioRecord.getMinBufferSize(16_000, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT)
    rec = AudioRecord(MediaRecorder.AudioSource.VOICE_COMMUNICATION, 16_000, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT, maxOf(minBuf, 6_400))
    check(rec.state == AudioRecord.STATE_INITIALIZED) { "the microphone is busy" }
    aec = if (AcousticEchoCanceler.isAvailable()) AcousticEchoCanceler.create(rec.audioSessionId)?.apply { enabled = true } else null
    ns = if (NoiseSuppressor.isAvailable()) NoiseSuppressor.create(rec.audioSessionId)?.apply { enabled = true } else null
    echoCancelled = aec?.enabled == true
    rec.startRecording()
  }

  override fun read(frame: ShortArray): Boolean {
    var got = 0
    while (got < frame.size) {
      val n = rec.read(frame, got, frame.size - got)
      if (n <= 0) return false
      got += n
    }
    return true
  }

  override fun close() {
    try { rec.stop() } catch (_: Exception) {}
    aec?.release()
    ns?.release()
    rec.release()
  }
}

/**
 * Debug builds: recorded speech instead of the microphone, for checks on the emulator. The
 * script in files/voice-test/script.txt has one step per line: `play x.wav`, `silence 500`,
 * `wait listening`, `wait speaking`, `end`.
 */
class ScriptMic(private val dir: File, private val state: () -> String) : Mic {
  private val steps = ArrayDeque(File(dir, "script.txt").readLines().map { it.trim() }.filter { it.isNotEmpty() })
  private var clip = ShortArray(0)
  private var at = 0
  private var silent = 0
  private var next = System.nanoTime()
  override val echoCancelled = true

  override fun read(frame: ShortArray): Boolean {
    next += 20_000_000
    val ms = (next - System.nanoTime()) / 1_000_000
    if (ms > 0) Thread.sleep(ms) else if (ms < -500) next = System.nanoTime()
    // A little noise, as any room has.
    for (i in frame.indices) frame[i] = ((i * 7919 + at) % 13 - 6).toShort()
    if (at < clip.size) {
      for (i in frame.indices) if (at + i < clip.size) frame[i] = clip[at + i]
      at += frame.size
      return true
    }
    if (silent > 0) { silent -= 20; return true }
    val s = steps.firstOrNull() ?: return true
    val (cmd, arg) = s.split(' ', limit = 2).let { it[0] to it.getOrElse(1) { "" } }
    when (cmd) {
      "play" -> {
        val b = File(dir, arg).readBytes()
        clip = ShortArray((b.size - 44) / 2) { i -> ((b[44 + 2 * i].toInt() and 0xff) or (b[45 + 2 * i].toInt() shl 8)).toShort() }
        at = 0
        steps.removeFirst()
      }
      "silence" -> { silent = arg.toIntOrNull() ?: 500; steps.removeFirst() }
      "wait" -> if (state() == arg) steps.removeFirst()
      else -> steps.clear()
    }
    return true
  }

  override fun close() {}
}

/** Plays streamed PCM, and can be cut off at once (barge-in). */
class Speaker(private val rate: Int, private val onFirst: () -> Unit, private val onDrained: () -> Unit) {
  private val track = AudioTrack.Builder()
    .setAudioAttributes(AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_VOICE_COMMUNICATION).setContentType(AudioAttributes.CONTENT_TYPE_SPEECH).build())
    .setAudioFormat(AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_PCM_16BIT).setSampleRate(rate).setChannelMask(AudioFormat.CHANNEL_OUT_MONO).build())
    .setBufferSizeInBytes(maxOf(AudioTrack.getMinBufferSize(rate, AudioFormat.CHANNEL_OUT_MONO, AudioFormat.ENCODING_PCM_16BIT), rate / 5))
    .setTransferMode(AudioTrack.MODE_STREAM)
    .build()
  private class Piece(val gen: Int, val pcm: ByteArray?)
  private val queue = LinkedBlockingQueue<Piece>()
  @Volatile private var gen = 0
  @Volatile private var running = true
  private var written = 0L
  private var first = true
  private val thread = Thread({ loop() }, "voice-speaker").apply { start() }

  fun play(pcm: ByteArray) { queue.add(Piece(gen, pcm)) }
  /** No more audio for this reply: [onDrained] fires when the last of it has been heard. */
  fun end() { queue.add(Piece(gen, null)) }

  fun cut() {
    gen++
    queue.clear()
    try { track.pause(); track.flush() } catch (_: Exception) {}
  }

  private fun loop() {
    var g = 0
    while (running) {
      val p = try { queue.take() } catch (_: InterruptedException) { break }
      if (p.gen != gen) continue
      if (g != p.gen || first) { g = p.gen; first = true; written = 0; try { track.pause(); track.flush() } catch (_: Exception) {} }
      if (p.pcm != null) {
        if (first) { first = false; track.play(); onFirst() }
        var off = 0
        while (off < p.pcm.size && p.gen == gen && running) {
          val n = track.write(p.pcm, off, minOf(p.pcm.size - off, 1_920))
          if (n <= 0) break
          off += n
          written += n / 2
        }
      } else {
        // stop() lets a short last buffer play out. The position may jump back to zero once
        // it has, so the wait is bounded by what was still to be heard, not by the position.
        val head = track.playbackHeadPosition.toLong() and 0xffffffffL
        val left = (written - head).coerceIn(0, rate.toLong())
        try { track.stop() } catch (_: Exception) {}
        val until = System.currentTimeMillis() + left * 1000 / rate + 80
        while (running && p.gen == gen && System.currentTimeMillis() < until) Thread.sleep(15)
        first = true
        if (p.gen == gen && running) onDrained()
      }
    }
  }

  fun release() {
    running = false
    gen++
    thread.interrupt()
    try { thread.join(500) } catch (_: InterruptedException) {}
    try { track.release() } catch (_: Exception) {}
  }
}

/** Call-style audio while a conversation is open (needed for echo cancelling), put back after. */
class AudioRoute(ctx: Context) {
  private val am = ctx.getSystemService(AudioManager::class.java)
  private val oldMode = am.mode
  private val focus = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT)
    .setAudioAttributes(AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_VOICE_COMMUNICATION).setContentType(AudioAttributes.CONTENT_TYPE_SPEECH).build())
    .build()

  init {
    am.requestAudioFocus(focus)
    am.mode = AudioManager.MODE_IN_COMMUNICATION
    val headset = am.getDevices(AudioManager.GET_DEVICES_OUTPUTS).any {
      it.type in intArrayOf(AudioDeviceInfo.TYPE_WIRED_HEADSET, AudioDeviceInfo.TYPE_WIRED_HEADPHONES, AudioDeviceInfo.TYPE_USB_HEADSET, AudioDeviceInfo.TYPE_BLUETOOTH_SCO, AudioDeviceInfo.TYPE_BLE_HEADSET)
    }
    if (!headset) {
      if (Build.VERSION.SDK_INT >= 31) am.availableCommunicationDevices.firstOrNull { it.type == AudioDeviceInfo.TYPE_BUILTIN_SPEAKER }?.let { am.setCommunicationDevice(it) }
      else @Suppress("DEPRECATION") { am.isSpeakerphoneOn = true }
    }
  }

  fun restore() {
    if (Build.VERSION.SDK_INT >= 31) am.clearCommunicationDevice() else @Suppress("DEPRECATION") { am.isSpeakerphoneOn = false }
    am.mode = oldMode
    am.abandonAudioFocusRequest(focus)
  }
}
