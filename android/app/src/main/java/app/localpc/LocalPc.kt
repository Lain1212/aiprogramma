package app.localpc

import android.app.Application

class LocalPc : Application() {
    val session by lazy { Session(this) }

    override fun onCreate() {
        super.onCreate()
        Notices.prepare(this)
    }
}
