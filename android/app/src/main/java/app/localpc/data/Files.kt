package app.localpc.data

import okhttp3.MediaType.Companion.toMediaType
import okhttp3.RequestBody
import okio.BufferedSink
import java.io.IOException
import java.io.InputStream

/** Откуда берётся файл. Каждая попытка читает его с начала. */
class Source(val size: Long, val open: () -> InputStream)

/** Файл не читается или не пишется. Причина написана для человека, повторять без него незачем. */
class Spoiled(message: String) : IOException(message)

/** Тело запроса, которое читается с диска кусками и не собирается в памяти. */
internal class Pour(private val source: Source, private val moved: (Float) -> Unit) : RequestBody() {
    override fun contentType() = "application/octet-stream".toMediaType()

    override fun contentLength() = source.size

    override fun writeTo(sink: BufferedSink) {
        val sent = source.open().use { file ->
            file.pour(source.size, moved) { piece, count -> sink.write(piece, 0, count) }
        }
        if (sent != source.size) throw Spoiled(CHANGED)
    }
}

private const val CHANGED = "Файл изменился по дороге. Отправьте его ещё раз"

/** Переливает кусками и рассказывает, какая часть уже прошла. */
internal fun InputStream.pour(size: Long, moved: (Float) -> Unit, write: (ByteArray, Int) -> Unit): Long {
    val piece = ByteArray(64 * 1024)
    var done = 0L
    var told = -1
    while (true) {
        val count = read(piece)
        if (count < 0) return done
        done += count
        if (done > size) throw Spoiled(CHANGED)
        write(piece, count)
        val percent = (done * 100 / size).toInt()
        if (percent != told) {
            told = percent
            moved(percent / 100f)
        }
    }
}

private const val LONGEST = 100

/** Имя из чужих рук: без папок и невидимых знаков, которыми прячут настоящее окончание. */
fun tidy(name: String): String {
    val clean = name
        .filterNot { it.isISOControl() || it.category == CharCategory.FORMAT }
        .map { if (it in "\\/:*?\"<>|") '_' else it }
        .joinToString("")
        .trim { it.isWhitespace() || it == '.' }
    val dot = clean.lastIndexOf('.').takeIf { it > 0 && clean.length - it <= 12 } ?: clean.length
    return clean.take(dot).take(LONGEST).ifEmpty { "Файл" } + clean.drop(dot)
}

/** Размер словами: «2,3 МБ». */
fun weigh(bytes: Long): String {
    if (bytes < 1024) return "$bytes Б"
    var size = bytes / 1024.0
    var unit = 0
    while (size >= 1000 && unit < 2) {
        size /= 1024
        unit += 1
    }
    val tenths = Math.round(size * 10)
    val number = if (tenths >= 100 || tenths % 10 == 0L) "${Math.round(size)}" else "${tenths / 10},${tenths % 10}"
    return "$number ${listOf("КБ", "МБ", "ГБ")[unit]}"
}

/** Умеет ли компьютер принимать и отдавать файлы, запускать и останавливать модель. */
val Home.modern: Boolean get() = compareVersions(version, "0.5") >= 0

/** Последнее число — мелкие правки, телефон и компьютер от них не расходятся. */
internal fun compareVersions(a: String, b: String): Int {
    if (a.isEmpty()) return 0
    val (left, right) = listOf(a, b).map { text -> text.split('.').take(2).map { it.toIntOrNull() ?: 0 } }
    return left.zip(right).firstOrNull { (x, y) -> x != y }?.let { (x, y) -> x.compareTo(y) } ?: 0
}
