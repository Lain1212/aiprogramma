package app.localpc

import android.content.Context
import android.graphics.Bitmap
import android.net.Uri
import android.os.SystemClock
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.clearText
import androidx.compose.foundation.text.input.setTextAndPlaceCursorAtEnd
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import app.localpc.data.Item.User
import app.localpc.data.Refused
import app.localpc.data.Shelf
import app.localpc.data.modern
import app.localpc.ui.shrink
import app.localpc.ui.small
import java.util.UUID
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

/** Фото или файл, который приложат к сообщению. Фото помощник увидит, файл ляжет в «Загрузки». */
@Stable
class Cargo(val uri: Uri?, photo: Boolean, var bytes: ByteArray? = null) {
    val id: String = UUID.randomUUID().toString()
    var photo by mutableStateOf(photo)
    var name by mutableStateOf("")
    var size by mutableStateOf<Long?>(null)
    var preview by mutableStateOf<Bitmap?>(null)
    var trip by mutableStateOf<Trip>(Trip.Waiting)
    internal var look: Job? = null
}

/** Сообщение, которое ещё не отправлено. */
@Stable
class Draft(
    private val session: Session,
    private val context: Context,
    private val shelf: Shelf,
    private val carrier: Carrier,
    private val scope: CoroutineScope,
) {
    class Edit(val chat: String, val index: Int)

    val text = TextFieldState()
    val cargo = mutableStateListOf<Cargo>()

    /** Отправленное сообщение, которое исправляют. */
    var editing by mutableStateOf<Edit?>(null)

    /** «Отправить» уже нажали, а фото и файлы ещё в пути. */
    var leaving by mutableStateOf(false)
        private set

    /** Положить на компьютер и сами файлы фотографий. */
    var whole by mutableStateOf(false)

    /** Пришло из другого приложения через «Поделиться». */
    var shared by mutableStateOf(false)

    /** Поле ввода ждёт курсора. */
    var calling by mutableStateOf(false)

    val empty get() = text.text.isBlank() && cargo.isEmpty()

    fun write(words: String) = text.setTextAndPlaceCursorAtEnd(words)

    fun add(words: String, gap: String = " ") {
        if (words.isBlank()) return
        val before = text.text.trimEnd().toString()
        write(if (before.isEmpty()) words else "$before$gap$words")
    }

    fun edit(chat: String, item: User) {
        clear()
        write(item.text)
        editing = Edit(chat, item.index)
    }

    fun clear() {
        text.clearText()
        cargo.toList().forEach(::drop)
        editing = null
        whole = false
        shared = false
    }

    /** Присланное другим приложением ждёт кнопки «Отправить» и до неё никуда не уходит. */
    fun welcome(gift: Shared) {
        if (editing != null) clear()
        session.fresh()
        if (gift.text.isNotEmpty()) add(gift.text + "\n", "\n")
        shared = true
        calling = true
        gift.lost?.let(session::say)
        scope.launch {
            val pictures = gift.files.filter { shelf.image(it) }
            // Столько картинок помощник за раз не разглядит. Скорее всего, их просто переносят.
            val photos = if (pictures.size <= PICTURES) pictures else emptyList()
            attach(photos, photo = true, wait = true)
            attach(gift.files - photos.toSet(), photo = false, wait = true)
        }
    }

    fun attach(uris: List<Uri>, photo: Boolean, wait: Boolean = false) {
        val room = FILES - cargo.size
        val space = if (photo) minOf(room, PICTURES - cargo.count { it.photo }) else room
        if (uris.size > space) {
            session.say(if (photo) "Не больше шести картинок в сообщении" else "Не больше двадцати файлов в сообщении")
        }
        uris.take(space.coerceAtLeast(0)).forEach { add(Cargo(it, photo), wait) }
    }

    fun attach(picture: ByteArray) {
        if (cargo.count { it.photo } < PICTURES) add(Cargo(null, true, picture), wait = false)
    }

    private fun add(item: Cargo, wait: Boolean) {
        cargo += item
        item.look = scope.launch { inspect(item) }
        if (!wait) carry(item)
    }

    private suspend fun inspect(item: Cargo) {
        item.uri?.let { uri ->
            val label = shelf.look(uri)
            item.name = label.name
            item.size = label.size
        }
        if (!item.photo) return
        val bytes = item.bytes ?: item.uri?.let { context.shrink(it) }
        item.bytes = bytes
        // С такой картинкой телефон не справился, но файлом она дойдёт.
        if (bytes == null) item.photo = false else item.preview = small(bytes)
    }

    /** Отправляет на компьютер. Повторный вызов начинает сначала. */
    fun carry(item: Cargo) {
        val before = item.trip as? Trip.There
        item.trip = Trip.Going(0f)
        carrier.start(item, { item.trip = Trip.Waiting }) {
            item.trip = try {
                item.look?.join()
                ship(item, before)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                Trip.Failed(session.words(e))
            }
            depart()
        }
    }

    private suspend fun ship(item: Cargo, before: Trip.There?): Trip.There {
        val job = currentCoroutineContext()
        val bytes = item.bytes.takeIf { item.photo }
        val image = before?.image ?: bytes?.let { picture -> carrier.steady { it.keep(picture) } }
        val file = item.uri?.takeIf { !item.photo || whole }?.let { uri ->
            if (session.view.value.home?.modern == false) throw Refused(OLD)
            shelf.open(uri) { source ->
                item.size = source.size
                carrier.steady { line ->
                    line.send(item.name, source) { if (job.isActive) item.trip = Trip.Going(it) }
                }
            }
        }
        return Trip.There(image, file, SystemClock.elapsedRealtime())
    }

    /** Уже лежит на компьютере, и компьютер об этом ещё помнит. */
    private fun arrived(item: Cargo): Boolean {
        val there = item.trip as? Trip.There ?: return false
        val missing = item.photo && whole && item.uri != null && there.file == null
        return !missing && SystemClock.elapsedRealtime() - there.at < KEPT
    }

    fun drop(item: Cargo) {
        // Человек передумал: отправлять остальное без его слова рано.
        leaving = false
        item.look?.cancel()
        carrier.cancel(item)
        cargo.remove(item)
        (item.trip as? Trip.There)?.file?.let { session.discard(listOf(it)) }
    }

    fun send() {
        val edit = editing
        if (edit != null) {
            session.edit(edit.index, text.text.trim().toString())
            return clear()
        }
        if (empty) return
        leaving = true
        cargo.filter { it.trip is Trip.Failed }.forEach(::carry)
        depart()
    }

    /** «Отправить» нажали, но пока файлы шли, передумали. */
    fun hold() {
        leaving = false
    }

    /** Отправляет сообщение, как только всё приложенное дошло. */
    private fun depart() {
        if (cargo.any { it.trip is Trip.Failed }) leaving = false
        if (!leaving) return
        val left = cargo.filterNot(::arrived)
        if (left.isNotEmpty()) return left.filter { it.trip !is Trip.Going }.forEach(::carry)
        leaving = false
        val gone = cargo.toList()
        val there = gone.mapNotNull { it.trip as? Trip.There }
        val words = text.text.toString()
        session.send(words.trim(), there.mapNotNull { it.image }, there.mapNotNull { it.file }) { trouble ->
            if (trouble == null) {
                cargo.removeAll(gone)
                if (text.text.toString() == words) text.clearText()
                shared = false
                whole = false
            } else if (trouble is Refused && session.view.value.home?.chats?.any { it.busy } != true) {
                // Компьютер мог перезапуститься и забыть присланное. В следующий раз всё уйдёт заново.
                gone.forEach { it.trip = Trip.Waiting }
            }
        }
    }

    /** Компьютер теперь другой: номера прежнего ему ничего не скажут. */
    fun astray() {
        leaving = false
        for (item in cargo) {
            carrier.cancel(item)
            item.trip = Trip.Waiting
        }
    }

    companion object {
        const val PICTURES = 6
        const val FILES = 20
        const val OLD = "Компьютер ещё не умеет принимать файлы. Обновите на нём LocalPC Agent"

        /** Компьютер хранит неотправленное час. */
        private const val KEPT = 50 * 60_000L
    }
}
