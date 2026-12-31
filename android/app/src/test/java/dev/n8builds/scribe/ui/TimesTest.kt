package dev.n8builds.scribe.ui

import java.time.LocalDate
import java.time.ZoneId
import java.util.Locale
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

@RunWith(RobolectricTestRunner::class)
class TimesTest {
    private val newYork = Times(false, ZoneId.of("America/New_York"), Locale.US)

    /** December 31, 2026, 2:30 in the night, UTC. */
    private val late = 1_798_684_200_000

    @Test
    fun `the day is the phone's, not that of UTC`() {
        assertEquals(LocalDate.of(2026, 12, 30), newYork.day(late))
        assertEquals("9:30 PM", newYork.time(late).replace('\u202F', ' '))
        assertEquals("21:30", Times(true, ZoneId.of("America/New_York"), Locale.US).time(late))
    }

    @Test
    fun `days have names`() {
        val today = LocalDate.of(2027, 1, 1)
        assertEquals("Today", newYork.dayName(today, today))
        assertEquals("Yesterday", newYork.dayName(LocalDate.of(2026, 12, 31), today))
        assertEquals("December 30, 2026", newYork.dayName(LocalDate.of(2026, 12, 30), today))
        assertEquals("Monday, January 4", newYork.dayName(LocalDate.of(2027, 1, 4), LocalDate.of(2027, 2, 1)))
    }

    @Test
    fun `lengths are written and spoken`() {
        assertEquals(listOf("0:07", "12:05", "1:02:05"), listOf(7, 725, 3725).map(::clock))
        assertEquals("1 hour 2 minutes 5 seconds", spokenLength(3725))
        assertEquals("1 minute", spokenLength(60))
        assertEquals("0 seconds", spokenLength(0))
    }

    @Test
    fun `a long note is cut between sentences and loses no word`() {
        val text = "This is a sentence. ".repeat(1000).trim()
        val parts = screenfuls(text)
        assertTrue(parts.size > 3)
        assertTrue(parts.all { it.endsWith(".") })
        assertEquals(text, parts.joinToString(" "))
        val unbroken = "x".repeat(10_000)
        assertEquals(unbroken, screenfuls(unbroken).joinToString(""))
    }
}
