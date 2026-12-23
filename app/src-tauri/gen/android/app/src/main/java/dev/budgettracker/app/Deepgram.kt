package dev.budgettracker.app

import java.net.URLEncoder
import java.util.concurrent.Executors
import java.util.concurrent.ScheduledFuture
import java.util.concurrent.TimeUnit
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okio.ByteString
import okio.ByteString.Companion.toByteString
import org.json.JSONObject

/**
 * Deepgram over WebSockets (PLAN §9A.5): Nova-3 streaming speech-to-text and Aura-2
 * text-to-speech. Only speech audio and the sentences to speak are sent, with
 * `mip_opt_out=true` (not used for their training). The key travels in the Authorization
 * header and appears in no log, event or exception text.
 *
 * `base` is Deepgram for the app; only unit tests point it at a local mock server.
 */
const val DEEPGRAM = "https://api.deepgram.com"
const val STT_MODEL = "nova-3"
const val TTS_MODEL = "aura-2-amalthea-en"
const val TTS_RATE = 24_000

/** Why a connection failed, without any header or URL detail. */
internal fun failureKind(t: Throwable?, r: Response?): String = when {
  r?.code == 401 || r?.code == 403 -> "key_rejected"
  r?.code == 402 -> "no_credit"
  r?.code == 429 -> "rate_limited"
  r != null && r.code >= 400 -> "http_${r.code}"
  t is java.net.UnknownHostException || t is java.net.ConnectException -> "offline"
  t is java.net.SocketTimeoutException -> "timeout"
  else -> "connection"
}

class DeepgramStt(
  private val client: OkHttpClient,
  private val key: String,
  private val keyterms: List<String>,
  private val on: Listener,
  private val base: String = DEEPGRAM,
  private val keepAliveMs: Long = 4_000,
) {
  interface Listener {
    fun sttOpen(ms: Long)
    /** Words heard so far in this turn (final pieces plus the current guess). */
    fun sttPartial(text: String)
    /** Everything heard in this turn, after [finishTurn]. May be empty (a cough). */
    fun sttFinal(text: String)
    fun sttDown(kind: String, code: Int)
  }

  private var ws: WebSocket? = null
  private val lock = Any()
  private val done = StringBuilder()
  @Volatile private var lastSend = 0L
  @Volatile private var closed = false
  @Volatile var open = false; private set
  private val timer = Executors.newSingleThreadScheduledExecutor { r -> Thread(r, "dg-keepalive").apply { isDaemon = true } }
  private var beat: ScheduledFuture<*>? = null

  fun url(): String {
    val terms = keyterms.take(50).joinToString("") { "&keyterm=" + URLEncoder.encode(it, "UTF-8") }
    return "$base/v1/listen?model=$STT_MODEL&language=tl&encoding=linear16&sample_rate=16000&channels=1" +
      "&interim_results=true&smart_format=true&numerals=true&endpointing=false&mip_opt_out=true$terms"
  }

  fun connect() {
    val t0 = System.currentTimeMillis()
    val req = Request.Builder().url(url()).header("Authorization", "Token $key").build()
    ws = client.newWebSocket(req, object : WebSocketListener() {
      override fun onOpen(webSocket: WebSocket, response: Response) {
        if (closed) { webSocket.close(1000, null); return }
        open = true
        lastSend = System.currentTimeMillis()
        beat = timer.scheduleWithFixedDelay({
          // Deepgram drops a silent socket after ~10 s; silence itself is never sent.
          if (open && System.currentTimeMillis() - lastSend >= keepAliveMs) webSocket.send("""{"type":"KeepAlive"}""")
        }, keepAliveMs / 2, keepAliveMs / 2, TimeUnit.MILLISECONDS)
        on.sttOpen(System.currentTimeMillis() - t0)
      }

      override fun onMessage(webSocket: WebSocket, text: String) = message(text)

      override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
        webSocket.close(1000, null)
        down("closed", code)
      }

      override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) = down(failureKind(t, response), response?.code ?: 0)
    })
  }

  private fun message(text: String) {
    val j = try { JSONObject(text) } catch (_: Exception) { return }
    if (j.optString("type") != "Results") return
    val words = j.optJSONObject("channel")?.optJSONArray("alternatives")?.optJSONObject(0)?.optString("transcript").orEmpty().trim()
    val isFinal = j.optBoolean("is_final")
    val flushed = j.optBoolean("from_finalize")
    val all: String
    synchronized(lock) {
      if (isFinal && words.isNotEmpty()) { if (done.isNotEmpty()) done.append(' '); done.append(words) }
      all = if (isFinal) done.toString() else listOf(done.toString(), words).filter { it.isNotEmpty() }.joinToString(" ")
      if (flushed) done.clear()
    }
    if (flushed) on.sttFinal(all) else if (all.isNotEmpty()) on.sttPartial(all)
  }

  private fun down(kind: String, code: Int) {
    val was = !closed
    open = false
    beat?.cancel(false)
    if (was) { closed = true; timer.shutdown(); on.sttDown(kind, code) }
  }

  /** 16-bit little-endian PCM at 16 kHz. */
  fun send(pcm: ByteArray, len: Int = pcm.size): Boolean {
    if (!open) return false
    lastSend = System.currentTimeMillis()
    return ws?.send(pcm.toByteString(0, len)) == true
  }

  /** The user stopped talking: asks for everything heard, answered with [Listener.sttFinal]. */
  fun finishTurn() { ws?.send("""{"type":"Finalize"}""") }

  /** What was heard so far, when the final answer doesn't come in time. */
  fun takeHeard(): String = synchronized(lock) { done.toString().also { done.clear() } }

  fun close() {
    if (closed) return
    closed = true
    open = false
    beat?.cancel(false)
    timer.shutdown()
    ws?.send("""{"type":"CloseStream"}""")
    ws?.close(1000, null)
  }
}

