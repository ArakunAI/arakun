package com.arakun.android.ui

import android.text.format.DateUtils
import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.clearText
import androidx.compose.foundation.text.input.rememberTextFieldState
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Text
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.arakun.android.AppModel
import com.arakun.android.R
import com.arakun.kit.InboxSession
import com.arakun.kit.SessionStatus
import com.arakun.kit.agentName
import kotlinx.coroutines.delay

/** How tall the New session button is; the list leaves room for it at the bottom. */
private val FAB_SIZE = 56.dp

/**
 * Every session on the computer, the ones waiting for you first, under the
 * computer's name and the account button, with New session at the bottom right.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun InboxScreen(model: AppModel) {
    val c = Palette.current
    var starting by rememberSaveable { mutableStateOf(false) }
    val query = rememberTextFieldState()
    var account by rememberSaveable { mutableStateOf(false) }
    var settings by rememberSaveable { mutableStateOf(false) }
    var limits by rememberSaveable { mutableStateOf(false) }
    var refreshing by remember { mutableStateOf(false) }

    LaunchedEffect(Unit) {
        if (model.demoNew) {
            model.demoNew = false
            starting = true
        }
    }
    // The pull settles once the fresh link is up or has failed.
    LaunchedEffect(refreshing, model.connection) {
        if (refreshing && model.connection != AppModel.Connection.Connecting) refreshing = false
        if (refreshing) {
            delay(8_000)
            refreshing = false
        }
    }

    val q = query.text.trim().toString().lowercase()
    val shown = if (q.isEmpty()) model.inbox else model.inbox.filter { "${it.title} ${it.project} ${it.env}".lowercase().contains(q) }
    val waiting = shown.filter { it.status == SessionStatus.NEEDS_INPUT }
    val projects = shown.filter { it.status != SessionStatus.NEEDS_INPUT }.groupBy { it.project }.toList()
    val mood = inboxMood(model)
    val offers = offersNotifications(model)
    val insets = WindowInsets.safeDrawing.asPaddingValues()
    val canStart = model.isLinked && model.places.isNotEmpty()
    // The first read of the list: the loading row says so, not the banner too.
    val reading = model.inbox.isEmpty() && model.connection == AppModel.Connection.Connecting

    Box(
        Modifier
            .fillMaxSize()
            .background(c.ground)
            // Under the plan limits the list is not there for a screen reader either.
            .then(if (limits) Modifier.clearAndSetSemantics {} else Modifier),
    ) {
        Column(Modifier.fillMaxSize().statusBarsPadding()) {
            TopBar(model, onAccount = { account = true })
            if (model.connection.hasBanner && !reading) {
                ConnectionBanner(model, Modifier.padding(start = 16.dp, end = 16.dp, bottom = 8.dp))
            }
            PullToRefreshBox(
                isRefreshing = refreshing,
                onRefresh = {
                    refreshing = true
                    model.refresh()
                },
                modifier = Modifier.fillMaxSize(),
            ) {
                LazyColumn(
                    Modifier.fillMaxSize(),
                    contentPadding = PaddingValues(
                        start = 16.dp,
                        end = 16.dp,
                        // Clear of the New session button, so the last row can be tapped.
                        bottom = FAB_SIZE + 48.dp + insets.calculateBottomPadding(),
                    ),
                    verticalArrangement = Arrangement.spacedBy(24.dp),
                ) {
                    summary(model)?.let { line ->
                        item(key = "summary") { Text(line, style = Type.small, color = c.textMuted, modifier = Modifier.padding(horizontal = 4.dp)) }
                    }
                    item(key = "search") { SearchField(query) }
                    if (offers) item(key = "offer") { NotificationOffer(model) }
                    if (waiting.isNotEmpty()) {
                        item(key = "needs") { Group("Needs you", c.accentInk, waiting, highlight = true, muted = model.muted, open = model::open) }
                    }
                    items(projects, key = { "p:" + it.first }) { (project, sessions) ->
                        Group(project.ifEmpty { "Sessions" }, c.textFaint, sessions, highlight = false, muted = model.muted, open = model::open)
                    }
                    when {
                        reading -> item(key = "loading") { LoadingRow("Reading sessions") }
                        model.isLinked && model.inbox.isEmpty() -> item(key = "empty") {
                            EmptyState(mood, "No sessions yet", "Start one and it shows up here.") {
                                PrimaryButton({ starting = true }, enabled = canStart, compact = true) { Text("New session") }
                            }
                        }
                        model.inbox.isNotEmpty() && shown.isEmpty() -> item(key = "nomatch") {
                            Text(
                                "No sessions match “${query.text.trim()}”",
                                style = Type.callout,
                                color = c.textMuted,
                                textAlign = TextAlign.Center,
                                modifier = Modifier.fillMaxWidth().padding(vertical = 48.dp),
                            )
                        }
                    }
                }
            }
        }
        NewSessionButton(
            enabled = canStart,
            onClick = { starting = true },
            modifier = Modifier.align(Alignment.BottomEnd).navigationBarsPadding().padding(16.dp),
        )
    }

    if (starting) {
        NewSessionSheet(model, onDismiss = { starting = false })
    }
    if (account) {
        AccountSheet(
            model,
            onDismiss = { account = false },
            onLimits = { limits = true },
            onSettings = { settings = true },
        )
    }
    if (settings) AppSettingsSheet(model, onDismiss = { settings = false })
    if (limits) {
        PlanLimitsScreen(model) { limits = false }
        BackHandler { limits = false }
    }
}

/** The raccoon's mood for the whole computer: what most needs you wins. */
private fun inboxMood(model: AppModel): Mood = when {
    model.connection is AppModel.Connection.ComputerAway -> Mood.SLEEPING
    model.connection == AppModel.Connection.Connecting -> Mood.THINKING
    model.inbox.any { it.status == SessionStatus.NEEDS_INPUT } -> Mood.WAITING
    model.inbox.any { it.status == SessionStatus.WORKING } -> Mood.WORKING
    else -> Mood.IDLE
}

