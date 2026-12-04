package com.arakun.android.ui

import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.EnterTransition
import androidx.compose.animation.ExitTransition
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.text.font.FontWeight
import com.arakun.android.AppModel
import com.arakun.android.Telemetry

/**
 * Sign-in until there is a session, then the account's computers, then the
 * inbox of the one picked, and a session over it.
 */
@Composable
fun Root(model: AppModel) {
    val c = Palette.current
    Box(Modifier.fillMaxSize().background(c.ground)) {
        val demo = model.demo
        when {
            demo?.moods == true -> MoodGallery()
            model.account == null -> SignInScreen(model)
            model.machine == null -> MachinesScreen(model)
            else -> {
                val open = model.session?.id
                val still = rememberStill()
                val focus = LocalFocusManager.current
                // The list's search field would otherwise keep the keyboard, and the
                // text typed, under the session.
                LaunchedEffect(open) { if (open != null) focus.clearFocus() }
                // The list stays under the session, so Back finds it as it was.
                Box(Modifier.fillMaxSize().then(if (open != null) Modifier.clearAndSetSemantics {} else Modifier)) {
                    InboxScreen(model)
                }
                AnimatedContent(
                    targetState = open,
                    modifier = Modifier.fillMaxSize(),
                    transitionSpec = {
                        when {
                            still -> EnterTransition.None togetherWith ExitTransition.None
                            targetState != null ->
                                (slideInHorizontally(tween(Tokens.Motion.slow)) { it / 3 } + fadeIn(tween(Tokens.Motion.base))) togetherWith
                                    fadeOut(tween(Tokens.Motion.fast))
                            else ->
                                fadeIn(tween(Tokens.Motion.base)) togetherWith
                                    (slideOutHorizontally(tween(Tokens.Motion.slow)) { it / 3 } + fadeOut(tween(Tokens.Motion.base)))
                        }
                    },
                    label = "session",
                ) { id ->
                    if (id != null) {
                        // Nothing under the session takes a tap meant for it.
                        Box(Modifier.fillMaxSize().pointerInput(Unit) {}) { SessionScreen(model, id) }
                    }
                }
                BackHandler(enabled = open != null) { model.close() }
            }
        }
        // Asked once, as the desktop asks on first launch; the account sheet changes it.
        if (Telemetry.asking && model.demo == null) {
            AlertDialog(
                onDismissRequest = {},
                title = { Text("Send crash reports?", style = geist(18f, FontWeight.SemiBold)) },
                text = {
                    Text(
                        "They tell us what breaks. A report holds the error and where it happened, never your " +
                            "sessions, prompts or code. Nothing is sent unless you say yes. Change it any time " +
                            "under the account button.",
                        style = Type.callout,
                        color = c.textMuted,
                    )
                },
                confirmButton = {
                    TextButton(onClick = { Telemetry.answer(true) }) {
                        Text("Send reports", color = c.accentInk, style = geist(15f, FontWeight.Medium))
                    }
                },
                dismissButton = {
                    TextButton(onClick = { Telemetry.answer(false) }) {
                        Text("Don't send", color = c.textMuted, style = geist(15f, FontWeight.Medium))
                    }
                },
                containerColor = c.raised,
            )
        }
        model.directLink?.let { link ->
            val uris = LocalUriHandler.current
            AlertDialog(
                onDismissRequest = model::answerDirectLink,
                title = { Text("Open ${link.host} in the browser?", style = geist(18f, FontWeight.SemiBold)) },
                text = {
                    Text(
                        "This link is to a computer's own page on Same Wi-Fi or Tailscale. The page pairs this phone " +
                            "in the browser. Only go on if Arakun on your own computer showed it.",
                        style = Type.callout,
                        color = c.textMuted,
                    )
                },
                confirmButton = {
                    TextButton(onClick = {
                        model.answerDirectLink()
                        // A phone with no browser throws; there is nothing else to open it with.
                        runCatching { uris.openUri(link.url) }
                    }) { Text("Open", color = c.accentInk, style = geist(15f, FontWeight.Medium)) }
                },
                dismissButton = {
                    TextButton(onClick = model::answerDirectLink) {
                        Text("Cancel", color = c.textMuted, style = geist(15f, FontWeight.Medium))
                    }
                },
                containerColor = c.raised,
            )
        }
        model.notice?.let { text ->
            AlertDialog(
                onDismissRequest = { model.notice = null },
                confirmButton = { TextButton(onClick = { model.notice = null }) { Text("OK", color = c.accentInk) } },
                title = { Text("Arakun", style = geist(18f, FontWeight.SemiBold)) },
                text = { Text(text, style = Type.callout, color = c.textMuted) },
                containerColor = c.raised,
            )
        }
    }
}
