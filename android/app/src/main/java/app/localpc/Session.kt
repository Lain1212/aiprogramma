package app.localpc

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.os.Build
import android.util.LruCache
import app.localpc.data.Ask
import app.localpc.data.Blocked
import app.localpc.data.Computer
import app.localpc.data.Done
import app.localpc.data.Finder
import app.localpc.data.Head
import app.localpc.data.Home
import app.localpc.data.Invite
import app.localpc.data.Item
import app.localpc.data.Item.Answer
import app.localpc.data.Item.Work
import app.localpc.data.Line
import app.localpc.data.Look
import app.localpc.data.Mode
import app.localpc.data.News
import app.localpc.data.Order
import app.localpc.data.Refused
import app.localpc.data.Shelf
import app.localpc.data.Spoiled
import app.localpc.data.Store
import app.localpc.data.Stranger
import app.localpc.data.Verdict
import java.io.IOException
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

data class Thread(val head: Head, val items: List<List<Item>>)

/** Всё, что видно на экране. */
data class View(
    val computer: Computer? = null,
    val look: Look = Look.Auto,
    val online: Boolean = false,
    /** Почему нет связи. Пусто, пока телефон ещё пробует. */
    val trouble: String? = null,
    val pairing: Boolean = false,
    /** Ссылка пришла из другого приложения: сначала спросить. */
    val offer: String? = null,
    val home: Home? = null,
    /** Открытый чат. Пусто — новый. */
    val chat: String = "",
    /** В каком проекте начнётся новый чат. */
    val project: String = "",
    val thread: Thread? = null,
    val sending: Boolean = false,
    val notice: String? = null,
) {
    /** Компьютер на связи и ничем не занят: ему можно поручить новое. */
    val free: Boolean
        get() = online && !sending && home?.chats.orEmpty().none { it.busy }
}

/** Чем компьютер занят, пока телефон в кармане. */
data class Task(val chat: String, val title: String, val text: String?, val ask: Ask?)

class Session(context: Context) {
    internal val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val store = Store(context)
    private val finder = Finder(context)
    private val state = MutableStateFlow(View(computer = store.computer, look = store.look))
    private val work = MutableStateFlow<Task?>(null)

    /** Какой чат слушаем. В кармане это тот, где идёт работа, а не тот, что открыт. */
    private val listening = MutableStateFlow("")

    /** Приложение на экране. Только тогда компьютер предлагает телефону файлы. */
    private val aboard = MutableStateFlow(true)
    private val threads = object : LinkedHashMap<String, Thread>(16, .75f, true) {
        override fun removeEldestEntry(eldest: Map.Entry<String, Thread>) = size > 12
    }
    private val pictures = object : LruCache<String, Bitmap>(48 * 1024 * 1024) {
        override fun sizeOf(key: String, value: Bitmap) = value.byteCount
    }
    private var line: Line? = null
    private var loop: Job? = null
    private var rest: Job? = null
    private var pocketed = false
    private val shelf = Shelf(context)
    val carrier = Carrier(this, scope)
    val draft = Draft(this, context, shelf, carrier, scope)
    val parcels = Parcels(this, shelf, carrier)

    /** Дорога через интернет, когда компьютера нет рядом. */
    val outside = Outside(context, this)

    val view: StateFlow<View> = state.asStateFlow()
    val task: StateFlow<Task?> = work.asStateFlow()

    /** Есть ли за чем следить. Только что отправленное тоже считается, хотя работа ещё не началась. */
    val busy: Boolean
        get() = !outside.on && (work.value != null || state.value.run { sending || thread?.head?.doing?.busy == true })

    // Связь

    /** Приложение на экране. */
    fun wake() {
        rest?.cancel()
        if (outside.expired) sleep()
        pocketed = false
        listening.value = state.value.chat
        aboard.value = true
        connect()
        carrier.resume()
    }

    /** Приложение свернули. Пока идёт работа, связь держит [Watcher]. */
    fun doze() {
        rest?.cancel()
        outside.away()
        pocketed = true
        work.value?.let { listening.value = it.chat }
        rest = scope.launch {
            // Камера и выбор фото тоже закрывают приложение, но ненадолго.
            delay(60_000)
            aboard.value = false
            carrier.pause()
            if (outside.on || work.value == null) sleep()
        }
    }

    fun sleep() {
        loop?.cancel()
        loop = null
        line = null
        outside.leave()
        work.value = null
        state.update { it.copy(online = false) }
    }

    private fun connect() {
        if (loop?.isActive == true || state.value.computer == null) return
        loop = scope.launch {
            var pause = 400L
            while (true) {
                val computer = state.value.computer ?: return@launch
                try {
                    val found = line ?: outside.search(computer, finder) ?: throw IOException()
                    line = found
                    if (!outside.on) remember(computer, found)
                    listening.combine(aboard, ::Pair).collectLatest { (chat, open) ->
                        found.live(chat, open).collect {
                            pause = 400
                            hear(chat, it)
                        }
                        throw IOException("Компьютер закрыл связь")
                    }
                } catch (e: CancellationException) {
                    throw e
                } catch (_: Stranger) {
                    unpaired("Компьютер отвязал этот телефон")
                    return@launch
                } catch (e: Exception) {
                    line = null
                    state.update { it.copy(online = false, trouble = (e as? Blocked)?.message ?: why()) }
                }
                delay(pause)
                pause = (pause * 2).coerceAtMost(5_000)
            }
        }
    }

