package app.localpc.data

import kotlinx.serialization.json.Json
import kotlinx.serialization.modules.SerializersModule

val wire = Json {
    ignoreUnknownKeys = true
    coerceInputValues = true
    explicitNulls = false
    // Старому компьютеру нужны все поля, даже пустые.
    encodeDefaults = true
    // Компьютер новее телефона может прислать то, чего здесь ещё не знают.
    serializersModule = SerializersModule {
        polymorphicDefaultDeserializer(Item::class) { Item.Unknown.serializer() }
    }
}

/** Что произойдёт, словами. Пусто, если это та же команда, что и в подробностях. */
val Ask.words get() = if (detail.startsWith(title)) "" else title
