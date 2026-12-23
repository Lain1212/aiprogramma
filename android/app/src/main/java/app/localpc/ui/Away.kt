package app.localpc.ui

import android.content.ActivityNotFoundException
import android.content.Intent
import android.provider.Settings
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.localpc.Lock
import app.localpc.Session
import app.localpc.View

/** Всё о дороге не из дома, что видно над чатом: предложение, согласие и пометка, что связь идёт через интернет. */
@Composable
fun AwayStrip(session: Session, view: View) {
    val passage by session.outside.passage.collectAsStateWithLifecycle()
    var explaining by rememberSaveable { mutableStateOf(false) }
    AnimatedVisibility(passage.on && view.online) {
        Row(
            Modifier.fillMaxWidth().padding(bottom = 4.dp),
            Arrangement.spacedBy(6.dp, Alignment.CenterHorizontally),
            Alignment.CenterVertically,
        ) {
            Glyph(Icons.Globe, 14.dp, shades.weak)
            Text("Через интернет", style = Type.small, color = shades.weak)
        }
    }
    AnimatedVisibility(!view.online && (passage.offered || passage.opening)) { Proposal(passage.opening) { session.outside.go() } }
    val fresh = view.computer?.run { road == null && !asked } == true
    AnimatedVisibility(fresh && view.online && view.home?.door != null) {
        Notice("Этот компьютер пускает и не из дома", "Подробнее") { explaining = true }
    }
    if (explaining) Consent(session) { explaining = false }
}

@Composable
private fun Proposal(opening: Boolean, go: () -> Unit) {
    Column(
        Modifier
            .padding(horizontal = 12.dp, vertical = 4.dp)
            .fillMaxWidth()
            .clip(RoundedCornerShape(16.dp))
            .background(shades.raised)
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Text("Подключиться через интернет?", style = Type.label)
        Text("Дома компьютера не видно. Телефон попросит отпечаток или ПИН.", style = Type.small, color = shades.weak)
        if (opening) {
            Row(Modifier.height(54.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
                Singularity(24.dp)
                Text("Подключаюсь", style = Type.body)
            }
        } else {
            Wide("Подключиться", Modifier.fillMaxWidth().padding(top = 6.dp), icon = Icons.Globe, onClick = go)
        }
    }
}

/** Что человек должен знать, прежде чем согласиться. */
@Composable
private fun Consent(session: Session, gone: () -> Unit) {
    val context = LocalContext.current
    Sheet(gone) { close ->
        Column(Modifier.padding(horizontal = 28.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Text("Подключаться не из дома", style = Type.title)
            Text(
                "Телефон дойдёт до компьютера и через мобильный интернет. Каждый раз он попросит отпечаток или ПИН, " +
                    "а связь закроется, когда вы уйдёте из приложения.",
                style = Type.body,
            )
            Text(
                "Переписка зашифрована от телефона до компьютера. Встретиться им помогают бесплатные серверы iroh: " +
                    "они видят, что два устройства связаны, но не о чём. Быстроту они не обещают.",
                style = Type.small,
                color = shades.weak,
            )
            Text(
                "Когда в мобильной сети открываются только сайты из «белого списка», так подключиться не выйдет.",
                style = Type.small,
                color = shades.weak,
            )
            if (Lock.exists(context)) {
                Wide("Разрешить", Modifier.fillMaxWidth().padding(top = 8.dp)) {
                    close()
                    session.outside.allow()
                }
            } else {
                Text(
                    "Сначала включите блокировку экрана: ПИН, пароль или отпечаток. Без неё до компьютера дойдёт любой, кто возьмёт телефон.",
                    style = Type.body,
                    color = shades.bad,
                )
                Wide("Открыть настройки", Modifier.fillMaxWidth().padding(top = 8.dp)) {
                    close()
                    try {
                        context.startActivity(Intent(Settings.ACTION_SECURITY_SETTINGS))
                    } catch (_: ActivityNotFoundException) {
                        session.say("Блокировка экрана включается в настройках телефона")
                    }
                }
            }
            Second("Не нужно", Modifier.fillMaxWidth()) {
                close()
                session.outside.later()
            }
        }
    }
}

/** Строка в настройках телефона. */
@Composable
fun AwaySetting(session: Session, view: View) {
    var explaining by rememberSaveable { mutableStateOf(false) }
    val title = "Подключаться не из дома"
    val on = view.computer?.road != null
    if (on || view.online && view.home?.door != null) {
        Turn(title, "Через интернет, с отпечатком или ПИН и только пока приложение открыто", on) {
            if (it) explaining = true else session.outside.forbid()
        }
    } else {
        Entry(title, icon = Icons.Globe, about = "Сначала разрешите это на компьютере: Настройки → Телефон")
    }
    if (explaining) Consent(session) { explaining = false }
}
