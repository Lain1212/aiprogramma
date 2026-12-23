package app.localpc.ui

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.provider.Settings
import android.util.Size
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts.RequestPermission
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.ImageProxy
import androidx.camera.core.resolutionselector.ResolutionSelector
import androidx.camera.core.resolutionselector.ResolutionStrategy
import androidx.camera.view.CameraController
import androidx.camera.view.LifecycleCameraController
import androidx.camera.view.PreviewView
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.ContextCompat
import androidx.lifecycle.compose.LocalLifecycleOwner
import app.localpc.R
import app.localpc.Session
import app.localpc.View
import com.google.zxing.BinaryBitmap
import com.google.zxing.PlanarYUVLuminanceSource
import com.google.zxing.ReaderException
import com.google.zxing.common.HybridBinarizer
import com.google.zxing.qrcode.QRCodeReader
import java.util.concurrent.Executors
import androidx.compose.ui.geometry.Size as Area

/** Первый запуск: телефон ещё не знает своего компьютера. */
@Composable
fun Welcome(session: Session, view: View) {
    val context = LocalContext.current
    var scanning by rememberSaveable { mutableStateOf(false) }
    var refused by rememberSaveable { mutableStateOf(false) }
    val camera = rememberLauncherForActivityResult(RequestPermission()) { yes ->
        scanning = yes
        refused = !yes
    }
    Column(
        Modifier.fillMaxSize().background(shades.back).safeDrawingPadding().verticalScroll(rememberScrollState()).padding(horizontal = 28.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Spacer(Modifier.height(56.dp))
        Box(Modifier.size(104.dp).clip(RoundedCornerShape(26.dp)).background(Color.Black)) {
            Image(painterResource(R.drawable.launcher), null, Modifier.fillMaxSize().graphicsLayer(1.45f, 1.45f), contentScale = ContentScale.Crop)
        }
        Spacer(Modifier.height(28.dp))
        Text("Компьютер под рукой, даже когда вы в кровати", style = Type.hello, textAlign = TextAlign.Center)
        Spacer(Modifier.height(14.dp))
        Text(
            "Пишете с телефона, а думает и работает ваш компьютер.",
            style = Type.body,
            color = shades.weak,
            textAlign = TextAlign.Center,
        )
        if (session.draft.shared && !session.draft.empty) {
            Row(
                Modifier.padding(top = 24.dp).widthIn(max = 420.dp).clip(RoundedCornerShape(16.dp)).background(shades.raised).padding(14.dp),
                horizontalArrangement = Arrangement.spacedBy(12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Glyph(Icons.ShareNetwork, 21.dp, shades.accent)
                Text("То, чем вы поделились, подождёт здесь. Привяжите компьютер, и его можно будет отправить", style = Type.small)
            }
        }
        Spacer(Modifier.height(34.dp))
        Column(Modifier.widthIn(max = 420.dp), verticalArrangement = Arrangement.spacedBy(16.dp)) {
            Move(1, "Откройте LocalPC Agent на компьютере: Настройки → Телефон")
            Move(2, "Включите «Пускать телефон по Wi-Fi»")
            Move(3, "Наведите камеру на код, который там появится")
        }
        Spacer(Modifier.height(34.dp))
        if (view.pairing) {
            Row(Modifier.height(48.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
                Singularity(26.dp)
                Shimmer("Знакомлюсь с компьютером", style = Type.body)
            }
        } else {
            Wide("Навести камеру", Modifier.widthIn(max = 420.dp).fillMaxWidth(), icon = Icons.QrCode) {
                session.say(null)
                val permission = Manifest.permission.CAMERA
                val able = ContextCompat.checkSelfPermission(context, permission) == PackageManager.PERMISSION_GRANTED
                if (able) scanning = true else camera.launch(permission)
            }
        }
        if (refused) {
            Text(
                "Без камеры код не прочитать.",
                Modifier.padding(top = 16.dp),
                style = Type.small,
                color = shades.weak,
                textAlign = TextAlign.Center,
            )
            Second("Разрешить в настройках", Modifier.padding(top = 10.dp)) {
                val page = Uri.fromParts("package", context.packageName, null)
                context.startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, page))
            }
        }
        view.notice?.let {
            Text(it, Modifier.padding(top = 20.dp).widthIn(max = 420.dp), style = Type.body, color = shades.bad, textAlign = TextAlign.Center)
        }
        Spacer(Modifier.height(40.dp))
    }
    if (scanning) {
        BackHandler { scanning = false }
        Scanner({ scanning = false }) { link ->
            scanning = false
            session.pair(link)
        }
    }
}

@Composable
private fun Move(number: Int, text: String) {
    Row(horizontalArrangement = Arrangement.spacedBy(14.dp)) {
        Box(Modifier.size(28.dp).clip(CircleShape).background(shades.raised), contentAlignment = Alignment.Center) {
            Text("$number", style = Type.label, color = shades.weak)
        }
        Text(text, Modifier.weight(1f).padding(top = 2.dp), style = Type.body)
    }
}

@Composable
private fun Scanner(close: () -> Unit, found: (String) -> Unit) {
    val context = LocalContext.current
    val owner = LocalLifecycleOwner.current
    val thread = remember { Executors.newSingleThreadExecutor() }
    val main = ContextCompat.getMainExecutor(context)
    val camera = remember {
        LifecycleCameraController(context).apply {
            setEnabledUseCases(CameraController.IMAGE_ANALYSIS)
            val sharp = ResolutionStrategy(Size(1280, 720), ResolutionStrategy.FALLBACK_RULE_CLOSEST_HIGHER_THEN_LOWER)
            imageAnalysisResolutionSelector = ResolutionSelector.Builder().setResolutionStrategy(sharp).build()
            imageAnalysisBackpressureStrategy = ImageAnalysis.STRATEGY_KEEP_ONLY_LATEST
            var seen = false
            setImageAnalysisAnalyzer(thread) { frame ->
                val link = frame.use(::read)
                if (link != null) main.execute {
                    if (!seen) {
                        seen = true
                        found(link)
                    }
                }
            }
        }
    }
    DisposableEffect(owner) {
        camera.bindToLifecycle(owner)
        onDispose {
            camera.unbind()
            thread.shutdown()
        }
    }
    Box(Modifier.fillMaxSize().background(Color.Black)) {
        AndroidView(
            { PreviewView(it).apply { controller = camera } },
            Modifier.fillMaxSize(),
        )
        Canvas(Modifier.fillMaxSize().graphicsLayer(compositingStrategy = CompositingStrategy.Offscreen)) {
            val side = size.minDimension * .72f
            val corner = Offset((size.width - side) / 2, (size.height - side) * .42f)
            drawRect(Color.Black.copy(alpha = .55f))
            drawRoundRect(Color.Black, corner, Area(side, side), CornerRadius(28.dp.toPx()), blendMode = BlendMode.Clear)
        }
        Text(
            "Код на компьютере: Настройки → Телефон",
            Modifier.align(Alignment.BottomCenter).safeDrawingPadding().padding(28.dp),
            style = Type.body,
            color = Color.White,
            textAlign = TextAlign.Center,
        )
        Touch(
            Icons.X,
            "Закрыть",
            Modifier.align(Alignment.TopStart).safeDrawingPadding().padding(8.dp),
            tint = Color.White,
            fill = Color.Black.copy(alpha = .4f),
            onClick = close,
        )
    }
}

private fun read(frame: ImageProxy): String? {
    val plane = frame.planes[0]
    val bytes = ByteArray(plane.buffer.remaining()).also(plane.buffer::get)
    return qr(bytes, plane.rowStride, frame.width, frame.height)
}

internal fun qr(bytes: ByteArray, stride: Int, width: Int, height: Int): String? = try {
    val source = PlanarYUVLuminanceSource(bytes, stride, height, 0, 0, width, height, false)
    QRCodeReader().decode(BinaryBitmap(HybridBinarizer(source))).text
} catch (_: ReaderException) {
    null
}
