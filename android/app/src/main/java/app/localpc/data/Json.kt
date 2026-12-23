package app.localpc.data

import kotlinx.serialization.json.Json
import kotlinx.serialization.modules.SerializersModule

val wire = Json {
    ignoreUnknownKeys = true
    coerceInputValues = true
    explicitNulls = false
    encodeDefaults = true
    serializersModule = SerializersModule {
        polymorphicDefaultDeserializer(Item::class) { Item.Unknown.serializer() }
    }
}

val Ask.words get() = if (detail.startsWith(title)) "" else title
