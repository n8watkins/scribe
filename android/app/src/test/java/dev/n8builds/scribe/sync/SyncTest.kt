package dev.n8builds.scribe.sync

import dev.n8builds.scribe.notes.Kind
import dev.n8builds.scribe.notes.NoteStore
import dev.n8builds.scribe.notes.newEntryId
import dev.n8builds.scribe.audio.WavWriter
import java.io.File
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment

/** Two phones and a hub that keeps the rules of `docs/HUB.md`, sections 3 and 4. */
@RunWith(RobolectricTestRunner::class)
class SyncTest {
    @get:Rule
    val folder = TemporaryFolder()

    private val hub = FakeHub()
    private val one = device("one")
    private val two = device("two")

    private fun device(name: String) =
        NoteStore(RuntimeEnvironment.getApplication(), File(RuntimeEnvironment.getApplication().filesDir, name), "$name.db")

    @After
    fun close() {
        one.close()
        two.close()
    }

    private fun NoteStore.sync() = runBlocking { Sync(this@sync, hub).run() }

    private fun NoteStore.note(text: String): String {
        val id = newEntryId()
        WavWriter(startRecording(id)).use { it.write(ShortArray(1600) { 500 }, 1600) }
        stopRecording(id, null)
        startWriting()
        wrote(id, text)
        return id
    }

    private fun NoteStore.texts() = list(null).map { it.preview }.toSet()

    @Test
    fun `a transcription that becomes a note is one everywhere, and can go back`() {
        val id = one.note("Hello")
        one.sync()
        two.sync()
        assertEquals(Kind.DICTATION, two.get(id)!!.kind)
        one.setKind(id, Kind.NOTE)
        one.sync()
        two.sync()
        assertEquals(Kind.NOTE, two.get(id)!!.kind)
        two.setKind(id, Kind.DICTATION)
        two.sync()
        one.sync()
        assertEquals(Kind.DICTATION, one.get(id)!!.kind)
        assertEquals("Hello", one.get(id)!!.text)
    }

    @Test
    fun `a note gets to the other device, without its sound`() {
        val id = one.note("Hello")
        one.sync()
        two.sync()
        val there = two.get(id)!!
        assertEquals("Hello", there.text)
        assertNull(there.sound)
        assertEquals(false, there.here)
        assertEquals(one.get(id)!!.made, there.made)
        // And it stays what it is on the phone it is from.
        one.sync()
        assertNotNull(one.get(id)!!.sound)
        assertTrue(one.get(id)!!.here)
    }

    @Test
    fun `nothing is sent twice, and a note without its text not at all`() {
        one.note("Hello")
        val waiting = newEntryId()
        WavWriter(one.startRecording(waiting)).use { it.write(ShortArray(1600) { 500 }, 1600) }
        one.stopRecording(waiting, null)
        one.sync()
        one.sync()
        assertEquals(1, hub.received)
    }

    @Test
    fun `an edit goes round`() {
        val id = one.note("Hello")
        one.sync()
        two.sync()
        two.edit(id, "Hello again")
        two.sync()
        one.sync()
        assertEquals("Hello again", one.get(id)!!.text)
        assertNotNull(one.get(id)!!.sound)
    }

    @Test
    fun `two edits at once lose no words`() {
        val id = one.note("Hello")
        one.sync()
        two.sync()
        one.edit(id, "From one")
        two.edit(id, "From two")
        one.sync()
        two.sync()
        one.sync()
        assertEquals(setOf("From one", "From two"), one.texts())
        assertEquals(setOf("From one", "From two"), two.texts())
        assertEquals("From one", two.get(id)!!.text)
    }

    @Test
    fun `an edit made while the request runs is sent the next time`() {
        val id = one.note("Hello")
        hub.meanwhile = { one.edit(id, "Hello, changed") }
        one.sync()
        two.sync()
        assertEquals("Hello, changed", two.get(id)!!.text)
    }

    @Test
    fun `an edit made while another device's words arrive keeps both`() {
        val id = one.note("Hello")
        one.sync()
        two.sync()
        two.edit(id, "From two")
        two.sync()
        one.edit(id, "From one")
        hub.meanwhile = { one.edit(id, "From one, later") }
        one.sync()
        assertTrue(one.texts().containsAll(setOf("From two", "From one, later")))
    }

    @Test
    fun `a deletion is one everywhere and wins over an edit`() {
        val id = one.note("Hello")
        one.sync()
        two.sync()
        one.delete(id)
        one.sync()
        assertNotNull("not before it is final", hub.entries[id])
        one.eraseDeleted()
        one.sync()
        two.edit(id, "Too late")
        two.sync()
        assertNull(two.get(id))
        assertEquals(emptyList<Outgoing>(), one.toSend(50).entries)
    }

    @Test
    fun `an answer that got lost makes no second copy`() {
        val id = one.note("Hello")
        hub.loseAnswer = true
        assertThrows(HubFailure.NoConnection::class.java) { one.sync() }
        one.sync()
        two.sync()
        assertEquals(setOf("Hello"), two.texts())
        assertEquals(1, one.get(id)!!.let { hub.entries.size })
    }

