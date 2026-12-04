// The design tokens (design/tokens.json, generated into Tokens.kt) as the
// screens use them: the desktop's default theme, Geist and Geist Mono.
// Every screen takes its colors, type and corners from here.
package com.arakun.android.ui

import android.app.UiModeManager
import android.os.Build
import androidx.annotation.DrawableRes
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.LocalTextSelectionColors
import androidx.compose.foundation.text.selection.TextSelectionColors
import androidx.compose.material3.Icon
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.material3.ripple
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import com.arakun.android.R

/**
 * The colors in force: the desktop's default theme from [Tokens], dark or
 * light, with the desktop's high contrast grays when the system asks for them.
 */
@Immutable
data class Palette(
    /** The page background. */
    val ground: Color,
    /** Bottom sheets. */
    val sheet: Color,
    /** Cards, fields and menus. */
    val raised: Color,
    /** Wells and code. */
    val deep: Color,
    /** Rules between rows. */
    val line: Color,
    /** Outlines of cards and controls. */
    val lineStrong: Color,
    val text: Color,
    val textMuted: Color,
    val textSubtle: Color,
    val textFaint: Color,
    /** The one accent, as a fill or a mark. */
    val accent: Color,
    /** Text and icons on an [accent] fill. */
    val onAccent: Color,
    /** The accent as text or a thin line: darker on white so it stays readable. */
    val accentInk: Color,
    val link: Color,
    // Status: state only, always with a word beside it.
    val success: Color,
    val failure: Color,
    val attention: Color,
    val scrim: Color,
    val dark: Boolean,
) {
    companion object {
        val current: Palette
            @Composable @ReadOnlyComposable
            get() = LocalPalette.current
    }
}

private val DarkBook = with(Tokens.Dark) {
    Palette(
        ground = background, sheet = sheet, raised = raised, deep = sunk,
        line = borderSubtle, lineStrong = border,
        text = text, textMuted = textMuted, textSubtle = textSubtle, textFaint = textFaint,
        accent = accent, onAccent = onAccent, accentInk = accentInk, link = link,
        success = success, failure = error, attention = attention, scrim = scrim,
        dark = true,
    )
}

private val LightBook = with(Tokens.Light) {
    Palette(
        ground = background, sheet = sheet, raised = raised, deep = sunk,
        line = borderSubtle, lineStrong = border,
        text = text, textMuted = textMuted, textSubtle = textSubtle, textFaint = textFaint,
        accent = accent, onAccent = onAccent, accentInk = accentInk, link = link,
        success = success, failure = error, attention = attention, scrim = scrim,
        dark = false,
    )
}

private val DarkHighContrast = with(Tokens.HighContrast.Dark) {
    DarkBook.copy(
        line = borderSubtle, lineStrong = border,
        textMuted = textMuted, textSubtle = textSubtle, textFaint = textFaint,
    )
}

private val LightHighContrast = with(Tokens.HighContrast.Light) {
    LightBook.copy(
        line = borderSubtle, lineStrong = border,
        textMuted = textMuted, textSubtle = textSubtle, textFaint = textFaint,
    )
}

internal fun palette(dark: Boolean, highContrast: Boolean): Palette = when {
    dark && highContrast -> DarkHighContrast
    dark -> DarkBook
    highContrast -> LightHighContrast
    else -> LightBook
}

/** The raccoon's own colors, the same on every ground. */
object Brand {
    /** Its eyes. */
    val amber = Tokens.Dark.accent

    /** Its paper fur and its ink, as the brand's marks draw it. */
    val fur = Color(0xFFF1EFE8)
    val furInk = Color(0xFF151515)
}

private val LocalPalette = staticCompositionLocalOf { DarkBook }

val Geist = FontFamily(
    Font(R.font.geist_regular, FontWeight.Normal),
    Font(R.font.geist_medium, FontWeight.Medium),
    Font(R.font.geist_semi_bold, FontWeight.SemiBold),
)

