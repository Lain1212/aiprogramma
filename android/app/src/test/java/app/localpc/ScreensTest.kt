package app.localpc

import android.app.KeyguardManager
import android.graphics.Bitmap
import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isFocused
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.core.net.toUri
import androidx.test.core.app.ApplicationProvider
import app.localpc.data.Ask
import app.localpc.data.ChatRow
import app.localpc.data.Computer
import app.localpc.data.DiffLine
import app.localpc.data.Doing
import app.localpc.data.Door
import app.localpc.data.Engine
import app.localpc.data.Goal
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
import app.localpc.data.Mode
import app.localpc.data.Model
import app.localpc.data.Offer
import app.localpc.data.Outcome
import app.localpc.data.Parcel
import app.localpc.data.Point
import app.localpc.data.Power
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
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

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
        engine = Engine(Power.Ready),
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
        tap("Добавить фото или файл")
        seen("Экран ПК")
        seen("Файл")
    }

    @Test
    fun away() {
        session.outside.show(Passage(offered = true))
        shot("13-away", view(*talk).copy(online = false, trouble = "Подключите телефон к домашнему Wi-Fi")) {
            compose.mainClock.advanceTimeBy(2000)
            settle()
            seen("Подключиться")
            compose.onAllNodesWithText("Подключите телефон к домашнему Wi-Fi").assertCountEquals(0)
        }
    }

    @Test
    fun throughTheInternet() {
        session.outside.show(Passage(on = true))
        shot("14-internet", view(*talk, look = Look.Dark)) { seen("Через интернет") }
    }

    private fun invited() = view(*talk).run { copy(home = home?.copy(door = Door("a", "https://relay.example.com/"))) }

    @Test
    fun consent() {
        val lock = ApplicationProvider.getApplicationContext<LocalPc>().getSystemService(KeyguardManager::class.java)
        shadowOf(lock).setIsDeviceSecure(true)
        shot("15-consent", invited()) {
            tap("Подробнее")
            seen("Разрешить")
        }
    }

    @Test
    fun aPhoneWithoutALockStaysHome() = shot("16-no-lock", invited()) {
        tap("Подробнее")
        seen("Открыть настройки")
        compose.onAllNodesWithText("Разрешить").assertCountEquals(0)
    }

    @Test
    fun lost() = shot(
        "12-lost",
        view(*talk).copy(online = false, trouble = "Не вижу компьютер. Проверьте, что он включён и на нём открыт LocalPC Agent"),
    ) { compose.mainClock.advanceTimeBy(2000) }

    private fun powered(state: Power, text: String = "", busy: Boolean = false) = home.copy(
        engine = Engine(state, text),
        chats = home.chats.map { it.copy(busy = busy && it.id == "2") },
    )

    @Test
    fun modelOff() = shot("13-model-off", view(*talk).copy(home = powered(Power.Off))) {
        seen("Модель выключена")
        tap("Быстрая")
        seen("Запустить")
    }

    @Test
    fun modelFailed() = shot(
        "14-model-failed",
        view(*talk, look = Look.Dark).copy(home = powered(Power.Failed, "Не хватило памяти. Закройте лишние программы или выберите модель поменьше")),
    ) {
        tap("Модель не запустилась")
        seen("Ещё раз")
    }

    @Test
    fun modelStop() = shot("15-model-stop", view(*talk).copy(home = powered(Power.Loading, "Загружаю модель · 40%", busy = true))) {
        tap("Быстрая")
        tap("Остановить")
        seen("Помощник сейчас работает, и задача прервётся.")
    }

    @Test
    fun oldComputer() = shot("16-old-computer", view(*talk).copy(home = powered(Power.Ready).copy(version = "0.4.1"))) {
        tap("Добавить фото или файл")
        seen("Чтобы отправлять файлы, обновите приложение на компьютере")
        compose.onNodeWithText("Файл").assertDoesNotExist()
        for (name in listOf("Продолжить", "Вернуть как было", "Запомнить, как это делать")) {
            compose.onNodeWithText(name).assertDoesNotExist()
        }
    }

    private fun cargo(name: String, size: Long, trip: Trip) = Cargo("content://other/$name".toUri(), false).also {
        it.name = name
        it.size = size
        it.trip = trip
    }

    private fun photo(trip: Trip) = Cargo("content://other/photo".toUri(), true).also {
        it.preview = Bitmap.createBitmap(200, 200, Bitmap.Config.ARGB_8888).apply { eraseColor(0xFF7FA58B.toInt()) }
        it.trip = trip
    }

    @Test
    fun luggage() {
        session.draft.cargo += listOf(
            photo(Trip.There("1")),
            cargo("Отчёт за декабрь, исправленный.pdf", 2_411_724, Trip.Going(.4f)),
            cargo("Видео с дачи.mp4", 1_300_000_000, Trip.Waiting),
        )
        shot("17-files", view(*talk))
    }

    @Test
    fun luggageFailed() {
        session.draft.cargo += listOf(
            cargo("Видео с дачи.mp4", 1_300_000_000, Trip.Failed("На компьютере не хватает места для этого файла")),
            photo(Trip.Failed("Компьютер не отвечает")),
        )
        shot("18-files-failed", view(*talk, look = Look.Dark))
    }

    @Test
    fun parcel() = shot(
        "19-parcel",
        view(*talk).copy(home = home.copy(parcels = listOf(Parcel("7", "отчёт.pdf", 2_411_724)))),
    ) {
        seen("Компьютер предлагает файл")
        seen("отчёт.pdf")
    }

    @Test
    fun leaving() = shot(
        "31-leaving",
        view(*talk).copy(home = home.copy(leaving = "Компьютер вот-вот выключится")),
    ) {
        seen("Компьютер вот-вот выключится")
        seen("Не надо")
    }

    @Test
    fun parcels() {
        fun delivery(name: String, trip: Trip) = Delivery(Parcel(name, name, 734_003_200)).also {
            it.trip = trip
            it.uri = "content://media/1".toUri()
        }
        session.parcels.taken += listOf(delivery("отчёт.pdf", Trip.There()), delivery("Запись экрана.mp4", Trip.Going(.62f)))
        shot("20-parcels", view(*talk, look = Look.Dark))
    }

    @Test
    fun share() {
        session.draft.welcome(Shared("https://habr.com/ru/articles/123456/", emptyList()))
        shot("21-share-link", view().copy(chat = "", thread = null)) {
            seen("Открой на компьютере")
            compose.onAllNodes(isFocused() and hasSetTextAction()).assertCountEquals(1)
        }
    }

    @Test
    fun shareToChat() {
        session.draft.shared = true
        session.draft.cargo += photo(Trip.Waiting)
        shot("22-share-chat", view(look = Look.Dark).copy(chat = "", thread = null)) {
            seen("Что тут?")
            compose.onAllNodesWithText("Новый чат")[0].performClick()
            settle()
            seen("Куда отправить")
        }
    }

    @Test
    fun shareBeforePairing() {
        session.draft.welcome(Shared("https://habr.com/ru/articles/123456/", emptyList()))
        shot("23-share-welcome", View(look = Look.Light))
    }

    @Test
    fun sentFiles() = shot(
        "24-sent-files",
        view(listOf(User(0, "Коротко расскажи, о чём этот файл\n\"C:\\Users\\Дом\\Downloads\\Отчёт за декабрь.pdf\""))),
    ) { seen("Отчёт за декабрь.pdf") }

    private val report = arrayOf(
        listOf(User(0, "Собери из таблиц за декабрь общий отчёт и положи его на рабочий стол")),
        listOf(
            Work("Работал 2 мин", listOf(Step(Mark.Create, "Создаю отчёт.xlsx"))),
            Answer("Отчёт готов и лежит на рабочем столе. В нём **три** таблицы и общий итог.", "2 мин · 38 ток/с", last = true),
        ),
    )

    private fun View.with(goal: Goal? = null, vararg offers: Offer) =
        copy(home = powered(Power.Ready), thread = thread?.run { copy(head = head.copy(goal = goal, offers = offers.toList())) })

    private val goal = Goal(
        "Собери из таблиц за декабрь общий отчёт и положи его на рабочий стол",
        listOf(
            Point("Найти таблицы за декабрь", true),
            Point("Проверить, что в них одинаковые столбцы", true),
            Point("Сложить продажи по дням"),
            Point("Сделать общий итог"),
            Point("Положить отчёт на рабочий стол"),
        ),
        steps = 14,
    )

    @Test
    fun goal() = shot("25-goal", view(report[0], doing = Doing(busy = true, text = "Читаю продажи.xlsx")).with(goal)) {
        seen("2 из 5 · Шагов: 14")
        compose.onNodeWithText("Сделать общий итог").assertDoesNotExist()
        compose.onNodeWithText("Продолжить").assertDoesNotExist()
    }

    @Test
    fun goalPlan() = shot(
        "26-goal-plan",
        view(report[0], doing = Doing(busy = true, text = "Читаю продажи.xlsx"), look = Look.Dark).with(goal),
    ) {
        tap("2 из 5 · Шагов: 14")
        seen("Сделать общий итог")
    }

    @Test
    fun goalPaused() = shot("27-goal-paused", view(report[0]).with(goal.copy(paused = true))) {
        seen("Не закончена · 2 из 5")
        compose.onNodeWithText("Продолжить").assertIsEnabled()
        tap("Не закончена · 2 из 5")
        seen("Сделать общий итог")
    }

    @Test
    fun goalWaits() = shot(
        "28-goal-waits",
        view(report[0], look = Look.Dark).with(goal.copy(plan = emptyList(), left = "сложить продажи за 30 и 31 декабря", paused = true)).copy(home = home),
    ) {
        seen("Не закончена · Шагов: 14")
        seen("Осталось: сложить продажи за 30 и 31 декабря")
        compose.onNodeWithText("Продолжить").assertIsNotEnabled()
    }

    @Test
    fun aimed() = shot("33-aimed", view(*talk).copy(home = powered(Power.Ready).copy(mode = Mode.Auto))) {
        tap("Добавить фото или файл")
        tap("Довести до конца")
        seen("Доведу до конца")
        tap("Не доводить")
        compose.onNodeWithText("Доведу до конца").assertDoesNotExist()
    }

    @Test
    fun resumable() = shot(
        "34-resumable",
        view(*report).copy(home = powered(Power.Ready)).run { copy(thread = thread?.run { copy(head = head.copy(resumable = true)) }) },
    ) {
        compose.onNodeWithText("Продолжить").assertIsEnabled()
    }

    private val offer = Offer(1, "9", 3, note = "Команды и действия в окнах и на сайтах отменить нельзя", teach = true)

    @Test
    fun offers() = shot("29-offers", view(*report).with(null, offer)) {
        seen("Запомнить, как это делать")
        tap("Вернуть как было")
        tap("Отмена")
        compose.onNodeWithText("Вернуть").assertDoesNotExist()
    }

    @Test
    fun offersQuestion() = shot("30-offers-question", view(*report).with(null, offer)) {
        tap("Вернуть как было")
        seen("Вернуть как было?")
    }

    @Test
    fun offersDone() = shot(
        "31-offers-done",
        view(*report, look = Look.Dark).with(null, offer.copy(files = 0, done = true, teach = false)),
    ) {
        seen("Файлы этой задачи возвращены")
        compose.onNodeWithText("Вернуть как было").assertDoesNotExist()
    }
}
