// Answering a notice without opening the app: Allow and Deny on a permission,
// a button per choice or a reply field on a question. NoticeReceiver takes the
// tap and AnswerWorker sends it in the background, through the relay with the
// sign-in the Keystore seals (NoticeAnswer in the kit), then says on the
// notice how it went. Nothing about the answer comes in the push itself
// beyond what the notice shows.
package com.arakun.android

import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import androidx.core.app.NotificationCompat
import androidx.core.app.RemoteInput
import androidx.core.os.bundleOf
import androidx.work.CoroutineWorker
import androidx.work.ExistingWorkPolicy
import androidx.work.ForegroundInfo
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.OutOfQuotaPolicy
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import androidx.work.workDataOf
import com.arakun.kit.AccountClient
import com.arakun.kit.AccountError
import com.arakun.kit.AccountKeeper
import com.arakun.kit.NoticeAnswer
import com.arakun.kit.WebPush
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.JsonObject

object NoticeAnswers {
    internal const val ACTION = "com.arakun.android.ANSWER_NOTICE"

    // The tap's intent and the work's data carry the same keys.
    private const val SESSION = "session"
    private const val TOOL_CALL_ID = "tool_call_id"
    private const val OPTION = "option"
    private const val WORDS = "words"
    private const val SAID = "said"
    private const val TITLE = "title"
    private const val SUBTITLE = "subtitle"

    /** The reply field's result key. */
    private const val REPLY = "reply"

    /** The notice's extra that names the request it asks about. */
    private const val ASKS = "com.arakun.android.asks"

    /** A sent answer's notice goes away after this, once it said so. */
    private const val SENT_SHOWS_FOR = 10_000L

    /** The notice the worker shows while it runs before Android 12, apart from the session's. */
    private const val SENDING_ID = 2

    /** Adds what `ask` lets the person answer to the notice `n` being built. */
    fun offer(context: Context, n: WebPush.Notice, ask: WebPush.Ask, note: NotificationCompat.Builder) {
        val start = Intent(context, NoticeReceiver::class.java)
            .setAction(ACTION)
            .putExtra(SESSION, n.session)
            .putExtra(TOOL_CALL_ID, ask.toolCallId)
            .putExtra(TITLE, n.title)
            .putExtra(SUBTITLE, n.subtitle)
        // Each button its own intent: Android keeps one per request code.
        fun code(i: Int) = "${n.session}\u0000${ask.toolCallId}\u0000$i".hashCode()
        fun button(i: Int, label: String, intent: Intent, unlocked: Boolean) =
            NotificationCompat.Action.Builder(
                null,
                label,
                PendingIntent.getBroadcast(context, code(i), intent, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT),
            ).setAuthenticationRequired(unlocked).build()
        val actions = when (ask) {
            // Allowing runs something on the computer: not from a locked phone.
            // Denying is safe from anyone holding it.
            is WebPush.Ask.Permission -> ask.options.mapIndexed { i, o ->
                button(i, o.name, Intent(start).putExtra(OPTION, o.id).putExtra(SAID, o.name), unlocked = o.allows)
            }
            is WebPush.Ask.Question -> if (ask.choices.isEmpty()) {
                // The reply field fills the intent in, so it must stay mutable.
                // It names this app's receiver, so only that receives it.
                val pending = PendingIntent.getBroadcast(
                    context,
                    code(0),
                    Intent(context, NoticeReceiver::class.java).setAction(ACTION).putExtras(start),
                    PendingIntent.FLAG_MUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
                )
                listOf(
                    NotificationCompat.Action.Builder(null, "Answer", pending)
                        .addRemoteInput(RemoteInput.Builder(REPLY).setLabel("Your answer").build())
                        .setAllowGeneratedReplies(false)
                        .setAuthenticationRequired(true)
                        .build(),
                )
            } else {
                ask.choices.mapIndexed { i, c -> button(i, c, Intent(start).putExtra(WORDS, c).putExtra(SAID, c), unlocked = true) }
            }
        }
        actions.forEach(note::addAction)
        note.addExtras(bundleOf(ASKS to ask.toolCallId))
    }

    /** A button or the reply field was used: the notice says so, and the work sends it. */
    fun picked(context: Context, intent: Intent) {
        val session = intent.getStringExtra(SESSION)?.takeIf { it.isNotEmpty() } ?: return
        val toolCallId = intent.getStringExtra(TOOL_CALL_ID)?.takeIf { it.isNotEmpty() } ?: return
        val title = intent.getStringExtra(TITLE).orEmpty()
        val subtitle = intent.getStringExtra(SUBTITLE).orEmpty()
        val option = intent.getStringExtra(OPTION)
        val words = RemoteInput.getResultsFromIntent(intent)?.getCharSequence(REPLY)?.toString()?.trim()
            ?: intent.getStringExtra(WORDS)
        if (option == null && words.isNullOrEmpty()) {
            say(context, session, toolCallId, title, subtitle, "Nothing was sent. Tap to answer in the session.")
            return
        }
        say(context, session, toolCallId, title, subtitle, "Sending…")
        val work = OneTimeWorkRequestBuilder<AnswerWorker>()
            .setExpedited(OutOfQuotaPolicy.RUN_AS_NON_EXPEDITED_WORK_REQUEST)
            .setInputData(
                workDataOf(
                    SESSION to session,
                    TOOL_CALL_ID to toolCallId,
                    OPTION to option,
                    WORDS to words,
                    SAID to (intent.getStringExtra(SAID) ?: words),
                    TITLE to title,
                    SUBTITLE to subtitle,
                ),
            )
            .build()
        // A second tap while the first is under way sends nothing more.
        WorkManager.getInstance(context).enqueueUniqueWork("answer:$session:$toolCallId", ExistingWorkPolicy.KEEP, work)
    }