val GeistMono = FontFamily(
    Font(R.font.geist_mono_regular, FontWeight.Normal),
    Font(R.font.geist_mono_medium, FontWeight.Medium),
    // The brand ships no semibold mono; medium stands in.
    Font(R.font.geist_mono_medium, FontWeight.SemiBold),
)

/** Geist, for everything people read. In sp, so it follows the font size setting. */
fun geist(size: TextUnit, weight: FontWeight = FontWeight.Normal) =
    TextStyle(fontFamily = Geist, fontSize = size, fontWeight = weight)

fun geist(size: Float, weight: FontWeight = FontWeight.Normal) = geist(size.sp, weight)

/** Geist Mono, for commands, paths and eyebrows. */
fun mono(size: TextUnit, weight: FontWeight = FontWeight.Normal) =
    TextStyle(fontFamily = GeistMono, fontSize = size, fontWeight = weight)

fun mono(size: Float, weight: FontWeight = FontWeight.Normal) = mono(size.sp, weight)

object Type {
    val body = geist(Tokens.Text.pageBody).copy(lineHeight = 23.sp)
    val callout = geist(Tokens.Text.mSub).copy(lineHeight = 21.sp)
    val small = geist(Tokens.Text.md).copy(lineHeight = 18.sp)
    val caption = geist(Tokens.Text.sm)
    val code = mono(Tokens.Style.mono.size.sp).copy(lineHeight = Tokens.Style.mono.line.sp)

    /** A sheet's or a bar's title. */
    val title = geist(Tokens.Text.mTitle, FontWeight.SemiBold)
}

/** Corners: chips, buttons and inputs, cards, dialogs, bottom sheets. */
object Radius {
    val chip = Tokens.Radius.sm
    val control = Tokens.Radius.md
    val card = Tokens.Radius.lg
    val dialog = Tokens.Radius.xl
    val sheet = Tokens.Radius.mSheet
}

/** The top corners of a bottom sheet. */
val SheetShape = RoundedCornerShape(topStart = Radius.sheet, topEnd = Radius.sheet)

/** The bar at the top of a bottom sheet that drags it. */
@Composable
fun SheetHandle() {
    Box(Modifier.padding(top = 10.dp, bottom = 4.dp).size(36.dp, 4.dp).background(Palette.current.lineStrong, CircleShape))
}

/**
 * Whether the system asks for more contrast (Settings › Accessibility ›
 * Contrast, from Android 14 on). Earlier versions have no setting an app can read.
 */
@Composable
fun rememberHighContrast(): Boolean {
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.UPSIDE_DOWN_CAKE) return false
    val context = LocalContext.current
    val modes = remember(context) { context.getSystemService(UiModeManager::class.java) } ?: return false
    var contrast by remember(modes) { mutableFloatStateOf(modes.contrast) }
    DisposableEffect(modes) {
        val listener = UiModeManager.ContrastChangeListener { contrast = it }
        modes.addContrastChangeListener(context.mainExecutor, listener)
        onDispose { modes.removeContrastChangeListener(listener) }
    }
    return contrast > 0f
}

