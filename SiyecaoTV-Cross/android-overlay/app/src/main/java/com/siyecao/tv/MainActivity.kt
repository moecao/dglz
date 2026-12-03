package com.siyecao.tv

import android.os.Bundle
import android.webkit.WebView
import androidx.activity.OnBackPressedCallback

class MainActivity : TauriActivity() {
  private var wv: WebView? = null
  private var lastBackAt: Long = 0L

  override fun onWebViewCreate(webView: WebView) {
    super.onWebViewCreate(webView)
    wv = webView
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
