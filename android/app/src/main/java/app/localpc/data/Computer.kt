package app.localpc.data

import androidx.core.net.toUri
import kotlinx.serialization.Serializable

/** Привязанный компьютер: где он был в последний раз, как его узнать и чем открыть. */
@Serializable
data class Computer(
    val name: String,
    val hosts: List<String>,
    val port: Int,
    val print: String,
    val key: String,
    /** Как найти его через интернет. */
    val door: Door? = null,
    /** Секрет для этого, запертый замком телефона. Нет секрета — нет и доступа не из дома. */
    val road: String? = null,
    /** Владелец уже решил, нужен ли ему такой доступ. */
    val asked: Boolean = false,
    /** Доступ отменён, а компьютер об этом ещё не знает. */
    val owed: Boolean = false,
)

/** Что написано в QR-коде. */
data class Invite(val hosts: List<String>, val port: Int, val print: String, val code: String) {
    companion object {
        fun parse(text: String): Invite? {
            val link = text.trim().toUri()
            if (link.scheme != "localpc" || link.host != "pair") return null
            val hosts = link.getQueryParameter("h").orEmpty().split(',').filter(::home)
            val port = link.getQueryParameter("p")?.toIntOrNull()?.takeIf { it in 1..65535 }
            val print = link.getQueryParameter("f")?.takeIf { it.length == 43 }
            val code = link.getQueryParameter("c")?.takeIf { it.length in 16..128 }
            if (hosts.isEmpty() || port == null || print == null || code == null) return null
            return Invite(hosts.take(8), port, print, code)
        }
    }
}

/** Код из чужих рук не должен увести телефон в интернет: подходят только домашние адреса. */
internal fun home(host: String): Boolean {
    val parts = host.split('.').map { it.toIntOrNull()?.takeIf { part -> part in 0..255 } ?: return false }
    if (parts.size != 4) return false
    val (a, b) = parts
    return a == 10 || (a == 192 && b == 168) || (a == 172 && b in 16..31)
}