@Composable
fun ArakunTheme(content: @Composable () -> Unit) {
    val dark = isSystemInDarkTheme()
    val high = rememberHighContrast()
    val p = remember(dark, high) { palette(dark, high) }
    val scheme = if (p.dark) {
        darkColorScheme(
            primary = p.accent, onPrimary = p.onAccent, secondary = p.accentInk, tertiary = p.link,
            background = p.ground, onBackground = p.text, surface = p.ground, onSurface = p.text,
            surfaceVariant = p.raised, onSurfaceVariant = p.textMuted,
            surfaceContainerLowest = p.deep, surfaceContainerLow = p.sheet, surfaceContainer = p.sheet,
            surfaceContainerHigh = p.raised, surfaceContainerHighest = p.raised,
            outline = p.lineStrong, outlineVariant = p.line, error = p.failure, scrim = p.scrim,
        )
    } else {
        lightColorScheme(
            primary = p.accent, onPrimary = p.onAccent, secondary = p.accentInk, tertiary = p.link,
            background = p.ground, onBackground = p.text, surface = p.ground, onSurface = p.text,
            surfaceVariant = p.raised, onSurfaceVariant = p.textMuted,
            surfaceContainerLowest = p.deep, surfaceContainerLow = p.sheet, surfaceContainer = p.sheet,
            surfaceContainerHigh = p.raised, surfaceContainerHighest = p.raised,
            outline = p.lineStrong, outlineVariant = p.line, error = p.failure, scrim = p.scrim,
        )
    }
    val base = Typography()
    val typography = Typography(
        displayLarge = base.displayLarge.copy(fontFamily = Geist),
        displayMedium = base.displayMedium.copy(fontFamily = Geist),
        displaySmall = base.displaySmall.copy(fontFamily = Geist),
        headlineLarge = base.headlineLarge.copy(fontFamily = Geist),
        headlineMedium = base.headlineMedium.copy(fontFamily = Geist),
        headlineSmall = base.headlineSmall.copy(fontFamily = Geist, fontWeight = FontWeight.SemiBold),
        titleLarge = Type.title,
        titleMedium = base.titleMedium.copy(fontFamily = Geist, fontWeight = FontWeight.SemiBold),
        titleSmall = base.titleSmall.copy(fontFamily = Geist),
        bodyLarge = Type.body,
        bodyMedium = Type.callout,
        bodySmall = Type.small,
        labelLarge = geist(Tokens.Text.mSub, FontWeight.Medium),
        labelMedium = geist(Tokens.Text.md, FontWeight.Medium),
        labelSmall = mono(Tokens.Text.xs, FontWeight.Medium),
    )
    CompositionLocalProvider(
        LocalPalette provides p,
        LocalTextSelectionColors provides TextSelectionColors(p.accentInk, p.accent.copy(alpha = 0.3f)),
    ) {
        MaterialTheme(colorScheme = scheme, typography = typography) {
            CompositionLocalProvider(LocalContentColor provides p.text, LocalTextStyle provides Type.body, content = content)
        }
    }
}

/** One of the brand's line icons (assets/icons, made vectors by android/tools/vectors.py). */
@Composable
fun BrandIcon(@DrawableRes id: Int, size: Dp, tint: Color, modifier: Modifier = Modifier) {
    Icon(painterResource(id), contentDescription = null, tint = tint, modifier = modifier.size(size))
}

/** The uppercase mono label over a group: faint, tracked +8%. */
@Composable
fun Eyebrow(text: String, color: Color = Palette.current.textFaint) {
    Text(
        text.uppercase(),
        style = mono(Tokens.Text.xs, FontWeight.Medium).copy(letterSpacing = 0.08.em),
        color = color,
    )
}

/** A card on the ground: raised, with a hairline. */
fun Modifier.card(fill: Color, stroke: Color, radius: Dp = Radius.card): Modifier {
    val shape = RoundedCornerShape(radius)
    return this.clip(shape).background(fill, shape).border(BorderStroke(1.dp, stroke), shape)
}

@Composable
fun Modifier.card(): Modifier {
    val c = Palette.current
    return card(c.raised, c.line)
}

/** The one primary action of a screen: an accent fill with ink text. */
@Composable
fun PrimaryButton(
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    /** As tall as an outline button, for a row of them. */
    compact: Boolean = false,
    content: @Composable RowScope.() -> Unit,
) {
    val c = Palette.current
    val source = remember { MutableInteractionSource() }
    val pressed by source.collectIsPressedAsState()
    val shape = RoundedCornerShape(Radius.control)
    Row(
        modifier
            .defaultMinSize(minHeight = if (compact) 40.dp else 48.dp)
            .alpha(if (!enabled) 0.4f else if (pressed) 0.85f else 1f)
            .clip(shape)
            .background(c.accent, shape)
            .clickable(source, ripple(color = c.onAccent), enabled = enabled, role = Role.Button, onClick = onClick)
            .padding(horizontal = if (compact) 14.dp else 18.dp),
        horizontalArrangement = Arrangement.spacedBy(10.dp, Alignment.CenterHorizontally),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        CompositionLocalProvider(
            LocalContentColor provides c.onAccent,
            LocalTextStyle provides geist(if (compact) 15f else 16f, FontWeight.SemiBold),
        ) { content() }
    }
}

