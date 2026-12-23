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
        // Система могла закрыть приложение, пока присланное ждало отправки.
        val again = savedInstanceState?.getBoolean(GIFT) == true && session.draft.empty
        if (savedInstanceState == null || again) take(intent)
        setContent {
            val view by session.view.collectAsStateWithLifecycle()
            Dressed(view.look) { Root(session, view) }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        take(intent)
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        outState.putBoolean(GIFT, session.draft.shared)
    }

    private fun take(intent: Intent) {
        val link = intent.takeIf { it.action == Intent.ACTION_VIEW }?.dataString
        val chat = intent.getStringExtra(CHAT).orEmpty()
        val gift = intent.shared(this)
        when {
            gift != null -> session.draft.welcome(gift)
            link != null -> session.offer(link)
            chat.isNotEmpty() -> session.open(chat)
        }
    }

    override fun onStart() {
        super.onStart()
        Watcher.stop(this)
        Notices.clear(this)
        session.outside.screen = this
        session.wake()
    }

    override fun onStop() {
        super.onStop()
        session.outside.screen = null
        if (isChangingConfigurations) return
        if (session.busy) Watcher.start(this)
        session.doze()
    }

    companion object {
        const val CHAT = "chat"
        private const val GIFT = "gift"
    }
}
