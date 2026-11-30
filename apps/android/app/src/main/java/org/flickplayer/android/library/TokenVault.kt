package org.flickplayer.android.library

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import androidx.core.content.edit
import java.security.GeneralSecurityException
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/** Where pairing tokens live, by server id. */
interface TokenVault {
    /** The token, or null when there is none or it can no longer be read. */
    fun read(id: String): String?
    fun save(id: String, token: String)
    fun remove(id: String)
}

/**
 * Encrypts each token with an AES-GCM key that never leaves Android Keystore,
 * bound to its server id. The ciphertext sits in app-private preferences that
 * are left out of backups, since the key does not travel with them.
 */
class KeystoreTokenVault(context: Context) : TokenVault {
    private val preferences = context.getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE)

    override fun read(id: String): String? {
        val stored = preferences.getString(id, null) ?: return null
        return try {
            val sealed = Base64.decode(stored, Base64.NO_WRAP)
            if (sealed.size <= IV_BYTES) return null
            val cipher = Cipher.getInstance(TRANSFORMATION)
            cipher.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(TAG_BITS, sealed, 0, IV_BYTES))
            cipher.updateAAD(id.toByteArray())
            String(cipher.doFinal(sealed, IV_BYTES, sealed.size - IV_BYTES), Charsets.UTF_8)
        } catch (_: GeneralSecurityException) {
            // A restored or reset device has a different key: pair again.
            null
        } catch (_: IllegalArgumentException) {
            null
        }
    }

    override fun save(id: String, token: String) {
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.ENCRYPT_MODE, key())
        cipher.updateAAD(id.toByteArray())
        val sealed = cipher.iv + cipher.doFinal(token.toByteArray(Charsets.UTF_8))
        check(cipher.iv.size == IV_BYTES)
        preferences.edit(commit = true) { putString(id, Base64.encodeToString(sealed, Base64.NO_WRAP)) }
    }

    override fun remove(id: String) {
        preferences.edit(commit = true) { remove(id) }
    }

    private fun key(): SecretKey {
        val store = KeyStore.getInstance(KEYSTORE).apply { load(null) }
        (store.getKey(ALIAS, null) as? SecretKey)?.let { return it }
        val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, KEYSTORE)
        generator.init(
            KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build(),
        )
        return generator.generateKey()
    }

    private companion object {
        const val PREFERENCES = "pairings"
        const val KEYSTORE = "AndroidKeyStore"
        const val ALIAS = "flick-remote-tokens"
        const val TRANSFORMATION = "AES/GCM/NoPadding"
        const val IV_BYTES = 12
        const val TAG_BITS = 128
    }
}
