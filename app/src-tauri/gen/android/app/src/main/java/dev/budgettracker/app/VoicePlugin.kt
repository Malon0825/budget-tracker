package dev.budgettracker.app

import android.Manifest
import android.app.Activity
import android.content.Intent
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.HandlerThread
import android.os.Looper
import android.speech.RecognitionListener
import android.speech.RecognizerIntent
import android.speech.SpeechRecognizer
import android.speech.tts.TextToSpeech
import android.speech.tts.UtteranceProgressListener
import android.view.WindowManager
import app.tauri.PermissionState
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.Permission
import app.tauri.annotation.PermissionCallback
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Channel
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.io.File
import java.util.Locale
import java.util.concurrent.TimeUnit
import okhttp3.OkHttpClient

@InvokeArg
class VoiceStartArgs {
  lateinit var channel: Channel
  var keyterms: Array<String> = arrayOf()
  /** False when the monthly cap is reached or the user turned Deepgram off. */
  var online: Boolean = true
}

@InvokeArg
class SpeakArgs {
  /** The heard turn this answers; anything older is dropped. */
  var turn: Int = 0
  var text: String = ""
  var last: Boolean = false
}

@InvokeArg
class MuteArgs { var muted: Boolean = false }

@InvokeArg
class KeyArgs { var key: String = "" }

/**
 * Live voice (PLAN §9A.5). Owns the microphone, turn taking, the Deepgram sockets, playback and
 * the offline engines. Raw audio stays here; Rust gets events over a channel (state, level,
 * partial, heard, interrupted, engine, timing, usage, ended) and answers with `speak`.
 *
 * Online: Deepgram for both directions, opened once per conversation; audio is sent only while
 * someone talks. Offline (no internet, no key, over the cap, or Deepgram fails mid-talk):
 * Android's on-device recogniser and an on-device system voice. Neither fallback may use the
 * network, so a phone without them says so instead of quietly sending speech elsewhere.
 */
@TauriPlugin(permissions = [Permission(strings = [Manifest.permission.RECORD_AUDIO], alias = "microphone")])
class VoicePlugin(private val activity: Activity) : Plugin(activity) {
  private var talk: Conversation? = null
  private val http by lazy { OkHttpClient.Builder().connectTimeout(4, TimeUnit.SECONDS).readTimeout(0, TimeUnit.SECONDS).build() }

  @Command
  fun start(invoke: Invoke) {
    if (getPermissionState("microphone") == PermissionState.GRANTED) begin(invoke)
    else requestPermissionForAlias("microphone", invoke, "micAnswered")
  }

  @PermissionCallback
  private fun micAnswered(invoke: Invoke) {
    if (getPermissionState("microphone") == PermissionState.GRANTED) begin(invoke)
    else invoke.reject("The microphone isn't allowed. You can turn it on in the phone's app settings.", "denied")
  }

