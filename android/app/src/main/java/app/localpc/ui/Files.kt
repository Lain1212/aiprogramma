package app.localpc.ui

import android.content.ActivityNotFoundException
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts.CreateDocument
import androidx.activity.result.contract.ActivityResultContracts.OpenMultipleDocuments
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import app.localpc.Cargo
import app.localpc.Delivery
import app.localpc.Draft
import app.localpc.MainActivity
import app.localpc.Session
import app.localpc.Trip
import app.localpc.View
import app.localpc.data.Parcel
import app.localpc.data.modern
import app.localpc.data.tidy
import app.localpc.data.weigh

private val CARD = RoundedCornerShape(14.dp)

/** Только то, что можно прочитать как файл: заметки и таблицы из облака так не отдаются. */
class PickFiles : OpenMultipleDocuments() {
    override fun createIntent(context: Context, input: Array<String>): Intent =
        super.createIntent(context, input).addCategory(Intent.CATEGORY_OPENABLE)
}

// Что приложено к сообщению

@Composable
fun Luggage(draft: Draft, modern: Boolean) {
    Column {
        Row(Modifier.horizontalScroll(rememberScrollState()).padding(4.dp), Arrangement.spacedBy(8.dp)) {
            for (item in draft.cargo) if (item.photo) Photo(item, draft) else Package(item, draft)
        }
        if (modern && draft.cargo.any { it.photo && it.uri != null }) {
            Row(
                Modifier
                    .clip(CircleShape)
                    .toggleable(draft.whole, role = Role.Checkbox) { draft.whole = it }
                    .padding(horizontal = 10.dp, vertical = 8.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Tick(draft.whole)
                Text("Сохранить и в «Загрузки» компьютера", style = Type.small, color = if (draft.whole) shades.text else shades.weak)
            }
        }
        if (draft.leaving) {
            Text(
                "Сообщение уйдёт, как только всё дойдёт",
                Modifier.padding(horizontal = 10.dp, vertical = 4.dp),
                style = Type.small,
                color = shades.weak,
            )
        }
    }
}

@Composable
private fun Tick(on: Boolean) {
    val shape = RoundedCornerShape(5.dp)
    Box(
        Modifier.size(17.dp).clip(shape).background(if (on) shades.accent else Color.Transparent).border(1.dp, if (on) shades.accent else shades.weak, shape),
        contentAlignment = Alignment.Center,
    ) { if (on) Glyph(Icons.Check, 12.dp, shades.onAccent) }
}

@Composable
private fun Photo(item: Cargo, draft: Draft) {
    Box(Modifier.size(72.dp).clip(CARD).background(shades.raised)) {
        item.preview?.let { Image(it.asImageBitmap(), "Картинка", Modifier.fillMaxSize(), contentScale = ContentScale.Crop) }
        when (val trip = item.trip) {
            is Trip.Going -> Veil { Ring(trip.part.takeIf { draft.whole }) }
            is Trip.Failed -> Veil(Modifier.clickable(onClickLabel = "Отправить ещё раз") { draft.carry(item) }) {
                Glyph(Icons.ArrowsClockwise, 24.dp, Color.White, "Не дошло: ${trip.why}")
            }
            else -> Unit
        }
        Cross("Убрать картинку", Modifier.align(Alignment.TopEnd).padding(4.dp), Color.White, Color.Black.copy(alpha = .6f)) { draft.drop(item) }
    }
}

@Composable
private fun BoxScope.Veil(modifier: Modifier = Modifier, content: @Composable () -> Unit) =
    Box(modifier.matchParentSize().background(Color.Black.copy(alpha = .45f)), contentAlignment = Alignment.Center) { content() }

/** Какая часть пройдена. Пока это неизвестно, кольцо просто крутится. */
@Composable
private fun Ring(part: Float?) {
    if (part == null) return Singularity(26.dp)
    Canvas(Modifier.size(28.dp)) {
        val line = Stroke(3.dp.toPx(), cap = StrokeCap.Round)
        drawArc(Color.White.copy(alpha = .3f), 0f, 360f, false, style = line)
        drawArc(Color.White, -90f, 360f * part, false, style = line)
    }
}

@Composable
private fun Cross(name: String, modifier: Modifier, tint: Color, fill: Color, onClick: () -> Unit) = Box(
    modifier.size(24.dp).clip(CircleShape).background(fill).clickable(onClickLabel = name, onClick = onClick),
    contentAlignment = Alignment.Center,
) { Glyph(Icons.X, 13.dp, tint, name) }

@Composable
private fun Package(item: Cargo, draft: Draft) {
    val trip = item.trip
    val failed = trip is Trip.Failed
    Box(
        Modifier
            .size(if (failed) 268.dp else 216.dp, 72.dp)
            .clip(CARD)
            .background(shades.raised)
            .border(1.dp, shades.line, CARD)
            .then(if (failed) Modifier.clickable(onClickLabel = "Отправить ещё раз") { draft.carry(item) } else Modifier),
    ) {
        Row(
            Modifier.fillMaxSize().padding(start = 12.dp, end = 32.dp),
            horizontalArrangement = Arrangement.spacedBy(10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (failed) Glyph(Icons.ArrowsClockwise, 22.dp, shades.bad) else Glyph(Icons.File, 22.dp, shades.weak)
            Column {
                Text(item.name.ifEmpty { "Файл" }, style = Type.small, maxLines = 1, overflow = TextOverflow.MiddleEllipsis)
                Text(
                    when (trip) {
                        is Trip.Failed -> trip.why
                        is Trip.Going -> "Отправляю · ${percent(trip.part)}"
                        else -> item.size?.let(::weigh).orEmpty()
                    },
                    style = Type.small,
                    color = if (failed) shades.bad else shades.weak,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
        if (trip is Trip.Going) Bar(trip.part, Modifier.align(Alignment.BottomStart))
        Cross("Убрать файл", Modifier.align(Alignment.TopEnd).padding(5.dp), shades.weak, Color.Transparent) { draft.drop(item) }
    }
}

private fun percent(part: Float) = "${(part * 100).toInt()}%"

@Composable
private fun Bar(part: Float, modifier: Modifier = Modifier) {
    Box(modifier.fillMaxWidth().height(3.dp).background(shades.line)) {
        Box(Modifier.fillMaxWidth(part).fillMaxHeight().background(shades.accent))
    }
}

// Что предлагает компьютер

@Composable
fun ParcelCards(session: Session, view: View) {
    val parcels = session.parcels
    val offers = parcels.offered(view.home)
    if (offers.isEmpty() && parcels.taken.isEmpty()) return
    var wanted by rememberSaveable { mutableStateOf("") }
    val place = rememberLauncherForActivityResult(CreateDocument("*/*")) { place ->
        val parcel = view.home?.parcels?.find { it.id == wanted }
        when {
            place == null -> Unit
            parcel == null -> session.say("Компьютер больше не предлагает этот файл")
            else -> parcels.save(parcel, place)
        }
    }
    fun save(parcel: Parcel) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) return parcels.save(parcel)
        wanted = parcel.id
        try {
            place.launch(tidy(parcel.name))
        } catch (_: ActivityNotFoundException) {
            session.say("На телефоне нечем выбрать место для файла")
        }
    }
    Column(
        Modifier.padding(horizontal = 12.dp, vertical = 4.dp).heightIn(max = 320.dp).verticalScroll(rememberScrollState()),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        for (delivery in parcels.taken) Delivered(session, delivery, { save(delivery.parcel) }) { parcels.close(delivery) }
        for (parcel in offers) {
            Card {
                Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                    Glyph(Icons.FileArrowDown, 24.dp, shades.accent)
                    Column(Modifier.weight(1f)) {
                        Text("Компьютер предлагает файл", style = Type.small, color = shades.weak)
                        Text(tidy(parcel.name), style = Type.label, maxLines = 2, overflow = TextOverflow.Ellipsis)
                        Text(weigh(parcel.bytes), style = Type.small, color = shades.weak)
                    }
                }
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    Second("Не надо", Modifier.weight(1f)) { parcels.refuse(parcel) }
                    Wide("Сохранить", Modifier.weight(1.4f), icon = Icons.DownloadSimple) { save(parcel) }
                }
            }
        }
    }
}

@Composable
internal fun Card(content: @Composable () -> Unit) {
    val shape = RoundedCornerShape(20.dp)
    Column(
        Modifier.fillMaxWidth().clip(shape).background(shades.field).border(1.dp, shades.line, shape).padding(14.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) { content() }
}

@Composable
private fun Delivered(session: Session, delivery: Delivery, again: () -> Unit, close: () -> Unit) {
    val context = LocalContext.current
    val trip = delivery.trip
    val done = trip is Trip.There
    Card {
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
            when (trip) {
                is Trip.There -> Glyph(Icons.Check, 24.dp, shades.good)
                is Trip.Failed -> Glyph(Icons.Warning, 24.dp, shades.bad)
                else -> Glyph(Icons.FileArrowDown, 24.dp, shades.accent)
            }
            Column(Modifier.weight(1f)) {
                Text(delivery.name, style = Type.label, maxLines = 2, overflow = TextOverflow.Ellipsis)
                Text(
                    when (trip) {
                        is Trip.There -> if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) "Сохранён в «Загрузках»" else "Сохранён"
                        is Trip.Failed -> trip.why
                        is Trip.Going -> "Сохраняю · ${percent(trip.part)} из ${weigh(delivery.parcel.bytes)}"
                        Trip.Waiting -> "Продолжу, когда приложение вернётся на экран"
                    },
                    style = Type.small,
                    color = if (trip is Trip.Failed) shades.bad else shades.weak,
                )
            }
            Touch(Icons.X, if (done || trip is Trip.Failed) "Убрать" else "Отменить", size = 17.dp, tint = shades.weak, onClick = close)
        }
        when (trip) {
            is Trip.Going -> Box(Modifier.clip(CircleShape)) { Bar(trip.part) }
            is Trip.Failed -> Second("Ещё раз", Modifier.fillMaxWidth(), Icons.ArrowsClockwise, onClick = again)
            is Trip.There -> delivery.uri?.let { uri ->
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    Second("Поделиться", Modifier.weight(1f)) { context.share(uri, delivery.name) }
                    Wide("Открыть", Modifier.weight(1f)) {
                        if (!context.show(uri)) session.say("На телефоне нечем открыть этот файл")
                    }
                }
            }
            Trip.Waiting -> Unit
        }
    }
}

