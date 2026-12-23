package app.localpc.ui

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.focusable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.clearText
import androidx.compose.foundation.text.input.rememberTextFieldState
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
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.localpc.BuildConfig
import app.localpc.Session
import app.localpc.View
import app.localpc.data.ChatRow
import app.localpc.data.Look
import app.localpc.data.Project
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import java.time.temporal.ChronoUnit

/** Когда был разговор: заголовок, под которым он лежит в списке. */
internal fun era(at: Long, today: LocalDate, zone: ZoneId): String {
    val days = ChronoUnit.DAYS.between(Instant.ofEpochMilli(at).atZone(zone).toLocalDate(), today)
    return when {
        days <= 0 -> "Сегодня"
        days == 1L -> "Вчера"
        days < 7 -> "На этой неделе"
        days < 31 -> "В этом месяце"
        else -> "Раньше"
    }
}

@Composable
fun Side(session: Session, view: View, close: () -> Unit) {
    val home = view.home
    val through = through(session)
    val search = rememberTextFieldState()
    val wanted = search.text.trim()
    var menu by remember { mutableStateOf<ChatRow?>(null) }
    var settings by rememberSaveable { mutableStateOf(false) }
    var folded by rememberSaveable { mutableStateOf(emptyList<String>()) }
    val chats = home?.chats.orEmpty().filter { it.title.contains(wanted, ignoreCase = true) }
    fun open(row: ChatRow) {
        session.open(row.id)
        close()
    }
    Column(
        Modifier
            .fillMaxHeight()
            .width(316.dp)
            .background(shades.side)
            .windowInsetsPadding(WindowInsets.safeDrawing)
            .padding(horizontal = 10.dp),
    ) {
        // Открытая панель забирает фокус. Без заголовка он достался бы поиску, и выезжала бы клавиатура.
        Text("LocalPC Agent", Modifier.padding(start = 12.dp, top = 12.dp, bottom = 10.dp).focusable(), style = Type.title)
        Search(search)
        Spacer(Modifier.height(6.dp))
        Entry("Новый чат", icon = Icons.NotePencil, onClick = {
            session.fresh()
            close()
        })
        LazyColumn(Modifier.weight(1f)) {
            val pinned = chats.filter { it.pinned }
            group("Закреплённые", pinned, view.chat, { menu = it }, ::open)
            val projects = home?.projects.orEmpty()
            if (wanted.isEmpty() && projects.isNotEmpty() || chats.any { it.project.isNotEmpty() && !it.pinned }) {
                item("projects") { Label("Проекты") }
            }
            for (project in projects) {
                val inside = chats.filter { it.project == project.id && !it.pinned }
                if (wanted.isNotEmpty() && inside.isEmpty()) continue
                item(project.id) {
                    val open = project.id !in folded
                    Folder(project, open, { folded = if (open) folded + project.id else folded - project.id }) {
                        session.fresh(project.id)
                        close()
                    }
                    AnimatedVisibility(open) {
                        Column(Modifier.padding(start = 18.dp)) {
                            inside.forEach { Chat(it, it.id == view.chat, { menu = it }) { open(it) } }
                        }
                    }
                }
            }
            val loose = chats.filter { it.project.isEmpty() && !it.pinned }
            val zone = ZoneId.systemDefault()
            for ((name, rows) in loose.groupBy { era(it.at, LocalDate.now(zone), zone) }) {
                group(name, rows, view.chat, { menu = it }, ::open)
            }
            if (home != null && chats.isEmpty()) {
                item("empty") {
                    val text = if (wanted.isEmpty()) "Здесь появятся ваши чаты" else "Ничего не нашлось"
                    Text(text, Modifier.padding(12.dp), style = Type.small, color = shades.weak)
                }
            }
        }
        Entry(
            view.computer?.name?.ifEmpty { null } ?: "Компьютер",
            Modifier.padding(vertical = 8.dp),
            about = if (view.online) "На связи$through" else "Нет связи",
            icon = Icons.Desktop,
            onClick = { settings = true },
        ) {
            Box(Modifier.size(9.dp).clip(CircleShape).background(if (view.online) shades.good else shades.line))
            Glyph(Icons.GearSix, 20.dp, shades.weak)
        }
    }
    menu?.let { row -> ChatMenu(session, view, row) { menu = null } }
    if (settings) Settings(session, view) { settings = false }
}

private fun LazyListScope.group(name: String, rows: List<ChatRow>, chosen: String, menu: (ChatRow) -> Unit, open: (ChatRow) -> Unit) {
    if (rows.isEmpty()) return
    item(name) { Label(name) }
    items(rows.size, { rows[it].id }) { index ->
        val row = rows[index]
        Chat(row, row.id == chosen, menu) { open(row) }
    }
}

@Composable
private fun Label(text: String) =
    Text(text, Modifier.padding(start = 12.dp, top = 18.dp, bottom = 5.dp), style = Type.small, color = shades.weak)

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun Chat(row: ChatRow, chosen: Boolean, menu: (ChatRow) -> Unit, open: () -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(12.dp))
            .background(if (chosen) shades.hover else Color.Transparent)
            .combinedClickable(onLongClick = { menu(row) }, onLongClickLabel = "Что сделать с чатом", onClick = open)
            .heightIn(min = 44.dp)
            .padding(horizontal = 12.dp, vertical = 10.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            row.title.ifEmpty { "Без названия" },
            Modifier.weight(1f),
            style = Type.body,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        if (row.busy) Singularity(17.dp)
    }
}

