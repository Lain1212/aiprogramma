package app.localpc

import app.localpc.data.Ears
import app.localpc.data.Goal
import app.localpc.data.Invite
import app.localpc.data.Item.Answer
import app.localpc.data.Item.Step
import app.localpc.data.Item.Unknown
import app.localpc.data.Item.User
import app.localpc.data.Item.Work
import app.localpc.data.Mode
import app.localpc.data.News
import app.localpc.data.Offer
import app.localpc.data.Order
import app.localpc.data.Point
import app.localpc.data.Verdict
import app.localpc.data.broadcast
import app.localpc.data.compareVersions
import app.localpc.data.wire
import app.localpc.ui.era
import app.localpc.ui.fit
import app.localpc.ui.loud
import app.localpc.ui.plain
import app.localpc.ui.progress
import app.localpc.ui.qr
import com.google.zxing.BarcodeFormat
import com.google.zxing.qrcode.QRCodeWriter
import java.time.LocalDate
import java.time.ZoneOffset
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36])
class WireTest {
    @Test
    fun newsAreReadEvenFromANewerComputer() {
        val news = wire.decodeFromString<News>(
            """{"chat":{"id":"a","title":"Чай","project":null,"pinned":false,"later":1,
               "doing":{"busy":true,"text":null,"helpers":[],"ask":{"id":7,"title":"mkdir a","detail":"","danger":null,
               "more":"До конца задачи","place":"","change":[{"side":null,"text":""}]},"waiting":null}},"from":1,
               "items":[[{"kind":"user","index":0,"text":"привет","images":[]},{"kind":"hologram","depth":3}],
               [{"kind":"work","title":"2 шага","items":[{"kind":"step","mark":"terminal","title":"dir","outcome":"ok",
               "request":"","result":"","markdown":false,"images":[],"change":[],"added":2,"removed":0}]},
               {"kind":"answer","text":"Готово","info":"","last":true}]]}""",
        )
        assertEquals(1, news.from)
        assertEquals(7L, news.chat?.doing?.ask?.id)
        assertEquals(listOf(User(0, "привет"), Unknown), news.items[0])
        assertEquals(2, ((news.items[1][0] as Work).items[0] as Step).added)
        assertEquals(Answer("Готово", "", true), news.items[1][1])
        assertEquals(Ears.Missing, wire.decodeFromString<News>("""{"home":{"mode":"later"}}""").home?.voice?.state)
        assertNull(wire.decodeFromString<News>("{}").home)
    }

    @Test
    fun theGoalAndTheOffersMayBeMissing() {
        val news = wire.decodeFromString<News>(
            """{"chat":{"id":"a","goal":{"text":"Собери отчёт","plan":[{"text":"начать","done":true},{"text":"посчитать"}],
               "steps":3,"paused":true},"offers":[{"after":2,"task":"9","files":1,"done":false,"note":"","teach":true}]}}""",
        )
        assertEquals(Goal("Собери отчёт", listOf(Point("начать", true), Point("посчитать")), steps = 3, paused = true), news.chat?.goal)
        assertEquals(listOf(Offer(2, "9", 1, teach = true)), news.chat?.offers)
        val old = wire.decodeFromString<News>("""{"chat":{"id":"a","title":"Чай","doing":{"busy":false}},"from":0,"items":[]}""")
        assertNull(old.chat?.goal)
        assertEquals(emptyList<Offer>(), old.chat?.offers)
    }

    @Test
    fun progressIsShort() {
        val plan = listOf(Point("начать", true), Point("посчитать"))
        assertEquals("1 из 2 · Шагов: 14", progress(Goal("", plan, steps = 14)))
        assertEquals("Шагов: 3", progress(Goal("", steps = 3)))
        assertEquals("Не закончена · 1 из 2", progress(Goal("", plan, steps = 14, paused = true)))
        assertEquals("Не закончена · Шагов: 3", progress(Goal("", steps = 3, paused = true)))
        assertEquals("Не закончена", progress(Goal(paused = true)))
    }

