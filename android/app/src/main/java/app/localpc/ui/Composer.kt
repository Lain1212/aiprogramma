package app.localpc.ui

import android.Manifest
import android.content.ActivityNotFoundException
import android.content.pm.PackageManager
import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts.PickMultipleVisualMedia
import androidx.activity.result.contract.ActivityResultContracts.PickVisualMedia
import androidx.activity.result.contract.ActivityResultContracts.RequestPermission
import androidx.activity.result.contract.ActivityResultContracts.TakePicture
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.SheetValue
import androidx.compose.material3.Text
import androidx.compose.material3.rememberBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import app.localpc.Draft
import app.localpc.Session
import app.localpc.View
import app.localpc.data.Ears
import app.localpc.data.Mode
import app.localpc.data.aims
import app.localpc.data.modern
import kotlinx.coroutines.launch

@Composable
fun Composer(session: Session, view: View, draft: Draft, focus: FocusRequester, screen: () -> Unit) {
    val context = LocalContext.current
    val haptic = LocalHapticFeedback.current
    val scope = rememberCoroutineScope()
    val recorder = remember { Recorder() }
    var recording by remember { mutableStateOf(false) }
    var recognizing by remember { mutableStateOf(false) }
    var sheet by rememberSaveable { mutableStateOf("") }
    val busy = view.thread?.head?.doing?.busy == true
    val modern = view.home?.modern != false
    val aims = view.home?.run { aims && mode != Mode.Chat } == true

    fun record() {
        haptic.performHapticFeedback(HapticFeedbackType.LongPress)
        recording = true
        scope.launch {
            val sound = recorder.record()
            recording = false
            if (sound == null) return@launch session.say("Микрофон занят или недоступен")
            if (sound.isEmpty()) return@launch
            recognizing = true
            session.listen(sound)?.let { draft.add(it) }
            recognizing = false
        }
    }

    var target by rememberSaveable { mutableStateOf<Uri?>(null) }
    val gallery = rememberLauncherForActivityResult(PickMultipleVisualMedia(Draft.PICTURES)) { draft.attach(it, photo = true) }
    val files = rememberLauncherForActivityResult(PickFiles()) { draft.attach(it, photo = false) }
    val camera = rememberLauncherForActivityResult(TakePicture()) { done ->
        if (done) draft.attach(listOfNotNull(target), photo = true)
    }
    fun shoot() {
        val place = context.shot()
        target = place
        runCatching { camera.launch(place) }.onFailure { session.say("На телефоне нет камеры") }
    }

    fun allowed(what: String) = ContextCompat.checkSelfPermission(context, what) == PackageManager.PERMISSION_GRANTED
    val eyes = rememberLauncherForActivityResult(RequestPermission()) { yes ->
        if (yes) shoot() else session.say("Без разрешения снять не получится. Его можно дать в настройках телефона")
    }
    val ears = rememberLauncherForActivityResult(RequestPermission()) { yes ->
        if (yes) record() else session.say("Без микрофона голос не услышать. Разрешение можно дать в настройках телефона")
    }

    fun speak() {
        val voice = view.home?.voice
        when {
            voice?.state != Ears.Ready -> sheet = "voice"
            allowed(Manifest.permission.RECORD_AUDIO) -> record()
            else -> ears.launch(Manifest.permission.RECORD_AUDIO)
        }
    }

    val shape = RoundedCornerShape(26.dp)
    Column(
        Modifier
            .padding(horizontal = 12.dp)
            .fillMaxWidth()
            .clip(shape)
            .background(shades.field)
            .border(1.dp, shades.line, shape)
            .padding(8.dp),
    ) {
        AnimatedVisibility(draft.editing != null) {
            Row(Modifier.padding(start = 10.dp), verticalAlignment = Alignment.CenterVertically) {
                Text("Изменить сообщение. Ответ после него пропадёт", Modifier.weight(1f), style = Type.small, color = shades.weak)
                Touch(Icons.X, "Не менять", size = 17.dp, tint = shades.weak) { draft.clear() }
            }
        }
        AnimatedVisibility(draft.aimed) {
            Row(Modifier.padding(start = 10.dp), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
                Glyph(Icons.Target, 17.dp, shades.accent)
                Text("Доведу до конца", Modifier.weight(1f), style = Type.small, color = shades.weak)
                Touch(Icons.X, "Не доводить", size = 17.dp, tint = shades.weak) { draft.aimed = false }
            }
        }
        AnimatedVisibility(draft.cargo.isNotEmpty()) { Luggage(draft, modern) }
        AnimatedContent(recording, label = "input") { on ->
            if (on) {
                Listening(recorder)
            } else {
                BasicTextField(
                    draft.text,
                    Modifier
                        .fillMaxWidth()
                        .heightIn(min = 44.dp, max = 190.dp)
                        .focusRequester(focus)
                        .padding(horizontal = 10.dp, vertical = 10.dp)
                        .semantics { contentDescription = "Сообщение" },
                    textStyle = Type.body.copy(color = shades.text),
                    keyboardOptions = KeyboardOptions(KeyboardCapitalization.Sentences),
                    cursorBrush = SolidColor(shades.accent),
                    decorator = { field ->
                        if (draft.text.text.isEmpty()) {
                            val hint = when {
                                recognizing -> "Разбираю речь…"
                                draft.cargo.isNotEmpty() -> "Что с этим сделать?"
                                busy -> "Можно поправить на ходу"
                                else -> "Напишите, что сделать"
                            }
                            Text(hint, style = Type.body, color = shades.weak)
                        }
                        field()
                    },
                )
            }
        }
        Row(verticalAlignment = Alignment.CenterVertically) {
            if (recording) {
                Touch(Icons.X, "Не записывать", tint = shades.weak) {
                    recorder.cancel()
                }
                Spacer(Modifier.weight(1f))
                Touch(Icons.Check, "Готово", tint = shades.onAccent, fill = shades.accent) { recorder.stop() }
            } else {
                Touch(Icons.Plus, "Добавить фото или файл", tint = shades.weak) { sheet = "add" }
                Box(Modifier.weight(1f)) { Brainpower(view) { sheet = "model" } }
                Touch(Icons.Microphone, "Сказать голосом", tint = shades.weak, enabled = view.online && !recognizing, onClick = ::speak)
                if (busy && draft.empty) {
                    Touch(Icons.StopFill, "Стоп", size = 18.dp, tint = shades.back, fill = shades.text) {
                        session.stop { draft.add(it) }
                    }
                } else if (draft.leaving) {
                    Touch(Icons.X, "Пока не отправлять", size = 18.dp, fill = shades.hover, onClick = draft::hold)
                } else {
                    val ready = view.online && !draft.empty && !view.sending
                    Touch(
                        Icons.ArrowUp,
                        "Отправить",
                        size = 20.dp,
                        tint = if (ready) shades.onAccent else shades.weak,
                        fill = if (ready) shades.accent else shades.hover,
                        enabled = ready,
                        onClick = draft::send,
                    )
                }
            }
        }
    }

    when (sheet) {
        "add" -> Sheet({ sheet = "" }) { close ->
            Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp), Arrangement.spacedBy(10.dp)) {
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    Tile("Камера", Icons.Camera, Modifier.weight(1f)) {
                        close()
                        if (allowed(Manifest.permission.CAMERA)) shoot() else eyes.launch(Manifest.permission.CAMERA)
                    }
                    Tile("Фото", Icons.Image, Modifier.weight(1f)) {
                        close()
                        gallery.launch(PickVisualMediaRequest(PickVisualMedia.ImageOnly))
                    }
                }
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    if (modern) Tile("Файл", Icons.File, Modifier.weight(1f)) {
                        close()
                        try {
                            files.launch(arrayOf("*/*"))
                        } catch (_: ActivityNotFoundException) {
                            session.say("На телефоне нечем выбрать файл")
                        }
                    }
                    Tile("Экран ПК", Icons.Monitor, Modifier.weight(1f)) {
                        close()
                        screen()
                    }
                }
                if (aims) {
                    Tile("Довести до конца", Icons.Target, Modifier.fillMaxWidth()) {
                        close()
                        if (busy) session.aim(true) else draft.aimed = true
                    }
                }
                if (!modern) {
                    Text(
                        "Чтобы отправлять файлы, обновите приложение на компьютере",
                        Modifier.padding(horizontal = 12.dp),
                        style = Type.small,
                        color = shades.weak,
                    )
                }
            }
        }
        "model" -> Sheet({ sheet = "" }) { Powers(session, view) }
        "voice" -> Sheet({ sheet = "" }) { close -> VoiceNeeded(session, view, close) }
    }
}

