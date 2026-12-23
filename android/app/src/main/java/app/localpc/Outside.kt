package app.localpc

import android.content.Context
import android.os.SystemClock
import androidx.activity.ComponentActivity
import app.localpc.data.Computer
import app.localpc.data.Door
import app.localpc.data.Finder
import app.localpc.data.Line
import app.localpc.data.Refused
import app.localpc.data.Road
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import java.io.IOException

data class Passage(
    val offered: Boolean = false,
    val opening: Boolean = false,
    val on: Boolean = false,
)

class Outside(private val context: Context, private val session: Session) {
    private val state = MutableStateFlow(Passage())
    private var road: Road? = null
    private var asking: Job? = null
    private var left = 0L

    val passage: StateFlow<Passage> = state.asStateFlow()

    var screen: ComponentActivity? = null

    val on: Boolean
        get() = road != null

    val expired: Boolean
        get() = on && SystemClock.elapsedRealtime() - left > LINGER

    private val computer get() = session.view.value.computer

    private fun note(change: Computer.() -> Computer) {
        computer?.let { session.settle(it.change()) }
    }

    suspend fun search(computer: Computer, finder: Finder): Line? {
        val road = road
        val home = if (road == null || finder.wifi) finder.find(computer, if (road == null) null else HASTE) else null
        if (home != null) {
            leave()
            if (computer.owed) session.scope.launch { settleUp(home) }
            return home
        }
        if (road == null) {
            state.update { it.copy(offered = computer.road != null && computer.door != null) }
            return null
        }
        return try {
            road.line(computer).also { state.value = Passage(on = true) }
        } catch (e: IOException) {
            state.value = Passage()
            throw e
        }
    }

    fun learn(door: Door?) {
        if (door != null && door != computer?.door) note { copy(door = door) }
    }

    fun go() = ask("Подключиться к компьютеру", "Связь пойдёт через интернет и закроется, когда вы уйдёте из приложения") {
        val (sealed, door) = (it.road ?: return@ask) to (it.door ?: return@ask)
        val secret = Lock.open(sealed)
        try {
            leave()
            state.value = Passage(opening = true)
            road = Road.open(context, secret, door)
        } finally {
            secret.fill(0)
        }
        session.hurry()
    }

    fun allow() = ask("Разрешить подключаться не из дома", "Ключ для этого останется на телефоне под его замком") {
        val (secret, name) = Road.secret()
        val sealed = try {
            Lock.seal(secret)
        } finally {
            secret.fill(0)
        }
        session.reach().introduce(name)
        note { copy(road = sealed, asked = true, owed = false) }
        session.say("Готово. Когда компьютера не будет рядом, телефон предложит подключиться через интернет")
    }

    fun later() = note { copy(asked = true) }

    fun forbid() {
        note { copy(road = null, asked = true, owed = true) }
        Lock.forget()
        if (on) {
            session.sleep()
            session.hurry()
        } else {
            session.scope.launch { runCatching { session.reach() }.getOrNull()?.let { settleUp(it) } }
        }
    }

    private suspend fun settleUp(line: Line) = try {
        line.introduce("")
        note { copy(owed = false) }
    } catch (_: IOException) {} catch (_: Refused) {}

    suspend fun agrees(title: String = "Разрешить опасное действие"): Boolean {
        if (!on) return true
        val screen = screen ?: return false
        return Lock.confirm(screen, title, "Компьютер сделает это сразу")
    }

    private fun ask(title: String, about: String, then: suspend (Computer) -> Unit) {
        val screen = screen ?: return
        val computer = computer ?: return
        asking?.cancel()
        asking = session.scope.launch {
            try {
                if (Lock.confirm(screen, title, about)) then(computer)
            } catch (e: CancellationException) {
                throw e
            } catch (_: Lost) {
                state.value = Passage()
                note { copy(road = null, asked = false, owed = true) }
                session.say("Блокировку экрана меняли, и прежний ключ стёрся. Подключитесь дома и разрешите это заново")
            } catch (e: Exception) {
                state.update { it.copy(opening = false) }
                session.say(if (e is Refused) e.message else "Не получилось, попробуйте ещё раз")
            }
        }
    }

    fun away() {
        left = SystemClock.elapsedRealtime()
    }

    fun leave() {
        road?.close()
        road = null
        state.value = Passage()
    }

    internal fun show(passage: Passage) {
        state.value = passage
    }

    private companion object {
        const val LINGER = 60_000L
        const val HASTE = 2_500L
    }
}
