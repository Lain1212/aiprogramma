package app.localpc.data

import kotlinx.serialization.ExperimentalSerializationApi
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonClassDiscriminator
import kotlinx.serialization.modules.SerializersModule

// Всё, о чём говорят телефон и компьютер. Имена полей должны совпадать
// с src/phone/view.rs и src/phone/orders.rs.

@OptIn(ExperimentalSerializationApi::class)
val wire = Json {
    ignoreUnknownKeys = true
    coerceInputValues = true
    explicitNulls = false
    classDiscriminator = "kind"
    // Компьютер новее телефона может прислать то, чего здесь ещё не знают.
    serializersModule = SerializersModule {
        polymorphicDefaultDeserializer(Item::class) { Unknown.serializer() }
    }
}

@Serializable
data class News(
    val home: Home? = null,
    val chat: Head? = null,
    val from: Int = 0,
    val items: List<List<Item>> = emptyList(),
    val gone: Boolean = false,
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
    val web: Boolean = true,
    val voice: Hearing = Hearing(),
    val skills: List<Skill> = emptyList(),
)

@Serializable
data class ChatRow(
    val id: String,
    val title: String = "",
    val at: Long = 0,
    val pinned: Boolean = false,
    val project: String = "",
    val busy: Boolean = false,
)

@Serializable
data class Project(val id: String, val name: String = "")

@Serializable
data class Model(
    val id: String,
    val name: String = "",
    val about: String = "",
    val chosen: Boolean = false,
)

@Serializable
data class Engine(val state: String = "off", val text: String = "")

@Serializable
data class Skill(val name: String, val about: String = "")

@Serializable
data class Hearing(val state: String = "missing", val part: Float? = null)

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
data class Head(
    val id: String,
    val title: String = "",
    val project: String? = null,
    val pinned: Boolean = false,
    val doing: Doing = Doing(),
)

@Serializable
data class Doing(
    val busy: Boolean = false,
    val text: String? = null,
    val helpers: List<Helper> = emptyList(),
    val ask: Ask? = null,
    val waiting: String? = null,
)

@Serializable
data class Helper(val task: String = "", val stage: String = "", val note: String = "")

@Serializable
data class Ask(
    val id: Long,
    val title: String = "",
    val detail: String = "",
    val danger: String? = null,
    val more: String? = null,
    val place: String = "",
    val change: List<DiffLine> = emptyList(),
) {
    /** Что произойдёт, словами. Пусто, если это та же команда, что и в [detail]. */
    val words get() = if (detail.startsWith(title)) "" else title
}

/** Строка правки. Без стороны — пропуск. */
@Serializable
data class DiffLine(val side: Side? = null, val text: String = "")

@Serializable
enum class Side {
    @SerialName("same")
    Same,

    @SerialName("gone")
    Gone,

    @SerialName("new")
    New,
}

@Serializable
sealed interface Item

@Serializable
@SerialName("user")
data class User(
    val index: Int,
    val text: String = "",
    val images: List<String> = emptyList(),
) : Item

@Serializable
@SerialName("thoughts")
data class Thoughts(val title: String = "", val text: String = "", val busy: Boolean = false) : Item

@Serializable
@SerialName("answer")
data class Answer(val text: String = "", val info: String = "", val last: Boolean = false) : Item

@Serializable
@SerialName("step")
data class Step(
    val mark: String = "",
    val title: String = "",
    val outcome: String = "ok",
    val request: String = "",
    val result: String = "",
    val markdown: Boolean = false,
    val images: List<String> = emptyList(),
    val change: List<DiffLine> = emptyList(),
    val added: Int = 0,
    val removed: Int = 0,
) : Item

@Serializable
@SerialName("work")
data class Work(val title: String = "", val items: List<Item> = emptyList()) : Item

@Serializable
@SerialName("note")
data class Note(val text: String = "") : Item

@Serializable
data object Unknown : Item

@OptIn(ExperimentalSerializationApi::class)
@Serializable
@JsonClassDiscriminator("do")
sealed interface Order {
    @Serializable
    @SerialName("send")
    data class Send(
        val chat: String,
        val project: String,
        val text: String,
        val images: List<String>,
    ) : Order

    @Serializable
    @SerialName("edit")
    data class Edit(val chat: String, val index: Int, val text: String) : Order

    @Serializable
    @SerialName("retry")
    data class Retry(val chat: String) : Order

    @Serializable
    @SerialName("stop")
    data class Stop(val chat: String) : Order

    @Serializable
    @SerialName("decide")
    data class Decide(val question: Long, val answer: Verdict) : Order

    @Serializable
    @SerialName("rename")
    data class Rename(val chat: String, val title: String) : Order

    @Serializable
    @SerialName("pin")
    data class Pin(val chat: String, val on: Boolean) : Order

    @Serializable
    @SerialName("move")
    data class Move(val chat: String, val project: String) : Order

    @Serializable
    @SerialName("delete")
    data class Delete(val chat: String) : Order

    @Serializable
    @SerialName("model")
    data class Choose(val id: String) : Order

    @Serializable
    @SerialName("set")
    data class Tune(
        val mode: Mode? = null,
        val think: Boolean? = null,
        val web: Boolean? = null,
    ) : Order

    @Serializable
    @SerialName("voice")
    data object Voice : Order
}

@Serializable
enum class Verdict {
    @SerialName("once")
    Once,

    @SerialName("more")
    More,

    @SerialName("deny")
    Deny,
}

@Serializable
data class Done(val chat: String = "", val text: String = "")

@Serializable
internal data class Knock(val code: String, val name: String)

@Serializable
internal data class Welcome(val key: String, val pc: String = "")

@Serializable
internal data class Kept(val name: String)

@Serializable
internal data class Heard(val text: String = "")

@Serializable
internal data class Trouble(val error: String = "")