    @Test
    fun `a hub that lost its data gets everything again`() {
        one.note("First")
        one.sync()
        two.sync()
        hub.forget()
        one.note("Second")
        one.sync()
        assertEquals(setOf("First", "Second"), hub.entries.values.map { it.text }.toSet())
        two.sync()
        assertEquals(setOf("First", "Second"), two.texts())
    }

    @Test
    fun `what the hub refuses stays here and is not sent again until it changes`() {
        val id = one.note("Too long")
        hub.refuse = { if (it.text == "Too long") "too_long" else null }
        one.sync()
        one.sync()
        assertEquals(1, hub.received)
        assertEquals("too_long", one.get(id)!!.refused)
        one.edit(id, "Shorter")
        one.sync()
        assertNull(one.get(id)!!.refused)
        assertEquals("Shorter", hub.entries[id]!!.text)
    }

    @Test
    fun `many notes go in batches of what the hub takes`() {
        repeat(120) { one.note("Note $it") }
        one.sync()
        two.sync()
        assertEquals(120, two.texts().size)
        assertEquals(50, hub.largest)
    }

    @Test
    fun `a transcription from the PC is kept apart from the notes`() {
        hub.add("tx_pc", Kind.DICTATION, "Dictated at the desk")
        one.sync()
        assertEquals(0, one.list(Kind.NOTE).size)
        assertEquals("Dictated at the desk", one.list(Kind.DICTATION).single().preview)
    }

    @Test
    fun `a batch that is too much is halved the next time`() {
        repeat(30) { one.note("Note $it") }
        val sync = Sync(one, hub)
        hub.most = 10
        repeat(2) { assertThrows(HubFailure.TooMuch::class.java) { runBlocking { sync.run() } } }
        assertThrows(HubFailure.TooMuch::class.java) { runBlocking { sync.run() } }
        runBlocking { sync.run() }
        assertEquals(30, hub.entries.size)
    }
}

/** The hub's rules without its network and database. */
private class FakeHub : Hub {
    val entries = LinkedHashMap<String, Incoming.Version>()
    private val removed = mutableSetOf<String>()

    /** Every change in order; a cursor is `<which database>:<how many were seen>`. */
    private val log = mutableListOf<String>()
    private var database = 1

    var received = 0
    var largest = 0
    var most = 50
    var loseAnswer = false
    var refuse: (Outgoing.Version) -> String? = { null }

    /** Runs once, after the hub has decided and before the device hears of it. */
    var meanwhile: (() -> Unit)? = null

    fun add(id: String, kind: Kind, text: String) {
        store(Incoming.Version(id, 0, kind, text, "", 1_800_000_000_000, null, null, null, "spoken", null, null))
    }

    fun forget() {
        entries.clear()
        removed.clear()
        log.clear()
        database++
    }

    private fun store(entry: Incoming.Version): Incoming.Version {
        val new = entry.copy(rev = (entries[entry.id]?.rev ?: 0) + 1)
        entries[entry.id] = new
        log += entry.id
        return new
    }

    override suspend fun sync(request: SyncRequest): SyncAnswer {
        val send = request.send
        if (send.size > most) throw HubFailure.TooMuch()
        check(send.map(Outgoing::id).toSet().size == send.size) { "The same id twice" }
        largest = maxOf(largest, send.size)
        received += send.size
        val results = send.map(::take)
        val (from, seen) = request.after?.split(":")?.map(String::toInt) ?: listOf(database, 0)
        val startOver = from != database
        val changed = log.drop(if (startOver) 0 else seen)
        val part = changed.take(200).distinct()
        val answer = SyncAnswer(
            results = results,
            startOver = startOver,
            changes = part.mapNotNull { if (it in removed) Incoming.Removal(it) else entries[it] },
            after = "$database:${log.size - (changed.size - changed.take(200).size)}",
            more = changed.size > 200,
        )
        meanwhile?.also { meanwhile = null }?.invoke()
        if (loseAnswer) {
            loseAnswer = false
            throw HubFailure.NoConnection("Lost")
        }
        return answer
    }

    private fun take(entry: Outgoing): SyncResult {
        val id = entry.id
        if (entry is Outgoing.Removal) {
            entries.remove(id)
            removed += id
            log += id
            return SyncResult.Removed(id)
        }
        entry as Outgoing.Version
        if (id in removed) return SyncResult.Removed(id)
        refuse(entry)?.let { return SyncResult.Refused(id, it) }
        val here = entries[id]
        val sent = Incoming.Version(
            id, 0, entry.kind, entry.text, entry.summary, entry.made, entry.offset, entry.started, entry.stopped,
            entry.origin, entry.savedBy, here?.copyOf,
        )
        return when {
            here == null -> SyncResult.Saved(id, store(sent).rev)
            here.text == entry.text && here.kind == entry.kind -> SyncResult.Saved(id, here.rev)
            entry.again -> SyncResult.Settled(id, here, null)
            entry.base == here.rev -> SyncResult.Saved(id, store(sent).rev)
            // One of the two says that it is a note, and that is what it stays.
            here.text == entry.text -> SyncResult.Settled(id, if (here.kind == Kind.NOTE) here else store(sent), null)
            else -> {
                val copyId = "tx_copy" + entry.text.hashCode().toUInt()
                SyncResult.Settled(id, here, entries[copyId] ?: store(sent.copy(id = copyId, copyOf = id)))
            }
        }
    }
}
