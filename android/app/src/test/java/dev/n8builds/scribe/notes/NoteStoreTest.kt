package dev.n8builds.scribe.notes

import android.content.Context
import dev.n8builds.scribe.audio.SAMPLE_RATE
import dev.n8builds.scribe.audio.WavWriter
import dev.n8builds.scribe.audio.readWav
import java.io.File
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment

private const val DAY = 86_400_000L

@RunWith(RobolectricTestRunner::class)
class NoteStoreTest {
    @get:Rule
    val folder = TemporaryFolder()

    private val context: Context get() = RuntimeEnvironment.getApplication()
    private var now = 1_800_000_000_000L
    private lateinit var sounds: File
    private lateinit var store: NoteStore

    @Before
    fun open() {
        sounds = File(folder.root, "notes")
        store = start()
    }

    @After
    fun close() = store.close()

    /** As the app does when it is started, with whatever is on the disk. */
    private fun start() = NoteStore(context, sounds, "test.db") { now }

    private fun restart() {
        store.close()
        store = start()
        store.mend()
    }

    private fun WavWriter.speak(seconds: Int) =
        repeat(seconds * 10) { write(ShortArray(SAMPLE_RATE / 10) { 1000 }, SAMPLE_RATE / 10) }

    /** Recorded, and waiting for its text. */
    private fun record(id: String = newEntryId(), seconds: Int = 2): String {
        now += 60_000
        val file = store.startRecording(id)
        if (seconds > 0) WavWriter(file).use { it.speak(seconds) }
        store.stopRecording(id, null)
        return id
    }

    private fun written(text: String): String {
        val id = record()
        assertEquals(id, store.startWriting()?.id)
        store.wrote(id, text)
        return id
    }

    private fun ids(query: String = "") = store.list(null, query).map(EntryLine::id)

    @Test
    fun `a recording is a transcription until somebody says that it is a note, however long it is`() {
        val short = record(seconds = 1)
        val long = record(seconds = 60)
        assertEquals(listOf(Kind.DICTATION, Kind.DICTATION), store.list(null).map(EntryLine::kind))
        store.setKind(long, Kind.NOTE)
        assertEquals(listOf(long), store.list(Kind.NOTE).map(EntryLine::id))
        assertEquals(listOf(short), store.list(Kind.DICTATION).map(EntryLine::id))
        store.setKind(long, Kind.DICTATION)
        assertEquals(0, store.list(Kind.NOTE).size)
    }

    @Test
    fun `a note stays one when the recording is cut off`() {
        val id = newEntryId()
        WavWriter(store.startRecording(id)).speak(2)
        store.setKind(id, Kind.NOTE)
        restart()
        assertEquals(Kind.NOTE, store.get(id)!!.kind)
        assertEquals(NoteState.WAITING, store.get(id)!!.state)
    }

    @Test
    fun `text goes on where it stopped, and a long one that gets further each time is never given up`() {
        val id = record()
        repeat(10) { round ->
            assertEquals(id, store.startWriting()?.id)
            assertEquals(round * 1000, store.written(id).to)
            store.wrotePart(id, NoteStore.Written("Part $round", (round + 1) * 1000))
            restart()
            assertEquals(NoteState.WAITING, store.get(id)!!.state)
        }
        assertEquals("Part 9", store.written(id).text)
        assertEquals("Not shown before it is whole", "", store.get(id)!!.text)
        store.startWriting()
        store.notWritten(id, "The phone ran out of memory.")
        store.tryAgain(id)
        assertEquals(10_000, store.written(id).to)
        store.startWriting()
        store.wrote(id, "All of it")
        assertEquals("All of it", store.get(id)!!.text)
        assertEquals(0, store.written(id).to)
    }

    @Test
    fun `a recording becomes a waiting note with its sound`() {
        val id = record(seconds = 3)
        val note = store.get(id)!!
        assertEquals(NoteState.WAITING, note.state)
        assertEquals(3.0, note.seconds!!, 0.01)
        assertEquals(note.made + 3000, note.stopped)
        assertEquals(3 * SAMPLE_RATE, note.sound!!.inputStream().use(::readWav).size)
        assertEquals("spoken", note.origin)
        assertTrue(note.here)
        assertEquals(1, store.waiting())
    }

    @Test
    fun `it is in no list while it is recorded`() {
        val id = newEntryId()
        WavWriter(store.startRecording(id)).speak(1)
        assertEquals(emptyList<String>(), ids())
        // Another part of the app starts up meanwhile.
        store.mend()
        assertEquals(NoteState.RECORDING, store.get(id)!!.state)
    }

    @Test
    fun `a recording without any sound leaves nothing behind`() {
        record(seconds = 0)
        assertEquals(emptyList<String>(), ids())
        assertEquals(0, store.soundBytes())
    }

    @Test
    fun `a microphone that never started leaves nothing behind`() {
        store.stopRecording(newEntryId(), "The microphone could not be opened.")
        assertEquals(emptyList<String>(), ids())
    }

    @Test
    fun `a recording that was cut off is a note after the next start`() {
        val id = newEntryId()
        WavWriter(store.startRecording(id)).speak(5) // Not closed: the app or the phone ended here.
        restart()
        val note = store.get(id)!!
        assertEquals(NoteState.WAITING, note.state)
        assertEquals(5.0, note.seconds!!, 1.0)
        assertNotNull(note.remark)
        assertTrue(note.sound!!.inputStream().use(::readWav).size >= 4 * SAMPLE_RATE)
    }

