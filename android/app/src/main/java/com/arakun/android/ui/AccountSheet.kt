package com.arakun.android.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.arakun.android.AppModel
import com.arakun.android.R
import com.arakun.android.Telemetry
import com.arakun.kit.Account

/**
 * What the account button opens: who is signed in, the account's computers,
 * then Plan limits, Settings, Reconnect and crash reports. Plan limits and
 * Reconnect are for the computer open, so the list of computers has neither.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun AccountSheet(model: AppModel, onDismiss: () -> Unit, onLimits: () -> Unit, onSettings: () -> Unit) {
    val c = Palette.current
    val sheet = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    val now = rememberNow(30_000)
    val open = model.machine
    // Read again here, so a computer signed in since shows up.
    LaunchedEffect(Unit) { if (open != null) model.loadAccount() }
    LaunchedEffect(model.account) { if (model.account == null) onDismiss() }

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheet,
        containerColor = c.sheet,
        shape = SheetShape,
        dragHandle = { SheetHandle() },
    ) {
        Column(
            Modifier.navigationBarsPadding().verticalScroll(rememberScrollState()).padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(24.dp),
        ) {
            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text("Account", style = Type.title)
                val login = model.me?.login ?: model.account?.login
                if (login != null) {
                    val via = if (Account.isEmailLogin(login)) "email" else "GitHub"
                    Text("Signed in with $via as $login", style = Type.callout, color = c.textMuted)
                }
            }

            if (open != null && model.machines.isNotEmpty()) {
                Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Eyebrow("Computers")
                    Column(Modifier.fillMaxWidth().card()) {
                        model.machines.forEachIndexed { i, m ->
                            if (i > 0) Rule(48)
                            MachineRow(m, now, current = m.label == open.label) {
                                onDismiss()
                                if (m.label != open.label) model.pick(m)
                            }
                        }
                        Rule(48)
                        // The list of computers also has the shared artifacts and the operator's notices.
                        MenuRow(R.drawable.ic_computer, "All computers") {
                            onDismiss()
                            model.leaveMachine()
                        }
                    }
                }
            }

            Column(Modifier.fillMaxWidth().card()) {
                if (open != null) {
                    MenuRow(R.drawable.ic_gauge, "Plan limits") {
                        onDismiss()
                        onLimits()
                    }
                    Rule(48)
                }
                MenuRow(R.drawable.ic_settings01, "Settings") {
                    onDismiss()
                    onSettings()
                }
                if (open != null) {
                    Rule(48)
                    MenuRow(R.drawable.ic_refresh01, "Reconnect") {
                        onDismiss()
                        model.reconnectNow()
                    }
                }
                Telemetry.crashes?.let { on ->
                    Rule(14)
                    SwitchRow(
                        "Send crash reports",
                        "The error and where it happened, never your sessions, prompts or code.",
                        on,
                    ) { Telemetry.answer(it) }
                }
            }
        }
    }
}

/** A rule between the rows of a card, from `start` dp in. */
@Composable
private fun Rule(start: Int) {
    Box(Modifier.padding(start = start.dp).fillMaxWidth().height(1.dp).background(Palette.current.line))
}

/** A row of the sheet that does one thing. */
@Composable
private fun MenuRow(icon: Int, title: String, onClick: () -> Unit) {
    val c = Palette.current
    Row(
        Modifier
            .fillMaxWidth()
            .heightIn(min = 52.dp)
            .tap(onClick = onClick)
            .padding(horizontal = 14.dp, vertical = 12.dp),
        horizontalArrangement = Arrangement.spacedBy(14.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        BrandIcon(icon, 20.dp, c.textMuted)
        Text(title, style = geist(Tokens.Text.mSub, FontWeight.Medium))
    }
}
