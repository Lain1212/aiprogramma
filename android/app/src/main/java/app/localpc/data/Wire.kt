// Создано из src/phone/wire.rs, руками не менять.
// Если проверка нашла разницу, свежий файл лежит в снимках задания Check.
package app.localpc.data

import kotlinx.serialization.ExperimentalSerializationApi
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonClassDiscriminator

@Serializable
data class ChatRow(
    val id: String = "",
    val title: String = "",
    val at: Long = 0,
    val pinned: Boolean = false,
    val project: String = "",
    val busy: Boolean = false,
)

@Serializable
data class Project(
    val id: String = "",
    val name: String = "",
)

@Serializable
data class Model(
    val id: String = "",
    val name: String = "",
    val about: String = "",
    val chosen: Boolean = false,
)

@Serializable
enum class Power {
    @SerialName("off")
    Off,

    @SerialName("loading")
    Loading,

    @SerialName("ready")
    Ready,

    @SerialName("failed")
    Failed,
}

@Serializable
data class Engine(
    val state: Power = Power.Off,
    val text: String = "",
)

@Serializable
enum class Mode {
    @SerialName("chat")
    Chat,

    @SerialName("ask")
    Ask,

    @SerialName("auto")
    Auto,
}

@Serializable
enum class Ears {
    @SerialName("missing")
    Missing,

    @SerialName("loading")
    Loading,

    @SerialName("ready")
    Ready,
}

/** Готов ли компьютер разбирать речь с телефона. */
@Serializable
data class Hearing(
    val state: Ears = Ears.Missing,
    /** Какая часть уже скачана. */
    val part: Float? = null,
)

@Serializable
data class Skill(
    val name: String = "",
    val about: String = "",
)

@Serializable
data class Parcel(
    val id: String = "",
    val name: String = "",
    val bytes: Long = 0,
)

@Serializable
data class Door(
    val id: String = "",
    val relay: String = "",
)

@Serializable
data class Home(
    val pc: String = "",
    val version: String = "",
    val chats: List<ChatRow> = emptyList(),
    val projects: List<Project> = emptyList(),
    val models: List<Model> = emptyList(),
    val engine: Engine = Engine(),
    val mode: Mode = Mode.Ask,
    val think: Boolean = false,
    val web: Boolean = false,
    val voice: Hearing = Hearing(),
    val skills: List<Skill> = emptyList(),
    /** Файлы, которые помощник предлагает сохранить на телефоне. */
    val parcels: List<Parcel> = emptyList(),
    /** Как найти компьютер не из дома. Пусто, если это выключено или ещё не готово. */
    val door: Door? = null,
    /** Компьютер вот-вот выключится или уснёт. Передумать просит `Stay`. */
    val leaving: String? = null,
)

@Serializable
enum class Stage {
    @SerialName("waiting")
    Waiting,

    @SerialName("working")
    Working,

    @SerialName("done")
    Done,

    @SerialName("failed")
    Failed,
}

@Serializable
data class Helper(
    val task: String = "",
    val stage: Stage = Stage.Waiting,
    val note: String = "",
)

@Serializable
enum class Side {
    @SerialName("same")
    Same,

    @SerialName("gone")
    Gone,

    @SerialName("new")
    New,
}

/** Строка правки. Без стороны — пропуск. */
@Serializable
data class DiffLine(
    val side: Side? = null,
    val text: String = "",
)

@Serializable
data class Ask(
    val id: Long = 0,
    val title: String = "",
    val detail: String = "",
    /** Чем опасно. Такое разрешают только один раз. */
    val danger: String? = null,
    /** Что ещё можно разрешить заодно. */
    val more: String? = null,
    val place: String = "",
    val change: List<DiffLine> = emptyList(),
)

/** Что происходит в чате прямо сейчас. */
@Serializable
data class Doing(
    val busy: Boolean = false,
    val text: String? = null,
    val helpers: List<Helper> = emptyList(),
    val ask: Ask? = null,
    /** Дополнение, которое помощник ещё не прочитал. */
    val waiting: String? = null,
)

