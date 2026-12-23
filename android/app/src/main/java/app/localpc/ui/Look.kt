@file:OptIn(ExperimentalTextApi::class)

package app.localpc.ui

import android.app.Activity
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.text.selection.LocalTextSelectionColors
import androidx.compose.foundation.text.selection.TextSelectionColors
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.text.ExperimentalTextApi
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontVariation
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.sp
import androidx.core.view.WindowCompat
import app.localpc.R
import app.localpc.data.Look

/** Те же цвета, что у компьютерного приложения (src/app/theme.rs). */
@Immutable
data class Shades(
    val back: Color,
    val side: Color,
    val raised: Color,
    val field: Color,
    val hover: Color,
    val line: Color,
    val text: Color,
    val weak: Color,
    val accent: Color,
    val onAccent: Color,
    val good: Color,
    val bad: Color,
    val link: Color,
    val dark: Boolean,
)

private val Night = Shades(
    back = Color(0xFF262624),
    side = Color(0xFF1F1E1D),
    raised = Color(0xFF30302E),
    field = Color(0xFF30302E),
    hover = Color(0xFF3B3A37),
    line = Color(0xFF43423E),
    text = Color(0xFFF0EEE6),
    weak = Color(0xFFAAA79C),
    accent = Color(0xFFC96442),
    onAccent = Color.White,
    good = Color(0xFF86BD8F),
    bad = Color(0xFFE88571),
    link = Color(0xFF8FB4E0),
    dark = true,
)

private val Day = Shades(
    back = Color(0xFFFAF9F5),
    side = Color(0xFFF2F0E8),
    raised = Color(0xFFEEEBE1),
    field = Color.White,
    hover = Color(0xFFE3DFD2),
    line = Color(0xFFD9D5C8),
    text = Color(0xFF262521),
    weak = Color(0xFF6B6860),
    accent = Color(0xFFC15F3C),
    onAccent = Color.White,
    good = Color(0xFF2F7D46),
    bad = Color(0xFFB8412C),
    link = Color(0xFF245FAE),
    dark = false,
)

private val LocalShades = staticCompositionLocalOf { Day }

val shades: Shades
    @Composable get() = LocalShades.current

private fun weighed(file: Int, weight: Int, style: FontStyle = FontStyle.Normal) = Font(
    file,
    FontWeight(weight),
    style,
    variationSettings = FontVariation.Settings(FontVariation.weight(weight)),
)

private val Onest = FontFamily(weighed(R.font.onest, 400), weighed(R.font.onest, 500), weighed(R.font.onest, 600))

private val Serif = FontFamily(
    weighed(R.font.serif, 400),
    weighed(R.font.serif, 500),
    weighed(R.font.serif, 650),
    weighed(R.font.serif_italic, 400, FontStyle.Italic),
    weighed(R.font.serif_italic, 650, FontStyle.Italic),
)

val Mono = FontFamily(weighed(R.font.mono, 400), weighed(R.font.mono, 600))

object Type {
    val hello = TextStyle(fontFamily = Serif, fontWeight = FontWeight(400), fontSize = 32.sp, lineHeight = 38.sp, letterSpacing = (-0.4).sp)
    val title = TextStyle(fontFamily = Serif, fontWeight = FontWeight(500), fontSize = 22.sp, lineHeight = 28.sp)
    val answer = TextStyle(fontFamily = Serif, fontWeight = FontWeight(400), fontSize = 17.5.sp, lineHeight = 27.sp)
    val body = TextStyle(fontFamily = Onest, fontWeight = FontWeight(400), fontSize = 16.sp, lineHeight = 23.sp)
    val label = TextStyle(fontFamily = Onest, fontWeight = FontWeight(500), fontSize = 15.sp, lineHeight = 20.sp)
    val small = TextStyle(fontFamily = Onest, fontWeight = FontWeight(400), fontSize = 13.5.sp, lineHeight = 19.sp)
    val code = TextStyle(fontFamily = Mono, fontWeight = FontWeight(400), fontSize = 13.sp, lineHeight = 20.sp)
}

@Composable
fun Dressed(look: Look, content: @Composable () -> Unit) {
    val dark = when (look) {
        Look.Auto -> isSystemInDarkTheme()
        Look.Light -> false
        Look.Dark -> true
    }
    val c = if (dark) Night else Day
    val scheme = (if (dark) darkColorScheme() else lightColorScheme()).copy(
        primary = c.accent,
        onPrimary = c.onAccent,
        background = c.back,
        onBackground = c.text,
        surface = c.back,
        onSurface = c.text,
        onSurfaceVariant = c.weak,
        surfaceContainer = c.raised,
        surfaceContainerLow = c.side,
        surfaceContainerHigh = c.raised,
        surfaceContainerHighest = c.hover,
        surfaceTint = Color.Transparent,
        outline = c.line,
        outlineVariant = c.line,
        error = c.bad,
        secondaryContainer = c.hover,
        onSecondaryContainer = c.text,
    )
    val window = (LocalView.current.context as? Activity)?.window
    if (window != null) {
        SideEffect {
            val bars = WindowCompat.getInsetsController(window, window.decorView)
            bars.isAppearanceLightStatusBars = !dark
            bars.isAppearanceLightNavigationBars = !dark
        }
    }
    MaterialTheme(colorScheme = scheme) {
        CompositionLocalProvider(
            LocalShades provides c,
            LocalContentColor provides c.text,
            LocalTextSelectionColors provides TextSelectionColors(c.accent, c.accent.copy(alpha = .28f)),
            content = content,
        )
    }
}

/** Кольцо сингулярности. Крутится, пока помощник думает. */
@Composable
fun Singularity(size: Dp, modifier: Modifier = Modifier, turning: Boolean = true) {
    val turn = if (turning) {
        val spin by rememberInfiniteTransition(label = "spin").animateFloat(
            initialValue = 0f,
            targetValue = 360f,
            animationSpec = infiniteRepeatable(tween(1800, easing = LinearEasing)),
            label = "turn",
        )
        spin
    } else {
        40f
    }
    val violet = if (shades.dark) Color(0xFFB07CFF) else Color(0xFF7A35E0)
    Canvas(modifier.size(size)) {
        val thick = this.size.minDimension * .11f
        val radius = this.size.minDimension * .33f
        rotate(turn) {
            val glow = Brush.sweepGradient(listOf(violet.copy(alpha = .12f), violet, violet.copy(alpha = .12f)), center)
            drawCircle(glow, radius, style = Stroke(thick))
        }
        rotate(18f) {
            val wide = Size(this.size.width * .98f, this.size.height * .30f)
            val corner = Offset(center.x - wide.width / 2, center.y - wide.height / 2)
            drawArc(violet, 8f, 164f, false, corner, wide, style = Stroke(thick * .8f, cap = StrokeCap.Round))
        }
    }
}
