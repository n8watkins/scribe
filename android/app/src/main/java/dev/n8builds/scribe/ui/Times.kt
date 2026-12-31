package dev.n8builds.scribe.ui

import android.content.Context
import android.text.format.DateFormat
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.Locale

/** Days and times in words, by the clock and the language of the phone. */
class Times(
    private val twentyFourHours: Boolean,
    private val zone: ZoneId = ZoneId.systemDefault(),
    private val locale: Locale = Locale.getDefault(),
) {
    fun day(millis: Long): LocalDate = Instant.ofEpochMilli(millis).atZone(zone).toLocalDate()

    /** "Today", "Yesterday", "Monday, December 28", and with the year when it is another one. */
    fun dayName(day: LocalDate, today: LocalDate): String = when (day) {
        today -> "Today"
        today.minusDays(1) -> "Yesterday"
        else -> format(if (day.year == today.year) "EEEEMMMMd" else "yMMMMd").format(day)
    }

    fun time(millis: Long): String =
        format(if (twentyFourHours) "Hm" else "hm").format(Instant.ofEpochMilli(millis).atZone(zone))

    /** The order and the commas are the language's own. */
    private fun format(parts: String) = DateTimeFormatter.ofPattern(DateFormat.getBestDateTimePattern(locale, parts), locale)

    companion object {
        fun of(context: Context) = Times(DateFormat.is24HourFormat(context))
    }
}

/** "0:42", "12:05", "1:02:05". */
fun clock(seconds: Int): String {
    val hours = seconds / 3600
    val minutes = seconds / 60 % 60
    return if (hours > 0) "%d:%02d:%02d".format(Locale.ROOT, hours, minutes, seconds % 60) else "%d:%02d".format(Locale.ROOT, minutes, seconds % 60)
}

/** The same for somebody who hears it: "1 minute 5 seconds". */
fun spokenLength(seconds: Int): String = buildList {
    fun add(count: Int, name: String) {
        if (count > 0) add("$count $name" + if (count == 1) "" else "s")
    }
    add(seconds / 3600, "hour")
    add(seconds / 60 % 60, "minute")
    add(seconds % 60, "second")
}.joinToString(" ").ifEmpty { "0 seconds" }
