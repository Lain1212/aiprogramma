package app.localpc

import android.net.Uri
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import app.localpc.data.Home
import app.localpc.data.Parcel
import app.localpc.data.Shelf
import app.localpc.data.tidy
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.isActive

/** Файл с компьютера, который разрешили сохранить. */
@Stable
class Delivery(val parcel: Parcel) {
    val name = tidy(parcel.name)
    var trip by mutableStateOf<Trip>(Trip.Going(0f))

    /** Где он теперь лежит. */
    var uri by mutableStateOf<Uri?>(null)
}

/** Файлы, которые предлагает компьютер. Пока человек не нажал «Сохранить», ничего не скачивается. */
class Parcels(private val session: Session, private val shelf: Shelf, private val carrier: Carrier) {
    val taken = mutableStateListOf<Delivery>()
    private val settled = mutableStateListOf<String>()

    fun offered(home: Home?): List<Parcel> =
        home?.parcels.orEmpty().filter { parcel -> parcel.id !in settled && taken.none { it.parcel.id == parcel.id } }

    /** [place] нужен на Android 9: там «Загрузки» открыты не всем, и место выбирает человек. */
    fun save(parcel: Parcel, place: Uri? = null) {
        val delivery = taken.find { it.parcel.id == parcel.id } ?: Delivery(parcel).also(taken::add)
        delivery.trip = Trip.Going(0f)
        carrier.start(delivery, { delivery.trip = Trip.Waiting }) {
            val job = currentCoroutineContext()
            try {
                shelf.fits(parcel.bytes)
                delivery.uri = carrier.steady { line ->
                    line.fetch(parcel.id) { body, size ->
                        shelf.keep(delivery.name, place, size, { if (job.isActive) delivery.trip = Trip.Going(it) }, body)
                    }
                }
                delivery.trip = Trip.There()
                settle(parcel)
            } catch (e: Exception) {
                place?.let(shelf::erase)
                if (e is CancellationException) throw e
                delivery.trip = Trip.Failed(session.words(e))
            }
        }
    }

    fun refuse(parcel: Parcel) = settle(parcel)

    private fun settle(parcel: Parcel) {
        settled += parcel.id
        session.settle(parcel.id)
    }

    /** Убирает карточку. Недокачанный файл компьютер предложит снова. */
    fun close(delivery: Delivery) {
        carrier.cancel(delivery)
        taken.remove(delivery)
    }

    fun clear() {
        taken.toList().forEach(::close)
        settled.clear()
    }
}
