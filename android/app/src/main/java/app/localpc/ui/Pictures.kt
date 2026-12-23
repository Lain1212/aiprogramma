package app.localpc.ui

import android.graphics.Bitmap
import androidx.compose.animation.Crossfade
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.calculateCentroid
import androidx.compose.foundation.gestures.calculatePan
import androidx.compose.foundation.gestures.calculateZoom
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChanged
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import app.localpc.Session
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** Картинка из чата. Хранится на компьютере, телефон берёт её по имени. */
@Composable
fun Picture(session: Session, name: String, side: Dp, modifier: Modifier = Modifier, open: (String) -> Unit) {
    val picture by produceState<Bitmap?>(null, name) { value = session.picture(name) }
    Crossfade(
        picture,
        modifier.size(side).clip(RoundedCornerShape(14.dp)).background(shades.raised).clickable { open(name) },
        label = "picture",
    ) { ready ->
        if (ready == null) {
            Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) { Glyph(Icons.Image, 22.dp, shades.weak) }
        } else {
            Image(ready.asImageBitmap(), "Картинка", Modifier.fillMaxSize(), contentScale = ContentScale.Crop)
        }
    }
}

@Composable
fun PictureViewer(session: Session, name: String, close: () -> Unit) {
    val picture by produceState<Bitmap?>(null, name) { value = session.picture(name) }
    Dark(close) { picture?.let { Zoomed(it, close) } ?: Singularity(44.dp, Modifier.align(Alignment.Center)) }
}

/** Экран компьютера. Обновляется сам, пока открыт. */
@Composable
fun ScreenViewer(session: Session, ask: (ByteArray) -> Unit, close: () -> Unit) {
    var bytes by remember { mutableStateOf<ByteArray?>(null) }
    var picture by remember { mutableStateOf<Bitmap?>(null) }
    LaunchedEffect(Unit) {
        while (true) {
            val fresh = session.screen()
            if (fresh == null) {
                if (picture == null) return@LaunchedEffect close()
            } else {
                picture = withContext(Dispatchers.Default) { decode(fresh) } ?: picture
                bytes = fresh
            }
            delay(1500)
        }
    }
    Dark(close) {
        picture?.let { Zoomed(it, null) } ?: Singularity(44.dp, Modifier.align(Alignment.Center))
        Row(
            Modifier.align(Alignment.BottomCenter).fillMaxWidth().safeDrawingPadding().padding(16.dp),
            horizontalArrangement = Arrangement.Center,
        ) {
            Wide("Спросить об этом", enabled = bytes != null, icon = Icons.ChatCircle) { bytes?.let(ask) }
        }
    }
}

@Composable
private fun Dark(close: () -> Unit, content: @Composable BoxScope.() -> Unit) {
    Box(Modifier.fillMaxSize().background(Color.Black)) {
        content()
        Touch(
            Icons.X,
            "Закрыть",
            Modifier.align(Alignment.TopEnd).safeDrawingPadding().padding(8.dp),
            tint = Color.White,
            fill = Color.Black.copy(alpha = .5f),
            onClick = close,
        )
    }
}

/** Два пальца приближают, двойное касание приближает и возвращает. */
@Composable
private fun Zoomed(picture: Bitmap, tap: (() -> Unit)?) {
    var scale by remember { mutableFloatStateOf(1f) }
    var shift by remember { mutableStateOf(Offset.Zero) }
    val scope = rememberCoroutineScope()
    fun bounded(at: Offset, width: Float, height: Float): Offset {
        val (x, y) = width * (scale - 1) / 2 to height * (scale - 1) / 2
        return Offset(at.x.coerceIn(-x, x), at.y.coerceIn(-y, y))
    }
    Image(
        picture.asImageBitmap(),
        "Картинка",
        Modifier
            .fillMaxSize()
            .pointerInput(Unit) {
                detectTapGestures(
                    onDoubleTap = { at ->
                        val middle = Offset(size.width / 2f, size.height / 2f)
                        scale = if (scale > 1.2f) 1f else 3f
                        val target = if (scale == 1f) Offset.Zero else (middle - at) * (scale - 1)
                        shift = bounded(target, size.width.toFloat(), size.height.toFloat())
                    },
                    onTap = { tap?.let { scope.launch { it() } } },
                )
            }
            .pointerInput(Unit) {
                awaitEachGesture {
                    awaitFirstDown(requireUnconsumed = false)
                    do {
                        val event = awaitPointerEvent()
                        val zoom = event.calculateZoom()
                        val pan = event.calculatePan()
                        if (scale > 1f || zoom != 1f) {
                            val middle = Offset(size.width / 2f, size.height / 2f)
                            val center = event.calculateCentroid().takeIf { it != Offset.Unspecified } ?: middle
                            val before = scale
                            scale = (scale * zoom).coerceIn(1f, 8f)
                            val rate = scale / before
                            val next = (shift - (center - middle)) * rate + (center - middle) + pan
                            shift = bounded(next, size.width.toFloat(), size.height.toFloat())
                            event.changes.forEach { if (it.positionChanged()) it.consume() }
                        }
                    } while (event.changes.any { it.pressed })
                }
            }
            .graphicsLayer {
                scaleX = scale
                scaleY = scale
                translationX = shift.x
                translationY = shift.y
            },
        contentScale = ContentScale.Fit,
    )
}
