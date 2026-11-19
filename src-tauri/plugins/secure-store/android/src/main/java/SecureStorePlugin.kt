package com.kirk.securestore

import android.app.Activity
import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

@InvokeArg
class NameArgs {
  lateinit var name: String
}

@InvokeArg
class EntryArgs {
  lateinit var name: String
  /** Base64 (standard, no line breaks). */
  lateinit var value: String
}

/**
 * get/set/delete of small secrets by name. Values cross the bridge as
 * Base64; see [Vault] for how they are stored. Any failure rejects the call
 * with its message: the Rust side never falls back to plaintext.
 */
@TauriPlugin
class SecureStorePlugin(private val activity: Activity) : Plugin(activity) {
  private val vault by lazy { Vault(activity.applicationContext) }

  @Command
  fun get(invoke: Invoke) = guarded(invoke) {
    val args = invoke.parseArgs(NameArgs::class.java)
    val result = JSObject()
    vault.get(args.name)?.let { plain ->
      result.put("value", Base64.encodeToString(plain, Base64.NO_WRAP))
      plain.fill(0)
    }
    invoke.resolve(result)
  }

  @Command
  fun set(invoke: Invoke) = guarded(invoke) {
    val args = invoke.parseArgs(EntryArgs::class.java)
    val plain = Base64.decode(args.value, Base64.NO_WRAP)
    try {
      vault.set(args.name, plain)
    } finally {
      plain.fill(0)
    }
    invoke.resolve()
  }

  @Command
  fun delete(invoke: Invoke) = guarded(invoke) {
    val args = invoke.parseArgs(NameArgs::class.java)
    vault.delete(args.name)
    invoke.resolve()
  }

  private inline fun guarded(invoke: Invoke, block: () -> Unit) {
    try {
      block()
    } catch (e: Exception) {
      invoke.reject("${e.javaClass.simpleName}: ${e.message ?: "no details"}")
    }
  }
}

/**
 * Ciphertexts in app-private SharedPreferences, sealed with one AES-256-GCM
 * key generated inside the Android Keystore (non-exportable; hardware-backed
 * where the device supports it). The entry name is bound as additional
 * authenticated data, so a ciphertext copied to another name fails to open.
 *
 * Stored format (Base64): version (1 byte) | IV length (1 byte) | IV | ciphertext+tag.
 */
internal class Vault(context: Context) {
  private val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

  fun get(name: String): ByteArray? {
    val stored = prefs.getString(name, null) ?: return null
    val blob = Base64.decode(stored, Base64.NO_WRAP)
    check(blob.size > 2 && blob[0] == VERSION) { "unknown format for '$name'" }
    val ivLength = blob[1].toInt()
    check(ivLength in 12..16 && blob.size > 2 + ivLength) { "truncated value for '$name'" }
    val key = key(create = false)
      ?: throw IllegalStateException("the Keystore key is missing; '$name' cannot be decrypted")
    val cipher = Cipher.getInstance(TRANSFORMATION)
    cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(TAG_BITS, blob, 2, ivLength))
    cipher.updateAAD(name.toByteArray(Charsets.UTF_8))
    return cipher.doFinal(blob, 2 + ivLength, blob.size - 2 - ivLength)
  }

  fun set(name: String, value: ByteArray) {
    val cipher = Cipher.getInstance(TRANSFORMATION)
    // The Keystore picks a random IV (randomized encryption is required).
    cipher.init(Cipher.ENCRYPT_MODE, key(create = true))
    cipher.updateAAD(name.toByteArray(Charsets.UTF_8))
    val sealed = cipher.doFinal(value)
    val iv = cipher.iv
    val blob = ByteArray(2 + iv.size + sealed.size)
    blob[0] = VERSION
    blob[1] = iv.size.toByte()
    iv.copyInto(blob, 2)
    sealed.copyInto(blob, 2 + iv.size)
    val written = prefs.edit().putString(name, Base64.encodeToString(blob, Base64.NO_WRAP)).commit()
    check(written) { "could not write '$name'" }
  }

  fun delete(name: String) {
    check(prefs.edit().remove(name).commit()) { "could not delete '$name'" }
  }

  private fun key(create: Boolean): SecretKey? {
    val keyStore = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
    (keyStore.getKey(KEY_ALIAS, null) as SecretKey?)?.let { return it }
    if (!create) return null
    val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, ANDROID_KEYSTORE)
    generator.init(
      KeyGenParameterSpec.Builder(
        KEY_ALIAS,
        KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT
      )
        .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
        .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
        .setKeySize(256)
        .setRandomizedEncryptionRequired(true)
        .build()
    )
    return generator.generateKey()
  }

  private companion object {
    const val ANDROID_KEYSTORE = "AndroidKeyStore"
    const val KEY_ALIAS = "com.kirk.organizer.secure-store.v1"
    const val PREFS = "com.kirk.organizer.secure-store"
    const val TRANSFORMATION = "AES/GCM/NoPadding"
    const val TAG_BITS = 128
    const val VERSION: Byte = 1
  }
}