@Serializable
data class Point(
    val text: String = "",
    val done: Boolean = false,
)

/** К чему идёт помощник, пока задача не закончена. Времени здесь нет: из-за него чат уходил бы на телефон каждую секунду. */
@Serializable
data class Goal(
    val text: String = "",
    val plan: List<Point> = emptyList(),
    /** Сколько действий уже сделано. */
    val steps: Int = 0,
    /** Работа прервалась. Продолжить её просит `Resume`. */
    val paused: Boolean = false,
)

/** Что сделать с законченной задачей: вернуть файлы или запомнить, как её делать. */
@Serializable
data class Offer(
    /** Под каким куском переписки это показать. */
    val after: Int = 0,
    /** Номер задачи для просьбы `Undo`. */
    val task: String = "",
    /** Сколько файлов можно вернуть. Ноль значит, что кнопка не нужна. */
    val files: Int = 0,
    /** Файлы уже вернули, об этом стоит написать вместо кнопки. */
    val done: Boolean = false,
    /** Чего вернуть не получится. Показать рядом с кнопкой. */
    val note: String = "",
    /** Показать кнопку «Запомнить, как это делать». Она отправляет обычное сообщение «Запомни, как это делать». */
    val teach: Boolean = false,
)

@Serializable
data class Head(
    val id: String = "",
    val title: String = "",
    val project: String = "",
    val pinned: Boolean = false,
    val doing: Doing = Doing(),
    val goal: Goal? = null,
    /** Что предложить под законченными задачами. */
    val offers: List<Offer> = emptyList(),
)

@Serializable
enum class Mark {
    @SerialName("terminal")
    Terminal,

    @SerialName("file")
    File,

    @SerialName("create")
    Create,

    @SerialName("edit")
    Edit,

    @SerialName("search")
    Search,

    @SerialName("folder")
    Folder,

    @SerialName("trash")
    Trash,

    @SerialName("memory")
    Memory,

    @SerialName("globe")
    Globe,

    @SerialName("play")
    Play,

    @SerialName("eye")
    Eye,

    @SerialName("pointer")
    Pointer,

    @SerialName("keyboard")
    Keyboard,

    @SerialName("window")
    Window,

    @SerialName("helpers")
    Helpers,

    @SerialName("skill")
    Skill,

    @SerialName("phone")
    Phone,

    @SerialName("clock")
    Clock,

    @SerialName("other")
    Other,
}

@Serializable
enum class Outcome {
    @SerialName("ok")
    Ok,

    @SerialName("failed")
    Failed,

    @SerialName("denied")
    Denied,
}

@OptIn(ExperimentalSerializationApi::class)
@Serializable
@JsonClassDiscriminator("kind")
sealed interface Item {
    @SerialName("user")
    @Serializable
    data class User(
        val index: Int = 0,
        val text: String = "",
        val images: List<String> = emptyList(),
    ) : Item

    @SerialName("thoughts")
    @Serializable
    data class Thoughts(
        val title: String = "",
        val text: String = "",
        val busy: Boolean = false,
    ) : Item

    @SerialName("answer")
    @Serializable
    data class Answer(
        val text: String = "",
        val info: String = "",
        val last: Boolean = false,
    ) : Item

    @SerialName("step")
    @Serializable
    data class Step(
        val mark: Mark = Mark.Other,
        val title: String = "",
        val outcome: Outcome = Outcome.Ok,
        val request: String = "",
        val result: String = "",
        val markdown: Boolean = false,
        val images: List<String> = emptyList(),
        val change: List<DiffLine> = emptyList(),
        val added: Int = 0,
        val removed: Int = 0,
    ) : Item

    @SerialName("work")
    @Serializable
    data class Work(
        val title: String = "",
        val items: List<Item> = emptyList(),
    ) : Item

    @SerialName("note")
    @Serializable
    data class Note(
        val text: String = "",
    ) : Item

    @Serializable
    data object Unknown : Item
}

