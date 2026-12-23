package app.localpc.data

import android.content.Context
import androidx.core.content.edit

enum class Look { Auto, Light, Dark }

/** Помнит компьютер и оформление. Лежит в закрытой папке приложения и не попадает в копии. */
class Store(context: Context) {
    private val prefs = context.getSharedPreferences("localpc", Context.MODE_PRIVATE)

    var computer: Computer?
        get() = prefs.getString("computer", null)?.let { text ->
            runCatching { wire.decodeFromString<Computer>(text) }.getOrNull()
        }
        set(value) = prefs.edit {
            if (value == null) remove("computer") else putString("computer", wire.encodeToString(value))
        }

    var look: Look
        get() = Look.entries.find { it.name == prefs.getString("look", null) } ?: Look.Auto
        set(value) = prefs.edit { putString("look", value.name) }

    /** Разрешение на уведомления просим один раз. */
    var askedToNotify: Boolean
        get() = prefs.getBoolean("asked", false)
        set(value) = prefs.edit { putBoolean("asked", value) }
}
