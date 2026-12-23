package app.localpc

import android.content.ContentProvider
import android.content.ContentValues
import android.content.Intent
import android.database.Cursor
import android.database.MatrixCursor
import android.net.Uri
import android.os.Looper
import android.os.ParcelFileDescriptor
import android.provider.OpenableColumns
import androidx.core.net.toUri
import androidx.test.core.app.ApplicationProvider
import app.localpc.data.Engine
import app.localpc.data.Home
import app.localpc.data.Model
import app.localpc.data.Parcel
import app.localpc.data.Pour
import app.localpc.data.Power
import app.localpc.data.Shelf
import app.localpc.data.Source
import app.localpc.data.Spoiled
import app.localpc.data.modern
import app.localpc.data.tidy
import app.localpc.data.weigh
import app.localpc.ui.brief
import app.localpc.ui.ideas
import app.localpc.ui.parted
import java.io.File
import java.time.Duration
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.runBlocking
import okio.Buffer
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/** Чужое приложение, которое отдаёт свои файлы. Одни честно, другие как попало. */
class Outsider : ContentProvider() {
    private var asked = 0

    override fun onCreate() = true

    override fun getType(uri: Uri) = if ("photo" in uri.path.orEmpty()) "image/png" else "application/pdf"

    override fun query(uri: Uri, columns: Array<out String>?, where: String?, args: Array<out String>?, order: String?): Cursor {
        if ("rude" in uri.path.orEmpty()) error("не скажу")
        return MatrixCursor(arrayOf(OpenableColumns.DISPLAY_NAME)).apply { addRow(arrayOf("../../shared_prefs/отчёт.pdf")) }
    }

    override fun openFile(uri: Uri, mode: String): ParcelFileDescriptor {
        if ("rude" in uri.path.orEmpty()) error("не дам")
        if ("secret" in uri.path.orEmpty() && asked++ == 0) error("размер не скажу")
        val file = File(context!!.cacheDir, "чужой").apply { writeBytes(BYTES) }
        return ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_READ_ONLY)
    }

    override fun insert(uri: Uri, values: ContentValues?) = null

    override fun update(uri: Uri, values: ContentValues?, where: String?, args: Array<out String>?) = 0

    override fun delete(uri: Uri, where: String?, args: Array<out String>?): Int {
        erased += uri
        return 1
    }

    companion object {
        val erased = mutableListOf<Uri>()
        val BYTES = ByteArray(200_000) { (it % 251).toByte() }
    }
}

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36])
class FilesTest {
    private val app get() = ApplicationProvider.getApplicationContext<LocalPc>()

    @Test
    fun aStrangeNameCannotLeadTheFileAway() {
        val names = mapOf(
            "../../a.txt" to "_.._a.txt",
            "C:\\Windows\\a.dll" to "C__Windows_a.dll",
            "счёт\u202Efdp.exe" to "счётfdp.exe",
            ".bashrc" to "bashrc",
            "архив.tar.gz. " to "архив.tar.gz",
            "a\nb.txt" to "ab.txt",
            "..." to "Файл",
            "" to "Файл",
        )
        for ((name, clean) in names) assertEquals(clean, tidy(name))
        val long = tidy("я".repeat(300) + ".pdf")
        assertTrue(long.endsWith(".pdf") && long.toByteArray().size < 240)
        assertEquals(listOf("5 Б", "2,3 МБ", "340 КБ", "1 МБ", "4,2 ГБ"), listOf(5L, 2_411_724L, 348_160L, 1_048_000L, 4_509_715_660L).map(::weigh))
    }

    @Test
    fun aFileIsSentPieceByPieceAndNeverHalfway() {
        val bytes = ByteArray(1_000_000) { it.toByte() }
        val parts = mutableListOf<Float>()
        val sink = Buffer()
        val body = Pour(Source(bytes.size.toLong()) { bytes.inputStream() }, parts::add)
        body.writeTo(sink)
        assertArrayEquals(bytes, sink.readByteArray())
        assertTrue(parts.last() == 1f && parts == parts.sorted() && parts.size <= 101)
        for (size in listOf(999_999L, 1_000_001L)) {
            assertThrows(Spoiled::class.java) { Pour(Source(size) { bytes.inputStream() }) {}.writeTo(Buffer()) }
        }
    }

