package app.localpc.ui

import android.Manifest
import android.content.ActivityNotFoundException
import android.content.Intent
import android.os.Build
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts.RequestPermission
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.Crossfade
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DrawerValue
import androidx.compose.material3.ModalNavigationDrawer
import androidx.compose.material3.Text
import androidx.compose.material3.rememberDrawerState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.core.net.toUri
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.localpc.BuildConfig
import app.localpc.Notices
import app.localpc.Session
import app.localpc.View
import app.localpc.data.compareVersions
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import java.time.LocalTime

const val APK = "https://github.com/Lain1212/aiprogramma/releases/latest/download/LocalPC-Agent.apk"

@Composable
fun Root(session: Session, view: View) {
    Crossfade(view.computer == null, label = "root") { alone ->
        if (alone) Welcome(session, view) else Room(session, view)
    }
    view.offer?.let { link ->
        Dialog(
            "Привязать к другому компьютеру?".takeIf { view.computer != null } ?: "Привязать к компьютеру?",
            "Соглашайтесь, только если этот код показал ваш компьютер: телефон будет отправлять сообщения ему.",
            "Привязать",
            { session.pair(link) },
        ) { session.decline() }
    }
}

@Composable
private fun Room(session: Session, view: View) {
    val drawer = rememberDrawerState(DrawerValue.Closed)
    val scope = rememberCoroutineScope()
    val keyboard = LocalSoftwareKeyboardController.current
    val focus = remember { FocusRequester() }
    val draft = session.draft
    var picture by rememberSaveable { mutableStateOf<String?>(null) }
    var screen by rememberSaveable { mutableStateOf(false) }
    AskToNotify(session, view)
    BackHandler(drawer.isOpen) { scope.launch { drawer.close() } }
    BackHandler(!drawer.isOpen && view.chat.isNotEmpty()) { session.fresh() }
    LaunchedEffect(view.chat) { if (draft.editing?.chat.let { it != null && it != view.chat }) draft.clear() }
    // Окно ещё выезжает, а клавиатура откроется, только когда оно станет главным.
    val front = LocalWindowInfo.current.isWindowFocused
    LaunchedEffect(front, draft.calling) {
        if (!front || !draft.calling) return@LaunchedEffect
        scope.launch { drawer.close() }
        focus.requestFocus()
        keyboard?.show()
        draft.calling = false
    }
    val glass = LocalView.current
    val moving = session.carrier.moving
    DisposableEffect(moving) {
        // Погасший экран остановил бы передачу.
        glass.keepScreenOn = moving
        onDispose { glass.keepScreenOn = false }
    }

    ModalNavigationDrawer(
        drawerContent = { Side(session, view) { scope.launch { drawer.close() } } },
        drawerState = drawer,
    ) {
        Column(
            Modifier
                .fillMaxSize()
                .background(shades.back)
                .windowInsetsPadding(WindowInsets.safeDrawing),
        ) {
            Top(session, view) {
                keyboard?.hide()
                scope.launch { drawer.open() }
            }
            AwayStrip(session, view)
            Strip(session, view)
            val thread = view.thread
            if (view.chat.isEmpty()) {
                Hello(view, busy = draft.shared && !draft.empty, Modifier.weight(1f)) {
                    draft.write(it)
                    focus.requestFocus()
                }
            } else if (thread != null) {
                val hands = remember(session) {
                    Hands(session, { picture = it }) {
                        draft.edit(session.view.value.chat, it)
                        focus.requestFocus()
                    }
                }
                Feed(thread, hands, view.free, Modifier.weight(1f))
            } else {
                Box(Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.Center) { Singularity(40.dp) }
            }
            LeavingCard(session, view)
            ParcelCards(session, view)
            GoalCard(session, view)
            Bubble(session, view)
            Gift(session, view, draft)
            Composer(session, view, draft, focus) { screen = true }
            Spacer(Modifier.height(10.dp))
        }
    }
    picture?.let {
        BackHandler { picture = null }
        PictureViewer(session, it) { picture = null }
    }
    if (screen) {
        BackHandler { screen = false }
        ScreenViewer(session, { bytes ->
            screen = false
            draft.attach(bytes)
        }) { screen = false }
    }
}

/** Спрашивает один раз и к месту: когда помощник впервые занялся делом. */
@Composable
private fun AskToNotify(session: Session, view: View) {
    val context = LocalContext.current
    val ask = rememberLauncherForActivityResult(RequestPermission()) {}
    val busy = view.home?.chats?.any { it.busy } == true
    LaunchedEffect(busy) {
        if (busy && Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU && !Notices.allowed(context) && session.mayAskToNotify()) {
            ask.launch(Manifest.permission.POST_NOTIFICATIONS)
        }
    }
}

