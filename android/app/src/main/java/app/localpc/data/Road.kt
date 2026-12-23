package app.localpc.data

import android.content.Context
import android.net.ConnectivityManager
import android.net.LinkProperties
import android.net.Network
import computer.iroh.Connection
import computer.iroh.Endpoint
import computer.iroh.EndpointAddr
import computer.iroh.EndpointBuilder
import computer.iroh.EndpointId
import computer.iroh.IrohAndroid
import computer.iroh.RecvStream
import computer.iroh.RelayMode
import computer.iroh.SecretKey
import computer.iroh.SendStream
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import java.io.IOException
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.util.concurrent.ConcurrentHashMap

private const val HERE = "127.0.0.1"
private const val PIECE = 64 * 1024
private val ALPN = "localpc/1".toByteArray()

/** Этим словом компьютер провожает телефон, которого не знает. */
private const val STRANGER = "stranger"

/** Дорога есть, а пройти по ней не вышло. Причина написана для человека. */
class Blocked(message: String) : IOException(message)

/**
 * Провод к компьютеру через интернет. Вход в него открыт на самом телефоне, поэтому [Line] ходит по нему
 * так же, как по домашней сети: с тем же отпечатком и тем же ключом.
 */
class Road private constructor(context: Context, private val endpoint: Endpoint, private val door: Door) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val entrance = ServerSocket(0, 16, InetAddress.getByName(HERE))
    private val guests = ConcurrentHashMap.newKeySet<Socket>()
    private val turn = Mutex()

    @Volatile
    private var wire: Connection? = null

    private val networks = context.getSystemService(ConnectivityManager::class.java)
    private val changes = object : ConnectivityManager.NetworkCallback() {
        override fun onAvailable(network: Network) = changed()

        override fun onLost(network: Network) = changed()

        override fun onLinkPropertiesChanged(network: Network, links: LinkProperties) = changed()
    }

    init {
        networks.registerDefaultNetworkCallback(changes)
        scope.launch {
            while (isActive) {
                val guest = try {
                    entrance.accept()
                } catch (_: IOException) {
                    break
                }
                guests += guest
                launch { carry(guest) }
            }
        }
    }

    /** Сам iroh не узнает, что телефон перешёл с Wi-Fi на мобильную сеть. */
    private fun changed() {
        scope.launch {
            try {
                endpoint.networkChange()
            } catch (_: IllegalStateException) {
                // Дорогу уже закрыли.
            }
        }
    }

    /** Связь с компьютером, которая точно работает. */
    suspend fun line(computer: Computer): Line {
        val line = Line(HERE, entrance.localPort, client(computer.print, null), computer.key)
        val open = withContext(Dispatchers.IO) {
            try {
                reach()
                line.alive()
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                false
            }
        }
        if (!open) throw Blocked(why())
        return line
    }

    private val refused get() = wire?.closeReason()?.contains(STRANGER) == true

    private fun why(): String = when {
        refused -> "Компьютер больше не пускает этот телефон не из дома. Подключитесь к нему дома и разрешите это заново"
        endpoint.homeRelayStatus().none { it.isConnected } ->
            "Через интернет не пройти. Проверьте связь. Если в мобильной сети сейчас открываются только сайты " +
                "из «белого списка», так не подключиться: попробуйте другую сеть"
        else ->
            "Интернет работает, а компьютер не отвечает. Проверьте, что он не спит, на нём открыт LocalPC Agent " +
                "и включён доступ не из дома"
    }

    /** Открытая связь, а если она оборвалась, то новая. */
    private suspend fun reach(): Connection = turn.withLock {
        if (refused) throw Blocked(why())
        wire?.takeIf { it.closeReason() == null } ?: EndpointId.fromString(door.id)
            .use { EndpointAddr(it, door.relay, emptyList()) }
            .use { endpoint.connect(it, ALPN) }
            .also { wire = it }
    }

    private suspend fun carry(guest: Socket) {
        try {
            guest.tcpNoDelay = true
            reach().openBi().use { both ->
                both.send().use { ask -> both.recv().use { answer -> exchange(guest, ask, answer) } }
            }
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            // Обрыв заметит тот, кто ждёт ответа на этом соединении.
        } finally {
            guests -= guest
            guest.close()
        }
    }

    /** Чтение из сокета не отменить, его прерывает только закрытие. Поэтому кто закончил первым, закрывает всё. */
    private suspend fun exchange(guest: Socket, ask: SendStream, answer: RecvStream) = coroutineScope {
        val down = launch {
            try {
                while (true) {
                    val piece = answer.read(PIECE.toUInt())
                    if (piece.isEmpty()) break
                    guest.getOutputStream().write(piece)
                }
            } finally {
                guest.close()
            }
        }
        val piece = ByteArray(PIECE)
        try {
            while (true) {
                val size = guest.getInputStream().read(piece)
                if (size < 0) break
                ask.writeAll(piece.copyOf(size))
            }
        } catch (_: IOException) {
            // Разговор закончен.
        }
        ask.finish()
        down.cancel()
    }

    /** Закрывает связь и стирает ключ: он был только здесь. */
    fun close() {
        networks.unregisterNetworkCallback(changes)
        entrance.close()
        guests.forEach(Socket::close)
        scope.cancel()
        CoroutineScope(Dispatchers.IO).launch {
            withTimeoutOrNull(3_000) { endpoint.shutdown() }
            wire?.close()
            endpoint.close()
        }
    }

    companion object {
        suspend fun open(context: Context, secret: ByteArray, door: Door): Road = withContext(Dispatchers.IO) {
            IrohAndroid.installAndroidContext(context)
            val endpoint = EndpointBuilder().use { builder ->
                builder.applyN0()
                // Встречаемся там же, где ждёт компьютер: это может быть и свой ретранслятор.
                RelayMode.customFromUrls(listOf(door.relay)).use(builder::relayMode)
                builder.secretKey(secret)
                builder.bind()
            }
            Road(context, endpoint, door)
        }

        /** Новый секрет и имя, по которому компьютер узнает его владельца. */
        suspend fun secret(): Pair<ByteArray, String> = withContext(Dispatchers.IO) {
            SecretKey.generate().use { key -> key.toBytes() to key.`public`().use { it.toString() } }
        }
    }
}
