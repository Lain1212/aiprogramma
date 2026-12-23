package app.localpc

import android.content.Intent
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.runtime.getValue
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.localpc.ui.Dressed
import app.localpc.ui.Root

class MainActivity : ComponentActivity() {
    private val session by lazy { (application as LocalPc).session }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        if (savedInstanceState == null) take(intent)
        setContent {
            val view by session.view.collectAsStateWithLifecycle()
            Dressed(view.look) { Root(session, view) }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        take(intent)
    }

    private fun take(intent: Intent) {
        val link = intent.takeIf { it.action == Intent.ACTION_VIEW }?.dataString
        val chat = intent.getStringExtra(CHAT).orEmpty()
        when {
            link != null -> session.offer(link)
            chat.isNotEmpty() -> session.open(chat)
        }
    }

    override fun onStart() {
        super.onStart()
        Watcher.stop(this)
        Notices.clear(this)
        session.wake()
    }

    override fun onStop() {
        super.onStop()
        if (isChangingConfigurations) return
        session.doze()
        if (session.task.value != null) Watcher.start(this)
    }

    companion object {
        const val CHAT = "chat"
    }
}