@Composable
private fun Top(session: Session, view: View, menu: () -> Unit) {
    var open by remember { mutableStateOf(false) }
    var power by remember { mutableStateOf(false) }
    val row = view.home?.chats?.find { it.id == view.chat }
    Row(Modifier.fillMaxWidth().padding(horizontal = 6.dp, vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
        Touch(Icons.List, "Чаты", onClick = menu)
        Column(Modifier.weight(1f), horizontalAlignment = Alignment.CenterHorizontally) {
            val title = view.thread?.head?.title?.ifEmpty { null } ?: row?.title
            if (view.chat.isNotEmpty() && title != null) {
                Row(
                    Modifier.clip(CircleShape).clickable(enabled = row != null) { open = true }.padding(horizontal = 14.dp, vertical = 5.dp),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(title, Modifier.weight(1f, fill = false), style = Type.label, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Glyph(Icons.CaretDown, 12.dp, shades.weak)
                }
            }
            Readiness(view) { power = true }
        }
        Touch(Icons.NotePencil, "Новый чат", enabled = view.chat.isNotEmpty()) { session.fresh() }
    }
    if (open && row != null) ChatMenu(session, view, row) { open = false }
    if (power) Sheet({ power = false }) { Powers(session, view) }
}

/** Полоса сверху: нет связи или вышла новая версия. */
@Composable
private fun Strip(session: Session, view: View) {
    // Короткий обрыв чинится сам, о нём не нужно знать.
    var lost by remember { mutableStateOf(false) }
    LaunchedEffect(view.online) {
        if (view.online) {
            lost = false
        } else {
            delay(1500)
            lost = true
        }
    }
    val passage by session.outside.passage.collectAsStateWithLifecycle()
    AnimatedVisibility(lost && !passage.offered && !passage.opening) {
        Notice(view.trouble ?: "Ищу компьютер", "Ещё раз".takeIf { view.trouble != null }) { session.hurry() }
    }
    val version = view.home?.version.orEmpty()
    val context = LocalContext.current
    var hidden by rememberSaveable { mutableStateOf(false) }
    val order = compareVersions(version, BuildConfig.VERSION_NAME)
    AnimatedVisibility(view.online && !hidden && order != 0) {
        if (order > 0) {
            Notice("На компьютере новее: $version. Обновите приложение", "Скачать") {
                hidden = true
                try {
                    context.startActivity(Intent(Intent.ACTION_VIEW, APK.toUri()))
                } catch (_: ActivityNotFoundException) {
                    session.say("На телефоне нет браузера. Адрес: $APK")
                }
            }
        } else {
            Notice("На компьютере старая версия. Обновите её там в настройках", "Понятно") { hidden = true }
        }
    }
}

@Composable
internal fun Notice(text: String, action: String?, act: () -> Unit) {
    Row(
        Modifier
            .padding(horizontal = 12.dp, vertical = 4.dp)
            .fillMaxWidth()
            .clip(RoundedCornerShape(16.dp))
            .background(shades.raised)
            .padding(start = 14.dp, end = 4.dp, top = 4.dp, bottom = 4.dp),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (action == null) Singularity(20.dp) else Glyph(Icons.Info, 19.dp, shades.weak)
        Text(text, Modifier.weight(1f).padding(vertical = 8.dp), style = Type.small)
        action?.let {
            Text(
                it,
                Modifier.clip(CircleShape).clickable(onClick = act).padding(horizontal = 12.dp, vertical = 10.dp),
                style = Type.label,
                color = shades.accent,
            )
        }
    }
}

/** Короткое сообщение над полем ввода. */
@Composable
private fun Bubble(session: Session, view: View) {
    LaunchedEffect(view.notice) {
        if (view.notice != null) {
            delay(6_000)
            session.say(null)
        }
    }
    AnimatedContent(view.notice, label = "notice") { notice ->
        if (notice != null) {
            Row(
                Modifier
                    .padding(horizontal = 12.dp, vertical = 6.dp)
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(16.dp))
                    .background(shades.raised)
                    .clickable(onClickLabel = "Скрыть") { session.say(null) }
                    .padding(14.dp),
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Glyph(Icons.Info, 19.dp, shades.weak)
                Text(notice, Modifier.weight(1f), style = Type.small)
            }
        } else {
            Spacer(Modifier.fillMaxWidth())
        }
    }
}

private fun greeting(hour: Int) = when (hour) {
    in 5..11 -> "Доброе утро"
    in 12..17 -> "Добрый день"
    in 18..23 -> "Добрый вечер"
    else -> "Чем займёмся?"
}

private val ideas = listOf(
    "Включи музыку" to "Включи на YouTube что-нибудь спокойное",
    "Сверни все окна" to "Сверни все окна",
    "Найди в интернете" to "Найди в интернете, ",
    "Что в загрузках?" to "Посмотри, какие большие файлы лежат в загрузках",
)

@Composable
private fun Hello(view: View, busy: Boolean, modifier: Modifier, pick: (String) -> Unit) {
    val project = view.home?.projects?.find { it.id == view.project }
    Column(
        modifier.fillMaxWidth().verticalScroll(rememberScrollState()),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center,
    ) {
        Singularity(52.dp, turning = false)
        Spacer(Modifier.height(20.dp))
        Text(
            project?.name ?: remember { greeting(LocalTime.now().hour) },
            Modifier.padding(horizontal = 28.dp),
            style = Type.hello,
            textAlign = TextAlign.Center,
        )
        if (project != null) {
            Text("Новый чат проекта", Modifier.padding(top = 6.dp), style = Type.body, color = shades.weak)
        } else if (!busy) {
            Spacer(Modifier.height(26.dp))
            Row(Modifier.horizontalScroll(rememberScrollState()).padding(horizontal = 18.dp), Arrangement.spacedBy(8.dp)) {
                for ((name, text) in ideas) {
                    Text(
                        name,
                        Modifier
                            .clip(CircleShape)
                            .border(1.dp, shades.line, CircleShape)
                            .clickable { pick(text) }
                            .padding(horizontal = 15.dp, vertical = 11.dp),
                        style = Type.small,
                    )
                }
            }
        }
    }
}

@Composable
fun Dialog(title: String, text: String, yes: String, agree: () -> Unit, danger: Boolean = false, close: () -> Unit) = AlertDialog(
    close,
    confirmButton = {
        Wide(yes, fill = if (danger) shades.bad else shades.accent, ink = if (danger && shades.dark) shades.side else shades.onAccent) {
            close()
            agree()
        }
    },
    dismissButton = { Second("Отмена", onClick = close) },
    title = { Text(title, style = Type.title) },
    text = { Text(text, style = Type.body, color = shades.weak) },
    shape = RoundedCornerShape(24.dp),
    containerColor = shades.back,
)