    @Test
    fun `sound without a note gets one, for example when the database was lost`() {
        val id = record(seconds = 4)
        store.close()
        context.deleteDatabase("test.db")
        restart()
        val note = store.get(id)!!
        assertEquals(NoteState.WAITING, note.state)
        assertEquals(4.0, note.seconds!!, 0.01)
    }

    @Test
    fun `the newest waiting note is written first`() {
        val older = record()
        val newer = record()
        assertEquals(newer, store.startWriting()?.id)
        assertEquals(older, store.startWriting()?.id)
        assertNull(store.startWriting())
    }

    @Test
    fun `text that comes too late does not replace what the owner wrote`() {
        val id = record()
        store.startWriting()
        store.edit(id, "My own words")
        store.wrote(id, "The model's words")
        store.notWritten(id, "Too late as well")
        assertEquals("My own words", store.get(id)!!.text)
        assertEquals(NoteState.DONE, store.get(id)!!.state)
    }

    @Test
    fun `a note that fails keeps its sound and can be tried again`() {
        val id = record()
        store.startWriting()
        store.notWritten(id, "The phone ran out of memory.")
        assertEquals("The phone ran out of memory.", store.get(id)!!.failure)
        assertNull(store.startWriting())
        assertTrue(store.get(id)!!.sound!!.exists())
        store.tryAgain(id)
        assertEquals(id, store.startWriting()?.id)
    }

    @Test
    fun `a recording without words says so`() {
        val id = written("  \n ")
        assertEquals(NoteState.EMPTY, store.get(id)!!.state)
        assertNotNull(store.get(id)!!.sound)
    }

    @Test
    fun `a note that ends the app each time is left alone in the end`() {
        val id = record()
        repeat(2) {
            assertEquals(id, store.startWriting()?.id)
            restart()
            assertEquals(NoteState.WAITING, store.get(id)!!.state)
        }
        store.startWriting()
        restart()
        assertEquals(NoteState.FAILED, store.get(id)!!.state)
    }

    @Test
    fun `being stopped does not count as a try`() {
        val id = record()
        repeat(5) {
            assertEquals(id, store.startWriting()?.id)
            store.writeLater(id)
        }
        store.startWriting()
        restart()
        assertEquals(NoteState.WAITING, store.get(id)!!.state)
    }

    @Test
    fun `a search finds all words in any order, with or without accents`() {
        val cafe = written("Meet Zoë at the Café on Monday, 100% sure")
        val shop = written("Buy coffee_beans on Monday")
        assertEquals(listOf(shop, cafe), ids("monday"))
        assertEquals(listOf(cafe), ids("cafe MONDAY zoe"))
        assertEquals(listOf(cafe), ids("100%"))
        assertEquals(listOf(shop), ids("e_b"))
        assertEquals(emptyList<String>(), ids("a_e"))
        assertEquals(emptyList<String>(), ids("tuesday"))
    }

    @Test
    fun `a search shows the place it found`() {
        written("word ".repeat(200) + "treasure is buried here " + "word ".repeat(200))
        assertFalse("treasure" in store.list(null).single().preview)
        assertTrue("treasure is buried" in store.list(null, "treasure").single().preview)
    }

    @Test
    fun `an edit is searched and an empty one is refused`() {
        val id = written("One")
        assertTrue(store.edit(id, "Two\r\nlines "))
        assertEquals("Two\nlines", store.get(id)!!.text)
        assertEquals(listOf(id), ids("lines"))
        assertEquals(emptyList<String>(), ids("one"))
        assertFalse(store.edit(id, " \n"))
        assertEquals("Two\nlines", store.get(id)!!.text)
    }

    @Test
    fun `a deletion can be undone until it is done`() {
        val id = written("Keep me")
        store.delete(id)
        assertNull(store.get(id))
        assertEquals(emptyList<String>(), ids())
        store.undelete(id)
        assertEquals("Keep me", store.get(id)!!.text)
        assertNotNull(store.get(id)!!.sound)

        store.delete(id)
        store.eraseDeleted()
        store.undelete(id)
        assertNull(store.get(id))
        assertEquals(0, store.soundBytes())
    }

    @Test
    fun `a deletion is done at the next start, and its sound does not come back as a note`() {
        val id = written("Delete me")
        store.delete(id)
        restart()
        restart()
        assertEquals(emptyList<String>(), ids())
        assertEquals(0, store.soundBytes())
        assertEquals(listOf(id), store.toSend(50).entries.map { it.id })
    }

    @Test
    fun `old sound goes and the text stays, but not the sound of a note without text`() {
        val done = written("Old and written")
        val waiting = record()
        now += 31 * DAY
        val new = written("New")
            .also { store.writeLater(waiting) }
        // The newest is written first, so the old one still waits.
        assertEquals(NoteState.WAITING, store.get(waiting)!!.state)
        assertEquals(1, store.soundOlderThan(30))
        store.deleteSoundOlderThan(30)
        assertNull(store.get(done)!!.sound)
        assertEquals("Old and written", store.get(done)!!.text)
        assertNotNull(store.get(waiting)!!.sound)
        assertNotNull(store.get(new)!!.sound)
        assertEquals(0, store.soundOlderThan(30))
    }

    @Test
    fun `every change is told`() {
        val before = store.changes.value
        val id = written("One")
        val then = store.changes.value
        assertTrue(then > before)
        store.edit(id, "Two")
        assertTrue(store.changes.value > then)
    }
}
