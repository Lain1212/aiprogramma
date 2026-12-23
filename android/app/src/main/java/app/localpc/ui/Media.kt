package app.localpc.ui

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.ImageDecoder
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import android.net.Uri
import androidx.core.content.FileProvider
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.withContext
import java.io.ByteArrayOutputStream
import java.io.File
import kotlin.math.log10
import kotlin.math.max
import kotlin.math.roundToInt
import kotlin.math.sqrt

private const val SIDE = 2048

fun decode(bytes: ByteArray): Bitmap? = BitmapFactory.decodeByteArray(bytes, 0, bytes.size)

/** Уменьшенная картинка для карточки в поле ввода. */
suspend fun small(bytes: ByteArray): Bitmap? = withContext(Dispatchers.Default) {
    BitmapFactory.decodeByteArray(bytes, 0, bytes.size, BitmapFactory.Options().apply { inSampleSize = 4 })
}

/** Готовит снимок к отправке: поворачивает как надо и уменьшает. */
suspend fun Context.shrink(photo: Uri): ByteArray? = withContext(Dispatchers.IO) {
    try {
        val source = ImageDecoder.createSource(contentResolver, photo)
        val bitmap = ImageDecoder.decodeBitmap(source) { decoder, info, _ ->
            decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
            val (width, height) = info.size.width to info.size.height
            val rate = SIDE.toFloat() / max(width, height)
            if (rate < 1) {
                decoder.setTargetSize(
                    (width * rate).roundToInt().coerceAtLeast(1),
                    (height * rate).roundToInt().coerceAtLeast(1),
                )
            }
        }
        ByteArrayOutputStream().also { bitmap.compress(Bitmap.CompressFormat.JPEG, 90, it) }.toByteArray()
    } catch (_: Exception) {
        // Картинку могло прислать чужое приложение, и сломаться она может по-разному.
        null
    }
}

/** Куда камера положит снимок. Прошлые больше не нужны. */
fun Context.shot(): Uri {
    val folder = File(cacheDir, "shots").apply { deleteRecursively(); mkdirs() }
    val file = File(folder, "${System.currentTimeMillis()}.jpg")
    return FileProvider.getUriForFile(this, "app.localpc.files", file)
}

private const val RATE = 16_000
private const val LONGEST = 180

/** Пишет голос так, как его ждёт компьютер: 16 кГц, один канал. */
class Recorder {
    private val loudness = MutableStateFlow(0f)

    @Volatile
    private var on = false

    val level: StateFlow<Float> = loudness.asStateFlow()

    @Volatile
    private var dropped = false

    fun stop() {
        on = false
    }

    /** Закончить и забыть записанное. */
    fun cancel() {
        dropped = true
        on = false
    }

    /** Пишет до [stop]. Пусто — запись отменили, `null` — микрофон занят или недоступен. */
    @SuppressLint("MissingPermission")
    suspend fun record(): ByteArray? = withContext(Dispatchers.IO) {
        on = true
        dropped = false
        val least = AudioRecord.getMinBufferSize(RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT)
        val microphone = try {
            AudioRecord(
                MediaRecorder.AudioSource.VOICE_RECOGNITION,
                RATE,
                AudioFormat.CHANNEL_IN_MONO,
                AudioFormat.ENCODING_PCM_16BIT,
                max(least, RATE),
            )
        } catch (_: IllegalArgumentException) {
            return@withContext null
        }
        try {
            if (microphone.state != AudioRecord.STATE_INITIALIZED) return@withContext null
            microphone.startRecording()
            val sound = ByteArrayOutputStream()
            val piece = ShortArray(RATE / 20)
            while (on && sound.size() < LONGEST * RATE * 2) {
                val count = microphone.read(piece, 0, piece.size)
                if (count <= 0) break
                for (index in 0 until count) {
                    val value = piece[index].toInt()
                    sound.write(value and 0xff)
                    sound.write(value shr 8 and 0xff)
                }
                loudness.value = loud(piece, count)
            }
            if (dropped) ByteArray(0) else sound.toByteArray()
        } finally {
            loudness.value = 0f
            microphone.release()
        }
    }
}

/** Громкость от 0 до 1: тише −50 дБ не слышно, громче −10 дБ уже крик. */
internal fun loud(samples: ShortArray, count: Int): Float {
    var sum = 0.0
    for (index in 0 until count) sum += samples[index].toDouble() * samples[index]
    val level = sqrt(sum / count.coerceAtLeast(1)) / Short.MAX_VALUE
    return ((20 * log10(level + 1e-6) + 50) / 40).toFloat().coerceIn(0f, 1f)
}
