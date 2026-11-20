package com.kirk.organizer

import android.content.res.Configuration
import android.graphics.drawable.ColorDrawable
import android.os.Bundle
import android.view.View
import androidx.activity.enableEdgeToEdge
import androidx.core.content.ContextCompat
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import kotlin.math.max

class MainActivity : TauriActivity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    // targetSdk 35+ draws edge to edge; the system bars stay transparent over the window background.
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)

    // Keep the web content between the status bar and the navigation bar (and clear of a display
    // cutout), and above the keyboard while it is open, so no header or field sits under system UI.
    // The manifest's adjustResize makes Android 7 to 10 report the keyboard inset too.
    val content = findViewById<View>(android.R.id.content)
    ViewCompat.setOnApplyWindowInsetsListener(content) { view, insets ->
      val bars = insets.getInsets(
        WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout()
      )
      val keyboard = insets.getInsets(WindowInsetsCompat.Type.ime())
      view.setPadding(bars.left, bars.top, bars.right, max(bars.bottom, keyboard.bottom))
      WindowInsetsCompat.CONSUMED
    }
  }

  // The manifest handles uiMode itself (no restart, the WebView keeps its state), so a light/dark
  // switch while open must repaint the strips behind the system bars and re-pick their icon colour.
  override fun onConfigurationChanged(newConfig: Configuration) {
    super.onConfigurationChanged(newConfig)
    val night = (newConfig.uiMode and Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES
    val color = ContextCompat.getColor(this, if (night) R.color.daymark_ink else R.color.daymark_paper)
    window.setBackgroundDrawable(ColorDrawable(color))
    enableEdgeToEdge()
  }
}
