package app.localpc

import android.app.Activity
import android.app.KeyguardManager
import android.content.Context
import android.content.Intent
import android.hardware.biometrics.BiometricManager.Authenticators
import android.hardware.biometrics.BiometricPrompt
import android.os.Build
import android.os.CancellationSignal
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyPermanentlyInvalidatedException
import android.security.keystore.KeyProperties
import androidx.activity.ComponentActivity
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.contract.ActivityResultContracts.StartActivityForResult
import androidx.annotation.RequiresApi
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import java.security.KeyStore
import java.util.Base64
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import kotlin.coroutines.resume

/** Запертое больше не открыть: блокировку экрана убирали или ключ пропал. */
class Lost : Exception()

/** Замок телефона. Подтверждает владельца и запирает секрет ключом, который без владельца не работает. */
object Lock {
    private const val STORE = "AndroidKeyStore"
    private const val NAME = "away"
    private const val CIPHER = "AES/GCM/NoPadding"
    private const val START = 12

    /** Сколько секунд после отпечатка секрет можно открыть. */
    private const val FRESH = 30

    fun exists(context: Context): Boolean =
        context.getSystemService(KeyguardManager::class.java).isDeviceSecure

    /** Отпечаток, лицо или ПИН. `false`, если владелец передумал. */
    suspend fun confirm(screen: ComponentActivity, title: String, about: String): Boolean =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) prompt(screen, title, about) else unlock(screen, title, about)

    @RequiresApi(Build.VERSION_CODES.R)
    private suspend fun prompt(screen: Activity, title: String, about: String): Boolean =
        suspendCancellableCoroutine { waiting ->
            val stop = CancellationSignal()
            waiting.invokeOnCancellation { stop.cancel() }
            fun answer(yes: Boolean) {
                if (waiting.isActive) waiting.resume(yes)
            }
            BiometricPrompt.Builder(screen)
                .setTitle(title)
                .setDescription(about)
                .setAllowedAuthenticators(Authenticators.BIOMETRIC_STRONG or Authenticators.DEVICE_CREDENTIAL)
                .build()
                .authenticate(
                    stop,
                    screen.mainExecutor,
                    object : BiometricPrompt.AuthenticationCallback() {
                        override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult?) = answer(true)

                        override fun onAuthenticationError(code: Int, message: CharSequence?) = answer(false)
                    },
                )
        }

    @Suppress("DEPRECATION")
    private suspend fun unlock(screen: ComponentActivity, title: String, about: String): Boolean {
        val ask = screen.getSystemService(KeyguardManager::class.java).createConfirmDeviceCredentialIntent(title, about)
            ?: return false
        return suspendCancellableCoroutine { waiting ->
            var window: ActivityResultLauncher<Intent>? = null
            window = screen.activityResultRegistry.register(NAME, StartActivityForResult()) { result ->
                window?.unregister()
                if (waiting.isActive) waiting.resume(result.resultCode == Activity.RESULT_OK)
            }
            window.launch(ask)
        }
    }

    /** Запирает секрет. Сразу после [confirm], иначе ключ не послушается. */
    suspend fun seal(secret: ByteArray): String = withContext(Dispatchers.Default) {
        val cipher = Cipher.getInstance(CIPHER)
        cipher.init(Cipher.ENCRYPT_MODE, key())
        Base64.getEncoder().encodeToString(cipher.iv + cipher.doFinal(secret))
    }

    suspend fun open(sealed: String): ByteArray = withContext(Dispatchers.Default) {
        val key = KeyStore.getInstance(STORE).apply { load(null) }.getKey(NAME, null) ?: throw Lost()
        val bytes = Base64.getDecoder().decode(sealed)
        val cipher = Cipher.getInstance(CIPHER)
        try {
            cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, bytes, 0, START))
        } catch (_: KeyPermanentlyInvalidatedException) {
            throw Lost()
        }
        cipher.doFinal(bytes, START, bytes.size - START)
    }

    fun forget() {
        KeyStore.getInstance(STORE).apply { load(null) }.deleteEntry(NAME)
    }

    @Suppress("DEPRECATION")
    private fun key(): SecretKey {
        val use = KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT
        val rules = KeyGenParameterSpec.Builder(NAME, use)
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .setUserAuthenticationRequired(true)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            rules.setUserAuthenticationParameters(FRESH, KeyProperties.AUTH_BIOMETRIC_STRONG or KeyProperties.AUTH_DEVICE_CREDENTIAL)
        } else {
            rules.setUserAuthenticationValidityDurationSeconds(FRESH)
        }
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, STORE).run {
            init(rules.build())
            generateKey()
        }
    }
}
