package app.localpc

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import app.localpc.data.Ask
import app.localpc.data.Verdict
import app.localpc.data.words
import app.localpc.ui.plain

/** Уведомления: работа идёт, нужен ответ, готово. */
object Notices {
    const val WORKING = 1
    private const val NEWS = 2
    private const val LEAVING = 3
    private const val QUIET = "work"
    private const val LOUD = "news"

    fun prepare(context: Context) {
        val manager = context.getSystemService(NotificationManager::class.java)
        manager.createNotificationChannels(
            listOf(
                NotificationChannel(QUIET, "Работа идёт", NotificationManager.IMPORTANCE_LOW),
                NotificationChannel(LOUD, "Готово и вопросы", NotificationManager.IMPORTANCE_HIGH),
            ),
        )
    }

    fun allowed(context: Context): Boolean =
        Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU ||
            ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) ==
            PackageManager.PERMISSION_GRANTED

    private fun base(context: Context, channel: String, chat: String) =
        NotificationCompat.Builder(context, channel)
            .setSmallIcon(R.drawable.mark)
            .setColor(0xFF9A5CF5.toInt())
            .setContentIntent(open(context, chat))

    private fun open(context: Context, chat: String): PendingIntent {
        val intent = Intent(context, MainActivity::class.java).putExtra(MainActivity.CHAT, chat)
        return PendingIntent.getActivity(
            context,
            0,
            intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
    }

    fun working(context: Context, task: Task?): Notification =
        base(context, QUIET, task?.chat.orEmpty())
            .setContentTitle(task?.title?.ifEmpty { null } ?: "Помощник работает")
            .setContentText(task?.text ?: "Пишет ответ")
            .setOngoing(true)
            .setSilent(true)
            .setProgress(0, 0, true)
            .build()

    fun ask(context: Context, task: Task, ask: Ask) {
        val text = listOf(ask.words, ask.detail).filter { it.isNotBlank() }.joinToString("\n")
        val notice = base(context, LOUD, task.chat)
            .setContentTitle(if (ask.danger == null) "Можно?" else "Опасное действие. Можно?")
            .setContentText(ask.title)
            .setStyle(NotificationCompat.BigTextStyle().bigText(text.take(700)))
            .addAction(verdict(context, ask, Verdict.Once, "Разрешить"))
            .addAction(verdict(context, ask, Verdict.Deny, "Нет"))
            .setAutoCancel(true)
            .build()
        show(context, notice)
    }

    fun done(context: Context, task: Task, answer: String?) {
        val text = answer?.let(::plain)?.ifBlank { null } ?: "Готово"
        val notice = base(context, LOUD, task.chat)
            .setContentTitle(task.title.ifEmpty { "Готово" })
            .setContentText(text.take(200))
            .setStyle(NotificationCompat.BigTextStyle().bigText(text.take(500)))
            .setAutoCancel(true)
            .build()
        show(context, notice)
    }

    fun leaving(context: Context, text: String) {
        val intent = Intent(context, Stay::class.java)
        val stay = PendingIntent.getBroadcast(context, 0, intent, PendingIntent.FLAG_IMMUTABLE)
        val notice = base(context, LOUD, "")
            .setContentTitle(text)
            .setContentText("Так вы просили в расписании")
            .addAction(NotificationCompat.Action.Builder(0, "Не надо", stay).setAuthenticationRequired(true).build())
            .build()
        show(context, notice, LEAVING)
    }

    fun clear(context: Context) = NotificationManagerCompat.from(context).cancel(NEWS)

    fun left(context: Context) = NotificationManagerCompat.from(context).cancel(LEAVING)

    private fun verdict(context: Context, ask: Ask, verdict: Verdict, title: String): NotificationCompat.Action {
        val intent = Intent(context, Reply::class.java)
            .putExtra(Reply.QUESTION, ask.id)
            .putExtra(Reply.VERDICT, verdict.name)
        val action = PendingIntent.getBroadcast(
            context,
            verdict.ordinal,
            intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        return NotificationCompat.Action.Builder(0, title, action)
            // С заблокированного телефона компьютером не управляют.
            .setAuthenticationRequired(true)
            .build()
    }

    @Suppress("MissingPermission")
    private fun show(context: Context, notice: Notification, id: Int = NEWS) {
        if (allowed(context)) NotificationManagerCompat.from(context).notify(id, notice)
    }
}
