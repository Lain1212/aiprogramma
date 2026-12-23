package app.localpc.ui

import android.Manifest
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
import androidx.compose.foundation.horizontalScroll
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
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.clearText
import androidx.compose.foundation.text.input.setTextAndPlaceCursorAtEnd
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.SheetValue
import androidx.compose.material3.Text
import androidx.compose.material3.rememberBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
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
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import app.localpc.Session
import app.localpc.View
import app.localpc.data.Ears
import app.localpc.data.Mode
import app.localpc.data.Power
import kotlinx.coroutines.launch

/** Сообщение, которое ещё не отправлено. */
@Stable
class Draft {
    val text = TextFieldState()
    val images = mutableStateListOf<String>()

    /** Номер сообщения, которое исправляют. */
    var editing by mutableStateOf<Int?>(null)
    var loading by mutableStateOf(0)

    val empty get() = text.text.isBlank() && images.isEmpty()

    fun write(words: String) = text.setTextAndPlaceCursorAtEnd(words)

    fun add(words: String) {
        if (words.isBlank()) return
        val before = text.text.trimEnd().toString()
        write(if (before.isEmpty()) words else "$before $words")
    }

    fun clear() {
        text.clearText()
        images.clear()
        editing = null
    }
}

val Mode.label: String
    get() = when (this) {
        Mode.Chat -> "Разговор"
        Mode.Ask -> "Спрашивать"
        Mode.Auto -> "Сам"
    }

private const val PICTURES = 6

@Composable
fun Composer(session: Session, view: View, draft: Draft, focus: FocusRequester, picture: (String) -> Unit, screen: () -> Unit) {
    val context = LocalContext.current
    val haptic = LocalHapticFeedback.current
    val scope = rememberCoroutineScope()
    val recorder = remember { Recorder() }
    var recording by remember { mutableStateOf(false) }
    var recognizing by remember { mutableStateOf(false) }
    var sheet by rememberSaveable { mutableStateOf("") }
    val busy = view.thread?.head?.doing?.busy == true
    val full = "Не больше шести картинок в сообщении"

    fun take(photos: List<Uri>) {
        if (photos.size > PICTURES - draft.images.size) session.say(full)
        for (photo in photos.take(PICTURES - draft.images.size)) scope.launch {
            draft.loading += 1
            val bytes = context.shrink(photo)
            if (bytes == null) session.say("Не удалось открыть картинку")
            bytes?.let { session.keep(it) }?.let(draft.images::add)
            draft.loading -= 1
        }
    }

    fun record() {
        haptic.performHapticFeedback(HapticFeedbackType.LongPress)
        recording = true
        scope.launch {
            val sound = recorder.record()
            recording = false
            if (sound == null) return@launch session.say("Микрофон занят или недоступен")
            if (sound.isEmpty()) return@launch
            recognizing = true
            session.listen(sound)?.let(draft::add)
            recognizing = false
        }
    }

    var target by rememberSaveable { mutableStateOf<Uri?>(null) }
    val gallery = rememberLauncherForActivityResult(PickMultipleVisualMedia(PICTURES), ::take)
    val camera = rememberLauncherForActivityResult(TakePicture()) { done -> if (done) take(listOfNotNull(target)) }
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

    fun send() {
        val text = draft.text.text.trim().toString()
        val index = draft.editing
        if (index != null) {
            session.edit(index, text)
            draft.clear()
        } else {
            session.send(text, draft.images.toList()) { draft.clear() }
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
        AnimatedVisibility(draft.images.isNotEmpty() || draft.loading > 0) {
            Row(Modifier.horizontalScroll(rememberScrollState()).padding(4.dp), Arrangement.spacedBy(8.dp)) {
                draft.images.forEach { name ->
                    Box {
                        Picture(session, name, 72.dp, open = picture)
                        Box(
                            Modifier
                                .align(Alignment.TopEnd)
                                .padding(4.dp)
                                .size(24.dp)
                                .clip(CircleShape)
                                .background(Color.Black.copy(alpha = .6f))
                                .clickable(onClickLabel = "Убрать картинку") { draft.images.remove(name) },
                            contentAlignment = Alignment.Center,
                        ) { Glyph(Icons.X, 13.dp, Color.White, "Убрать картинку") }
                    }
                }
                if (draft.loading > 0) {
                    Box(Modifier.size(72.dp), contentAlignment = Alignment.Center) { Singularity(26.dp) }
                }
            }
        }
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
                Touch(Icons.Plus, "Добавить картинку", tint = shades.weak) { sheet = "add" }
                Box(Modifier.weight(1f)) { Brainpower(view) { sheet = "model" } }
                Touch(Icons.Microphone, "Сказать голосом", tint = shades.weak, enabled = view.online && !recognizing, onClick = ::speak)
                if (busy && draft.empty) {
                    Touch(Icons.StopFill, "Стоп", size = 18.dp, tint = shades.back, fill = shades.text) {
                        session.stop(draft::add)
                    }
                } else {
                    val ready = view.online && !draft.empty && !view.sending && draft.loading == 0
                    Touch(
                        Icons.ArrowUp,
                        "Отправить",
                        size = 20.dp,
                        tint = if (ready) shades.onAccent else shades.weak,
                        fill = if (ready) shades.accent else shades.hover,
                        enabled = ready,
                        onClick = ::send,
                    )
                }
            }
        }
    }

    when (sheet) {
        "add" -> Sheet({ sheet = "" }) { close ->
            Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp), Arrangement.spacedBy(10.dp)) {
                Tile("Камера", Icons.Camera, Modifier.weight(1f)) {
                    close()
                    if (allowed(Manifest.permission.CAMERA)) shoot() else eyes.launch(Manifest.permission.CAMERA)
                }
                Tile("Фото", Icons.Image, Modifier.weight(1f)) {
                    close()
                    gallery.launch(PickVisualMediaRequest(PickVisualMedia.ImageOnly))
                }
                Tile("Экран ПК", Icons.Monitor, Modifier.weight(1f)) {
                    close()
                    screen()
                }
            }
        }
        "model" -> Sheet({ sheet = "" }) { Powers(session, view) }
        "voice" -> Sheet({ sheet = "" }) { close -> VoiceNeeded(session, view, close) }
    }
}

