// An answer given on a notice, without opening the app: a short link to the
// computer through the relay, the same `permission` or `answer` the session
// screen sends with the request's `tool_call_id` added, then the computer's
// `answered` (docs/superpowers/specs/2026-11-28-answer-from-a-notice-design.md).
package com.arakun.kit

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import okhttp3.OkHttpClient

object NoticeAnswer {
    /** What the person picked on the notice. */
    sealed interface Reply {
        /** A permission's option, by its id. */
        data class Option(val id: String) : Reply

        /** A question's choice, or the words typed in the reply field. */
        data class Words(val text: String) : Reply
    }

    enum class Outcome {
        /** The computer took the answer. */
        ANSWERED,

        /** Nothing waits for it any more: answered elsewhere, moved on, or the session is gone. */
        NOT_WAITING,

        /** No computer that has the session could be reached, or it did not say. */
        UNREACHED,
    }

    /** How long one computer gets to link, list its sessions and answer. */
    const val WITHIN = 20_000L

    /** The message for `reply`, or null when it does not fit the ask. */
    fun message(session: String, ask: WebPush.Ask, reply: Reply): JsonObject? {
        val fits = when (ask) {
            is WebPush.Ask.Permission -> reply is Reply.Option && ask.options.any { it.id == reply.id }
            is WebPush.Ask.Question -> reply is Reply.Words
        }
        return if (fits) message(session, ask.toolCallId, reply) else null
    }

    /** The message for `reply` to the request `toolCallId`; null for no words. */
    fun message(session: String, toolCallId: String, reply: Reply): JsonObject? = when (reply) {
        is Reply.Option -> buildJsonObject {
            put("type", "permission")
            put("session", session)
            put("option", reply.id)
            put("tool_call_id", toolCallId)
        }
        is Reply.Words -> reply.text.trim().takeIf { it.isNotEmpty() }?.let { words ->
            buildJsonObject {
                put("type", "answer")
                put("session", session)
                put("answers", buildJsonArray { add(JsonPrimitive(words)) })
                put("tool_call_id", toolCallId)
            }
        }
    }

    /** Whether the request got the answer, from an `answered` about it; null for any other message. */
    fun answered(msg: JsonElement, session: String, toolCallId: String): Boolean? {
        if (msg["type"].str != "answered" || msg["id"].str != session || msg["tool_call_id"].str != toolCallId) return null
        return msg["ok"].bool
    }

    /**
     * Sends `message` to whichever of `machines` has `session`, in the order
     * given, and says how it went. A notice does not name its computer, so
     * each is asked in turn; one that does not list the session is left alone.
     */
    suspend fun send(
        base: String,
        token: String,
        machines: List<Machine>,
        session: String,
        message: JsonObject,
        client: OkHttpClient? = null,
        within: Long = WITHIN,
    ): Outcome {
        val toolCallId = message["tool_call_id"]?.str ?: ""
        var unreached = false
        for (m in machines) {
            when (one(base, token, m, session, toolCallId, message, client, within)) {
                Here.ANSWERED -> return Outcome.ANSWERED
                Here.NOT_WAITING -> return Outcome.NOT_WAITING
                Here.ELSEWHERE -> {}
                Here.UNREACHED -> unreached = true
            }
        }
        // Every computer listed its sessions and none has it: it ended.
        return if (unreached) Outcome.UNREACHED else Outcome.NOT_WAITING
    }

    internal enum class Here { ANSWERED, NOT_WAITING, ELSEWHERE, UNREACHED }

    private suspend fun one(
        base: String,
        token: String,
        machine: Machine,
        session: String,
        toolCallId: String,
        message: JsonObject,
        client: OkHttpClient?,
        within: Long,
    ): Here {
        val events = Channel<RelayLink.Event>(Channel.UNLIMITED)
        // The link wants one thing at a time on its scope.
        val thread = Dispatchers.IO.limitedParallelism(1)
        val scope = CoroutineScope(SupervisorJob() + thread)
        // Its own page: under the app's, the relay would drop the app's link for this one.
        val link = RelayLink(base, token, machine, scope, client ?: RelayLink.defaultClient, RelayLink.newPage()) { events.trySend(it) }
        try {
            withContext(thread) { link.start() }
            return withTimeoutOrNull(within) { listen(events, link, thread, session, toolCallId, message) } ?: Here.UNREACHED
        } finally {
            withContext(NonCancellable + thread) { link.close() }
            scope.cancel()
        }
    }

    private suspend fun listen(
        events: Channel<RelayLink.Event>,
        link: RelayLink,
        thread: kotlinx.coroutines.CoroutineDispatcher,
        session: String,
        toolCallId: String,
        message: JsonObject,
    ): Here {
        var sent = false
        for (e in events) {
            when (e) {
                // Not someone looking at a session: the computer keeps sending notices.
                RelayLink.Event.Open -> withContext(thread) { link.send(buildJsonObject { put("type", "visible"); put("visible", false) }) }
                is RelayLink.Event.Closed -> return Here.UNREACHED
                is RelayLink.Event.Computer -> if (!e.online) return Here.UNREACHED
                is RelayLink.Event.Message -> {
                    val msg = parseJson(e.bytes)?.takeIf { it.isObject } ?: continue
                    // The computer lists every session as soon as the link is up.
                    if (!sent && msg["type"].str == "inbox") {
                        if (msg["sessions"].array.none { it["id"].str == session }) return Here.ELSEWHERE
                        withContext(thread) { link.send(message) }
                        sent = true
                    }
                    if (sent) answered(msg, session, toolCallId)?.let { return if (it) Here.ANSWERED else Here.NOT_WAITING }
                }
            }
        }
        return Here.UNREACHED
    }
}
