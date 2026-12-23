package app.localpc.ui

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import app.localpc.Session
import app.localpc.View
import app.localpc.data.Goal
import app.localpc.data.Point

/** Сколько уже сделано. Что происходит прямо сейчас, пишет лента. */
internal fun progress(goal: Goal): String = listOfNotNull(
    "Не закончена".takeIf { goal.paused },
    "${goal.plan.count { it.done }} из ${goal.plan.size}".takeIf { goal.plan.isNotEmpty() },
    "Шагов: ${goal.steps}".takeIf { goal.steps > 0 && !(goal.paused && goal.plan.isNotEmpty()) },
).joinToString(" · ")

/** К чему идёт помощник. Если работа прервалась, отсюда её можно продолжить. */
@Composable
internal fun GoalCard(session: Session, view: View) {
    AnimatedContent(view.thread?.head?.goal, contentKey = { it != null }, label = "goal") { goal ->
        if (goal != null) Aim(goal, view.chat, view.free, session::resume) else Spacer(Modifier.fillMaxWidth())
    }
}

@Composable
private fun Aim(goal: Goal, chat: String, free: Boolean, resume: () -> Unit) {
    var open by rememberSaveable(chat) { mutableStateOf(false) }
    val keyboard = LocalSoftwareKeyboardController.current
    val (density, ime) = LocalDensity.current to WindowInsets.ime
    // Рядом с клавиатурой плану нет места.
    val typing by remember(density, ime) { derivedStateOf { ime.getBottom(density) > 0 } }
    val unfolded = open && !typing
    Column(
        Modifier
            .padding(horizontal = 12.dp, vertical = 4.dp)
            .fillMaxWidth()
            .clip(RoundedCornerShape(16.dp))
            .background(shades.raised),
    ) {
        Row(
            Modifier
                .fillMaxWidth()
                .clickable(onClickLabel = if (unfolded) "Свернуть" else "Раскрыть") {
                    open = !unfolded
                    keyboard?.hide()
                }
                .padding(start = 14.dp, end = 14.dp, top = 9.dp, bottom = 9.dp),
            horizontalArrangement = Arrangement.spacedBy(10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Glyph(Icons.Target, 19.dp, shades.accent)
            Column(Modifier.weight(1f)) {
                Text(goal.text, style = Type.small, maxLines = if (unfolded) 4 else 1, overflow = TextOverflow.Ellipsis)
                progress(goal).let { if (it.isNotEmpty()) Text(it, style = Type.small, color = shades.weak, maxLines = 1) }
            }
            if (goal.paused) {
                Text(
                    "Продолжить",
                    Modifier
                        .clip(CircleShape)
                        .clickable(enabled = free, role = Role.Button, onClick = resume)
                        .alpha(if (free) 1f else .5f)
                        .padding(horizontal = 10.dp, vertical = 10.dp),
                    style = Type.label,
                    color = shades.accent,
                )
            }
            Caret(unfolded)
        }
        AnimatedVisibility(
            unfolded && goal.plan.isNotEmpty(),
            enter = expandVertically() + fadeIn(),
            exit = shrinkVertically() + fadeOut(),
        ) { Plan(goal.plan) }
    }
}

@Composable
private fun Plan(points: List<Point>) {
    val tall = with(LocalDensity.current) { (LocalWindowInfo.current.containerSize.height * .3f).toDp() }
    Column(
        Modifier
            .fillMaxWidth()
            .heightIn(max = tall)
            .verticalScroll(rememberScrollState())
            .padding(start = 14.dp, end = 14.dp, bottom = 12.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        for (point in points) {
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                if (point.done) Glyph(Icons.CheckCircle, 19.dp, shades.accent, "Сделано") else Glyph(Icons.Circle, 19.dp, shades.weak, "Впереди")
                Text(point.text, Modifier.weight(1f), style = Type.small, color = if (point.done) shades.weak else shades.text)
            }
        }
    }
}