class DeepgramTts(
  private val client: OkHttpClient,
  private val key: String,
  private val on: Listener,
  private val base: String = DEEPGRAM,
) {
  interface Listener {
    fun ttsOpen(ms: Long)
    /** PCM for the speaker, 16-bit little-endian at [TTS_RATE]. */
    fun ttsAudio(pcm: ByteArray)
    /** Every sentence sent so far has been turned into audio. */
    fun ttsAllSent()
    fun ttsDown(kind: String, code: Int)
  }

  private var ws: WebSocket? = null
  private val lock = Any()
  private var waiting = 0
  /** Clears sent and not yet confirmed: audio arriving meanwhile belongs to the old reply. */
  private var clearing = 0
  @Volatile private var closed = false
  @Volatile var open = false; private set

  fun url() = "$base/v1/speak?model=$TTS_MODEL&encoding=linear16&sample_rate=$TTS_RATE&mip_opt_out=true"

  fun connect() {
    val t0 = System.currentTimeMillis()
    val req = Request.Builder().url(url()).header("Authorization", "Token $key").build()
    ws = client.newWebSocket(req, object : WebSocketListener() {
      override fun onOpen(webSocket: WebSocket, response: Response) {
        if (closed) { webSocket.close(1000, null); return }
        open = true
        on.ttsOpen(System.currentTimeMillis() - t0)
      }

      override fun onMessage(webSocket: WebSocket, bytes: ByteString) {
        if (synchronized(lock) { clearing == 0 }) on.ttsAudio(bytes.toByteArray())
      }

      override fun onMessage(webSocket: WebSocket, text: String) {
        val type = try { JSONObject(text).optString("type") } catch (_: Exception) { "" }
        var all = false
        synchronized(lock) {
          when (type) {
            "Flushed" -> if (clearing == 0 && waiting > 0) { waiting--; all = waiting == 0 }
            "Cleared" -> if (clearing > 0) clearing--
          }
        }
        if (all) on.ttsAllSent()
      }

      override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
        webSocket.close(1000, null)
        down("closed", code)
      }

      override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) = down(failureKind(t, response), response?.code ?: 0)
    })
  }

  private fun down(kind: String, code: Int) {
    val was = !closed
    open = false
    if (was) { closed = true; on.ttsDown(kind, code) }
  }

  fun speak(sentence: String): Boolean {
    if (!open) return false
    synchronized(lock) { waiting++ }
    return ws?.send(JSONObject().put("type", "Speak").put("text", sentence).toString()) == true && ws?.send("""{"type":"Flush"}""") == true
  }

  /** Barge-in: forget everything not yet spoken. */
  fun clear() {
    if (!open) return
    synchronized(lock) { waiting = 0; clearing++ }
    ws?.send("""{"type":"Clear"}""")
  }

  fun close() {
    if (closed) return
    closed = true
    open = false
    ws?.send("""{"type":"Close"}""")
    ws?.close(1000, null)
  }
}
