package com.arakun.kit

import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okio.ByteString
import okio.ByteString.Companion.toByteString
import java.security.KeyPair
import java.security.Signature
import java.security.interfaces.ECPublicKey
import java.util.concurrent.LinkedBlockingQueue
import javax.crypto.KeyAgreement

/**
 * The computer's side of a relay link, as core/src/phone/e2e.rs plays it:
 * it opens the channel, answers the hello, and keeps what the phone said, in order.
 */
internal class FakeComputer(private val identity: KeyPair, private val channel: Int) : WebSocketListener() {
    val heard = LinkedBlockingQueue<JsonElement>()
    lateinit var socket: WebSocket
    private var session: E2E.Session? = null

    override fun onOpen(webSocket: WebSocket, response: Response) {
        socket = webSocket
        control(buildJsonObject {
            put("type", "open")
            put("channel", channel)
        })
    }

    fun control(obj: JsonObject) {
        socket.send(Frame(Frame.Kind.CONTROL, obj.toString().encodeToByteArray()).encoded.toByteString())
    }

    fun say(obj: JsonObject) {
        val sealed = session!!.seal(obj.toString().encodeToByteArray())
        socket.send(Frame(Frame.Kind.DATA, sealed).encoded.toByteString())
    }

    override fun onMessage(webSocket: WebSocket, bytes: ByteString) {
        val f = Frame.decode(bytes.toByteArray())!!
        when (f.kind) {
            Frame.Kind.HELLO -> answerHello(parseJson(f.payload)!!)
            Frame.Kind.DATA -> parseJson(session!!.open(f.payload))!!.let {
                heard.put(it)
                onHeard(it)
            }
            Frame.Kind.CONTROL -> {}
        }
    }

    override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
        webSocket.close(1000, null)
    }

    /** Called once the channel is sealed, as a computer sends its inbox. */
    var onReady: () -> Unit = {}

    /** Called with each message from the phone, after it is kept in [heard]. */
    var onHeard: (JsonElement) -> Unit = {}

    /** The key this computer answers with; a stand-in to play one the account does not name. */
    var answerAs: KeyPair = identity

    private fun answerHello(hello: JsonElement) {
        val identity = answerAs
        val label = E2E.label(P256.x963(identity.public as ECPublicKey))
        val ePhone = Base64Url.decode(hello["e"].str)!!
        val noncePhone = Base64Url.decode(hello["nonce"].str)!!
        val eph = P256.generate()
        val ePc = P256.x963(eph.public as ECPublicKey)
        val noncePc = ByteArray(16).also(E2E.random::nextBytes)
        val der = Signature.getInstance("SHA256withECDSA").run {
            initSign(identity.private)
            update(E2E.transcript(label, channel, ePhone, ePc, noncePhone, noncePc))
            sign()
        }
        val shared = KeyAgreement.getInstance("ECDH").run {
            init(eph.private)
            doPhase(P256.publicKey(ePhone), true)
            generateSecret()
        }
        val (phoneToPc, pcToPhone) = E2E.deriveKeys(shared, noncePhone, noncePc)
        session = E2E.Session(pcToPhone, phoneToPc)
        val reply = buildJsonObject {
            put("v", 1)
            put("pub", Base64Url.encode(P256.x963(identity.public as ECPublicKey)))
            put("e", Base64Url.encode(ePc))
            put("nonce", Base64Url.encode(noncePc))
            put("sig", Base64Url.encode(derToRaw(der)))
            put("arakun", "test")
        }
        socket.send(Frame(Frame.Kind.HELLO, reply.toString().encodeToByteArray()).encoded.toByteString())
        onReady()
    }
}
