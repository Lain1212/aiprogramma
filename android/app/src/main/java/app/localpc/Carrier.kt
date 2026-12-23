package app.localpc

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import app.localpc.data.Line
import app.localpc.data.Spoiled
import java.io.IOException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull

/** Что сейчас с файлом, который едет на компьютер или с него. */
sealed interface Trip {
    /** Ещё не тронулся. */
    data object Waiting : Trip

    data class Going(val part: Float) : Trip

    /** Дошёл. На компьютер он приходит под номером. */
    data class There(val image: String? = null, val file: String? = null, val at: Long = 0) : Trip

    data class Failed(val why: String) : Trip
}

/** Возит файлы, только пока приложение на экране. Остановленное продолжится, когда оно вернётся. */
class Carrier(private val session: Session, private val scope: CoroutineScope) {
    private class Load(val turn: (Trip) -> Unit, val work: suspend () -> Unit, var job: Job? = null)

    private val loads = LinkedHashMap<Any, Load>()
    private var open = true

    var moving by mutableStateOf(false)
        private set

    /** [turn] узнаёт, что файл тронулся или остановился на паузу. */
    fun start(key: Any, turn: (Trip) -> Unit, work: suspend () -> Unit) {
        cancel(key)
        val load = Load(turn, work)
        loads[key] = load
        moving = open
        if (open) run(key, load) else turn(Trip.Waiting)
    }

    private fun run(key: Any, load: Load) {
        load.turn(Trip.Going(0f))
        val job = scope.launch(start = CoroutineStart.LAZY) {
            load.work()
            loads.remove(key, load)
            moving = open && loads.isNotEmpty()
        }
        load.job = job
        job.start()
    }

    fun cancel(key: Any) {
        loads.remove(key)?.job?.cancel()
        moving = open && loads.isNotEmpty()
    }

    fun pause() {
        open = false
        moving = false
        for (load in loads.values) {
            load.job?.cancel()
            load.turn(Trip.Waiting)
        }
    }

    fun resume() {
        if (open) return
        open = true
        moving = loads.isNotEmpty()
        for ((key, load) in loads.toMap()) run(key, load)
    }

    /** Короткий обрыв связи передачу не отменяет. */
    suspend fun <T> steady(work: suspend (Line) -> T): T {
        for (pause in listOf(1_000L, 5_000L)) {
            try {
                return work(session.reach())
            } catch (e: Spoiled) {
                throw e
            } catch (_: IOException) {
                delay(pause)
                withTimeoutOrNull(20_000) { session.view.first { it.online } }
            }
        }
        return work(session.reach())
    }
}
