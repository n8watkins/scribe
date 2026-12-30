package dev.n8builds.scribe.widget

import android.app.Activity
import android.os.Looper
import android.os.SystemClock
import android.view.View
import android.widget.Chronometer
import android.widget.FrameLayout
import android.widget.TextView
import com.github.takahirom.roborazzi.captureRoboImage
import dev.n8builds.scribe.R
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/** The widget as a launcher draws it, at the sizes of a Galaxy S20 FE's home screen. Pictures go to app/build/screenshots. */
@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = "w411dp-h914dp-420dpi", sdk = [33])
class RecordWidgetTest {
    private fun draw(layout: Int, look: RecordWidget.Look, width: Int, height: Int, picture: String): View {
        val activity = Robolectric.buildActivity(Activity::class.java).setup().get()
        val home = FrameLayout(activity)
        activity.setContentView(home)
        // A minute and 23 seconds ago.
        val view = RecordWidget.views(activity, layout, look, SystemClock.elapsedRealtime() - 83_000).apply(activity, home)
        val density = activity.resources.displayMetrics.density
        home.addView(view, FrameLayout.LayoutParams((width * density).toInt(), (height * density).toInt()))
        shadowOf(Looper.getMainLooper()).idle()
        view.captureRoboImage("build/screenshots/widget-$picture.png")
        // Nothing may be cut off, or half of a word would be all there is to read.
        val label = view.findViewById<TextView>(R.id.widget_label)
        assertEquals("The label is cut off", 0, label.layout.getEllipsisCount(0))
        view.findViewById<TextView>(R.id.widget_hint)?.layout?.let { assertEquals("The hint needs a second line", 1, it.lineCount) }
        for (id in listOf(R.id.widget_label, R.id.widget_time)) {
            val part = view.findViewById<View>(id)
            if (part.visibility == View.VISIBLE) assertTrue("It does not fit", part.bottom <= (part.parent as View).height)
        }
        return view
    }

    private fun drawAll(theme: String) {
        val recording = draw(R.layout.widget_large, RecordWidget.Look.RECORDING, 250, 160, "recording-$theme")
        assertTrue(recording.findViewById<Chronometer>(R.id.widget_time).text.startsWith("01:2"))
        draw(R.layout.widget_large, RecordWidget.Look.READY, 250, 160, "ready-$theme")
        draw(R.layout.widget_large, RecordWidget.Look.NEEDS_PERMISSION, 250, 160, "needs-permission-$theme")
        draw(R.layout.widget_small, RecordWidget.Look.RECORDING, 130, 70, "small-recording-$theme")
        draw(R.layout.widget_small, RecordWidget.Look.READY, 130, 70, "small-ready-$theme")
        draw(R.layout.widget_small, RecordWidget.Look.NEEDS_PERMISSION, 130, 70, "small-needs-permission-$theme")
    }

    @Test
    @Config(qualifiers = "w411dp-h914dp-notnight-420dpi")
    fun `by day`() = drawAll("light")

    @Test
    @Config(qualifiers = "w411dp-h914dp-night-420dpi")
    fun `by night`() = drawAll("dark")

    @Test
    fun `with large text`() {
        RuntimeEnvironment.setFontScale(1.5f)
        drawAll("large-text")
    }
}
