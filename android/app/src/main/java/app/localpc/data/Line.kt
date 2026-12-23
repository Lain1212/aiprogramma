package app.localpc.data

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.channels.awaitClose
import kotlinx.coroutines.channels.trySendBlocking
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.callbackFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.suspendCancellableCoroutine
import okhttp3.Call
import okhttp3.Callback
import okhttp3.Dispatcher
import okhttp3.HttpUrl
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Request
import okhttp3.RequestBody
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.Response
import java.io.IOException
import java.io.InputStream
import java.security.MessageDigest
import java.security.cert.CertificateException
import java.security.cert.X509Certificate
import java.time.Duration
import java.util.Base64
import javax.net.SocketFactory
import javax.net.ssl.SSLContext
import javax.net.ssl.X509TrustManager
import kotlin.coroutines.resumeWithException

/** Компьютер понял просьбу и отказал. Причина написана для человека. */
class Refused(message: String) : Exception(message)

/** Телефон отвязали. */
class Stranger : Exception("Этот телефон больше не привязан к компьютеру")

private val JSON = "application/json".toMediaType()
private val BYTES = "application/octet-stream".toMediaType()

fun fingerprint(certificate: ByteArray): String =
    Base64.getUrlEncoder().withoutPadding()
        .encodeToString(MessageDigest.getInstance("SHA-256").digest(certificate))

/** Верит только одному компьютеру: тому, чей отпечаток был в QR-коде. */
private class OnlyThis(private val print: String) : X509TrustManager {
    override fun checkClientTrusted(chain: Array<out X509Certificate>?, type: String?) =
        throw CertificateException("Сюда не подключаются")

    override fun checkServerTrusted(chain: Array<out X509Certificate>?, type: String?) {
        val found = chain?.firstOrNull()?.encoded?.let(::fingerprint)
        if (found != print) throw CertificateException("Это другой компьютер")
    }

    override fun getAcceptedIssuers() = emptyArray<X509Certificate>()
}

internal fun client(print: String, sockets: SocketFactory?): OkHttpClient {
    val trust = OnlyThis(print)
    val context = SSLContext.getInstance("TLS").apply { init(null, arrayOf(trust), null) }
    return OkHttpClient.Builder()
        .sslSocketFactory(context.socketFactory, trust)
        // Компьютер узнают по отпечатку, а адрес в домашней сети меняется.
        .hostnameVerifier { _, _ -> true }
        .protocols(listOf(Protocol.HTTP_1_1))
        .proxy(java.net.Proxy.NO_PROXY)
        .followRedirects(false)
        .connectTimeout(Duration.ofSeconds(4))
        .writeTimeout(Duration.ofSeconds(20))
        .readTimeout(Duration.ofSeconds(60))
        .apply { sockets?.let(::socketFactory) }
        .build()
}

/** Прямая связь с компьютером. */
class Line(val host: String, val port: Int, private val http: OkHttpClient, private val key: String) {
    // Пока компьютер молчит, он всё равно подаёт голос каждые четыре секунды.
    private val attentive = http.newBuilder().readTimeout(Duration.ofSeconds(13)).build()

    // Большой файл записывается на диск не сразу. Отдельная очередь не задерживает остальные просьбы.
    private val patient by lazy {
        val queue = Dispatcher().apply { maxRequestsPerHost = 2 }
        http.newBuilder().dispatcher(queue).readTimeout(Duration.ofMinutes(3)).build()
    }

    private fun request(path: String, vararg query: Pair<String, String>, body: RequestBody? = null): Request {
        val url = HttpUrl.Builder().scheme("https").host(host).port(port).encodedPath(path)
        for ((name, value) in query) url.addQueryParameter(name, value)
        val request = Request.Builder().url(url.build())
        if (key.isNotEmpty()) request.header("Authorization", "Bearer $key")
        body?.let(request::post)
        return request.build()
    }

    private suspend fun <T> ask(request: Request, by: OkHttpClient = http, read: (Response) -> T): T =
        suspendCancellableCoroutine { waiting ->
            val call = by.newCall(request)
            waiting.invokeOnCancellation { call.cancel() }
            call.enqueue(object : Callback {
                override fun onFailure(call: Call, e: IOException) = waiting.resumeWithException(e)

                override fun onResponse(call: Call, response: Response) =
                    waiting.resumeWith(runCatching { response.use { read(it.checked()) } })
            })
        }

    private suspend inline fun <reified T> post(path: String, body: RequestBody): T =
        ask(request(path, body = body)) { wire.decodeFromString<T>(it.body.string()) }

    /** Отвечает ли по этому адресу наш компьютер. */
    suspend fun alive(): Boolean = try {
        ask(request("/image/")) {}
        true
    } catch (_: Refused) {
        true
    } catch (_: Stranger) {
        true
    } catch (_: IOException) {
        false
    }

    internal suspend fun pair(code: String, name: String): Welcome =
        post("/pair", wire.encodeToString(Knock(code, name)).toRequestBody(JSON))

    /** Говорит, под каким именем телефон придёт не из дома. Пустое имя это отменяет. */
    suspend fun introduce(name: String) {
        post<Away>("/away", wire.encodeToString(Away(name)).toRequestBody(JSON))
    }

    suspend fun order(order: Order): Done =
        post("/order", wire.encodeToString(Order.serializer(), order).toRequestBody(JSON))

    suspend fun keep(picture: ByteArray): String =
        post<Kept>("/image", picture.toRequestBody(BYTES)).name

    suspend fun hear(sound: ByteArray): String =
        post<Heard>("/hear", sound.toRequestBody(BYTES)).text

    suspend fun picture(name: String): ByteArray = ask(request("/image/$name")) { it.body.bytes() }

    suspend fun screen(): ByteArray = ask(request("/screen")) { it.body.bytes() }

    /** Отправляет файл и возвращает номер, под которым он ждёт на компьютере. */
    suspend fun send(name: String, source: Source, moved: (Float) -> Unit): String {
        val request = request("/file", "name" to name, body = Pour(source, moved)).newBuilder()
            // Если файл не поместится, компьютер откажет сразу, а не после последнего байта.
            .header("Expect", "100-continue")
            .build()
        return ask(request, patient) { wire.decodeFromString<Kept>(it.body.string()).name }
    }

    /** Забирает файл, который предложил компьютер. */
    suspend fun <T> fetch(parcel: String, take: (InputStream, Long) -> T): T =
        ask(request("/parcel/$parcel"), patient) { take(it.body.byteStream(), it.body.contentLength()) }

    /** Новости компьютера и одного чата, пока их слушают. [open] — приложение на экране, а не в кармане. */
    fun live(chat: String, open: Boolean): Flow<News> = callbackFlow {
        val call = attentive.newCall(request("/live", "chat" to chat, "open" to if (open) "1" else "0"))
        launch(Dispatchers.IO) {
            try {
                call.execute().use { response ->
                    val source = response.checked().body.source()
                    while (true) {
                        val line = source.readUtf8Line() ?: break
                        trySendBlocking(wire.decodeFromString<News>(line)).getOrThrow()
                    }
                }
                close()
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                close(e)
            }
        }
        awaitClose { call.cancel() }
    }
}

private fun Response.checked(): Response = when (code) {
    200 -> this
    401 -> throw Stranger()
    400 -> {
        val trouble = runCatching { wire.decodeFromString<Trouble>(body.string()).error }
        throw Refused(trouble.getOrNull()?.ifEmpty { null } ?: "Компьютер не смог это сделать")
    }
    else -> throw IOException("Непонятный ответ: $code")
}