  private fun begin(invoke: Invoke) {
    try {
      val a = invoke.parseArgs(VoiceStartArgs::class.java)
      talk?.stop("restarted")
      val c = Conversation(a.channel, a.keyterms.toList(), a.online)
      talk = c
      activity.runOnUiThread { activity.window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON) }
      c.start()
      invoke.resolve(JSObject().put("ok", true))
    } catch (e: Exception) {
      talk?.stop("error")
      invoke.reject("Couldn't start listening: ${e.message}", e)
    }
  }

  @Command
  fun stop(invoke: Invoke) { talk?.stop("ended"); invoke.resolve() }

  @Command
  fun speak(invoke: Invoke) {
    val a = invoke.parseArgs(SpeakArgs::class.java)
    talk?.speak(a.turn, a.text, a.last)
    invoke.resolve()
  }

  @Command
  fun mute(invoke: Invoke) { talk?.mute(invoke.parseArgs(MuteArgs::class.java).muted); invoke.resolve() }

  @Command
  fun setKey(invoke: Invoke) {
    val k = invoke.parseArgs(KeyArgs::class.java).key.trim()
    if (k.length < 20 || k.any { it.isWhitespace() }) { invoke.reject("That doesn't look like a Deepgram key."); return }
    try { VoiceKey.save(activity, k); invoke.resolve() } catch (e: Exception) { invoke.reject("Couldn't store the key", e) }
  }

  @Command
  fun clearKey(invoke: Invoke) { VoiceKey.clear(activity); invoke.resolve() }

  @Command
  fun status(invoke: Invoke) {
    invoke.resolve(JSObject().put("hasKey", VoiceKey.load(activity) != null).put("offlineSpeech", offlineSpeech()))
  }

  // The microphone is never on outside the open screen.
  override fun onPause() { talk?.stop("background") }
  override fun onDestroy() { talk?.stop("closed") }

  private fun offlineSpeech() = Build.VERSION.SDK_INT >= 31 && SpeechRecognizer.isOnDeviceRecognitionAvailable(activity)

  private fun hasInternet(): Boolean {
    val cm = activity.getSystemService(ConnectivityManager::class.java) ?: return false
    val caps = cm.getNetworkCapabilities(cm.activeNetwork ?: return false) ?: return false
    return caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
  }

  private enum class State(val key: String) { CONNECTING("connecting"), LISTENING("listening"), HEARING("hearing"), THINKING("thinking"), SPEAKING("speaking") }

  private inner class Conversation(private val channel: Channel, private val keyterms: List<String>, private val online: Boolean) {
    // Every change of state happens on this one thread; the audio and socket threads post to it.
    private val thread = HandlerThread("voice").apply { start() }
    private val h = Handler(thread.looper)
    private val main = Handler(Looper.getMainLooper())
    @Volatile private var state = State.CONNECTING
    @Volatile private var live = true
    @Volatile private var muted = false
    private var route: AudioRoute? = null
    private var mic: Mic? = null
    private var stt: DeepgramStt? = null
    private var tts: DeepgramTts? = null
    private var speaker: Speaker? = null
    private var recogniser: SpeechRecognizer? = null
    private var sysTts: TextToSpeech? = null
    private var sysTtsReady = false
    private val sysQueue = ArrayList<String>()
    private var sysPending = 0
    private val turns = TurnDetector()
    private var turn = 0
    private var replying = -1
    private var gotLast = false
    private var ttsIdle = true
    private var sentMs = 0L
    private var ttsChars = 0L
    // One turn's clock: last speech heard → turn judged over → words → first sentence → first sound.
    private var tSpeechEnd = 0L
    private var tTurnEnd = 0L
    private var tHeard = 0L
    private var tSentence = 0L
    private val lateFinal = Runnable { stt?.let { heard(it.takeHeard(), "late") } }

    private fun send(type: String, vararg kv: Pair<String, Any?>) {
      if (live || type == "ended") channel.sendObject(hashMapOf<String, Any?>("type" to type, *kv))
    }

    private fun go(s: State) {
      if (state == s) return
      state = s
      turns.strict = s == State.SPEAKING
      send("state", "state" to if (muted && s == State.LISTENING) "muted" else s.key)
    }

    fun start() {
      val key = if (online) VoiceKey.load(activity) else null
      route = AudioRoute(activity)
      h.post {
        send("state", "state" to state.key)
        val why = when { !online -> "cap"; key == null -> "no_key"; !hasInternet() -> "offline"; else -> null }
        if (why == null && key != null) goOnline(key) else goOffline(why ?: "offline")
      }
    }

    // ── Deepgram ─────────────────────────────────────────────

    private fun goOnline(key: String) {
      val s = DeepgramStt(http, key, keyterms, object : DeepgramStt.Listener {
        override fun sttOpen(ms: Long) { h.post { send("engine", "ears" to "deepgram", "model" to STT_MODEL, "connect_ms" to ms); if (state == State.CONNECTING) go(State.LISTENING) } }
        override fun sttPartial(text: String) { turns.trailing = TurnDetector.trailsOff(text); h.post { if (state == State.HEARING) send("partial", "text" to text) } }
        override fun sttFinal(text: String) { h.post { heard(text, "final") } }
        override fun sttDown(kind: String, code: Int) { h.post { if (live) { stt = null; send("engine_down", "part" to "ears", "reason" to kind, "code" to code); goOffline(kind) } } }
      })
      stt = s
      s.connect()
      openVoice(key)
      startMic()
    }

    private fun openVoice(key: String) {
      val sp = Speaker(TTS_RATE, onFirst = { h.post { firstSound("deepgram") } }, onDrained = { h.post { spoken() } })
      speaker = sp
      val t = DeepgramTts(http, key, object : DeepgramTts.Listener {
        override fun ttsOpen(ms: Long) { h.post { send("engine", "mouth" to "deepgram", "model" to TTS_MODEL, "connect_ms" to ms) } }
        override fun ttsAudio(pcm: ByteArray) { if (live) sp.play(pcm) }
        override fun ttsAllSent() { h.post { ttsIdle = true; maybeEnd() } }
        override fun ttsDown(kind: String, code: Int) {
          h.post {
            if (!live) return@post
            tts = null
            send("engine_down", "part" to "mouth", "reason" to kind, "code" to code)
            openSystemVoice()
            // Whatever was being said is on screen; don't leave the talk stuck on it.
            if (state == State.SPEAKING && !ttsIdle) { ttsIdle = true; maybeEnd() }
          }
        }
      })
      tts = t
      t.connect()
    }

    private fun startMic() {
      val script = File(activity.filesDir, "voice-test/script.txt")
      val m = try {
        if (BuildConfig.DEBUG && script.exists()) ScriptMic(script.parentFile!!) { state.key } else PhoneMic()
      } catch (e: Exception) {
        send("error", "message" to "The microphone is busy. Close other apps using it and try again.")
        stop("mic")
        return
      }
      mic = m
      send("mic", "echo_cancelled" to m.echoCancelled)
      Thread({ listen(m) }, "voice-mic").start()
    }

    /** The audio thread: finds speech and streams only that. */
    private fun listen(m: Mic) {
      val frame = ShortArray(TurnDetector.FRAME)
      val bytes = ByteArray(TurnDetector.FRAME * 2)
      // The start of a word comes before we know it is one: keep the last 300 ms.
      val before = ArrayDeque<ByteArray>()
      var sinceLevel = 0
      while (live && mic === m) {
        val ok = try { m.read(frame) } catch (_: Exception) { false }
        if (!ok) break
        if (muted) { if (turns.inSpeech) { turns.reset(); h.post { cancelHearing() } }; before.clear(); continue }
        for (i in frame.indices) { bytes[2 * i] = frame[i].toByte(); bytes[2 * i + 1] = (frame[i].toInt() shr 8).toByte() }
        val was = turns.inSpeech
        val ev = turns.frame(frame)
        if (was || ev == TurnDetector.Event.START) {
          if (ev == TurnDetector.Event.START) {
            h.post { startedTalking() }
            for (b in before) if (stt?.send(b) == true) sentMs += TurnDetector.FRAME_MS
            before.clear()
          }
          if (stt?.send(bytes) == true) sentMs += TurnDetector.FRAME_MS
        } else {
          before.addLast(bytes.copyOf())
          if (before.size > 15) before.removeFirst()
        }
        if (ev == TurnDetector.Event.END) {
          val now = System.currentTimeMillis()
          val end = now - turns.silenceMs
          val noise = turns.voicedMs < 120
          stt?.finishTurn()
          turns.trailing = false
          h.post { stoppedTalking(end, now, noise) }
        }
        if (++sinceLevel >= 5) {
          sinceLevel = 0
          if (state == State.HEARING || state == State.LISTENING) send("level", "level" to ((turns.levelDb - turns.floorDb) / 40f).coerceIn(0f, 1f))
        }
      }
      m.close()
    }

    private fun startedTalking() {
      if (!live) return
      h.removeCallbacks(lateFinal)
      if (state == State.SPEAKING || state == State.THINKING) interrupt()
      go(State.HEARING)
    }

    private fun interrupt() {
      send("interrupted", "turn" to turn, "while" to state.key)
      replying = -1
      ttsIdle = true
      tts?.clear()
      speaker?.cut()
      sysQueue.clear()
      sysPending = 0
      sysTts?.stop()
    }

    private fun cancelHearing() { h.removeCallbacks(lateFinal); stt?.takeHeard(); if (state == State.HEARING) go(State.LISTENING) }

    private fun stoppedTalking(end: Long, now: Long, noise: Boolean) {
      if (!live || state != State.HEARING) return
      tSpeechEnd = end
      tTurnEnd = now
      go(State.THINKING)
      h.removeCallbacks(lateFinal)
      h.postDelayed(lateFinal, if (noise) 500 else 1_800)
    }

    private fun heard(text: String, how: String) {
      // A final that comes after the user started again belongs to the next turn's words.
      if (!live || state != State.THINKING || replying == turn) return
      h.removeCallbacks(lateFinal)
      val t = text.trim()
      if (t.isEmpty()) { go(State.LISTENING); return }
      tHeard = System.currentTimeMillis()
      tSentence = 0
      turn++
      replying = turn
      gotLast = false
      ttsIdle = true
      send("usage", "stt_ms" to sentMs, "tts_chars" to 0)
      sentMs = 0
      send("heard", "turn" to turn, "text" to t, "how" to how)
    }

    // ── Speaking ─────────────────────────────────────────────

    fun speak(forTurn: Int, text: String, last: Boolean) {
      h.post {
        if (!live || forTurn != turn || replying != turn) return@post
        if (text.isNotBlank()) {
          if (tSentence == 0L) tSentence = System.currentTimeMillis()
          val d = tts
          if (d != null && d.speak(text)) {
            ttsIdle = false
            ttsChars += text.length
          } else {
            if (sysTts == null) openSystemVoice()
            sysSay(text)
          }
          go(State.SPEAKING)
        }
        if (last) { gotLast = true; maybeEnd() }
      }
    }

    private fun maybeEnd() {
      if (!gotLast || replying != turn) return
      if (sysPending > 0 || sysQueue.isNotEmpty()) return
      if (ttsIdle) { if (state == State.SPEAKING && speaker != null && ttsChars > 0) speaker?.end() else spoken() }
    }

    private fun firstSound(engine: String) {
      if (!live) return
      val now = System.currentTimeMillis()
      send("timing", "engine" to engine, "turn" to turn, "pause_ms" to tTurnEnd - tSpeechEnd, "transcript_ms" to tHeard - tTurnEnd,
        "reply_ms" to tSentence - tHeard, "voice_ms" to now - tSentence, "total_ms" to now - tSpeechEnd)
    }

    /** The reply has been heard in full. */
    private fun spoken() {
      if (!live || replying != turn) return
      replying = -1
      if (ttsChars > 0) send("usage", "stt_ms" to 0, "tts_chars" to ttsChars)
      ttsChars = 0
      go(State.LISTENING)
      if (recogniser != null) listenOffline()
    }

    // ── On-device fallback ───────────────────────────────────

    private fun goOffline(reason: String) {
      if (!live) return
      mic = null // the audio thread sees it and closes the microphone
      stt?.close()
      stt = null
      if (tts == null) openSystemVoice()
      if (!offlineSpeech()) {
        send("error", "message" to when (reason) {
          "no_key" -> "Add your Deepgram key in Settings to talk. This phone has no offline speech recognition."
          "cap" -> "This month's voice limit is reached and this phone has no offline speech recognition. Typing still works."
          "key_rejected" -> "Deepgram didn't accept the key. Check it in Settings."
          "no_credit" -> "Your Deepgram credit has run out. Typing still works."
          else -> "Can't reach Deepgram, and this phone has no offline speech recognition. Typing still works."
        }, "reason" to reason)
        stop("no_speech")
        return
      }
      send("engine", "ears" to "android", "reason" to reason)
      main.postDelayed({
        if (!live) return@postDelayed
        recogniser = SpeechRecognizer.createOnDeviceSpeechRecognizer(activity)
        listenOffline()
      }, 150)
    }

    private var lang = "fil-PH"
    private var fails = 0

    private fun listenOffline() { main.post {
      val r = recogniser
      if (!live || r == null || muted) return@post
      r.setRecognitionListener(object : RecognitionListener {
        override fun onReadyForSpeech(p: Bundle?) { h.post { go(State.LISTENING) } }
        override fun onBeginningOfSpeech() { h.post { go(State.HEARING) } }
        override fun onRmsChanged(db: Float) { send("level", "level" to ((db + 2) / 12f).coerceIn(0f, 1f)) }
        override fun onBufferReceived(b: ByteArray?) {}
        override fun onEndOfSpeech() { val n = System.currentTimeMillis(); h.post { if (state == State.HEARING) { tSpeechEnd = n; tTurnEnd = n; go(State.THINKING) } } }
        override fun onPartialResults(b: Bundle?) { first(b)?.let { t -> h.post { send("partial", "text" to t) } } }
        override fun onEvent(t: Int, p: Bundle?) {}
        override fun onResults(b: Bundle?) {
          fails = 0
          val t = first(b).orEmpty()
          h.post { if (t.isBlank()) { go(State.LISTENING); listenOffline() } else { if (state != State.THINKING) { tSpeechEnd = System.currentTimeMillis(); tTurnEnd = tSpeechEnd; go(State.THINKING) }; heard(t, "offline") } }
        }
        override fun onError(code: Int) {
          // 12 and 13: this language isn't supported or its pack isn't on the phone.
          if ((code == 12 || code == 13) && lang != "en-US") { lang = "en-US"; listenOffline(); return }
          if (code == 12 || code == 13) {
            h.post {
              send("error", "message" to "To talk without internet, this phone needs its offline speech pack: in the phone's settings, search for \u201coffline speech\u201d and download English. Typing still works.", "reason" to "recogniser_$code")
              stop("no_speech")
            }
            return
          }
          val quiet = code == SpeechRecognizer.ERROR_NO_MATCH || code == SpeechRecognizer.ERROR_SPEECH_TIMEOUT
          if (!quiet && ++fails > 3) {
            h.post { send("error", "message" to "The phone's offline speech recognition isn't working. Typing still works.", "reason" to "recogniser_$code"); stop("no_speech") }
          } else main.postDelayed({ h.post { if (live && state != State.SPEAKING && replying != turn) { go(State.LISTENING); listenOffline() } } }, 250)
        }
        private fun first(b: Bundle?) = b?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)?.firstOrNull()
      })
      r.startListening(Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH)
        .putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
        .putExtra(RecognizerIntent.EXTRA_LANGUAGE, lang)
        .putExtra(RecognizerIntent.EXTRA_PREFER_OFFLINE, true)
        .putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, true))
    } }

    private fun openSystemVoice() {
      if (sysTts != null) return
      sysTts = TextToSpeech(activity) { status ->
        h.post {
          val t = sysTts ?: return@post
          // Only a voice that is on the phone: network voices would send the reply to Google.
          val v = if (status == TextToSpeech.SUCCESS) try {
            t.voices?.filter { !it.isNetworkConnectionRequired && it.locale.language == "en" && "notInstalled" !in it.features.orEmpty() }
              ?.sortedWith(compareBy({ it.locale.country != "PH" }, { it.locale != Locale.US }, { -it.quality }))?.firstOrNull()
          } catch (_: Exception) { null } else null
          if (v == null) {
            send("engine_down", "part" to "mouth", "reason" to "no_offline_voice", "code" to status)
            sysTtsReady = false
            sysQueue.clear()
            sysPending = 0
            noVoice = true
            maybeEnd()
            return@post
          }
          t.voice = v
          t.setOnUtteranceProgressListener(object : UtteranceProgressListener() {
            override fun onStart(id: String?) { h.post { if (id?.endsWith(":0") == true) firstSound("android") } }
            override fun onDone(id: String?) = over(id)
            @Deprecated("Deprecated in Java") override fun onError(id: String?) = over(id)
            private fun over(id: String?) { h.post { if (id?.startsWith("$turn:") == true && sysPending > 0) { sysPending--; maybeEnd() } } }
          })
          sysTtsReady = true
          send("engine", "mouth" to "android")
          val q = sysQueue.toList()
          sysQueue.clear()
          q.forEach { sysSay(it) }
        }
      }
    }

    private var noVoice = false
    private var sysN = 0
    private var sysTurn = -1

    private fun sysSay(text: String) {
      if (noVoice) return // the reply is on screen
      if (!sysTtsReady) { sysQueue.add(text); return }
      if (sysTurn != turn) { sysTurn = turn; sysN = 0 }
      sysPending++
      sysTts?.speak(text, TextToSpeech.QUEUE_ADD, null, "$turn:${sysN++}")
    }

    // ── Controls ─────────────────────────────────────────────

    fun mute(on: Boolean) {
      muted = on
      h.post { send("state", "state" to if (on && state == State.LISTENING) "muted" else state.key) }
      if (recogniser != null) main.post { if (on) recogniser?.cancel() else listenOffline() }
    }

    fun stop(why: String) {
      if (!live) return
      if (sentMs > 0 || ttsChars > 0) send("usage", "stt_ms" to sentMs, "tts_chars" to ttsChars)
      live = false
      if (talk === this) talk = null
      mic = null
      stt?.close()
      tts?.close()
      h.post {
        speaker?.release()
        route?.restore()
        thread.quitSafely()
      }
      main.post {
        recogniser?.destroy()
        sysTts?.shutdown()
        activity.window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
      }
      send("ended", "why" to why)
    }
  }
}