/** Строка из `/live`: что изменилось с прошлой строки. Пустая значит, что связь жива. */
@Serializable
data class News(
    val home: Home? = null,
    val chat: Head? = null,
    /** С какого куска заменить переписку. */
    val from: Int = 0,
    val items: List<List<Item>> = emptyList(),
    /** Открытого чата больше нет. */
    val gone: Boolean = false,
)

@Serializable
enum class Verdict {
    @SerialName("deny")
    Deny,

    @SerialName("once")
    Once,

    @SerialName("more")
    More,
}

/** О чём телефон просит компьютер. */
@OptIn(ExperimentalSerializationApi::class)
@Serializable
@JsonClassDiscriminator("do")
sealed interface Order {
    /** Без чата — начать новый. `files` называет то, что уже отправлено через `/file`. */
    @SerialName("send")
    @Serializable
    data class Send(
        val chat: String = "",
        val project: String = "",
        val text: String = "",
        val images: List<String> = emptyList(),
        val files: List<String> = emptyList(),
    ) : Order

    @SerialName("edit")
    @Serializable
    data class Edit(
        val chat: String = "",
        val index: Int = 0,
        val text: String = "",
    ) : Order

    @SerialName("retry")
    @Serializable
    data class Retry(
        val chat: String = "",
    ) : Order

    @SerialName("stop")
    @Serializable
    data class Stop(
        val chat: String = "",
    ) : Order

    /** Продолжить прерванную задачу с того же места. */
    @SerialName("resume")
    @Serializable
    data class Resume(
        val chat: String = "",
    ) : Order

    /** Вернуть файлы, какими они были до задачи. Итог придёт в чат ответом помощника. */
    @SerialName("undo")
    @Serializable
    data class Undo(
        val chat: String = "",
        val task: String = "",
    ) : Order

    @SerialName("decide")
    @Serializable
    data class Decide(
        val question: Long = 0,
        val answer: Verdict = Verdict.Deny,
    ) : Order

    @SerialName("rename")
    @Serializable
    data class Rename(
        val chat: String = "",
        val title: String = "",
    ) : Order

    @SerialName("pin")
    @Serializable
    data class Pin(
        val chat: String = "",
        val on: Boolean = false,
    ) : Order

    @SerialName("move")
    @Serializable
    data class Move(
        val chat: String = "",
        val project: String = "",
    ) : Order

    @SerialName("delete")
    @Serializable
    data class Delete(
        val chat: String = "",
    ) : Order

    @SerialName("model")
    @Serializable
    data class Model(
        val id: String = "",
    ) : Order

    /** Запустить или остановить модель. */
    @SerialName("engine")
    @Serializable
    data class Engine(
        val on: Boolean = false,
    ) : Order

    @SerialName("set")
    @Serializable
    data class Set(
        val mode: Mode? = null,
        val think: Boolean? = null,
        val web: Boolean? = null,
    ) : Order

    /** Скачать на компьютер модель, которая разбирает речь. */
    @SerialName("voice")
    @Serializable
    data object Voice : Order

    /** Не выключать и не усыплять компьютер. */
    @SerialName("stay")
    @Serializable
    data object Stay : Order

    /** Файл сохранён на телефоне или не нужен. */
    @SerialName("parcel")
    @Serializable
    data class Parcel(
        val id: String = "",
    ) : Order

    /** Отправленные файлы передумали прикладывать. */
    @SerialName("discard")
    @Serializable
    data class Discard(
        val files: List<String> = emptyList(),
    ) : Order

    @Serializable
    data object Unknown : Order
}

@Serializable
data class Done(
    /** В каком чате продолжать. */
    val chat: String = "",
    /** Что вернуть в поле ввода. */
    val text: String = "",
)

@Serializable
data class Knock(
    val code: String = "",
    val name: String = "",
)

@Serializable
data class Welcome(
    val key: String = "",
    val pc: String = "",
)

/** Чем телефон назовётся, когда придёт не из дома. Пустое имя запрещает ему это. */
@Serializable
data class Away(
    val id: String = "",
)

@Serializable
data class Kept(
    val name: String = "",
)

@Serializable
data class Heard(
    val text: String = "",
)

@Serializable
data class Trouble(
    val error: String = "",
)
