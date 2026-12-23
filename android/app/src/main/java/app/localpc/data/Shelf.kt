package app.localpc.data

import android.content.ContentValues
import android.content.Context
import android.net.Uri
import android.os.Build
import android.provider.DocumentsContract
import android.provider.MediaStore
import android.provider.OpenableColumns
import android.webkit.MimeTypeMap
import androidx.annotation.RequiresApi
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.withContext
import java.io.File
import java.io.FilterInputStream
import java.io.IOException
import java.io.InputStream
import java.util.UUID

private const val UNREADABLE = "Файл не читается. Выберите его ещё раз"
private const val FULL = "На телефоне не хватает места"
private const val SPARE = 100_000_000L

/** Файлы телефона: те, что выбрали или прислали, и те, что пришли с компьютера. */
class Shelf(private val context: Context) {
    private val files = context.contentResolver
    private val types = MimeTypeMap.getSingleton()
    private val copies get() = File(context.cacheDir, "copies")

    init {
        // Остались, если приложение закрыли посреди отправки.
        copies.deleteRecursively()
    }

    class Label(val name: String, val size: Long?)

    suspend fun image(uri: Uri): Boolean = withContext(Dispatchers.IO) {
        type(uri).run { startsWith("image/") && !startsWith("image/svg") }
    }

    suspend fun look(uri: Uri): Label = withContext(Dispatchers.IO) {
        val columns = arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE)
        val (name, size) = guarded {
            files.query(uri, columns, null, null, null)?.use { row ->
                if (!row.moveToFirst()) return@use null
                val (title, bytes) = columns.map { row.getColumnIndex(it).takeIf { at -> at >= 0 && !row.isNull(at) } }
                title?.let(row::getString) to bytes?.let(row::getLong)
            }
        } ?: (null to null)
        val clean = tidy(name.orEmpty())
        val media = type(uri).takeIf { type -> listOf("image/", "video/", "audio/").any(type::startsWith) }
        val end = media?.let(types::getExtensionFromMimeType)
        Label(if ('.' in clean || end == null) clean else "$clean.$end", size?.takeIf { it > 0 })
    }

    /** Даёт [use] файл с точным размером: без него компьютер не поймёт, что файл дошёл целиком. */
    suspend fun <T> open(uri: Uri, use: suspend (Source) -> T): T {
        val size = withContext(Dispatchers.IO) {
            guarded { files.openAssetFileDescriptor(uri, "r")?.use { it.length } } ?: 0
        }
        if (size > 0) return use(Source(size) { read(uri) })
        val copy = File(copies.apply { mkdirs() }, UUID.randomUUID().toString())
        try {
            withContext(Dispatchers.IO) {
                read(uri).use { from ->
                    copy.outputStream().use { to ->
                        from.pour(Long.MAX_VALUE, {}) { piece, count ->
                            ensureActive()
                            if (copy.usableSpace < SPARE) throw Spoiled(FULL)
                            to.write(piece, 0, count)
                        }
                    }
                }
            }
            return use(Source(copy.length()) { copy.inputStream() })
        } finally {
            copy.delete()
        }
    }

    private fun read(uri: Uri): InputStream {
        val stream = guarded { files.openInputStream(uri) } ?: throw Spoiled(UNREADABLE)
        return object : FilterInputStream(stream) {
            override fun read(piece: ByteArray, at: Int, count: Int): Int =
                guarded { stream.read(piece, at, count) } ?: throw Spoiled(UNREADABLE)
        }
    }

    private fun type(uri: Uri): String = guarded { files.getType(uri) }.orEmpty()

    fun fits(bytes: Long) {
        val room = context.getExternalFilesDir(null)?.usableSpace ?: return
        if (room < bytes + SPARE) throw Spoiled(FULL)
    }

    /** Кладёт файл в [place], а без него в «Загрузки». Недописанный файл не остаётся. */
    fun keep(name: String, place: Uri?, size: Long, moved: (Float) -> Unit, body: InputStream): Uri {
        if (place != null) {
            write(place, size, moved, body)
            return place
        }
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) throw Spoiled("Выберите, куда сохранить файл")
        val spot = guarded { files.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, entry(name)) }
            ?: throw Spoiled("Не удалось создать файл в «Загрузках»")
        try {
            write(spot, size, moved, body)
            files.update(spot, ContentValues().apply { put(MediaStore.Downloads.IS_PENDING, 0) }, null, null)
            return spot
        } catch (e: Exception) {
            erase(spot)
            throw e
        }
    }

    @RequiresApi(Build.VERSION_CODES.Q)
    private fun entry(name: String) = ContentValues().apply {
        put(MediaStore.Downloads.DISPLAY_NAME, name)
        put(MediaStore.Downloads.MIME_TYPE, kind(name))
        // Пока файл не дописан, другие приложения его не видят.
        put(MediaStore.Downloads.IS_PENDING, 1)
    }

    private fun write(uri: Uri, size: Long, moved: (Float) -> Unit, body: InputStream) {
        val out = guarded { files.openOutputStream(uri, "wt") } ?: throw Spoiled("Сюда сохранить не получилось")
        out.use {
            body.pour(size, moved) { piece, count ->
                try {
                    it.write(piece, 0, count)
                } catch (_: IOException) {
                    throw Spoiled("Файл не записался. Проверьте, есть ли место на телефоне")
                }
            }
        }
    }

    fun erase(uri: Uri) {
        guarded {
            if (DocumentsContract.isDocumentUri(context, uri)) {
                DocumentsContract.deleteDocument(files, uri)
            } else {
                files.delete(uri, null, null)
            }
        }
    }

    fun kind(name: String): String =
        types.getMimeTypeFromExtension(name.substringAfterLast('.', "").lowercase()) ?: "application/octet-stream"
}

/** За чужим адресом стоит чужой код, и упасть он может как угодно. */
private inline fun <T> guarded(work: () -> T?): T? = try {
    work()
} catch (_: Exception) {
    null
}
