package app.localpc

import android.app.Service
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import app.localpc.data.Verdict
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.distinctUntilChangedBy
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull

/** Держит связь, пока помощник работает, а телефон в кармане. */
class Watcher : Service() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private var watch: Job? = null

    override fun onBind(intent: Intent?) = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val session = (application as LocalPc).session
        ServiceCompat.startForeground(
            this,
            Notices.WORKING,
            Notices.working(this, session.task.value),
            ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE,
        )
        if (watch == null) watch = scope.launch { watch(session) }
        return START_NOT_STICKY
    }

    private suspend fun watch(session: Session) {
        val lost = scope.launch {
            session.view.map { it.online }.distinctUntilChangedBy { it }.collectLatest { online ->
                if (!online) {
                    delay(10 * 60_000)
                    finish(session)
                }
            }
        }
        withTimeoutOrNull(10_000) { session.task.first { it != null } }
        var asked: Long? = null
        var last: Task? = session.task.value
        session.task.distinctUntilChangedBy { listOf(it?.chat, it?.text, it?.ask?.id) }.collectLatest { task ->
            if (task == null) {
                // Ответ может прийти на миг позже, чем весть о том, что работа закончена.
                delay(700)
                last?.let { Notices.done(this, it, session.outcome(it.chat)) }
                lost.cancel()
                linger(session)
                return@collectLatest finish(session)
            }
            last = task
            val ask = task.ask
            if (ask == null) {
                if (asked != null) Notices.clear(this)
            } else if (ask.id != asked) {
                Notices.ask(this, task, ask)
            }
            asked = ask?.id
            val manager = getSystemService(android.app.NotificationManager::class.java)
            manager.notify(Notices.WORKING, Notices.working(this, task))
        }
    }

    /** После дела из расписания компьютер может выключиться. Пока это можно отменить, связь нужна. */
    private suspend fun linger(session: Session) {
        val leaving = session.view.value.home?.leaving ?: return
        Notices.leaving(this, leaving)
        try {
            withTimeoutOrNull(90_000) { session.view.first { it.home?.leaving == null || !it.online } }
        } finally {
            Notices.left(this)
        }
    }

    private fun finish(session: Session) {
        session.sleep()
        stopSelf()
    }

    override fun onDestroy() = scope.cancel()

    companion object {
        /** Можно вызывать, только пока приложение ещё на экране или только что с него ушло. */
        fun start(context: Context) = runCatching {
            ContextCompat.startForegroundService(context, Intent(context, Watcher::class.java))
        }

        fun stop(context: Context) {
            context.stopService(Intent(context, Watcher::class.java))
        }
    }
}

/** Ответ на вопрос прямо из уведомления. */
class Reply : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val verdict = Verdict.entries.find { it.name == intent.getStringExtra(VERDICT) } ?: return
        val session = (context.applicationContext as LocalPc).session
        session.decide(intent.getLongExtra(QUESTION, 0), verdict)
        Notices.clear(context)
    }

    companion object {
        const val QUESTION = "question"
        const val VERDICT = "verdict"
    }
}

/** «Не надо» в уведомлении о выключении компьютера. */
class Stay : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        (context.applicationContext as LocalPc).session.stay()
        Notices.left(context)
    }
}
