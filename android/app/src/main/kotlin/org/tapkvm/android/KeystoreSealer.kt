package org.tapkvm.android

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Log
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * Seals device tokens with AES-GCM and a key that never leaves the Android
 * Keystore. The layout (12-byte IV, then ciphertext and tag) and the key alias
 * are the ones the 1.1.0 app used, so its saved tokens still open.
 */
object KeystoreSealer : Sealer {
    private const val ALIAS = "tapkvm-device-tokens"

    private fun key(): SecretKey {
        val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        if (!ks.containsAlias(ALIAS)) {
            KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore").apply {
                init(
                    KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                        .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                        .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                        .setKeySize(256)
                        .build(),
                )
                generateKey()
            }
        }
        return ks.getKey(ALIAS, null) as SecretKey
    }

    override fun seal(plain: ByteArray): ByteArray? = try {
        val c = Cipher.getInstance("AES/GCM/NoPadding")
        c.init(Cipher.ENCRYPT_MODE, key())
        c.iv + c.doFinal(plain)
    } catch (e: Exception) {
        Log.w("TapKVM", "sealing a token: ${e.javaClass.simpleName}")
        null
    }

    override fun unseal(sealed: ByteArray): ByteArray? {
        if (sealed.size < 13) return null
        return try {
            val c = Cipher.getInstance("AES/GCM/NoPadding")
            c.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, sealed, 0, 12))
            c.doFinal(sealed, 12, sealed.size - 12)
        } catch (e: Exception) {
            Log.w("TapKVM", "opening a token: ${e.javaClass.simpleName}")
            null
        }
    }
}