    /**
     * Shows `text` on the session's notice for the request `toolCallId`,
     * without its buttons and without a sound. A newer notice about the
     * session asks something else, so it stays. With `gone`, a notice the
     * person already put away is not brought back.
     */
    private fun say(
        context: Context,
        session: String,
        toolCallId: String,
        title: String,
        subtitle: String,
        text: String,
        gone: Boolean = false,
        showsFor: Long? = null,
    ) {
        val shown = Push.shown(context, session)
        if (shown == null && gone) return
        val asks = shown?.extras?.getString(ASKS)
        if (shown != null && asks != toolCallId) return
        val note = Push.builder(context, session, Push.INPUT, title, subtitle)
            .setContentText(text)
            .setStyle(NotificationCompat.BigTextStyle().bigText(text))
            .setSilent(true)
            .setOnlyAlertOnce(true)
            .addExtras(bundleOf(ASKS to toolCallId))
        showsFor?.let(note::setTimeoutAfter)
        Push.post(context, session, note.build())
    }

    internal suspend fun send(context: Context, w: WorkerParameters): Boolean {
        val d = w.inputData
        val session = d.getString(SESSION) ?: return false
        val toolCallId = d.getString(TOOL_CALL_ID) ?: return false
        val reply = d.getString(OPTION)?.let(NoticeAnswer.Reply::Option)
            ?: d.getString(WORDS)?.let(NoticeAnswer.Reply::Words)
            ?: return false
        val message = NoticeAnswer.message(session, toolCallId, reply) ?: return false
        val said = d.getString(SAID).orEmpty()
        val title = d.getString(TITLE).orEmpty()
        val subtitle = d.getString(SUBTITLE).orEmpty()
        val text = when (answer(context, session, message)) {
            Sent.ANSWERED -> return true.also {
                say(context, session, toolCallId, title, subtitle, "Sent: $said", gone = true, showsFor = SENT_SHOWS_FOR)
            }
            Sent.NOT_WAITING -> "Already answered, or the agent moved on."
            Sent.UNREACHED -> "Could not reach the computer. Tap to answer in the session."
            Sent.SIGNED_OUT -> "Sign in to Arakun to answer."
        }
        say(context, session, toolCallId, title, subtitle, text)
        return true
    }

    private enum class Sent { ANSWERED, NOT_WAITING, UNREACHED, SIGNED_OUT }

    /** Sends `message` to whichever of the account's computers has `session`, the one opened last first. */
    private suspend fun answer(context: Context, session: String, message: JsonObject): Sent {
        val keeper = AccountKeeper(CredentialStore(context))
        val account = withContext(Dispatchers.IO) { keeper.load() } ?: return Sent.SIGNED_OUT
        val machines = try {
            withContext(Dispatchers.IO) { AccountClient(account.host).machines(account.token) }
        } catch (e: AccountError) {
            return if (e is AccountError.SignedOut) Sent.SIGNED_OUT else Sent.UNREACHED
        }
        val last = withContext(Dispatchers.IO) { keeper.machine }
        val ordered = machines.sortedBy {
            when {
                it.label == last -> 0
                it.online -> 1
                else -> 2
            }
        }
        return when (NoticeAnswer.send(account.host, account.token, ordered, session, message)) {
            NoticeAnswer.Outcome.ANSWERED -> Sent.ANSWERED
            NoticeAnswer.Outcome.NOT_WAITING -> Sent.NOT_WAITING
            NoticeAnswer.Outcome.UNREACHED -> Sent.UNREACHED
        }
    }

    /** Before Android 12 an expedited job runs as a foreground service, which shows a notice of its own. */
    internal fun sending(context: Context): ForegroundInfo {
        val note = NotificationCompat.Builder(context, Push.channel(Push.INPUT))
            .setSmallIcon(R.drawable.ic_notification)
            .setContentTitle("Sending your answer")
            .setSilent(true)
            .build()
        // Only asked for before Android 12, where a service needs no type.
        return ForegroundInfo(SENDING_ID, note)
    }
}

/** Where a notice's buttons and reply field land; only this app's notices reach it. */
class NoticeReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action == NoticeAnswers.ACTION) NoticeAnswers.picked(context, intent)
    }
}

/** Sends an answer picked on a notice, with no screen of the app open. */
class AnswerWorker(context: Context, private val params: WorkerParameters) : CoroutineWorker(context, params) {
    override suspend fun doWork(): Result =
        if (NoticeAnswers.send(applicationContext, params)) Result.success() else Result.failure()

    override suspend fun getForegroundInfo(): ForegroundInfo = NoticeAnswers.sending(applicationContext)
}
