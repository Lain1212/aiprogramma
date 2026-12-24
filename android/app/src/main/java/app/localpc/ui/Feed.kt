package app.localpc.ui

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import app.localpc.Session
import app.localpc.Thread
import app.localpc.data.Ask
import app.localpc.data.DiffLine
import app.localpc.data.Doing
import app.localpc.data.Item
import app.localpc.data.Item.Answer
import app.localpc.data.Item.Note
import app.localpc.data.Item.Step
import app.localpc.data.Item.Thoughts
import app.localpc.data.Item.Unknown
import app.localpc.data.Item.User
import app.localpc.data.Item.Work
import app.localpc.data.Mark
import app.localpc.data.Outcome
import app.localpc.data.Side
import app.localpc.data.Stage
import app.localpc.data.Verdict
import app.localpc.data.words
import kotlinx.coroutines.launch

class Hands(
    val session: Session,
    val picture: (String) -> Unit,
    val edit: (User) -> Unit,
)

@Composable
fun Feed(thread: Thread, hands: Hands, free: Boolean, modifier: Modifier = Modifier) {
    val list = rememberLazyListState()
    val scope = rememberCoroutineScope()
    var follow by remember(thread.head.id) { mutableStateOf(true) }
    val doing = thread.head.doing
    val count = thread.items.size + 1
    LaunchedEffect(list) {
        snapshotFlow { list.isScrollInProgress to list.canScrollForward }.collect { (moving, more) ->
            if (moving || !more) follow = !more
        }
    }
    val height by remember { derivedStateOf { list.layoutInfo.viewportSize.height } }
    LaunchedEffect(thread, height) { if (follow && !list.isScrollInProgress) list.scrollToItem(count - 1, FAR) }
    Box(modifier) {
        LazyColumn(
            Modifier.fillMaxSize(),
            list,
            contentPadding = PaddingValues(start = 18.dp, end = 18.dp, top = 10.dp, bottom = 18.dp),
            verticalArrangement = Arrangement.spacedBy(18.dp),
        ) {
            items(thread.items.size, key = { it }) { index ->
                Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    thread.items[index].forEach { Piece(it, hands) }
                    for (offer in thread.head.offers) if (offer.after == index) Offered(offer, hands.session, free)
                }
            }
            item("doing") {
                if (thread.head.resumable) Onward(free, hands.session::resume) else Now(doing, hands.session)
            }
        }
        AnimatedVisibility(
            !follow && list.canScrollForward,
            Modifier.align(Alignment.BottomCenter).padding(bottom = 10.dp),
            enter = fadeIn(),
            exit = fadeOut(),
        ) {
            Touch(
                Icons.ArrowDown,
                "К последнему сообщению",
                Modifier.border(1.dp, shades.line, CircleShape),
                size = 18.dp,
                fill = shades.field,
            ) {
                follow = true
                scope.launch { list.animateScrollToItem(count - 1, FAR) }
            }
        }
    }
}

private const val FAR = 1_000_000

@Composable
private fun Piece(item: Item, hands: Hands) {
    when (item) {
        is User -> Said(item, hands)
        is Answer -> Reply(item, hands.session)
        is Thoughts -> Mused(item)
        is Work -> Worked(item, hands)
        is Step -> Stepped(item, hands)
        is Note -> Text(item.text, style = Type.small, color = shades.weak)
        Unknown -> Text("Обновите приложение, чтобы увидеть это", style = Type.small, color = shades.weak)
    }
}

@Composable
private fun Said(item: User, hands: Hands) {
    val context = LocalContext.current
    val haptic = LocalHapticFeedback.current
    var menu by remember { mutableStateOf(false) }
    val (words, files) = remember(item.text) { parted(item.text) }
    Column(
        Modifier.fillMaxWidth(),
        horizontalAlignment = Alignment.End,
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        for (file in files) Enclosed(file)
        if (item.images.isNotEmpty()) {
            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                val side = if (item.images.size == 1) 200.dp else 120.dp
                item.images.forEach { Picture(hands.session, it, side, open = hands.picture) }
            }
        }
        if (words.isNotBlank()) {
            Box {
                Text(
                    words,
                    Modifier
                        .widthIn(max = 320.dp)
                        .clip(RoundedCornerShape(20.dp, 20.dp, 6.dp, 20.dp))
                        .background(shades.raised)
                        .combinedClickable(
                            onLongClick = {
                                haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                                menu = true
                            },
                            onLongClickLabel = "Скопировать или изменить",
                            onClick = {},
                        )
                        .padding(horizontal = 16.dp, vertical = 11.dp),
                    style = Type.body,
                )
                DropdownMenu(menu, { menu = false }, shape = RoundedCornerShape(14.dp), containerColor = shades.field) {
                    Choice("Скопировать", Icons.Copy) {
                        menu = false
                        context.copy(item.text)
                    }
                    Choice("Изменить", Icons.PencilSimple) {
                        menu = false
                        hands.edit(item)
                    }
                }
            }
        }
    }
}