/** Everything else that is a button: an outline on the ground. */
@Composable
fun OutlineButton(
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    tone: Color = Palette.current.text,
    content: @Composable RowScope.() -> Unit,
) {
    val c = Palette.current
    val source = remember { MutableInteractionSource() }
    val pressed by source.collectIsPressedAsState()
    val shape = RoundedCornerShape(Radius.control)
    Row(
        modifier
            .defaultMinSize(minHeight = 40.dp)
            .alpha(if (enabled) 1f else 0.4f)
            .clip(shape)
            .background(c.raised, shape)
            .then(if (pressed) Modifier.background(c.lineStrong, shape) else Modifier)
            .border(1.dp, c.lineStrong, shape)
            .clickable(source, ripple(color = tone), enabled = enabled, role = Role.Button, onClick = onClick)
            .padding(horizontal = 14.dp),
        horizontalArrangement = Arrangement.spacedBy(6.dp, Alignment.CenterHorizontally),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        CompositionLocalProvider(LocalContentColor provides tone, LocalTextStyle provides geist(15f, FontWeight.Medium)) {
            content()
        }
    }
}

@Composable
fun OutlineButton(text: String, onClick: () -> Unit, modifier: Modifier = Modifier, enabled: Boolean = true, tone: Color = Palette.current.text) {
    OutlineButton(onClick, modifier, enabled, tone) { Text(text, maxLines = 1) }
}

/** A plain clickable with no ripple, for rows that show their own pressed state. */
@Composable
fun Modifier.tap(enabled: Boolean = true, role: Role = Role.Button, onClick: () -> Unit): Modifier =
    clickable(remember { MutableInteractionSource() }, ripple(), enabled = enabled, role = role, onClick = onClick)

val ZeroPadding = PaddingValues(0.dp)

@Composable
fun Centered(modifier: Modifier = Modifier, content: @Composable () -> Unit) {
    Box(modifier, contentAlignment = Alignment.Center) { content() }
}

/**
 * A text field on the brand: the caller draws its box, this draws the
 * placeholder, the accent cursor and anything beside the text.
 */
@Composable
fun Field(
    state: androidx.compose.foundation.text.input.TextFieldState,
    placeholder: String,
    modifier: Modifier = Modifier,
    style: TextStyle = Type.callout,
    lines: androidx.compose.foundation.text.input.TextFieldLineLimits =
        androidx.compose.foundation.text.input.TextFieldLineLimits.SingleLine,
    keyboardOptions: androidx.compose.foundation.text.KeyboardOptions =
        androidx.compose.foundation.text.KeyboardOptions.Default,
    onAction: (() -> Unit)? = null,
    enabled: Boolean = true,
    padding: PaddingValues = PaddingValues(horizontal = 12.dp, vertical = 10.dp),
    leading: @Composable () -> Unit = {},
    trailing: @Composable () -> Unit = {},
) {
    val c = Palette.current
    androidx.compose.foundation.text.BasicTextField(
        state = state,
        modifier = modifier,
        enabled = enabled,
        textStyle = style.copy(color = c.text),
        keyboardOptions = keyboardOptions,
        onKeyboardAction = onAction?.let { act -> androidx.compose.foundation.text.input.KeyboardActionHandler { act() } },
        lineLimits = lines,
        cursorBrush = androidx.compose.ui.graphics.SolidColor(c.accentInk),
        decorator = { inner ->
            Row(
                Modifier.padding(padding),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = if (lines == androidx.compose.foundation.text.input.TextFieldLineLimits.SingleLine) {
                    Alignment.CenterVertically
                } else {
                    Alignment.Top
                },
            ) {
                leading()
                Box(Modifier.weight(1f)) {
                    if (state.text.isEmpty()) Text(placeholder, style = style, color = c.textFaint, maxLines = 1)
                    inner()
                }
                trailing()
            }
        },
    )
}
