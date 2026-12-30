package dev.n8builds.scribe.widget

import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.util.SizeF
import android.view.View
import android.widget.RemoteViews
import dev.n8builds.scribe.MainActivity
import dev.n8builds.scribe.R
import dev.n8builds.scribe.ScribeApp
import dev.n8builds.scribe.ScribeService
import dev.n8builds.scribe.audio.Recording

/**
 * One tap records, the next one stops, and the app stays closed.
 *
 * The launcher draws the widget, from a layout and a few values this sends it. The time runs there by itself. So it
 * is sent something new only when a recording starts or ends, and when the app starts: a recording that ended with
 * the app would otherwise go on counting for good.
 */
class RecordWidget : AppWidgetProvider() {
    override fun onUpdate(context: Context, manager: AppWidgetManager, ids: IntArray) = refresh(context)

    override fun onAppWidgetOptionsChanged(context: Context, manager: AppWidgetManager, id: Int, options: Bundle) =
        refresh(context)

    /**
     * [short] is for one row of the home screen, where the whole [label] has no room, and [spoken] for a screen reader.
     * The [hint] is above the button of the large one, where the bars are while it records.
     */
    enum class Look(val label: Int, val short: Int, val spoken: Int, val hint: Int) {
        READY(R.string.widget_record, R.string.widget_record_short, R.string.widget_record, R.string.widget_hint),
        RECORDING(R.string.widget_stop, R.string.widget_stop_short, R.string.widget_stop, R.string.widget_hint),
        NEEDS_PERMISSION(R.string.widget_set_up, R.string.widget_set_up, R.string.widget_allow, R.string.widget_allow_hint),
    }

    companion object {
        fun refresh(context: Context) {
            val manager = AppWidgetManager.getInstance(context) ?: return
            val ids = manager.getAppWidgetIds(ComponentName(context, RecordWidget::class.java))
            if (ids.isEmpty()) return
            val recording = (context.applicationContext as? ScribeApp)?.recording?.value as? Recording.Running
            val look = when {
                recording != null -> Look.RECORDING
                ScribeService.mayRecord(context) -> Look.READY
                else -> Look.NEEDS_PERMISSION
            }
            for (id in ids) manager.updateAppWidget(id, views(context, manager.getAppWidgetOptions(id), look, recording?.startedAt ?: 0))
        }

        private fun views(context: Context, options: Bundle, look: Look, startedAt: Long): RemoteViews {
            val small = views(context, R.layout.widget_small, look, startedAt)
            val large = views(context, R.layout.widget_large, look, startedAt)
            // From Android 12 on the launcher picks the one that fits by itself.
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                return RemoteViews(mapOf(SizeF(40f, 40f) to small, SizeF(LARGE_WIDTH.toFloat(), LARGE_HEIGHT.toFloat()) to large))
            }
            val fits = options.getInt(AppWidgetManager.OPTION_APPWIDGET_MIN_WIDTH) >= LARGE_WIDTH &&
                options.getInt(AppWidgetManager.OPTION_APPWIDGET_MAX_HEIGHT) >= LARGE_HEIGHT
            return if (fits) large else small
        }

        /** [layout] is the small or the large one: both have the same parts. */
        internal fun views(context: Context, layout: Int, look: Look, startedAt: Long) =
            RemoteViews(context.packageName, layout).apply {
                val recording = look == Look.RECORDING
                val large = layout == R.layout.widget_large
                setTextViewText(R.id.widget_label, context.getString(if (large) look.label else look.short))
                setContentDescription(R.id.widget_button, context.getString(look.spoken))
                setImageViewResource(R.id.widget_icon, if (recording) R.drawable.ic_square else R.drawable.ic_mic)
                setViewVisibility(R.id.widget_time, if (recording) View.VISIBLE else View.GONE)
                setChronometer(R.id.widget_time, startedAt, null, recording)
                if (large) {
                    setViewVisibility(R.id.widget_bars, if (recording) View.VISIBLE else View.GONE)
                    setTextViewText(R.id.widget_hint, context.getString(look.hint))
                    setViewVisibility(R.id.widget_hint, if (recording) View.GONE else View.VISIBLE)
                    setOnClickPendingIntent(R.id.widget_head, openApp(context))
                }
                setOnClickPendingIntent(
                    R.id.widget_button,
                    when (look) {
                        Look.READY -> ScribeService.recordIntent(context)
                        Look.RECORDING -> ScribeService.stopIntent(context)
                        Look.NEEDS_PERMISSION -> openApp(context, MainActivity.ALLOW_MICROPHONE)
                    },
                )
            }

        private fun openApp(context: Context, action: String? = null): PendingIntent = PendingIntent.getActivity(
            context, 0, Intent(context, MainActivity::class.java).setAction(action), PendingIntent.FLAG_IMMUTABLE,
        )

        // In dp.
        private const val LARGE_WIDTH = 200
        private const val LARGE_HEIGHT = 130

        /** Asks the launcher to put the widget on the home screen. False when it can't be asked. */
        fun offer(context: Context): Boolean {
            val manager = AppWidgetManager.getInstance(context)
            return manager.isRequestPinAppWidgetSupported &&
                manager.requestPinAppWidget(ComponentName(context, RecordWidget::class.java), null, null)
        }
    }
}
