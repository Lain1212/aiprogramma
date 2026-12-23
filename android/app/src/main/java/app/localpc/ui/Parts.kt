package app.localpc.ui

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.ripple
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay

@Composable
fun Glyph(icon: ImageVector, size: Dp = 20.dp, tint: Color = shades.text, name: String? = null, modifier: Modifier = Modifier) =
    Icon(icon, name, modifier.size(size), tint)

/** Кнопка-значок. Площадь нажатия всегда не меньше 44 dp. */
@Composable
fun Touch(
    icon: ImageVector,
    name: String,
    modifier: Modifier = Modifier,
    size: Dp = 22.dp,
    tint: Color = shades.text,
    fill: Color = Color.Transparent,
    enabled: Boolean = true,
    onClick: () -> Unit,
) {
    Box(
        modifier
            .size(44.dp)
            .clip(CircleShape)
            .background(fill)
            .clickable(enabled = enabled, role = Role.Button, onClickLabel = name, onClick = onClick)
            .alpha(if (enabled) 1f else .4f),
        contentAlignment = Alignment.Center,
    ) { Glyph(icon, size, tint, name) }
}

fun Context.copy(text: String) =
    getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("LocalPC Agent", text))

/** Копирует и на миг показывает галочку. */
@Composable
fun Copier(text: String, name: String = "Скопировать") {
    val context = LocalContext.current
    var done by remember { mutableStateOf(false) }
    LaunchedEffect(done) {
        if (done) {
            delay(1500)
            done = false
        }
    }
    Touch(
        if (done) Icons.Check else Icons.Copy,
        name,
        size = 17.dp,
        tint = if (done) shades.good else shades.weak,
    ) {
        context.copy(text)
        done = true
    }
}

@Composable
fun Wide(
    text: String,
    modifier: Modifier = Modifier,
    fill: Color = shades.accent,
    ink: Color = shades.onAccent,
    edge: Color = Color.Transparent,
    enabled: Boolean = true,
    icon: ImageVector? = null,
    onClick: () -> Unit,
) {
    val shape = RoundedCornerShape(14.dp)
    Row(
        modifier
            .defaultMinSize(minHeight = 48.dp)
            .clip(shape)
            .background(fill)
            .border(1.dp, edge, shape)
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick)
            .alpha(if (enabled) 1f else .5f)
            .padding(horizontal = 18.dp, vertical = 12.dp),
        horizontalArrangement = Arrangement.spacedBy(9.dp, Alignment.CenterHorizontally),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        icon?.let { Glyph(it, 19.dp, ink) }
        Text(text, style = Type.label, color = ink, textAlign = TextAlign.Center)
    }
}

@Composable
fun Second(text: String, modifier: Modifier = Modifier, icon: ImageVector? = null, enabled: Boolean = true, onClick: () -> Unit) =
    Wide(text, modifier, Color.Transparent, shades.text, shades.line, enabled, icon, onClick)

/** Черта слева от вложенного: цитаты, хода работы. */
fun Modifier.rail(color: Color, width: Dp) = drawBehind {
    val x = width.toPx() / 2
    drawLine(color, Offset(x, x), Offset(x, size.height - x), width.toPx(), StrokeCap.Round)
}

/** Строка меню или списка. */
@Composable
fun Entry(
    title: String,
    modifier: Modifier = Modifier,
    icon: ImageVector? = null,
    about: String = "",
    tint: Color = shades.text,
    shape: Shape = RoundedCornerShape(12.dp),
    fill: Color = Color.Transparent,
    onClick: (() -> Unit)? = null,
    end: @Composable RowScope.() -> Unit = {},
) {
    Row(
        modifier
            .fillMaxWidth()
            .clip(shape)
            .background(fill)
            .then(if (onClick == null) Modifier else Modifier.clickable(role = Role.Button, onClick = onClick))
            .heightIn(min = 48.dp)
            .padding(horizontal = 12.dp, vertical = 9.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        icon?.let { Glyph(it, 21.dp, if (tint == shades.text) shades.weak else tint) }
        Column(Modifier.weight(1f)) {
            Text(title, style = Type.body, color = tint)
            if (about.isNotEmpty()) Text(about, style = Type.small, color = shades.weak)
        }
        end()
    }
}

@Composable
fun Turn(title: String, about: String, on: Boolean, change: (Boolean) -> Unit) {
    val touch = remember { MutableInteractionSource() }
    Row(
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(12.dp))
            .toggleable(on, touch, ripple(), role = Role.Switch, onValueChange = change)
            .padding(horizontal = 12.dp, vertical = 10.dp),
        horizontalArrangement = Arrangement.spacedBy(16.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(title, style = Type.body)
            Text(about, style = Type.small, color = shades.weak)
        }
        Switch(
            on,
            null,
            colors = SwitchDefaults.colors(
                checkedTrackColor = shades.accent,
                checkedThumbColor = shades.onAccent,
                uncheckedTrackColor = shades.hover,
                uncheckedThumbColor = shades.weak,
                uncheckedBorderColor = shades.line,
            ),
        )
    }
}

/** Выбор одного из нескольких. */
@Composable
fun <T> Pills(options: List<Pair<T, String>>, chosen: T, modifier: Modifier = Modifier, choose: (T) -> Unit) {
    Row(
        modifier.fillMaxWidth().clip(RoundedCornerShape(14.dp)).background(shades.raised).padding(4.dp),
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        for ((value, name) in options) {
            val on = value == chosen
            Box(
                Modifier
                    .weight(1f)
                    .heightIn(min = 40.dp)
                    .clip(RoundedCornerShape(10.dp))
                    .background(if (on) (if (shades.dark) shades.line else shades.field) else Color.Transparent)
                    .clickable(role = Role.RadioButton) { choose(value) }
                    .padding(horizontal = 6.dp, vertical = 9.dp),
                contentAlignment = Alignment.Center,
            ) {
                Text(name, style = Type.label, color = if (on) shades.text else shades.weak, maxLines = 1)
            }
        }
    }
}