@Composable
private fun Listening(recorder: Recorder) {
    val levels = remember { mutableStateListOf<Float>().apply { repeat(BARS) { add(0f) } } }
    LaunchedEffect(recorder) {
        recorder.level.collect {
            levels.removeAt(0)
            levels.add(it)
        }
    }
    Row(
        Modifier.fillMaxWidth().height(44.dp).padding(horizontal = 10.dp),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        for (level in levels) {
            val height by animateFloatAsState(level, label = "level")
            Box(Modifier.width(3.dp).height((4 + height * 34).dp).clip(CircleShape).background(shades.accent))
        }
    }
}

private const val BARS = 38

@Composable
private fun Tile(name: String, icon: ImageVector, modifier: Modifier, onClick: () -> Unit) {
    Column(
        modifier.clip(RoundedCornerShape(18.dp)).background(shades.raised).clickable(onClick = onClick).padding(vertical = 20.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(9.dp),
    ) {
        Glyph(icon, 26.dp)
        Text(name, style = Type.label)
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun Sheet(gone: () -> Unit, content: @Composable (close: () -> Unit) -> Unit) {
    val state = rememberBottomSheetState(SheetValue.Hidden, setOf(SheetValue.Hidden, SheetValue.Expanded))
    val scope = rememberCoroutineScope()
    ModalBottomSheet(gone, sheetState = state, containerColor = shades.back, contentColor = shades.text) {
        Column(Modifier.padding(bottom = 20.dp)) {
            content { scope.launch { state.hide() }.invokeOnCompletion { gone() } }
        }
    }
}

@Composable
private fun VoiceNeeded(session: Session, view: View, close: () -> Unit) {
    val voice = view.home?.voice
    Column(Modifier.padding(horizontal = 28.dp).widthIn(max = 480.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Text("Чтобы понимать речь", style = Type.title)
        when (voice?.state) {
            Ears.Ready -> LaunchedEffect(Unit) { close() }
            Ears.Loading -> {
                val part = ((voice.part ?: 0f) * 100).toInt()
                Text("Компьютер скачивает модель речи: $part%. Чат пока работает как обычно.", style = Type.body)
            }
            else -> {
                Text(
                    "Компьютеру нужно один раз скачать модель речи. Потом она работает без интернета, и голос никуда не отправляется.",
                    style = Type.body,
                )
                Wide("Скачать на компьютер", Modifier.fillMaxWidth(), icon = Icons.DownloadSimple) { session.fetchVoice() }
            }
        }
    }
}
