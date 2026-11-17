package com.ferritenotes.notes

import android.content.Context
import android.os.Bundle
import android.print.PrintAttributes
import android.print.PrintManager
import android.view.View
import android.webkit.JavascriptInterface
import android.webkit.WebView
import androidx.activity.enableEdgeToEdge
import androidx.core.graphics.Insets
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat

class MainActivity : TauriActivity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
    keepAboveKeyboard(findViewById(android.R.id.content))
  }

  /**
   * Android's WebView ignores window.print(), so "Share as PDF" calls
   * `window.FerritePrint.print(title)` instead. The system print dialog prints
   * the page with its print styles (only the note) and offers "Save as PDF".
   */
  override fun onWebViewCreate(webView: WebView) {
    webView.addJavascriptInterface(PrintBridge(this, webView), "FerritePrint")
  }

  private class PrintBridge(private val activity: MainActivity, private val webView: WebView) {
    @JavascriptInterface
    fun print(title: String) {
      webView.post {
        val name = title.ifBlank { "Note" }
        val printManager = activity.getSystemService(Context.PRINT_SERVICE) as PrintManager
        printManager.print(name, webView.createPrintDocumentAdapter(name), PrintAttributes.Builder().build())
      }
    }
  }

  /**
   * Edge-to-edge apps aren't resized for the keyboard, so the editor would end
   * up behind it. Shrink the content by the keyboard's height instead; the web
   * page then lays out in the space that's left. While the keyboard is up, the
   * gesture bar is behind it, so the page gets no bottom inset for it.
   */
  private fun keepAboveKeyboard(content: View) {
    ViewCompat.setOnApplyWindowInsetsListener(content) { view, insets ->
      val ime = insets.getInsets(WindowInsetsCompat.Type.ime()).bottom
      view.setPadding(0, 0, 0, ime)
      if (ime == 0) {
        insets
      } else {
        val bars = insets.getInsets(WindowInsetsCompat.Type.systemBars())
        WindowInsetsCompat.Builder(insets)
          .setInsets(WindowInsetsCompat.Type.systemBars(), Insets.of(bars.left, bars.top, bars.right, 0))
          .build()
      }
    }
  }
}
