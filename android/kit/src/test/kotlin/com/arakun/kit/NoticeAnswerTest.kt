package com.arakun.kit

import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import mockwebserver3.MockResponse
import mockwebserver3.MockWebServer
import okhttp3.OkHttpClient
import java.security.KeyPair
import java.security.interfaces.ECPublicKey
import kotlin.test.AfterTest
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNull
import kotlin.test.assertTrue

/**
 * Answering from a notice against computers played over a real socket, as
 * src/shell/phone.rs answers: the inbox first, then `answered` for an answer
 * that names its request.
 */
class NoticeAnswerTest {
    private val server = MockWebServer().apply { start() }
    private val base = "http://localhost:${server.port}"
    private val client = OkHttpClient()

    @AfterTest
    fun done() = server.close()

    private val permission = WebPush.Ask.Permission(
        "t1",
        listOf(WebPush.Ask.Option("yes", "Allow", "allow_once"), WebPush.Ask.Option("no", "Deny", "reject_once")),
    )

    /** A computer of the account with these sessions; `ok` is what it says to an answer, null for nothing. */
    private inner class Pc(sessions: List<String>, ok: Boolean?, channel: Int = 3) {
        val identity: KeyPair = P256.generate()
        val machine = Machine(
            E2E.label(P256.x963(identity.public as ECPublicKey)),
            Base64Url.encode(P256.x963(identity.public as ECPublicKey)),
            "studio",
            "app",
            true,
            0,
        )
        val computer = FakeComputer(identity, channel).apply {
            onReady = {
                say(buildJsonObject {
                    put("type", "inbox")
                    put("host", "studio")
                    put("sessions", buildJsonArray { sessions.forEach { add(buildJsonObject { put("id", it) }) } })
                })
            }
            onHeard = { msg ->
                val id = msg["tool_call_id"].string
                if (ok != null && id != null) {
                    say(buildJsonObject {
                        put("type", "answered")
                        put("id", msg["session"].str)
                        put("tool_call_id", id)
                        put("ok", ok)
                    })
                }
            }
        }

        init {
            server.enqueue(MockResponse.Builder().webSocketUpgrade(computer).build())
        }

        fun said(): List<JsonElement> = computer.heard.toList()
    }

    private fun send(vararg pcs: Pc, reply: NoticeAnswer.Reply = NoticeAnswer.Reply.Option("yes"), within: Long = 10_000) = runBlocking {
        val msg = NoticeAnswer.message("s1", permission, reply)!!
        NoticeAnswer.send(base, "tok", pcs.map { it.machine }, "s1", msg, client, within)
    }

    @Test
    fun theComputerWithTheSessionTakesTheAnswerForThatRequest() {
        val pc = Pc(listOf("s1"), ok = true)
        assertEquals(NoticeAnswer.Outcome.ANSWERED, send(pc))
        val said = pc.said()
        assertEquals("visible", said[0]["type"].str)
        assertEquals(false, said[0]["visible"].bool)
        assertEquals("permission", said[1]["type"].str)
        assertEquals("s1", said[1]["session"].str)
        assertEquals("yes", said[1]["option"].str)
        assertEquals("t1", said[1]["tool_call_id"].str)
        // Its own page, so the app's link to the same computer stays up.
        val target = server.takeRequest().target
        assertTrue(target.startsWith("/machines/${pc.machine.label}/ws?page="), target)
        assertFalse(RelayLink.PAGE in target)
    }

    @Test
    fun aComputerWithoutTheSessionHearsNoAnswer() {
        val other = Pc(listOf("s9"), ok = true)
        val home = Pc(listOf("s1"), ok = false)
        assertEquals(NoticeAnswer.Outcome.NOT_WAITING, send(other, home))
        assertTrue(other.said().none { it["type"].str == "permission" })
        assertEquals("permission", home.said().last()["type"].str)
    }

    @Test
    fun aSessionNoComputerHasNoLongerWaits() {
        assertEquals(NoticeAnswer.Outcome.NOT_WAITING, send(Pc(emptyList(), ok = true)))
    }

    @Test
    fun aComputerThatNeverSaysIsUnreached() {
        assertEquals(NoticeAnswer.Outcome.UNREACHED, send(Pc(listOf("s1"), ok = null), within = 2_000))
    }

    @Test
    fun anAnswerMustFitTheAsk() {
        assertNull(NoticeAnswer.message("s1", permission, NoticeAnswer.Reply.Option("always")))
        assertNull(NoticeAnswer.message("s1", permission, NoticeAnswer.Reply.Words("yes")))
        val question = WebPush.Ask.Question("t2", emptyList())
        assertNull(NoticeAnswer.message("s1", question, NoticeAnswer.Reply.Words("  ")))
        val msg: JsonElement = NoticeAnswer.message("s1", question, NoticeAnswer.Reply.Words(" Postgres "))!!
        assertEquals("answer", msg["type"].str)
        assertEquals(listOf("Postgres"), msg["answers"].array.map { it.str })
        assertEquals("t2", msg["tool_call_id"].str)
    }

    @Test
    fun onlyTheAnsweredForThisRequestCounts() {
        fun answered(id: String, tool: String, ok: Boolean) = buildJsonObject {
            put("type", "answered")
            put("id", id)
            put("tool_call_id", tool)
            put("ok", ok)
        }
        assertEquals(true, NoticeAnswer.answered(answered("s1", "t1", true), "s1", "t1"))
        assertEquals(false, NoticeAnswer.answered(answered("s1", "t1", false), "s1", "t1"))
        assertNull(NoticeAnswer.answered(answered("s1", "t2", true), "s1", "t1"))
        assertNull(NoticeAnswer.answered(answered("s2", "t1", true), "s1", "t1"))
        assertNull(NoticeAnswer.answered(buildJsonObject { put("type", "inbox") }, "s1", "t1"))
    }
}