private fun Context.show(uri: Uri): Boolean = try {
    val view = Intent(Intent.ACTION_VIEW).setDataAndType(uri, contentResolver.getType(uri))
    startActivity(view.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION))
    true
} catch (_: ActivityNotFoundException) {
    false
}

private fun Context.share(uri: Uri, name: String) {
    val send = Intent(Intent.ACTION_SEND)
        .setType(contentResolver.getType(uri) ?: "application/octet-stream")
        .putExtra(Intent.EXTRA_STREAM, uri)
        .putExtra(Intent.EXTRA_TITLE, name)
        .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
    // Себе отправлять незачем: файл и так с этого компьютера.
    val own = arrayOf(ComponentName(this, MainActivity::class.java))
    startActivity(Intent.createChooser(send, null).putExtra(Intent.EXTRA_EXCLUDE_COMPONENTS, own))
}

// Файлы в отправленных сообщениях

private val PATH = Regex("^\"((?:[A-Za-z]:|/|\\\\\\\\).*[/\\\\]([^/\\\\]+))\"$")

/** Отделяет от слов файлы, которые компьютер дописал в конец сообщения. */
internal fun parted(text: String): Pair<String, List<String>> {
    val lines = text.lines()
    val files = lines.takeLastWhile { PATH.matches(it) }
    return lines.dropLast(files.size).joinToString("\n") to files.mapNotNull { PATH.find(it)?.groupValues?.get(2) }
}

