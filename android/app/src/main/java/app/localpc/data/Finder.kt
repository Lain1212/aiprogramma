package app.localpc.data

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import java.io.IOException
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.Inet4Address
import java.net.InetAddress
import java.net.SocketTimeoutException

private const val BEACON = 47821
private const val CALL = "localpc?"
private const val REPLY = "localpc!"

/** Ищет компьютер в домашней сети: по прежним адресам и криком «отзовись». */
class Finder(context: Context) {
    private val networks = context.getSystemService(ConnectivityManager::class.java)

    @Suppress("DEPRECATION")
    private fun all(): List<Pair<Network, NetworkCapabilities>> = networks.allNetworks.mapNotNull { network ->
        networks.getNetworkCapabilities(network)?.let { network to it }
    }

    /** Домашняя сеть напрямую, мимо VPN, а затем как получится. */
    private fun ways(): List<Network?> {
        val home = all().filter { (_, able) ->
            !able.hasTransport(NetworkCapabilities.TRANSPORT_VPN) &&
                (able.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) ||
                    able.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET))
        }
        return home.map { it.first } + null
    }

    val vpn: Boolean
        get() = all().any { (_, able) -> able.hasTransport(NetworkCapabilities.TRANSPORT_VPN) }

    val wifi: Boolean
        get() = ways().size > 1

    /** Без Wi-Fi домашней сети нет, долго искать незачем. */
    suspend fun find(computer: Computer, patience: Long? = null): Line? =
        race(computer.hosts, computer.port, computer.print, computer.key, patience ?: if (wifi) 6_000 else 2_500)

    /** Человек рядом и ждёт, а Windows как раз может спрашивать его про доступ к сети. */
    suspend fun find(invite: Invite): Line? = race(invite.hosts, invite.port, invite.print, "", 15_000)

    /** Пробует всё сразу, пока кто-нибудь не ответит. */
    private suspend fun race(hosts: List<String>, port: Int, print: String, key: String, patience: Long): Line? {
        val ways = ways()
        val clients = ways.associateWith { client(print, it?.socketFactory) }
        return withTimeoutOrNull(patience) {
            val found = Channel<Line>(Channel.UNLIMITED)
            coroutineScope {
                val search = launch {
                    fun attempt(way: Network?, host: String, port: Int) = launch {
                        val line = Line(host, port, clients.getValue(way), key)
                        while (!line.alive()) delay(500)
                        found.send(line)
                    }
                    for (way in ways) {
                        hosts.forEach { attempt(way, it, port) }
                        launch { shout(way, print) { host, port -> attempt(way, host, port) } }
                    }
                }
                found.receive().also { search.cancel() }
            }
        }
    }

    private suspend fun shout(way: Network?, print: String, heard: (String, Int) -> Unit) =
        withContext(Dispatchers.IO) {
            try {
                DatagramSocket().use { socket ->
                    way?.bindSocket(socket)
                    socket.broadcast = true
                    socket.soTimeout = 400
                    val call = "$CALL$print".toByteArray()
                    val known = mutableSetOf<String>()
                    repeat(12) {
                        if (!isActive) return@use
                        for (target in targets(way)) {
                            try {
                                socket.send(DatagramPacket(call, call.size, target, BEACON))
                            } catch (_: IOException) {
                                // Не всякая сеть пускает широковещательный запрос.
                            }
                        }
                        val packet = DatagramPacket(ByteArray(64), 64)
                        try {
                            socket.receive(packet)
                        } catch (_: SocketTimeoutException) {
                            return@repeat
                        }
                        val reply = String(packet.data, 0, packet.length)
                        val host = packet.address.hostAddress
                        val port = reply.removePrefix(REPLY).toIntOrNull()
                        if (reply.startsWith(REPLY) && host != null && port != null && known.add(host)) {
                            heard(host, port)
                        }
                    }
                }
            } catch (_: IOException) {
                // В этой сети кричать нельзя, остаются прежние адреса.
            }
        }

    private fun targets(way: Network?): List<InetAddress> {
        val links = way?.let(networks::getLinkProperties)?.linkAddresses.orEmpty()
        val near = links.mapNotNull { link ->
            (link.address as? Inet4Address)?.let { broadcast(it.address, link.prefixLength) }
        }
        return (near + "255.255.255.255").map(InetAddress::getByName)
    }
}

internal fun broadcast(address: ByteArray, prefix: Int): String =
    address.withIndex().joinToString(".") { (index, byte) ->
        val free = (8 * (index + 1) - prefix).coerceIn(0, 8)
        (byte.toInt() and 0xff or ((1 shl free) - 1)).toString()
    }
