package app.localpc

import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.core.content.IntentCompat

data class Shared(val text: String, val files: List<Uri>, val lost: String? = null)

private const val LONGEST = 90_000

fun Intent.shared(context: Context): Shared? {
    if (action != Intent.ACTION_SEND && action != Intent.ACTION_SEND_MULTIPLE) return null
    if (flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY != 0) return null
    val text = attempt { getCharSequenceExtra(Intent.EXTRA_TEXT) }
        ?: attempt { getCharSequenceArrayListExtra(Intent.EXTRA_TEXT) }?.joinToString("\n")
        ?: attempt { getCharSequenceExtra(Intent.EXTRA_SUBJECT) }
    val sent = attempt { IntentCompat.getParcelableArrayListExtra(this, Intent.EXTRA_STREAM, Uri::class.java) }
        ?: attempt { IntentCompat.getParcelableExtra(this, Intent.EXTRA_STREAM, Uri::class.java) }?.let(::listOf)
        ?: attempt { clipData }?.let { clip -> List(clip.itemCount) { clip.getItemAt(it).uri } }.orEmpty()
    val named = sent.filterNotNull().distinct()
    val files = named.filter { it.foreign(context.packageName) }
    val words = text?.toString()?.trim().orEmpty()
    if (words.isEmpty() && named.isEmpty()) return null
    val lost = when {
        files.size < named.size -> "Этим файлом поделиться не получилось"
        words.length > LONGEST -> "Текст слишком длинный, взято только начало"
        else -> null
    }
    return Shared(words.take(LONGEST), files, lost)
}

internal fun Uri.foreign(own: String): Boolean {
    val owner = authority?.substringAfterLast('@').orEmpty()
    return scheme == "content" && owner.isNotEmpty() && owner != own && !owner.startsWith("$own.")
}

private inline fun <T> attempt(work: () -> T?): T? = try {
    work()
} catch (_: RuntimeException) {
    null
}
