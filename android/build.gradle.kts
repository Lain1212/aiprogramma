buildscript {
    dependencies {
        // Kotlin встроен в плагин Android, но нужен той же версии, что и компилятор Compose.
        classpath("org.jetbrains.kotlin:kotlin-gradle-plugin:${libs.versions.kotlin.get()}")
    }
}

plugins {
    alias(libs.plugins.android) apply false
    alias(libs.plugins.compose) apply false
    alias(libs.plugins.serialization) apply false
    alias(libs.plugins.roborazzi) apply false
}
