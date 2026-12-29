package dev.n8builds.scribe

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.drawable.AdaptiveIconDrawable
import androidx.core.graphics.createBitmap
import androidx.core.graphics.get
import androidx.test.core.app.ApplicationProvider
import java.io.File
import kotlin.math.hypot
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

@RunWith(RobolectricTestRunner::class)
class IconTest {
    /** Phones cut an icon to shapes of their own, but never inside the middle circle, 66 of its 108 wide. */
    @Test
    fun `no phone cuts anything off the logo`() {
        val icon = ApplicationProvider.getApplicationContext<Context>().getDrawable(R.mipmap.ic_launcher) as AdaptiveIconDrawable
        val size = 432
        val logo = createBitmap(size, size)
        icon.foreground.apply { setBounds(0, 0, size, size) }.draw(Canvas(logo))
        val far = (0 until size).maxOf { y ->
            (0 until size).maxOf { x -> if (Color.alpha(logo[x, y]) > 20) hypot(x - size / 2.0, y - size / 2.0) else 0.0 }
        }
        assertEquals("the logo reaches $far", true, far > 0 && far <= size * 33 / 108.0)

        val whole = createBitmap(size, size)
        icon.apply { setBounds(0, 0, size, size) }.draw(Canvas(whole))
        val picture = File("build/screenshots/icon.png").apply { parentFile?.mkdirs() }
        picture.outputStream().use { whole.compress(Bitmap.CompressFormat.PNG, 100, it) }
    }
}