@Composable
private fun Brainpower(view: View, open: () -> Unit) {
    val model = view.home?.models?.find { it.chosen }
    val mode = view.home?.mode ?: return
    Row(
        Modifier.clip(CircleShape).clickable(onClickLabel = "Модель и режим", onClick = open).padding(horizontal = 10.dp, vertical = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(5.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            model?.name ?: "Выбрать модель",
            Modifier.weight(1f, fill = false),
            style = Type.small,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        Text(mode.label, style = Type.small, color = shades.weak, maxLines = 1)
        Glyph(Icons.CaretDown, 12.dp, shades.weak)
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
private fun Powers(session: Session, view: View) {
    val home = view.home ?: return
    Column(Modifier.padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Text("Модель", Modifier.padding(start = 12.dp, bottom = 4.dp), style = Type.title)
        if (home.models.isEmpty()) {
            Text("Скачайте модель на компьютере: раздел «Модели»", Modifier.padding(12.dp), style = Type.small, color = shades.weak)
        }
        for (model in home.models) {
            Entry(
                model.name,
                about = model.about,
                fill = if (model.chosen) shades.raised else Color.Transparent,
                onClick = { if (!model.chosen) session.choose(model.id) },
            ) { if (model.chosen) Glyph(Icons.Check, 19.dp, shades.accent, "Выбрана") }
        }
        if (home.engine.text.isNotEmpty()) {
            val failed = home.engine.state == Power.Failed
            Text(home.engine.text, Modifier.padding(12.dp), style = Type.small, color = if (failed) shades.bad else shades.weak)
        }
        Text("Что можно без спроса", Modifier.padding(start = 12.dp, top = 14.dp, bottom = 4.dp), style = Type.title)
        Pills(Mode.entries.map { it to it.label }, home.mode) { session.tune(mode = it) }
        Text(
            when (home.mode) {
                Mode.Chat -> "Только разговор, без доступа к компьютеру"
                Mode.Ask -> "Смотрит сам, перед изменениями спросит"
                Mode.Auto -> "Делает без вопросов, кроме опасного"
            },
            Modifier.padding(horizontal = 12.dp, vertical = 6.dp),
            style = Type.small,
            color = shades.weak,
        )
        Turn("Рассуждать", "Думает дольше, но ошибается реже", home.think) { session.tune(think = it) }
        Turn("Искать в интернете", "Сам решает, когда это нужно", home.web) { session.tune(web = it) }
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