@Composable
fun Choice(name: String, icon: ImageVector, tint: Color = shades.text, onClick: () -> Unit) = DropdownMenuItem(
    { Text(name, style = Type.body, color = tint) },
    onClick,
    leadingIcon = { Glyph(icon, 19.dp, if (tint == shades.text) shades.weak else tint) },
)

@Composable
private fun Reply(item: Answer, session: Session) {
    Column {
        SelectionContainer { Markdown(item.text) }
        if (item.last) {
            Row(Modifier.padding(top = 2.dp), verticalAlignment = Alignment.CenterVertically) {
                Box(Modifier.width(32.dp)) { Copier(item.text, "Скопировать ответ") }
                Touch(Icons.ArrowsClockwise, "Ответить заново", size = 17.dp, tint = shades.weak) { session.retry() }
                Text(item.info, Modifier.padding(start = 4.dp), style = Type.small, color = shades.weak)
            }
        }
    }
}

@Composable
internal fun Onward(free: Boolean, resume: () -> Unit) = Text(
    "Продолжить",
    Modifier
        .offset(x = (-10).dp)
        .clip(CircleShape)
        .clickable(enabled = free, role = Role.Button, onClick = resume)
        .alpha(if (free) 1f else .5f)
        .padding(horizontal = 10.dp, vertical = 10.dp),
    style = Type.label,
    color = shades.accent,
)

@Composable
internal fun Caret(open: Boolean) {
    val turn by animateFloatAsState(if (open) 90f else 0f, label = "caret")
    Glyph(Icons.CaretRight, 13.dp, shades.weak, modifier = Modifier.rotate(turn))
}

@Composable
private fun Fold(open: Boolean, toggle: () -> Unit, head: @Composable () -> Unit, body: @Composable () -> Unit) {
    Column {
        Row(
            Modifier
                .clip(RoundedCornerShape(10.dp))
                .clickable(onClickLabel = if (open) "Свернуть" else "Раскрыть", onClick = toggle)
                .heightIn(min = 36.dp)
                .padding(vertical = 5.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            head()
            Caret(open)
        }
        AnimatedVisibility(open, enter = expandVertically() + fadeIn(), exit = shrinkVertically() + fadeOut()) { body() }
    }
}

@Composable
private fun Threaded(content: @Composable () -> Unit) {
    Box(Modifier.padding(start = 9.dp, top = 6.dp, bottom = 4.dp).rail(shades.line, 1.5.dp).padding(start = 17.5.dp)) { content() }
}

@Composable
private fun Mused(item: Thoughts) {
    var open by rememberSaveable { mutableStateOf(false) }
    Fold(
        open,
        { open = !open },
        head = {
            Glyph(Icons.Brain, 18.dp, shades.weak)
            if (item.busy) Shimmer(item.title) else Text(item.title, style = Type.small, color = shades.weak)
        },
    ) {
        Threaded {
            SelectionContainer { Markdown(item.text, style = Type.small.copy(color = shades.weak)) }
        }
    }
}

@Composable
private fun Worked(item: Work, hands: Hands) {
    var open by rememberSaveable { mutableStateOf(false) }
    Fold(
        open,
        { open = !open },
        head = { Text(item.title, style = Type.small, color = shades.weak) },
    ) {
        Threaded {
            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) { item.items.forEach { Piece(it, hands) } }
        }
    }
}

