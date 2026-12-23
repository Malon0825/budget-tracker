package dev.budgettracker.app

import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import okhttp3.OkHttpClient
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okio.ByteString
import okio.ByteString.Companion.toByteString
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

/** The Deepgram clients against a local mock WebSocket (the app itself only talks to Deepgram). */
class DeepgramTest {
  private val server = MockWebServer()
  private val http = OkHttpClient()
  private val got = LinkedBlockingQueue<String>()
  private var peer: WebSocket? = null

  @Before fun up() = server.start()
  @After fun down() { http.dispatcher.cancelAll(); try { server.shutdown() } catch (_: Exception) {} }

  private fun next(q: LinkedBlockingQueue<String>): String? = q.poll(3, TimeUnit.SECONDS)

  private fun serve(onText: (WebSocket, String) -> Unit = { _, _ -> }) = server.enqueue(MockResponse().withWebSocketUpgrade(object : WebSocketListener() {
    override fun onOpen(webSocket: WebSocket, response: Response) { peer = webSocket }
    override fun onMessage(webSocket: WebSocket, text: String) { got.add(text); onText(webSocket, text) }
    override fun onMessage(webSocket: WebSocket, bytes: ByteString) { got.add("audio:${bytes.size}") }
    override fun onClosing(webSocket: WebSocket, code: Int, reason: String) { webSocket.close(code, null) }
  }))

  private fun results(t: String, final: Boolean, fin: Boolean = false) =
    """{"type":"Results","is_final":$final,"from_finalize":$fin,"channel":{"alternatives":[{"transcript":"$t"}]}}"""

  private class Ears(val q: LinkedBlockingQueue<String>) : DeepgramStt.Listener {
    override fun sttOpen(ms: Long) { q.add("open") }
    override fun sttPartial(text: String) { q.add("partial:$text") }
    override fun sttFinal(text: String) { q.add("final:$text") }
    override fun sttDown(kind: String, code: Int) { q.add("down:$kind:$code") }
  }

  private class Mouth(val q: LinkedBlockingQueue<String>) : DeepgramTts.Listener {
    override fun ttsOpen(ms: Long) { q.add("open") }
    override fun ttsAudio(pcm: ByteArray) { q.add("pcm:${pcm.size}") }
    override fun ttsAllSent() { q.add("all") }
    override fun ttsDown(kind: String, code: Int) { q.add("down:$kind:$code") }
  }

  private val base get() = server.url("/").toString().trimEnd('/')

  @Test fun a_turn_is_heard_in_pieces_and_finished() {
    serve { ws, t -> if ("Finalize" in t) { ws.send(results("sa merienda", true, true)) } }
    val q = LinkedBlockingQueue<String>()
    val s = DeepgramStt(http, "test-key", listOf("Jollibee", "7-Eleven Shaw"), Ears(q), base)
    s.connect()
    assertEquals("open", next(q))
    val r = server.takeRequest(3, TimeUnit.SECONDS)!!
    assertEquals("Token test-key", r.getHeader("Authorization"))
    val path = r.path!!
    for (p in listOf("model=nova-3", "language=tl", "mip_opt_out=true", "encoding=linear16", "keyterm=Jollibee", "keyterm=7-Eleven+Shaw")) assertTrue(p, p in path)
    assertFalse("the key is never in the URL", "test-key" in path)
    assertTrue(s.send(ByteArray(640)))
    assertEquals("audio:640", next(got))
    peer!!.send(results("nag-gas", false))
    peer!!.send(results("nag-gas ako 300, tapos", true))
    peer!!.send(results("180", false))
    assertEquals("partial:nag-gas", next(q))
    assertEquals("partial:nag-gas ako 300, tapos", next(q))
    assertEquals("partial:nag-gas ako 300, tapos 180", next(q))
    s.finishTurn()
    assertEquals("final:nag-gas ako 300, tapos sa merienda", next(q))
    // The next turn starts clean.
    peer!!.send(results("oo", true, true))
    assertEquals("final:oo", next(q))
    s.close()
  }

  @Test fun silence_is_kept_alive_not_streamed() {
    serve()
    val q = LinkedBlockingQueue<String>()
    val s = DeepgramStt(http, "k", emptyList(), Ears(q), base, keepAliveMs = 100)
    s.connect()
    next(q)
    assertEquals("""{"type":"KeepAlive"}""", next(got))
    s.close()
  }

  @Test fun failures_have_a_name_and_no_secret() {
    server.enqueue(MockResponse().setResponseCode(401).setBody("bad"))
    server.enqueue(MockResponse().setResponseCode(402))
    val q = LinkedBlockingQueue<String>()
    DeepgramStt(http, "test-key", emptyList(), Ears(q), base).connect()
    assertEquals("down:key_rejected:401", next(q))
    DeepgramTts(http, "test-key", Mouth(q), base).connect()
    assertEquals("down:no_credit:402", next(q))
    server.shutdown()
    DeepgramStt(http, "test-key", emptyList(), Ears(q), base).connect()
    assertEquals("down:offline:0", next(q))
  }

  @Test fun a_drop_mid_conversation_is_reported_once_and_closing_is_quiet() {
    serve()
    val q = LinkedBlockingQueue<String>()
    val s = DeepgramStt(http, "k", emptyList(), Ears(q), base)
    s.connect()
    next(q)
    while (peer == null) Thread.sleep(5)
    peer!!.close(1011, "net")
    assertEquals("down:closed:1011", next(q))
    assertNull(q.poll(200, TimeUnit.MILLISECONDS))
    assertFalse(s.send(ByteArray(10)))
    serve()
    val s2 = DeepgramStt(http, "k", emptyList(), Ears(q), base)
    s2.connect()
    assertEquals("open", next(q))
    s2.close()
    assertNull(q.poll(200, TimeUnit.MILLISECONDS))
  }

  @Test fun sentences_are_spoken_and_barge_in_drops_the_rest() {
    serve()
    val q = LinkedBlockingQueue<String>()
    val t = DeepgramTts(http, "k", Mouth(q), base)
    t.connect()
    assertEquals("open", next(q))
    t.speak("One \"quoted\" sentence.")
    t.speak("Two.")
    assertEquals("""One "quoted" sentence.""", org.json.JSONObject(next(got)!!).getString("text"))
    assertEquals("""{"type":"Flush"}""", next(got))
    assertNotNull(next(got)); assertNotNull(next(got))
    peer!!.send(ByteArray(480).toByteString())
    peer!!.send("""{"type":"Flushed","sequence_id":0}""")
    assertEquals("pcm:480", next(q))
    assertNull("one sentence still to come", q.poll(150, TimeUnit.MILLISECONDS))
    t.clear()
    // Late audio of the cut reply, then the server confirms.
    peer!!.send(ByteArray(960).toByteString())
    peer!!.send("""{"type":"Flushed","sequence_id":1}""")
    peer!!.send("""{"type":"Cleared"}""")
    assertNull(q.poll(200, TimeUnit.MILLISECONDS))
    assertEquals("""{"type":"Clear"}""", next(got))
    t.speak("New reply.")
    peer!!.send(ByteArray(2).toByteString())
    peer!!.send("""{"type":"Flushed","sequence_id":2}""")
    assertEquals("pcm:2", next(q))
    assertEquals("all", next(q))
    t.close()
  }
}
