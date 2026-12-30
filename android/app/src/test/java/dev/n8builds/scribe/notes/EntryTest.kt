package dev.n8builds.scribe.notes

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class EntryTest {
    @Test
    fun `an id is one the hub takes`() {
        assertTrue(Regex("^tx_[A-Za-z0-9_-]{1,125}$").matches(newEntryId()))
        assertNotEquals(newEntryId(), newEntryId())
    }

    @Test
    fun `text is tidied as the hub does it`() {
        assertEquals("a\nb\nc", tidy("  a\r\nb\rc \n"))
        assertEquals("a\tb", tidy("a\tb\u0000\u0007"))
        assertEquals("\uFFFDx \uD83D\uDE00", tidy("\uD83Dx \uD83D\uDE00"))
        assertEquals("", tidy("\uFEFF \n\t"))
    }

    @Test
    fun `a preview is one short line`() {
        assertEquals("one two", preview("one\n\ntwo"))
        assertEquals(PREVIEW_LENGTH, preview("x".repeat(1000)).length)
        assertEquals("", preview(""))
    }
}
