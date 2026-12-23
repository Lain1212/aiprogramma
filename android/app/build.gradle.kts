import org.gradle.api.tasks.testing.logging.TestExceptionFormat
import org.jetbrains.kotlin.gradle.dsl.JvmTarget

plugins {
    alias(libs.plugins.android)
    alias(libs.plugins.compose)
    alias(libs.plugins.serialization)
    alias(libs.plugins.roborazzi)
}

// Версия одна на оба приложения: её задаёт Cargo.toml.
val (major, minor, patch) = Regex("(?m)^version = \"(\\d+)\\.(\\d+)\\.(\\d+)\"")
    .find(providers.fileContents(rootProject.layout.projectDirectory.file("../Cargo.toml")).asText.get())!!
    .destructured

android {
    namespace = "app.localpc"
    compileSdk {
        version = release(37) { minorApiLevel = 2 }
    }

    defaultConfig {
        applicationId = "app.localpc"
        minSdk = 28
        // С 37 Android спрашивает отдельное разрешение на домашнюю сеть.
        targetSdk = 36
        versionCode = major.toInt() * 10_000 + minor.toInt() * 100 + patch.toInt()
        versionName = "$major.$minor.$patch"
        // Телефоны и эмулятор для проверок.
        ndk.abiFilters += setOf("arm64-v8a", "armeabi-v7a", "x86_64")
    }

    val key = providers.environmentVariable("ANDROID_KEY_FILE").orNull
    val secret = providers.environmentVariable("ANDROID_KEY_PASSWORD").orNull
    if (key != null) {
        signingConfigs.create("release") {
            storeFile = file(key)
            storePassword = secret
            keyAlias = "localpc"
            keyPassword = secret
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            signingConfig = signingConfigs.findByName("release") ?: signingConfigs.getByName("debug")
        }
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    testOptions.unitTests {
        isIncludeAndroidResources = true
        all {
            it.maxHeapSize = "3g"
            it.testLogging.exceptionFormat = TestExceptionFormat.FULL
        }
    }

    packaging {
        // Вместе с iroh приезжают его сборки для компьютеров.
        resources.excludes += setOf("/META-INF/{AL2.0,LGPL2.1,LICENSE*,NOTICE*}", "/win32-*/**", "/linux-*/**", "/darwin-*/**")
        // APK скачивают с сайта, поэтому пусть он будет меньше.
        jniLibs.useLegacyPackaging = true
    }
}

kotlin.compilerOptions {
    jvmTarget = JvmTarget.JVM_17
    allWarningsAsErrors = true
}

dependencies {
    implementation(platform(libs.compose.bom))
    implementation(libs.compose.ui)
    implementation(libs.compose.foundation)
    implementation(libs.compose.material3)
    implementation(libs.activity.compose)
    implementation(libs.core)
    implementation(libs.lifecycle.compose)
    implementation(libs.bundles.camera)
    implementation(libs.zxing)
    implementation(libs.okhttp)
    implementation(libs.iroh)
    implementation(libs.serialization)
    implementation(libs.coroutines)
    implementation(libs.bundles.commonmark)
    debugImplementation(libs.compose.test.manifest)
    testImplementation(platform(libs.compose.bom))
    testImplementation(libs.bundles.testing)
}