    @Test
    fun aFileFromAStrangerIsReadWholeOrNotAtAll() = runBlocking(Dispatchers.Default) {
        Robolectric.buildContentProvider(Outsider::class.java).create("other.app")
        val shelf = Shelf(app)
        for (path in listOf("content://other.app/plain", "content://other.app/secret")) {
            val uri = path.toUri()
            assertEquals("_.._shared_prefs_отчёт.pdf", shelf.look(uri).name)
            shelf.open(uri) { source ->
                assertEquals(path, Outsider.BYTES.size.toLong(), source.size)
                // Вторая попытка после обрыва начинает сначала.
                repeat(2) { assertArrayEquals(Outsider.BYTES, source.open().use { it.readBytes() }) }
            }
        }
        val rude = "content://other.app/rude".toUri()
        assertEquals("Файл", shelf.look(rude).name)
        assertTrue(runCatching { shelf.open(rude) {} }.exceptionOrNull() is Spoiled)
        assertEquals(0, File(app.cacheDir, "copies").list().orEmpty().size)
    }

    @Test
    fun sharingBringsWordsAndForeignFilesOnly() {
        fun intent(action: String = Intent.ACTION_SEND, fill: Intent.() -> Unit) = Intent(action).apply(fill).shared(app)
        assertEquals(Shared("https://ya.ru", emptyList()), intent { putExtra(Intent.EXTRA_TEXT, " https://ya.ru ") })
        assertEquals("Заголовок", intent { putExtra(Intent.EXTRA_SUBJECT, "Заголовок") }?.text)
        val good = "content://media/external/images/1".toUri()
        val bad = listOf(
            "file:///data/data/app.localpc/shared_prefs/localpc.xml",
            "content://app.localpc.files/shots/1.jpg",
            "content://0@app.localpc.files/shots/1.jpg",
            "http://192.168.1.5/a.png",
        ).map(String::toUri)
        for (uri in bad) {
            val gift = intent { putExtra(Intent.EXTRA_STREAM, uri) }
            assertTrue("$uri", gift?.files?.isEmpty() == true && gift.lost != null)
        }
        val many = intent(Intent.ACTION_SEND_MULTIPLE) {
            putParcelableArrayListExtra(Intent.EXTRA_STREAM, ArrayList(bad + good + good))
        }
        assertEquals(listOf(good), many?.files)
        assertEquals(90_000, intent { putExtra(Intent.EXTRA_TEXT, "я".repeat(200_000)) }?.text?.length)
        assertNull(intent {})
        assertNull(intent { putExtra(Intent.EXTRA_TEXT, 7) })
        assertNull(intent(Intent.ACTION_VIEW) { putExtra(Intent.EXTRA_TEXT, "а") })
        assertNull(intent { putExtra(Intent.EXTRA_TEXT, "а").addFlags(Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY) })
    }

    @Test
    fun aGiftWaitsForThePersonAndIsNotLostWithoutAComputer() {
        Robolectric.buildContentProvider(Outsider::class.java).create("other.app")
        val draft = app.session.draft
        draft.welcome(Shared("https://ya.ru", listOf("content://other.app/plain".toUri())))
        settle { draft.cargo.singleOrNull()?.name?.isNotEmpty() == true }
        assertEquals("https://ya.ru\n", draft.text.text.toString())
        assertEquals(listOf("Открой на компьютере", "О чём это?", "Скачай"), run {
            val item = draft.cargo.single()
            draft.cargo.clear()
            ideas(draft, true).map { it.first }.also { draft.cargo.add(item) }
        })
        assertEquals("до кнопки ничего не уходит", Trip.Waiting, draft.cargo.single().trip)
        app.session.unpair()
        assertTrue(draft.shared && draft.cargo.size == 1 && !draft.leaving)
        draft.clear()
        assertTrue(draft.empty)
    }