    /** Попробовать прямо сейчас, не дожидаясь паузы. */
    fun hurry() {
        loop?.cancel()
        loop = null
        state.update { it.copy(trouble = null) }
        connect()
    }

    private fun why(): String = when {
        !finder.wifi -> "Подключите телефон к домашнему Wi-Fi"
        finder.vpn -> "Не вижу компьютер. На телефоне включён VPN, он может мешать"
        else -> "Не вижу компьютер. Проверьте, что он включён и на нём открыт LocalPC Agent"
    }

    private fun remember(computer: Computer, found: Line) {
        if (computer.hosts.firstOrNull() == found.host && computer.port == found.port) return
        val hosts = (listOf(found.host) + computer.hosts).distinct().take(8)
        settle(computer.copy(hosts = hosts, port = found.port))
    }

    internal fun settle(computer: Computer) {
        store.computer = computer
        state.update { it.copy(computer = computer) }
    }

    fun pair(link: String) {
        val invite = Invite.parse(link) ?: return say("Это не тот код. Он на компьютере: Настройки → Телефон")
        if (state.value.pairing) return
        state.update { it.copy(pairing = true, offer = null, notice = null) }
        scope.launch {
            try {
                val found = finder.find(invite) ?: throw Refused(
                    "Компьютер не отвечает. Подключите телефон к тому же Wi-Fi" +
                        (if (finder.vpn) ", выключите на нём VPN" else "") +
                        " и нажмите «Разрешить», если Windows спросит про доступ к сети",
                )
                val welcome = found.pair(invite.code, Build.MODEL)
                sleep()
                forgetEverything()
                val hosts = (listOf(found.host) + invite.hosts).distinct()
                settle(Computer(welcome.pc, hosts, found.port, invite.print, welcome.key))
                connect()
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                tell(e)
            } finally {
                state.update { it.copy(pairing = false) }
            }
        }
    }

    /** Код мог подсунуть чужой сайт, поэтому без согласия по нему не идём. */
    fun offer(link: String) = state.update { it.copy(offer = link) }

    fun decline() = state.update { it.copy(offer = null) }

    fun unpair() = unpaired(null)

    private fun unpaired(why: String?) {
        store.computer = null
        forgetEverything()
        state.update { View(look = it.look, notice = why) }
        sleep()
    }

    private fun forgetEverything() {
        threads.clear()
        pictures.evictAll()
        listening.value = ""
        draft.astray()
        parcels.clear()
        state.update { View(computer = it.computer, look = it.look, pairing = it.pairing) }
    }

    // Новости

    private fun hear(chat: String, news: News) {
        news.home?.let { home ->
            state.update { it.copy(home = home) }
            outside.learn(home.door)
        }
        news.chat?.let { head ->
            val known = threads[head.id]?.items.orEmpty()
            val thread = Thread(head, known.take(news.from) + news.items)
            threads[head.id] = thread
            state.update { if (it.chat == head.id) it.copy(thread = thread) else it }
        }
        if (news.gone) {
            threads.remove(chat)
            if (state.value.chat == chat) fresh()
        }
        state.update { if (it.online && it.trouble == null) it else it.copy(online = true, trouble = null) }
        work.value = state.value.home?.chats?.firstOrNull { it.busy }?.let { row ->
            val doing = threads[row.id]?.head?.doing
            Task(row.id, row.title, doing?.text, doing?.ask)
        }
        // Следующую задачу могли дать с компьютера и в другом чате.
        if (pocketed) work.value?.let { listening.value = it.chat }
    }

    /** Чем закончился разговор: для уведомления. */
    fun outcome(chat: String): String? {
        fun last(items: List<Item>): String? = items.asReversed().firstNotNullOfOrNull { item ->
            when (item) {
                is Answer -> item.text
                is Work -> last(item.items)
                else -> null
            }
        }
        return threads[chat]?.items?.lastOrNull()?.let(::last)
    }

    // Чаты

    fun open(chat: String) {
        state.update { it.copy(chat = chat, project = "", thread = threads[chat]) }
        listening.value = chat
    }

    fun fresh(project: String = "") {
        state.update { it.copy(chat = "", project = project, thread = null) }
        listening.value = ""
    }

    /** [sent] узнаёт, что помешало, или получает `null`, если всё ушло. */
    fun send(text: String, images: List<String>, files: List<String>, sent: (Exception?) -> Unit) {
        val (chat, project) = state.value.run { chat to project }
        begin(Order.Send(chat, project, text, images, files), sent) { done ->
            if (state.value.chat == chat && done.chat != chat) open(done.chat)
        }
    }

