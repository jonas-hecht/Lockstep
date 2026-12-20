package de.hecht.lockstep.data

import android.content.Context
import android.os.Build
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/** Server URL, device name and the device token (encrypted with an Android Keystore key). */
class Settings(context: Context) {
    private val prefs = context.getSharedPreferences("settings", Context.MODE_PRIVATE)

    val serverUrl: String get() = prefs.getString("serverUrl", "") ?: ""
    val deviceName: String get() = prefs.getString("deviceName", null) ?: defaultDeviceName()
    val isConfigured: Boolean get() = serverUrl.isNotEmpty() && token != null

    val token: String?
        get() {
            val enc = prefs.getString("token", null) ?: return null
            return runCatching {
                val bytes = Base64.decode(enc, Base64.NO_WRAP)
                val cipher = Cipher.getInstance("AES/GCM/NoPadding")
                cipher.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, bytes, 0, 12))
                String(cipher.doFinal(bytes, 12, bytes.size - 12), Charsets.UTF_8)
            }.getOrNull()
        }

    fun save(serverUrl: String, deviceName: String, token: String) {
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, key())
        val enc = cipher.iv + cipher.doFinal(token.toByteArray(Charsets.UTF_8))
        prefs.edit()
            .putString("serverUrl", serverUrl)
            .putString("deviceName", deviceName)
            .putString("token", Base64.encodeToString(enc, Base64.NO_WRAP))
            .commit()
    }

    fun clearToken() {
        prefs.edit().remove("token").commit()
    }

    private fun key(): SecretKey {
        val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (ks.getKey(KEY_ALIAS, null) as? SecretKey)?.let { return it }
        val gen = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
        gen.init(
            KeyGenParameterSpec.Builder(KEY_ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .build(),
        )
        return gen.generateKey()
    }

    companion object {
        private const val KEY_ALIAS = "lockstep-token"
        fun defaultDeviceName(): String = Build.MODEL.ifBlank { "android" }
    }
}