@Composable
private fun Folder(project: Project, open: Boolean, toggle: () -> Unit, start: () -> Unit) {
    Entry(project.name, icon = Icons.Folder, onClick = toggle) {
        if (open) Touch(Icons.Plus, "Новый чат в проекте", Modifier.size(32.dp), 17.dp, shades.weak, onClick = start)
    }
}

@Composable
private fun Search(state: TextFieldState) {
    Row(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(14.dp)).background(shades.raised).padding(horizontal = 12.dp),
        horizontalArrangement = Arrangement.spacedBy(9.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Glyph(Icons.MagnifyingGlass, 18.dp, shades.weak)
        BasicTextField(
            state,
            Modifier.weight(1f).padding(vertical = 12.dp),
            textStyle = Type.body.copy(color = shades.text),
            lineLimits = TextFieldLineLimits.SingleLine,
            cursorBrush = SolidColor(shades.accent),
            decorator = { field ->
                if (state.text.isEmpty()) Text("Найти чат", style = Type.body, color = shades.weak)
                field()
            },
        )
        if (state.text.isNotEmpty()) {
            Touch(Icons.X, "Очистить", Modifier.size(32.dp), 15.dp, shades.weak) { state.clearText() }
        }
    }
}

@Composable
fun ChatMenu(session: Session, view: View, row: ChatRow, gone: () -> Unit) {
    var page by rememberSaveable { mutableStateOf("") }
    if (page == "delete") {
        return Dialog("Удалить чат?", "Он пропадёт и на компьютере. Вернуть его не получится.", "Удалить", { session.delete(row.id) }, danger = true, gone)
    }
    Sheet(gone) { close ->
        Column(Modifier.padding(horizontal = 16.dp)) {
            when (page) {
                "rename" -> Rename(row.title) {
                    session.rename(row.id, it)
                    close()
                }
                "move" -> {
                    Text("Перенести в проект", Modifier.padding(start = 12.dp, bottom = 8.dp), style = Type.title)
                    val none = Project("", "Без проекта")
                    for (project in listOf(none) + view.home?.projects.orEmpty()) {
                        val here = project.id == row.project
                        Entry(project.name, icon = if (project.id.isEmpty()) Icons.ChatCircle else Icons.Folder, onClick = {
                            if (!here) session.move(row.id, project.id)
                            close()
                        }) { if (here) Glyph(Icons.Check, 19.dp, shades.accent) }
                    }
                }
                else -> {
                    Text(
                        row.title,
                        Modifier.padding(start = 12.dp, end = 12.dp, bottom = 8.dp),
                        style = Type.title,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Entry(if (row.pinned) "Открепить" else "Закрепить", icon = if (row.pinned) Icons.PushPinSlash else Icons.PushPin, onClick = {
                        session.pin(row.id, !row.pinned)
                        close()
                    })
                    Entry("Переименовать", icon = Icons.PencilSimple, onClick = { page = "rename" })
                    if (view.home?.projects?.isNotEmpty() == true) {
                        Entry("Перенести в проект", icon = Icons.Folder, onClick = { page = "move" })
                    }
                    Entry("Удалить", icon = Icons.Trash, tint = shades.bad, onClick = { page = "delete" })
                }
            }
        }
    }
}

@Composable
private fun Rename(title: String, done: (String) -> Unit) {
    val text = rememberTextFieldState(title)
    val shape = RoundedCornerShape(14.dp)
    Text("Название чата", Modifier.padding(start = 12.dp, bottom = 10.dp), style = Type.title)
    BasicTextField(
        text,
        Modifier.fillMaxWidth().clip(shape).background(shades.field).border(1.dp, shades.line, shape).padding(14.dp),
        textStyle = Type.body.copy(color = shades.text),
        cursorBrush = SolidColor(shades.accent),
        lineLimits = TextFieldLineLimits.MultiLine(maxHeightInLines = 3),
    )
    Spacer(Modifier.height(12.dp))
    Wide("Сохранить", Modifier.fillMaxWidth(), enabled = text.text.isNotBlank()) { done(text.text.trim().toString()) }
}

@Composable
private fun through(session: Session): String {
    val passage by session.outside.passage.collectAsStateWithLifecycle()
    return if (passage.on) " через интернет" else ""
}

@Composable
private fun Settings(session: Session, view: View, gone: () -> Unit) {
    val through = through(session)
    var leaving by rememberSaveable { mutableStateOf(false) }
    if (leaving) {
        return Dialog("Отвязать компьютер?", "Чаты останутся на нём. Чтобы вернуться, нужно будет снова навести камеру на код.", "Отвязать", session::unpair, danger = true, gone)
    }
    Sheet(gone) {
        Column(Modifier.padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text("Оформление", Modifier.padding(start = 12.dp), style = Type.title)
            Pills(listOf(Look.Auto to "Как в телефоне", Look.Light to "Светлое", Look.Dark to "Тёмное"), view.look, choose = session::dress)
            Text("Компьютер", Modifier.padding(start = 12.dp, top = 14.dp), style = Type.title)
            val home = view.home
            Entry(
                view.computer?.name.orEmpty(),
                icon = Icons.Desktop,
                about = if (view.online) "На связи$through, версия ${home?.version}" else view.trouble ?: "Нет связи",
            )
            AwaySetting(session, view)
            Entry("Отвязать", icon = Icons.LinkBreak, tint = shades.bad, onClick = { leaving = true })
            Text(
                "LocalPC Agent для Android ${BuildConfig.VERSION_NAME}",
                Modifier.padding(start = 12.dp, top = 8.dp),
                style = Type.small,
                color = shades.weak,
            )
        }
    }
}