/** "1 needs you · 2 working · 5 in all", under the title; null with nothing to count. */
private fun summary(model: AppModel): String? {
    if (model.inbox.isEmpty()) return null
    val needs = model.inbox.count { it.status == SessionStatus.NEEDS_INPUT }
    val working = model.inbox.count { it.status == SessionStatus.WORKING }
    return buildList {
        if (needs > 0) add("$needs need${if (needs == 1) "s" else ""} you")
        if (working > 0) add("$working working")
        add("${model.inbox.size} in all")
    }.joinToString(" · ")
}

/**
 * The computer's name as the title, and the account button. With more than
 * one computer on the account, the title switches between them.
 */
@Composable
private fun TopBar(model: AppModel, onAccount: () -> Unit) {
    val c = Palette.current
    var switching by remember { mutableStateOf(false) }
    val others = model.machines.size > 1
    Row(
        Modifier.fillMaxWidth().height(56.dp).padding(start = 8.dp, end = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.weight(1f)) {
            Row(
                Modifier
                    .clip(RoundedCornerShape(Radius.control))
                    .then(if (others) Modifier.tap(role = Role.DropdownList) { switching = true } else Modifier)
                    .heightIn(min = Tokens.Size.touch)
                    .padding(horizontal = 8.dp),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    model.host.ifEmpty { "Arakun" },
                    style = Type.title,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f, fill = false),
                )
                if (others) BrandIcon(R.drawable.ic_arrow_down01, 18.dp, c.text)
            }
            DropdownMenu(
                expanded = switching,
                onDismissRequest = { switching = false },
                containerColor = c.raised,
                shape = RoundedCornerShape(Radius.card),
            ) {
                val open = model.machine?.label
                model.machines.forEach { m ->
                    DropdownMenuItem(
                        text = { Text(m.name.ifEmpty { m.label }, style = Type.callout, maxLines = 1) },
                        leadingIcon = {
                            Box(Modifier.size(7.dp).background(if (m.online) c.success else c.textFaint, CircleShape))
                        },
                        trailingIcon = {
                            if (m.label == open) BrandIcon(R.drawable.ic_checkmark_circle02, 18.dp, c.accentInk)
                        },
                        onClick = {
                            switching = false
                            if (m.label != open) model.pick(m)
                        },
                    )
                }
            }
        }
        AccountButton(model, onAccount)
    }
}

