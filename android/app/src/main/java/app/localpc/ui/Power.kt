package app.localpc.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import app.localpc.Session
import app.localpc.View
import app.localpc.data.Home
import app.localpc.data.Mode
import app.localpc.data.Power
import app.localpc.data.modern

val Mode.label: String
    get() = when (this) {
        Mode.Chat -> "Разговор"
        Mode.Ask -> "Спрашивать"
        Mode.Auto -> "Сам"
    }

/** Готова ли модель, в двух словах. */
internal fun brief(home: Home): String = when (home.engine.state) {
    Power.Off -> if (home.models.any { it.chosen }) "Модель выключена" else "Модель не выбрана"
    Power.Loading -> home.engine.text.ifEmpty { "Модель загружается" }
    Power.Ready -> "Модель готова"
    Power.Failed -> "Модель не запустилась"
}

/** Расписание выключает компьютер. Минуту это ещё можно отменить. */
@Composable
internal fun LeavingCard(session: Session, view: View) {
    val leaving = view.home?.leaving?.takeIf { view.online } ?: return
    Column(Modifier.padding(horizontal = 12.dp, vertical = 4.dp)) {
        Card {
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                Glyph(Icons.Power, 24.dp, shades.accent)
                Column(Modifier.weight(1f)) {
                    Text(leaving, style = Type.label)
                    Text("Так вы просили в расписании", style = Type.small, color = shades.weak)
                }
            }
            Wide("Не надо", Modifier.fillMaxWidth()) { session.stay() }
        }
    }
}

@Composable
private fun Light(home: Home?, size: Dp = 7.dp) {
    val state = home?.engine?.state
    if (state == Power.Loading) return Singularity(size * 2)
    val color = when (state) {
        Power.Ready -> shades.good
        Power.Failed -> shades.bad
        else -> shades.weak.copy(alpha = .55f)
    }
    Box(Modifier.size(size).clip(CircleShape).background(color))
}

/** Вторая строка сверху: одного взгляда хватает, чтобы понять, готова ли модель. */
@Composable
fun Readiness(view: View, open: () -> Unit) {
    val home = view.home ?: return
    Row(
        Modifier.clip(CircleShape).clickable(onClickLabel = "Модель и режим", onClick = open).padding(horizontal = 14.dp, vertical = 5.dp),
        horizontalArrangement = Arrangement.spacedBy(7.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Light(home.takeIf { view.online })
        Text(
            if (view.online) brief(home) else "Нет связи",
            style = Type.small,
            color = if (view.online && home.engine.state == Power.Failed) shades.bad else shades.weak,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

/** Модель и режим под полем ввода. */
@Composable
fun Brainpower(view: View, open: () -> Unit) {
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

/** Дело, ради которого придётся прервать помощника. */
private class Break(val title: String, val text: String, val yes: String, val act: () -> Unit)

@Composable
fun Powers(session: Session, view: View) {
    val home = view.home ?: return
    val working = home.chats.any { it.busy }
    var doubt by remember { mutableStateOf<Break?>(null) }
    fun carefully(risk: Break) = if (working) doubt = risk else risk.act()
    Column(Modifier.verticalScroll(rememberScrollState()).padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Text("Модель", Modifier.padding(start = 12.dp, bottom = 4.dp), style = Type.title)
        if (home.models.isEmpty()) {
            Text("Скачайте модель на компьютере: раздел «Модели»", Modifier.padding(12.dp), style = Type.small, color = shades.weak)
        }
        for (model in home.models) {
            if (model.chosen) {
                Column(Modifier.clip(RoundedCornerShape(16.dp)).background(shades.raised)) {
                    Entry(model.name, about = model.about) { Glyph(Icons.Check, 19.dp, shades.accent, "Выбрана") }
                    Switchboard(session, view, home) {
                        carefully(
                            Break("Остановить модель?", "Помощник сейчас работает, и задача прервётся.", "Остановить") { session.power(false) },
                        )
                    }
                }
            } else {
                Entry(model.name, about = model.about, onClick = {
                    carefully(
                        Break("Сменить модель?", "Помощник сейчас работает, и задача прервётся.", "Сменить") { session.choose(model.id) },
                    )
                })
            }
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
    doubt?.let { Dialog(it.title, it.text, it.yes, it.act, danger = true) { doubt = null } }
}

/** Что с выбранной моделью и одна кнопка: запустить или остановить. */
@Composable
private fun Switchboard(session: Session, view: View, home: Home, stop: () -> Unit) {
    val state = home.engine.state
    val on = state == Power.Ready || state == Power.Loading
    val text = when (state) {
        Power.Off -> "Выключена. Включится сама, когда напишете"
        Power.Loading -> home.engine.text.ifEmpty { "Загружается" }
        Power.Ready -> "Готова к работе"
        Power.Failed -> "Не запустилась. ${home.engine.text}"
    }
    Row(
        Modifier.fillMaxWidth().heightIn(min = 60.dp).padding(start = 12.dp, end = 8.dp, bottom = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Light(home, 9.dp)
        Text(
            text,
            Modifier.weight(1f),
            style = Type.small,
            color = if (state == Power.Failed) shades.bad else shades.text,
            maxLines = 6,
            overflow = TextOverflow.Ellipsis,
        )
        if (home.modern) {
            if (on) {
                Second("Остановить", enabled = view.online, onClick = stop)
            } else {
                Wide(if (state == Power.Failed) "Ещё раз" else "Запустить", enabled = view.online) { session.power(true) }
            }
        }
    }
    if (!home.modern) {
        Text(
            "Чтобы запускать и останавливать модель отсюда, обновите приложение на компьютере",
            Modifier.padding(start = 12.dp, end = 12.dp, bottom = 12.dp),
            style = Type.small,
            color = shades.weak,
        )
    }
}