private fun icon(mark: Mark): ImageVector = when (mark) {
    Mark.Terminal -> Icons.TerminalWindow
    Mark.File -> Icons.FileText
    Mark.Create -> Icons.FilePlus
    Mark.Edit -> Icons.PencilSimple
    Mark.Search -> Icons.MagnifyingGlass
    Mark.Folder -> Icons.Folder
    Mark.Trash -> Icons.Trash
    Mark.Memory -> Icons.Brain
    Mark.Globe -> Icons.Globe
    Mark.Play -> Icons.PlayCircle
    Mark.Eye -> Icons.Eye
    Mark.Pointer -> Icons.CursorClick
    Mark.Keyboard -> Icons.Keyboard
    Mark.Window -> Icons.AppWindow
    Mark.Helpers -> Icons.UsersThree
    Mark.Skill -> Icons.PuzzlePiece
    Mark.Phone -> Icons.DeviceMobile
    Mark.Clock -> Icons.Clock
    Mark.Other -> Icons.Wrench
}

@Composable
private fun Stepped(step: Step, hands: Hands) {
    var open by rememberSaveable { mutableStateOf(false) }
    val more = step.request.isNotEmpty() || step.result.isNotEmpty() || step.change.isNotEmpty() || step.images.isNotEmpty()
    Column {
        Row(
            Modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(10.dp))
                .then(if (more) Modifier.clickable { open = !open } else Modifier)
                .heightIn(min = 36.dp)
                .padding(vertical = 5.dp),
            horizontalArrangement = Arrangement.spacedBy(10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Glyph(icon(step.mark), 18.dp, if (step.outcome == Outcome.Ok) shades.weak else shades.bad)
            Text(
                step.title,
                Modifier.weight(1f, fill = false),
                style = Type.small,
                color = shades.text,
                maxLines = if (open) 8 else 2,
                overflow = TextOverflow.Ellipsis,
            )
            when (step.outcome) {
                Outcome.Denied -> Text("отказано", style = Type.small, color = shades.bad)
                Outcome.Failed -> Text("не вышло", style = Type.small, color = shades.bad)
                else -> Counts(step.added, step.removed)
            }
            if (more) Caret(open)
        }
        AnimatedVisibility(open && more, enter = expandVertically() + fadeIn(), exit = shrinkVertically() + fadeOut()) {
            Details(step, hands)
        }
    }
}

@Composable
private fun Counts(added: Int, removed: Int) {
    if (added + removed == 0) return
    Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        Text("+$added", style = Type.small, color = shades.good)
        Text("−$removed", style = Type.small, color = shades.bad)
    }
}