    @Test
    fun ordersLookTheWayTheComputerExpects() {
        fun text(order: Order) = wire.encodeToString(Order.serializer(), order)
        assertEquals("""{"do":"decide","question":7,"answer":"deny"}""", text(Order.Decide(7, Verdict.Deny)))
        assertEquals("""{"do":"set","mode":"auto"}""", text(Order.Set(mode = Mode.Auto)))
        assertEquals("""{"do":"voice"}""", text(Order.Voice))
        assertEquals("""{"do":"stay"}""", text(Order.Stay))
        assertEquals("""{"do":"resume","chat":"a"}""", text(Order.Resume("a")))
        assertEquals("""{"do":"undo","chat":"a","task":"5"}""", text(Order.Undo("a", "5")))
        assertEquals("""{"do":"send","chat":"","project":"","text":"а","images":[],"files":["1"],"aimed":false}""", text(Order.Send(text = "а", files = listOf("1"))))
        assertEquals("""{"do":"aim","chat":"a","on":true}""", text(Order.Aim("a", true)))
    }

    @Test
    fun onlyAHomeComputerCanInvite() {
        val print = "p".repeat(43)
        fun link(host: String, more: String = "") = "localpc://pair?h=$host&p=47821&f=$print&c=${"c".repeat(43)}$more"
        assertEquals(listOf("192.168.1.5", "10.0.0.2"), Invite.parse(link("192.168.1.5,10.0.0.2,8.8.8.8"))?.hosts)
        for (bad in listOf("8.8.8.8", "evil.com", "192.168.1", "", "172.32.0.1", "192.168.1.5.nip.io")) {
            assertNull(bad, Invite.parse(link(bad)))
        }
        assertNull(Invite.parse("https://pair?h=192.168.1.5"))
        assertNull(Invite.parse("просто текст"))
        assertNull(Invite.parse(link("10.0.0.1").replace("47821", "0")))
    }

    @Test
    fun theCodeIsReadFromACameraFrame() {
        val link = "localpc://pair?h=192.168.1.5&p=47821&f=${"f".repeat(43)}&c=${"c".repeat(43)}"
        val code = QRCodeWriter().encode(link, BarcodeFormat.QR_CODE, 300, 300)
        val (width, height, stride) = Triple(640, 480, 704)
        val frame = ByteArray(stride * (height - 1) + width) { 90 }
        for (y in 0 until 300) for (x in 0 until 300) {
            frame[(y + 80) * stride + x + 150] = if (code[x, y]) 20 else 230.toByte()
        }
        assertEquals(link, qr(frame, stride, width, height))
        assertNull(qr(ByteArray(stride * height), stride, width, height))
        assertNotNull(Invite.parse(link))
    }

    @Test
    fun noticesCarryNoMarkup() {
        assertEquals("Папка создана, всё готово.", plain("Папка создана, **всё готово**."))
        assertEquals(false, plain("## Итог\n\n- *раз*\n- ~~два~~\n\n| а | б |\n|---|---|\n| **в** | г |").contains(Regex("[*#]")))
    }

    @Test
    fun aWideTableShrinksWhileItsWordsStayWhole() {
        assertEquals(listOf(50, 60), fit(listOf(50, 60), listOf(20, 30), 200))
        assertEquals(listOf(50, 150), fit(listOf(50, 350), listOf(50, 90), 200))
        assertEquals(listOf(300, 300), fit(listOf(300, 300), listOf(150, 150), 200))
    }

    @Test
    fun smallThings() {
        assertEquals("192.168.1.255", broadcast(byteArrayOf(192.toByte(), 168.toByte(), 1, 5), 24))
        assertEquals("10.0.15.255", broadcast(byteArrayOf(10, 0, 3, 5), 20))
        assertTrue(compareVersions("0.5.0", "0.4.9") > 0 && compareVersions("0.10.0", "0.9.9") > 0)
        assertTrue(compareVersions("", "0.4.0") == 0 && compareVersions("0.4.1", "0.4.0") == 0)
        val today = LocalDate.of(2026, 12, 23)
        fun days(count: Long) = era(today.minusDays(count).atTime(12, 0).toInstant(ZoneOffset.UTC).toEpochMilli(), today, ZoneOffset.UTC)
        assertEquals(listOf("Сегодня", "Вчера", "На этой неделе", "Раньше"), listOf(0L, 1L, 4L, 40L).map(::days))
        assertEquals(0f, loud(ShortArray(100), 100))
        assertEquals(1f, loud(ShortArray(100) { 30_000 }, 100))
    }
}
