package com.arakun.android.ui

import android.annotation.SuppressLint
import android.content.ActivityNotFoundException
import android.content.Intent
import android.webkit.WebResourceRequest
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.key
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import com.arakun.android.AppModel
import com.arakun.android.OpenArtifact
import com.arakun.android.R

/** Opens a tool row's artifact page by its file name; null where none can be opened. */
val LocalOpenArtifact = compositionLocalOf<((String) -> Unit)?> { null }

/** An artifact page over everything, with its title and a close button. */
@Composable
fun ArtifactView(model: AppModel, open: OpenArtifact, onClose: () -> Unit) {
    val c = Palette.current
    // Asked when it opens and again when the link comes back: a request sent offline is dropped.
    LaunchedEffect(open.ask, model.canSend) { model.loadArtifact() }
    Dialog(onClose, DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false)) {
        Column(Modifier.fillMaxSize().background(c.ground)) {
            Box(
                Modifier
                    .fillMaxWidth()
                    .statusBarsPadding()
                    .drawWithContent {
                        drawContent()
                        drawLine(c.line, Offset(0f, size.height), Offset(size.width, size.height), 1.dp.toPx())
                    }
                    .height(56.dp),
            ) {
                Box(Modifier.align(Alignment.CenterStart).padding(start = 4.dp)) {
                    IconTap(R.drawable.ic_cancel01, "Close", c.text, onClick = onClose)
                }
                Column(
                    Modifier.align(Alignment.Center).fillMaxWidth().padding(horizontal = 56.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(2.dp),
                ) {
                    Text(
                        open.page?.title ?: open.name.removeSuffix(".html"),
                        style = geist(15f, FontWeight.SemiBold),
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Text(open.name, style = mono(11f), color = c.textMuted, maxLines = 1, overflow = TextOverflow.MiddleEllipsis)
                }
            }
            val page = open.page
            val html = page?.html
            when {
                page == null -> Waiting(model, "Reading the artifact")
                html == null -> Row(
                    Modifier.fillMaxWidth().padding(horizontal = 24.dp, vertical = 40.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    BrandIcon(R.drawable.ic_alert_circle, 15.dp, c.failure, Modifier.padding(top = 2.dp))
                    Text(page.error ?: "", style = Type.callout, color = c.textMuted)
                }
                // A new page is a new view, so nothing of the last one stays.
                else -> key(html) {
                    PageView(html, c.ground.toArgb(), Modifier.fillMaxSize().navigationBarsPadding())
                }
            }
        }
    }
}

/**
 * The page in a WebView that reaches nothing of the phone's: no files, no
 * content providers, no bridge to the app. Pages run scripts, so JavaScript is on.
 */
@SuppressLint("SetJavaScriptEnabled")
@Suppress("DEPRECATION")
@Composable
private fun PageView(html: String, ground: Int, modifier: Modifier) {
    AndroidView(
        factory = { context ->
            WebView(context).apply {
                setBackgroundColor(ground)
                settings.javaScriptEnabled = true
                settings.allowFileAccess = false
                settings.allowContentAccess = false
                // A no-op from Android 8 on, which is all the app runs on; kept to say so.
                settings.saveFormData = false
                settings.setGeolocationEnabled(false)
                webViewClient = PageClient
                loadDataWithBaseURL(null, html, "text/html", "utf-8", null)
            }
        },
        onRelease = { it.destroy() },
        modifier = modifier,
    )
}

/** Keeps the page where it is: a web link goes to the browser, anything else nowhere. */
private object PageClient : WebViewClient() {
    override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
        val url = request.url
        // A link to a place on the page itself moves within it.
        if (url.fragment != null && url.toString().substringBefore('#') == view.url?.substringBefore('#')) return false
        // Only a tap opens the browser, so a script cannot keep opening it.
        if (request.isForMainFrame && request.hasGesture() && url.scheme in setOf("http", "https")) {
            try {
                view.context.startActivity(Intent(Intent.ACTION_VIEW, url).addCategory(Intent.CATEGORY_BROWSABLE))
            } catch (_: ActivityNotFoundException) {
                // No browser: the link goes nowhere.
            }
        }
        return true
    }
}