/** The signed-in account's initial in a ring; it opens the account sheet. */
@Composable
fun AccountButton(model: AppModel, onClick: () -> Unit) {
    val c = Palette.current
    val initial = (model.me?.login ?: model.account?.login).orEmpty().firstOrNull { it.isLetterOrDigit() }?.uppercaseChar()
    Box(
        Modifier
            .size(48.dp)
            .clip(CircleShape)
            .tap(onClick = onClick)
            .clearAndSetSemantics {
                contentDescription = "Account"
                role = Role.Button
            },
        contentAlignment = Alignment.Center,
    ) {
        Box(
            Modifier.size(32.dp).background(c.raised, CircleShape).border(1.dp, c.lineStrong, CircleShape),
            contentAlignment = Alignment.Center,
        ) {
            if (initial != null) {
                Text(initial.toString(), style = geist(Tokens.Text.md, FontWeight.SemiBold))
            } else {
                BrandIcon(R.drawable.ic_user, 16.dp, c.text)
            }
        }
    }
}

/** New session, at the bottom right within reach of the thumb; off until the computer is linked. */
@Composable
private fun NewSessionButton(enabled: Boolean, onClick: () -> Unit, modifier: Modifier = Modifier) {
    val c = Palette.current
    val shape = RoundedCornerShape(Tokens.Radius.xl)
    Box(
        modifier
            .size(FAB_SIZE)
            .alpha(if (enabled) 1f else 0.4f)
            .clip(shape)
            .background(c.accent, shape)
            .tap(enabled = enabled, onClick = onClick)
            .semantics { contentDescription = "New session" },
        contentAlignment = Alignment.Center,
    ) { BrandIcon(R.drawable.ic_add01, 24.dp, c.onAccent) }
}

/** A toolbar icon with a touch target of 48. */
@Composable
fun IconTap(id: Int, label: String, tint: Color, enabled: Boolean = true, size: Int = 22, onClick: () -> Unit) {
    Box(
        Modifier
            .size(48.dp)
            .clip(CircleShape)
            .tap(enabled = enabled, onClick = onClick)
            .alpha(if (enabled) 1f else 0.4f)
            .semantics { contentDescription = label },
        contentAlignment = Alignment.Center,
    ) { BrandIcon(id, size.dp, tint) }
}

@Composable
private fun SearchField(query: TextFieldState) {
    val c = Palette.current
    val shape = RoundedCornerShape(Radius.control)
    Field(
        state = query,
        placeholder = "Search sessions",
        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
        modifier = Modifier.fillMaxWidth().heightIn(min = 40.dp).background(c.raised, shape).border(1.dp, c.line, shape),
        leading = { BrandIcon(R.drawable.ic_search01, 16.dp, c.textFaint) },
        trailing = {
            if (query.text.isNotEmpty()) {
                Box(Modifier.clip(CircleShape).tap { query.clearText() }.semantics { contentDescription = "Clear" }) {
                    BrandIcon(R.drawable.ic_cancel01, 16.dp, c.textFaint)
                }
            }
        },
    )
}