@Composable
fun Enclosed(name: String) {
    Row(
        Modifier.clip(CARD).background(shades.raised).padding(horizontal = 13.dp, vertical = 11.dp),
        horizontalArrangement = Arrangement.spacedBy(9.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Glyph(Icons.File, 19.dp, shades.weak)
        Text(name, Modifier.weight(1f, fill = false), style = Type.small, maxLines = 1, overflow = TextOverflow.MiddleEllipsis)
    }
}

// «Поделиться» из других приложений

private val LINK = Regex("https?://\\S+")

/** Что с присланным обычно делают. Дальше решает помощник. */
internal fun ideas(draft: Draft, modern: Boolean): List<Pair<String, String>> = buildList {
    val text = draft.text.text
    when {
        draft.cargo.any { it.photo } -> {
            add("Что тут?" to "Что тут?")
            add("Переведи" to "Переведи текст с картинки на русский")
        }
        draft.cargo.isNotEmpty() -> add("О чём тут?" to "Коротко расскажи, о чём этот файл")
        LINK.containsMatchIn(text) -> {
            add("Открой на компьютере" to "Открой это на компьютере")
            add("О чём это?" to "Коротко расскажи, о чём это")
            add("Скачай" to "Скачай это на компьютер")
        }
        else -> {
            add("О чём это?" to "Коротко расскажи, о чём это")
            add("Переведи" to "Переведи это на русский")
        }
    }
    if (draft.cargo.isNotEmpty() && modern) add(DESK to "Положи это на рабочий стол")
}

private const val DESK = "На рабочий стол"

/** Куда отправить присланное и что с ним сделать. Одно нажатие, и оно на компьютере. */
@Composable
fun Gift(session: Session, view: View, draft: Draft) {
    if (!draft.shared || draft.empty || draft.leaving || view.sending) return
    var choosing by remember { mutableStateOf(false) }
    val title = view.home?.chats?.find { it.id == view.chat }?.title
    Row(Modifier.horizontalScroll(rememberScrollState()).padding(horizontal = 12.dp, vertical = 6.dp), Arrangement.spacedBy(8.dp)) {
        Row(
            Modifier.clip(CircleShape).background(shades.raised).clickable(onClickLabel = "Выбрать чат") { choosing = true }
                .padding(horizontal = 14.dp, vertical = 10.dp),
            horizontalArrangement = Arrangement.spacedBy(7.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Glyph(Icons.ChatCircle, 17.dp, shades.weak)
            Text(
                if (view.chat.isEmpty()) "Новый чат" else title ?: "Этот чат",
                Modifier.widthIn(max = 150.dp),
                style = Type.small,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Glyph(Icons.CaretDown, 12.dp, shades.weak)
        }
        for ((name, words) in ideas(draft, view.home?.modern != false)) {
            Text(
                name,
                Modifier
                    .clip(CircleShape)
                    .border(1.dp, shades.line, CircleShape)
                    .clickable(enabled = view.online) {
                        if (name == DESK) draft.whole = true
                        draft.add(words, "\n")
                        draft.send()
                    }
                    .padding(horizontal = 14.dp, vertical = 10.dp),
                style = Type.small,
            )
        }
    }
    if (choosing) Sheet({ choosing = false }) { close -> Chats(session, view, close) }
}

@Composable
private fun Chats(session: Session, view: View, close: () -> Unit) {
    @Composable
    fun row(name: String, icon: ImageVector, chat: String, busy: Boolean = false) {
        Entry(name, icon = icon, onClick = {
            if (chat.isEmpty()) session.fresh() else session.open(chat)
            close()
        }) {
            if (busy) Singularity(17.dp)
            if (chat == view.chat) Glyph(Icons.Check, 19.dp, shades.accent, "Выбран")
        }
    }
    Column(Modifier.heightIn(max = 480.dp).verticalScroll(rememberScrollState()).padding(horizontal = 16.dp)) {
        Text("Куда отправить", Modifier.padding(start = 12.dp, bottom = 8.dp), style = Type.title)
        row("Новый чат", Icons.NotePencil, "")
        for (chat in view.home?.chats.orEmpty().sortedByDescending { it.at }.take(20)) {
            row(chat.title.ifEmpty { "Без названия" }, Icons.ChatCircle, chat.id, chat.busy)
        }
    }
}
