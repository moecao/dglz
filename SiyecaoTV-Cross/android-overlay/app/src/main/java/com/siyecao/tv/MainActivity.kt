package com.siyecao.tv

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import android.view.WindowManager
import android.webkit.JavascriptInterface
import android.webkit.WebView
import androidx.activity.OnBackPressedCallback
import androidx.core.content.FileProvider
import java.io.File
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

class MainActivity : TauriActivity() {
  private var wv: WebView? = null
  private var lastBackAt: Long = 0L

  override fun onWebViewCreate(webView: WebView) {
    super.onWebViewCreate(webView)
    wv = webView
    webView.addJavascriptInterface(AndroidBridge(), "SiyecaoAndroid")
  }

  private inner class AndroidBridge {
    @JavascriptInterface
    fun setKeepScreenOn(on: Boolean) {
      runOnUiThread {
        if (on) {
          window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        } else {
          window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        }
      }
    }

    @JavascriptInterface
    fun installApk(apkPath: String): Boolean {
      return try {
        val file = File(apkPath).canonicalFile
        val filesRoot = filesDir.canonicalFile
        val cacheRoot = cacheDir.canonicalFile
        val inAllowed = file.path.startsWith(filesRoot.path + File.separator) ||
          file.path.startsWith(cacheRoot.path + File.separator)
        if (!inAllowed || !file.isFile || !file.name.lowercase().endsWith(".apk")) {
          return false
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && !packageManager.canRequestPackageInstalls()) {
          val permIntent = Intent(
            Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
            Uri.parse("package:$packageName")
          ).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
          startActivity(permIntent)
          return false
        }
        val uri = FileProvider.getUriForFile(this@MainActivity, "$packageName.fileprovider", file)
        val intent = Intent(Intent.ACTION_VIEW).apply {
          setDataAndType(uri, "application/vnd.android.package-archive")
          addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
          addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        startActivity(intent)
        true
      } catch (_: Exception) {
        false
      }
    }

    @JavascriptInterface
    fun credSet(key: String, value: String): Boolean {
      if (key.isBlank() || key.length > 128) return false
      return try {
        val prefs = getSharedPreferences("siyecao_secure_creds", Context.MODE_PRIVATE)
        if (value.isEmpty()) {
          prefs.edit().remove(key).apply()
          return true
        }
        val secretKey = getOrCreateKeystoreKey()
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, secretKey)
        val iv = cipher.iv
        val ct = cipher.doFinal(value.toByteArray(Charsets.UTF_8))
        val packed = Base64.encodeToString(iv + ct, Base64.NO_WRAP)
        prefs.edit().putString(key, packed).apply()
        true
      } catch (_: Exception) {
        false
      }
    }

    @JavascriptInterface
    fun credGet(key: String): String {
      if (key.isBlank() || key.length > 128) return ""
      return try {
        val prefs = getSharedPreferences("siyecao_secure_creds", Context.MODE_PRIVATE)
        val packed = prefs.getString(key, null) ?: return ""
        val raw = Base64.decode(packed, Base64.NO_WRAP)
        if (raw.size <= 12) return ""
        val iv = raw.copyOfRange(0, 12)
        val ct = raw.copyOfRange(12, raw.size)
        val secretKey = getOrCreateKeystoreKey()
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.DECRYPT_MODE, secretKey, GCMParameterSpec(128, iv))
        String(cipher.doFinal(ct), Charsets.UTF_8)
      } catch (_: Exception) {
        ""
      }
    }
  }

  private fun getOrCreateKeystoreKey(): SecretKey {
    val alias = "siyecao_cred_aes_key"
    val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
    val existing = ks.getEntry(alias, null) as? KeyStore.SecretKeyEntry
    if (existing != null) return existing.secretKey
    val keyGen = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
    val spec = KeyGenParameterSpec.Builder(
      alias,
      KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT
    )
      .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
      .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
      .setKeySize(256)
      .build()
    keyGen.init(spec)
    return keyGen.generateKey()
  }

  override fun onCreate(savedInstanceState: Bundle?) {
    super.onCreate(savedInstanceState)
    onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
      override fun handleOnBackPressed() {
        val view = wv
        if (view == null) {
          isEnabled = false
          onBackPressedDispatcher.onBackPressed()
          return
        }
        view.evaluateJavascript(
          "(function(){try{return window.__sycAndroidBack?!!window.__sycAndroidBack():false}catch(e){return false}})()"
        ) { res ->
          if (res == "true") {
            return@evaluateJavascript
          }
          val now = System.currentTimeMillis()
          if (now - lastBackAt < 2000L) {
            isEnabled = false
            onBackPressedDispatcher.onBackPressed()
            isEnabled = true
          } else {
            lastBackAt = now
            view.evaluateJavascript(
              "try{if(window.toast)window.toast('再按一次退出四叶草TV')}catch(e){}",
              null
            )
          }
        }
      }
    })
  }
}
