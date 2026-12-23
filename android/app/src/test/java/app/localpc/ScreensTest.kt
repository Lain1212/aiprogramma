package app.localpc

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isFocused
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.core.app.ApplicationProvider
import app.localpc.data.Ask
import app.localpc.data.ChatRow
import app.localpc.data.Computer
import app.localpc.data.DiffLine
import app.localpc.data.Doing
import app.localpc.data.Head
import app.localpc.data.Home
import app.localpc.data.Item
import app.localpc.data.Item.Answer
import app.localpc.data.Item.Step
import app.localpc.data.Item.Thoughts
import app.localpc.data.Item.User
import app.localpc.data.Item.Work
import app.localpc.data.Look
import app.localpc.data.Mark
import app.localpc.data.Model
import app.localpc.data.Outcome
import app.localpc.data.Project
import app.localpc.data.Side
import app.localpc.ui.Dressed
import app.localpc.ui.Root
import com.github.takahirom.roborazzi.ExperimentalRoborazziApi
import com.github.takahirom.roborazzi.captureScreenRoboImage
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** Снимает экраны, чтобы посмотреть на них глазами, и заодно проверяет, что они вообще рисуются. */
@OptIn(ExperimentalRoborazziApi::class)
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [36], qualifiers = "ru-w400dp-h860dp-xhdpi")
class ScreensTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    private val session get() = ApplicationProvider.getApplicationContext<LocalPc>().session
    private val now = System.currentTimeMillis()
    private val day = 86_400_000L

    private val home = Home(
        pc = "ДОМ",
        version = BuildConfig.VERSION_NAME,
        chats = listOf(
            ChatRow("1", "Чай на вечер", now, pinned = true),
            ChatRow("2", "Скрипт для бэкапа", now, busy = true),
            ChatRow("3", "Почему шумит кулер", now - day),
            ChatRow("4", "Инвентарь и подбор предметов", now - 3 * day, project = "p"),
            ChatRow("5", "Рецепт сырников", now - 50 * day),
        ),
        projects = listOf(Project("p", "Игра на Unity")),
        models = listOf(
            Model("a", "Быстрая", "Qwen3.5 4B", chosen = true),
            Model("b", "Умная", "Qwen3.5 35B"),
        ),
    )

    private fun view(vararg items: List<Item>, doing: Doing = Doing(), look: Look = Look.Light) = View(
        computer = Computer("ДОМ", listOf("192.168.1.5"), 47821, "", ""),
        look = look,
        online = true,
        home = home,
        chat = "1",
        thread = Thread(Head("1", "Чай на вечер", doing = doing), items.toList()),
    )

    private fun shot(name: String, view: View, act: () -> Unit = {}) {
        session.show(view)
        compose.mainClock.autoAdvance = false
        compose.setContent { Dressed(view.look) { Root(session, view) } }
        compose.mainClock.advanceTimeBy(700)
        act()
        settle()
        captureScreenRoboImage("build/screens/$name.png")
    }

    /** Нижний лист живёт в своём окне: оно появляется, только когда система передохнёт между кадрами. */
    private fun settle() = repeat(4) {
        compose.waitForIdle()
        compose.mainClock.advanceTimeBy(300)
    }

    private fun tap(name: String) {
        compose.onNode(hasContentDescription(name) or hasText(name)).performClick()
        settle()
    }

    private fun seen(name: String) = compose.onNodeWithText(name).assertIsDisplayed()

    private val talk = arrayOf(
        listOf(User(0, "Какой чай заварить вечером, чтобы потом уснуть?")),
        listOf(Thoughts("Рассуждения · 4 с", "Вечером лучше без кофеина.\n\n> | Чай | Кофеин |\n> |---|---|\n> | Мята | нет |")),
        listOf(
            Answer(
                """
                Возьмите что-нибудь **без кофеина**. Вот три варианта:

                1. *Ромашка* расслабляет, заваривать 5 минут
                2. *Мята* помогает после плотного ужина
                3. *Ройбуш* похож на обычный чай, но спать не мешает

                | Чай | Минут | Кофеин |
                |---|---|---|
                | Ромашка | 5 | нет |
                | Зелёный | 3 | есть, и его в чашке около тридцати миллиграммов |

                ## Как заварить
                Залейте водой `95°` и накройте крышкой. Подробнее на [сайте о чае](https://example.com).

                ```python
                for minute in range(5):
                    print("ждём", minute)
                ```
                """.trimIndent(),
                "12 с · 41 ток/с",
                last = true,
            ),
        ),
    )

    @Test
    fun welcome() = shot("01-welcome", View(look = Look.Light))

    @Test
    fun hello() = shot("02-hello", view().copy(chat = "", thread = null))

    @Test
    fun helloDark() = shot("03-hello-dark", view(look = Look.Dark).copy(chat = "", thread = null))

    @Test
    fun answer() = shot("04-answer", view(*talk))

    @Test
    fun answerDark() = shot("05-answer-dark", view(*talk, look = Look.Dark)) { tap("Рассуждения · 4 с") }

    @Test
    fun working() = shot(
        "06-working",
        view(
            listOf(User(0, "Сделай в проекте скрипт для бэкапа и проверь его")),
            listOf(
                Work(
                    "Работал 41 с · 2 шага",
                    listOf(
                        Step(Mark.Folder, "Смотрю папку проекта", result = "backup.ps1"),
                        Step(
                            Mark.Edit,
                            "Правлю backup.ps1",
                            change = listOf(
                                DiffLine(Side.Same, "\$from = 'D:\\work'"),
                                DiffLine(Side.Gone, "Copy-Item \$from E:\\"),
                                DiffLine(Side.New, "Copy-Item \$from E:\\ -Recurse"),
                            ),
                            added = 1,
                            removed = 1,
                        ),
                    ),
                ),
            ),
            listOf(Step(Mark.Terminal, "powershell -File backup.ps1", outcome = Outcome.Failed, result = "Нет диска E:")),
            doing = Doing(busy = true, text = "Готовлю действие", waiting = "Диск на самом деле F"),
            look = Look.Dark,
        ),
    ) {
        tap("Работал 41 с · 2 шага")
        tap("Правлю backup.ps1")
    }

    @Test
    fun question() = shot(
        "07-question",
        view(
            listOf(User(0, "Сделай папку для фоток")),
            doing = Doing(busy = true, ask = Ask(1, "mkdir Фото", "mkdir \"D:\\Фото\"\n\nПапка: D:\\", more = "До конца задачи")),
        ),
    )

    @Test
    fun danger() = shot(
        "08-danger",
        view(
            listOf(User(0, "Удали старые загрузки")),
            doing = Doing(busy = true, ask = Ask(1, "Удаляю файлы", "Remove-Item D:\\Загрузки\\* -Recurse", danger = "Файлы пропадут насовсем")),
            look = Look.Dark,
        ),
    )

    @Test
    fun chats() = shot("09-chats", view(*talk)) {
        tap("Чаты")
        compose.onAllNodes(isFocused() and hasSetTextAction()).assertCountEquals(0)
    }

    @Test
    fun powers() = shot("10-powers", view(*talk)) {
        tap("Быстрая")
        seen("Рассуждать")
    }

    @Test
    fun attach() = shot("11-attach", view(*talk, look = Look.Dark)) {
        tap("Добавить картинку")
        seen("Экран ПК")
    }

    @Test
    fun lost() = shot(
        "12-lost",
        view(*talk).copy(online = false, trouble = "Не вижу компьютер. Проверьте, что он включён и на нём открыт LocalPC Agent"),
    ) { compose.mainClock.advanceTimeBy(2000) }
}