    /** Помощник запишет навык по законченной задаче. */
    fun teach() = send(TEACH, emptyList(), emptyList()) {}

    /** Продолжить прерванную задачу с того же места. */
    fun resume() = begin(Order.Resume(state.value.chat))

    /** Вернуть файлы на компьютере, какими они были до задачи. */
    fun undo(task: String) {
        val chat = state.value.chat
        scope.launch { if (outside.agrees("Вернуть файлы, как было")) order(Order.Undo(chat, task)) }
    }

    /** Просьба, после которой помощник начнёт работать. */
    private fun begin(wish: Order, sent: (Exception?) -> Unit = {}, then: (Done) -> Unit = {}) {
        state.update { it.copy(sending = true) }
        val after = { trouble: Exception? ->
            state.update { it.copy(sending = false) }
            sent(trouble)
        }
        order(wish, after, then)
    }

    fun edit(index: Int, text: String) = order(Order.Edit(state.value.chat, index, text))

    fun retry() = order(Order.Retry(state.value.chat))

    /** Возвращает в поле ввода то, что помощник не успел прочитать. */
    fun stop(back: (String) -> Unit) = order(Order.Stop(state.value.chat)) { back(it.text) }

    /** [back] возвращает кнопки, если владелец передумал подтверждать опасное. */
    fun decide(question: Long, answer: Verdict, back: () -> Unit = {}) {
        val danger = threads.values.any { it.head.doing.ask?.run { id == question && danger != null } == true }
        scope.launch {
            if (answer == Verdict.Deny || !danger || outside.agrees()) order(Order.Decide(question, answer)) else back()
        }
    }

    fun rename(chat: String, title: String) = order(Order.Rename(chat, title))

    fun pin(chat: String, on: Boolean) = order(Order.Pin(chat, on))

    fun move(chat: String, project: String) = order(Order.Move(chat, project))

    fun delete(chat: String) = order(Order.Delete(chat)) { if (state.value.chat == chat) fresh() }

    fun choose(model: String) = order(Order.Model(model))

    /** Запускает или останавливает модель на компьютере. */
    fun power(on: Boolean) = order(Order.Engine(on))

    /** Файл сохранён или не нужен: компьютеру больше не нужно его предлагать. */
    fun settle(parcel: String) = whisper(Order.Parcel(parcel))

    fun discard(files: List<String>) = whisper(Order.Discard(files))

    fun tune(mode: Mode? = null, think: Boolean? = null, web: Boolean? = null) =
        order(Order.Set(mode, think, web))

    fun fetchVoice() = order(Order.Voice)

    /** Отменяет выключение компьютера. */
    fun stay() = order(Order.Stay)

    private fun order(order: Order, after: (Exception?) -> Unit = {}, then: (Done) -> Unit = {}) {
        scope.launch {
            val trouble = try {
                then(reach().order(order))
                null
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                e.also(::tell)
            }
            after(trouble)
        }
    }

    /** Просьба, о неудаче которой человеку знать незачем. */
    private fun whisper(order: Order) {
        scope.launch {
            try {
                reach().order(order)
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                // Компьютер сам забудет о файле через час.
            }
        }
    }

    internal fun reach(): Line = line ?: throw IOException()

    // Картинки и звук

    suspend fun screen(): ByteArray? = attempt { reach().screen() }

    suspend fun listen(sound: ByteArray): String? = attempt { reach().hear(sound) }

    suspend fun picture(name: String): Bitmap? = pictures[name] ?: try {
        val bytes = reach().picture(name)
        withContext(Dispatchers.Default) { BitmapFactory.decodeByteArray(bytes, 0, bytes.size) }
            ?.also { pictures.put(name, it) }
    } catch (e: CancellationException) {
        throw e
    } catch (_: Exception) {
        null
    }

    private suspend fun <T> attempt(work: suspend () -> T): T? = try {
        work()
    } catch (e: CancellationException) {
        throw e
    } catch (e: Exception) {
        tell(e)
        null
    }

    // Мелочи

    private fun tell(e: Exception) = say(words(e))

    /** Что случилось, словами. */
    internal fun words(e: Exception): String = when (e) {
        is Refused, is Stranger, is Spoiled -> e.message.orEmpty()
        else -> "Компьютер не отвечает, попробуйте ещё раз"
    }

    fun say(text: String?) = state.update { it.copy(notice = text) }

    fun dress(look: Look) {
        store.look = look
        state.update { it.copy(look = look) }
    }

    /** Просить ли разрешение на уведомления. Второй раз не просим. */
    fun mayAskToNotify(): Boolean = !store.askedToNotify.also { store.askedToNotify = true }

    /** Для снимков экранов: показать готовое состояние без компьютера. */
    internal fun show(view: View) {
        state.value = view
    }

    private companion object {
        const val TEACH = "Запомни, как это делать"
    }
}