    @Test
    fun transfersStopWithTheAppAndGoOnWithIt() {
        val carrier = Carrier(app.session, CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate))
        var (started, halted) = 0 to 0
        var road = CompletableDeferred<Unit>()
        var arrived = false
        carrier.start("файл", { if (it == Trip.Waiting) halted += 1 }) {
            started += 1
            road.await()
            arrived = true
        }
        assertTrue(carrier.moving && started == 1)
        carrier.pause()
        road.complete(Unit)
        settle()
        assertFalse(arrived || carrier.moving)
        assertEquals(1, halted)
        road = CompletableDeferred()
        carrier.resume()
        assertTrue(carrier.moving && started == 2)
        road.complete(Unit)
        settle { arrived }
        assertFalse(carrier.moving)
        carrier.start("другой", {}) { road = CompletableDeferred<Unit>().also { it.await() } }
        carrier.cancel("другой")
        carrier.pause()
        carrier.resume()
        assertFalse(carrier.moving)
    }

    @Test
    fun aPauseKeepsThePlaceAndAFailureCleansIt() {
        Robolectric.buildContentProvider(Outsider::class.java).create("other.app")
        Outsider.erased.clear()
        val carrier = Carrier(app.session, CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate))
        val parcels = Parcels(app.session, Shelf(app), carrier)
        val place = "content://other.app/place".toUri()
        // Компьютера нет, поэтому файл ждёт связи, и его застаёт пауза.
        parcels.save(Parcel("1", "а.pdf", 5), place)
        val first = parcels.taken.single()
        assertTrue(first.trip is Trip.Going)
        carrier.pause()
        settle()
        assertEquals(Trip.Waiting, first.trip)
        carrier.resume()
        settle()
        assertTrue(first.trip is Trip.Going)
        assertEquals("после паузы место на месте", emptyList<Uri>(), Outsider.erased)
        parcels.close(first)
        settle()
        assertEquals("закрыли карточку", listOf(place), Outsider.erased)

        parcels.save(Parcel("2", "б.pdf", 5), place)
        shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMinutes(2))
        val second = parcels.taken.single()
        assertTrue("${second.trip}", second.trip is Trip.Failed)
        assertEquals("связь не вернулась", listOf(place, place), Outsider.erased)
        parcels.close(second)
        assertEquals("второй раз стирать нечего", 2, Outsider.erased.size)
    }

    @Test
    fun aRefusedParcelIsNotOfferedAgain() {
        val parcels = app.session.parcels
        val home = Home(parcels = listOf(Parcel("1", "а.pdf", 5), Parcel("2", "б.pdf", 5)))
        assertEquals(2, parcels.offered(home).size)
        assertTrue("без нажатия ничего не сохраняется", parcels.taken.isEmpty())
        parcels.refuse(home.parcels[0])
        assertEquals(listOf("2"), parcels.offered(home).map { it.id })
        parcels.save(home.parcels[1])
        assertTrue(parcels.offered(home).isEmpty())
        parcels.close(parcels.taken.single())
        assertEquals("отменённое предлагают снова", listOf("2"), parcels.offered(home).map { it.id })
    }

    @Test
    fun wordsAreShortAndClear() {
        val models = listOf(Model("a", "Быстрая", chosen = true))
        fun said(state: Power, text: String = "") = brief(Home(models = models, engine = Engine(state, text)))
        assertEquals(
            listOf("Модель выключена", "Модель загружается", "Загружаю модель · 40%", "Модель готова", "Модель не запустилась", "Модель не выбрана"),
            listOf(
                said(Power.Off), said(Power.Loading), said(Power.Loading, "Загружаю модель · 40%"),
                said(Power.Ready), said(Power.Failed, "Не хватило памяти"), brief(Home()),
            ),
        )
        assertFalse(Home(version = "0.4.1").modern)
        assertTrue(Home(version = "0.5.0").modern && Home(version = "1.0.0").modern)
        assertEquals("посмотри" to listOf("отчёт.pdf", "б.bin"), parted("посмотри\n\"C:\\Загрузки\\отчёт.pdf\"\n\"/tmp/б.bin\""))
        assertEquals("" to listOf("a.txt"), parted("\"D:\\a.txt\""))
        assertEquals("он сказал\n\"привет\"" to emptyList<String>(), parted("он сказал\n\"привет\""))
    }

    /** Даёт отработать и главному потоку, и тем, кто читает файлы. */
    private fun settle(ready: () -> Boolean = { true }) {
        repeat(200) {
            shadowOf(Looper.getMainLooper()).idle()
            if (ready()) return
            java.lang.Thread.sleep(10)
        }
    }
}