@Composable
private fun Group(
    title: String,
    color: Color,
    sessions: List<InboxSession>,
    highlight: Boolean,
    muted: List<String>,
    open: (String) -> Unit,
) {
    val c = Palette.current
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Row(Modifier.padding(horizontal = 4.dp)) {
            Eyebrow(title, color)
            Spacer(Modifier.weight(1f))
            Text("${sessions.size}", style = mono(Tokens.Text.xs), color = c.textFaint)
        }
        Column(
            Modifier.fillMaxWidth().card(
                fill = c.raised,
                stroke = if (highlight) c.accent.copy(alpha = 0.35f) else c.line,
            ),
        ) {
            sessions.forEachIndexed { i, s ->
                if (i > 0) {
                    Box(
                        Modifier.padding(start = 16.dp).fillMaxWidth().height(1.dp)
                            .background(if (highlight) c.accent.copy(alpha = 0.2f) else c.line),
                    )
                }
                SessionRow(s, muted = s.id in muted) { open(s.id) }
            }
        }
    }
}

/** Ticks every `period` ms, so a shown age keeps up. */
@Composable
fun rememberNow(period: Long): Long {
    var now by remember { mutableLongStateOf(System.currentTimeMillis()) }
    LaunchedEffect(period) {
        while (true) {
            delay(period)
            now = System.currentTimeMillis()
        }
    }
    return now
}

@Composable
fun SessionRow(session: InboxSession, muted: Boolean = false, onClick: () -> Unit) {
    val c = Palette.current
    val now = rememberNow(30_000)
    Column(
        Modifier.fillMaxWidth().tap(onClick = onClick).padding(horizontal = 16.dp, vertical = 14.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Text(
                session.title.ifEmpty { "New session" },
                style = geist(Tokens.Text.pageBody, FontWeight.Medium),
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
            // The computer sends no notices about it.
            if (muted) {
                BrandIcon(
                    R.drawable.ic_notification_off01, 14.dp, c.textFaint,
                    Modifier.padding(top = 3.dp).semantics { contentDescription = "Muted" },
                )
            }
            Text(shortAgo(session.updated, now), style = mono(11.5f), color = c.textFaint, modifier = Modifier.padding(top = 3.dp))
        }
        session.asks?.let { asks ->
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                BrandIcon(R.drawable.ic_hand, 13.dp, c.accentInk, Modifier.padding(top = 2.dp))
                Text(asks, style = Type.code, color = c.accentInk, maxLines = 2, overflow = TextOverflow.Ellipsis)
            }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
            StatusChip(session.status)
            Text(agentName(session.agent), style = Type.small, color = c.textMuted, maxLines = 1)
            if (session.env.isNotEmpty()) {
                Text(
                    session.env, style = mono(11.5f), color = c.textFaint, maxLines = 1,
                    overflow = TextOverflow.MiddleEllipsis, modifier = Modifier.weight(1f),
                )
            }
            if (session.env.isEmpty()) Spacer(Modifier.weight(1f))
            Changes(session.added, session.removed)
        }
    }
}

/** Lines added and removed, in the status colors with their signs. */
@Composable
fun Changes(added: Int, removed: Int) {
    if (added + removed <= 0) return
    val c = Palette.current
    Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        Text("+$added", style = mono(11.5f), color = c.success)
        Text("−$removed", style = mono(11.5f), color = c.failure)
    }
}

/** A state in the words every surface uses (docs/design.md, Status). */
val SessionStatus.word: String
    get() = when (this) {
        SessionStatus.IDLE -> "Done"
        SessionStatus.WORKING -> "Working"
        SessionStatus.NEEDS_INPUT -> "Needs you"
        SessionStatus.ERROR -> "Failed"
    }

/** A session's state: its mark and its word, never the color alone. */
@Composable
fun StatusChip(status: SessionStatus) {
    val c = Palette.current
    val tone = when (status) {
        SessionStatus.IDLE -> c.textSubtle
        SessionStatus.WORKING -> c.link
        SessionStatus.NEEDS_INPUT -> c.accentInk
        SessionStatus.ERROR -> c.failure
    }
    Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
        StatusMark(status)
        Text(status.word, style = mono(Tokens.Text.xs, FontWeight.Medium), color = tone)
    }
}

/**
 * The mark of a state: a link-blue ring that pulses slowly while working, an
 * accent dot when it needs you, a red dot when it failed, and nothing when done.
 * With Remove animations on, the ring stays still.
 */