@Composable
private fun Details(step: Step, hands: Hands) {
    Column(
        Modifier.fillMaxWidth().padding(top = 4.dp, bottom = 8.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        if (step.request.isNotEmpty()) Paper(step.request)
        if (step.change.isNotEmpty()) Change(step.change)
        if (step.result.isNotEmpty()) {
            if (step.markdown) {
                Markdown(step.result, style = Type.small.copy(color = shades.text))
            } else {
                Paper(step.result, shades.weak)
            }
        }
        if (step.images.isNotEmpty()) {
            Row(Modifier.horizontalScroll(rememberScrollState()), Arrangement.spacedBy(8.dp)) {
                step.images.forEach { Picture(hands.session, it, 150.dp, open = hands.picture) }
            }
        }
    }
}

@Composable
private fun Paper(text: String, ink: Color = shades.text) {
    Box(Modifier.fillMaxWidth().heightIn(max = 320.dp).clip(RoundedCornerShape(12.dp)).background(shades.side)) {
        SelectionContainer(Modifier.verticalScroll(rememberScrollState())) {
            Text(text, Modifier.padding(12.dp), style = Type.code.copy(color = ink))
        }
    }
}

@Composable
private fun Change(lines: List<DiffLine>) {
    val shape = RoundedCornerShape(12.dp)
    Column(
        Modifier
            .fillMaxWidth()
            .heightIn(max = 360.dp)
            .clip(shape)
            .background(shades.side)
            .verticalScroll(rememberScrollState())
            .padding(vertical = 8.dp),
    ) {
        for (line in lines) {
            val (ink, sign) = when (line.side) {
                Side.New -> shades.good to "+"
                Side.Gone -> shades.bad to "−"
                Side.Same -> shades.weak to " "
                null -> shades.weak to "⋯"
            }
            val fill = if (line.side == Side.New || line.side == Side.Gone) ink.copy(alpha = .12f) else Color.Transparent
            Row(Modifier.fillMaxWidth().background(fill).padding(horizontal = 12.dp)) {
                Text(sign, Modifier.width(16.dp), style = Type.code, color = ink)
                Text(line.text, style = Type.code, color = if (line.side == Side.Same) shades.weak else shades.text)
            }
        }
    }
}

@Composable
fun Shimmer(text: String, modifier: Modifier = Modifier, style: TextStyle = Type.small) {
    val run by rememberInfiniteTransition(label = "shimmer").animateFloat(
        initialValue = -1f,
        targetValue = 2f,
        animationSpec = infiniteRepeatable(tween(1700, easing = LinearEasing)),
        label = "run",
    )
    val brush = Brush.linearGradient(
        listOf(shades.weak, shades.text, shades.weak),
        start = Offset(run * 420f, 0f),
        end = Offset(run * 420f + 260f, 0f),
    )
    Text(text, modifier, style = style.copy(brush = brush))
}

@Composable
private fun Now(doing: Doing, session: Session) {
    if (!doing.busy) return
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        for (helper in doing.helpers) {
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                when (helper.stage) {
                    Stage.Done -> Glyph(Icons.Check, 18.dp, shades.good)
                    Stage.Failed -> Glyph(Icons.X, 18.dp, shades.bad)
                    Stage.Working -> Singularity(18.dp)
                    else -> Singularity(18.dp, turning = false)
                }
                Column {
                    Text(helper.task, style = Type.small, maxLines = 2, overflow = TextOverflow.Ellipsis)
                    if (helper.note.isNotEmpty()) {
                        Text(helper.note, style = Type.small, color = shades.weak, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                }
            }
        }
        val ask = doing.ask
        if (ask != null) {
            Question(ask, session)
        } else {
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
                Singularity(24.dp)
                AnimatedContent(doing.text.orEmpty(), label = "doing") { text ->
                    if (text.isNotEmpty()) Shimmer(text)
                }
            }
        }
        doing.waiting?.let {
            Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.End) {
                Text(
                    it,
                    Modifier
                        .widthIn(max = 320.dp)
                        .border(1.dp, shades.line, RoundedCornerShape(20.dp, 20.dp, 6.dp, 20.dp))
                        .padding(horizontal = 16.dp, vertical = 11.dp),
                    style = Type.body,
                    color = shades.weak,
                )
                Text("Прочитает после этого шага", Modifier.padding(top = 4.dp), style = Type.small, color = shades.weak)
            }
        }
    }
}

@Composable
private fun Question(ask: Ask, session: Session) {
    val shape = RoundedCornerShape(20.dp)
    val danger = ask.danger != null
    var answered by remember(ask.id) { mutableStateOf(false) }
    fun answer(verdict: Verdict) {
        answered = true
        session.decide(ask.id, verdict) { answered = false }
    }
    Column(
        Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(shades.field)
            .border(1.dp, if (danger) shades.bad.copy(alpha = .6f) else shades.line, shape)
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Row(horizontalArrangement = Arrangement.spacedBy(9.dp), verticalAlignment = Alignment.CenterVertically) {
            Glyph(if (danger) Icons.Warning else Icons.Hand, 20.dp, if (danger) shades.bad else shades.accent)
            Text(ask.danger ?: "Разрешить это действие?", style = Type.label, color = if (danger) shades.bad else shades.text)
        }
        if (ask.words.isNotEmpty()) SelectionContainer { Text(ask.words, style = Type.body) }
        if (ask.place.isNotEmpty()) Text(ask.place, style = Type.small, color = shades.weak)
        if (ask.detail.isNotEmpty()) Paper(ask.detail)
        if (ask.change.isNotEmpty()) Change(ask.change)
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Second("Нет", Modifier.weight(1f), enabled = !answered) { answer(Verdict.Deny) }
            Wide(
                "Разрешить",
                Modifier.weight(1.6f),
                fill = if (danger) shades.bad else shades.accent,
                ink = if (danger && shades.dark) shades.side else shades.onAccent,
                enabled = !answered,
            ) { answer(Verdict.Once) }
        }
        ask.more?.let { more ->
            Second(more, Modifier.fillMaxWidth(), enabled = !answered) {
                answer(Verdict.More)
            }
        }
    }
}