@Composable
fun StatusMark(status: SessionStatus) {
    val c = Palette.current
    when (status) {
        SessionStatus.WORKING -> {
            val alpha = if (rememberStill()) {
                1f
            } else {
                rememberInfiniteTransition(label = "pulse").animateFloat(
                    1f, 0.35f, infiniteRepeatable(tween(Tokens.Motion.pulse / 2), RepeatMode.Reverse), label = "ring",
                ).value
            }
            Box(Modifier.size(8.dp).alpha(alpha).border(1.5.dp, c.link, CircleShape))
        }
        SessionStatus.NEEDS_INPUT -> Box(Modifier.size(7.dp).background(c.accent, CircleShape))
        SessionStatus.ERROR -> Box(Modifier.size(7.dp).background(c.failure, CircleShape))
        SessionStatus.IDLE -> {}
    }
}

/** Whether the banner has something to say. */
val AppModel.Connection.hasBanner: Boolean
    get() = this != AppModel.Connection.Connected && this != AppModel.Connection.Idle

/**
 * How the link to the computer is doing, when it is not up: a banner
 * at the top, with what was on screen still readable below it.
 */
@Composable
fun ConnectionBanner(model: AppModel, modifier: Modifier = Modifier) {
    val c = Palette.current
    val now = rememberNow(30_000)
    when (val conn = model.connection) {
        AppModel.Connection.Connected, AppModel.Connection.Idle -> {}
        AppModel.Connection.Connecting -> BannerLine(R.drawable.ic_loading03, "Connecting to your computer…", null, c.textMuted, modifier)
        is AppModel.Connection.ComputerAway -> BannerLine(
            R.drawable.ic_computer,
            conn.since?.let { "Offline since ${sinceTime(it, now)}" } ?: "Your computer is offline",
            "The app reconnects when it is back.",
            c.textMuted,
            modifier,
        )
        // Said here once, for as long as it holds: a dialog at every try would come back for hours.
        is AppModel.Connection.Limited -> BannerLine(R.drawable.ic_alert_circle, limitText(conn.which), limitDetail(conn.which), c.textMuted, modifier) {
            OutlineButton("Try again", { model.reconnectNow() }, Modifier.padding(top = 8.dp))
        }
    }
}

/** "9:41" today, a date before that, in the phone's own format. */
private fun sinceTime(at: Long, now: Long): String =
    DateUtils.formatSameDayTime(at, now, java.text.DateFormat.SHORT, java.text.DateFormat.SHORT).toString()

private fun limitText(which: String): String = when (which) {
    "daily" -> "Today's relay limit for your account is used up."
    "phones" -> "Too many devices are connected to this computer."
    else -> "The relay is busy."
}

private fun limitDetail(which: String): String = when (which) {
    "daily" -> "It starts over at midnight UTC, and the app reconnects then."
    "phones" -> "Close Arakun on one of them. The app tries again in a few minutes."
    else -> "The app tries again in a few minutes."
}

@Composable
private fun BannerLine(
    icon: Int,
    text: String,
    detail: String?,
    tone: Color,
    modifier: Modifier = Modifier,
    action: (@Composable () -> Unit)? = null,
) {
    val c = Palette.current
    Row(
        modifier.fillMaxWidth().card().padding(12.dp),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        BrandIcon(icon, 16.dp, tone, Modifier.padding(top = 2.dp))
        Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(text, style = Type.callout, color = tone)
            detail?.let { Text(it, style = Type.small, color = c.textFaint) }
            action?.invoke()
        }
    }
}

/** "now", "4m", "3h", "2d": the inbox's short ages. */
fun shortAgo(at: Long, now: Long = System.currentTimeMillis()): String {
    val s = maxOf(0L, (now - at) / 1000)
    return when {
        s < 60 -> "now"
        s < 3600 -> "${s / 60}m"
        s < 86400 -> "${s / 3600}h"
        else -> "${s / 86400}d"
    }
}
