package dev.n8builds.scribe.notes

import android.content.Context
import android.database.Cursor
import android.database.sqlite.SQLiteDatabase
import android.database.sqlite.SQLiteOpenHelper
import androidx.core.content.contentValuesOf
import androidx.core.database.getIntOrNull
import androidx.core.database.getLongOrNull
import androidx.core.database.getStringOrNull
import androidx.core.database.sqlite.transaction
import dev.n8builds.scribe.audio.mendWav
import dev.n8builds.scribe.sync.Incoming
import dev.n8builds.scribe.sync.Outgoing
import dev.n8builds.scribe.sync.SyncAnswer
import dev.n8builds.scribe.sync.SyncResult
import java.io.File
import java.util.TimeZone
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update

/**
 * Every note and transcription on this phone, and the sound of those recorded here.
 *
 * The text is in one table, with what syncing needs beside each entry (`docs/HUB.md`, section 8): the revision the
 * hub last gave, and a count of changes made here since, which is raised in the same transaction as the change
 * itself. The sound of a note is `<id>.wav` in [sounds]. All functions block; none is for the main thread.
 */
class NoteStore(
    context: Context,
    private val sounds: File,
    name: String? = "notes.db",
    private val now: () -> Long = System::currentTimeMillis,
) {
    private val helper = Helper(context, name)
    private val db: SQLiteDatabase get() = helper.writableDatabase

    private val mutableChanges = MutableStateFlow(0)

    /** Another number after each change to what a list or a note shows. */
    val changes: StateFlow<Int> = mutableChanges.asStateFlow()

    /** The note this process is recording, which [mend] must not take for one that was cut off. */
    @Volatile
    private var live: String? = null

    private fun changed() = mutableChanges.update { it + 1 }

    // Reading

    /** Newest first, of one [kind] or of both. With [query], those that have all its words. */
    fun list(kind: Kind?, query: String = ""): List<EntryLine> {
        val words = searchWords(query)
        // A search shows the place it found, so it needs the whole text.
        val text = if (words.isEmpty()) "substr(text, 1, $PREVIEW_LENGTH)" else "text"
        val where = buildString {
            append("deleted IS NULL AND state <> 'recording'")
            if (kind != null) append(" AND kind = ?")
            repeat(words.size) { append(" AND find LIKE ? ESCAPE '\\'") }
        }
        val values = listOfNotNull(kind?.key) + words.map { "%" + it.replace(Regex("[\\\\%_]")) { sign -> "\\" + sign.value } + "%" }
        return db.rawQuery(
            "SELECT id, kind, $text AS text, made, origin, saved_by, here, state, remark, failure, seconds " +
                "FROM entries WHERE $where ORDER BY made DESC, id DESC",
            values.toTypedArray(),
        ).use { row ->
            buildList {
                while (row.moveToNext()) {
                    add(
                        EntryLine(
                            id = row.text("id"),
                            kind = Kind.of(row.text("kind")),
                            preview = preview(row.text("text"), words),
                            made = row.long("made"),
                            origin = row.textOrNull("origin"),
                            savedBy = row.textOrNull("saved_by"),
                            here = row.long("here") == 1L,
                            state = NoteState.of(row.text("state")),
                            remark = row.textOrNull("remark"),
                            failure = row.textOrNull("failure"),
                            seconds = row.doubleOrNull("seconds"),
                        ),
                    )
                }
            }
        }
    }

    fun get(id: String): Entry? =
        db.rawQuery("SELECT * FROM entries WHERE id = ? AND deleted IS NULL", arrayOf(id)).use { row ->
            if (row.moveToFirst()) row.entry() else null
        }

    /** How many notes wait for their text. */
    fun waiting(): Int = count("state IN ('waiting', 'writing') AND deleted IS NULL")

    private fun count(where: String, vararg values: String): Int =
        db.rawQuery("SELECT count(*) FROM entries WHERE $where", values).use {
            it.moveToFirst()
            it.getInt(0)
        }

    private fun Cursor.entry() = Entry(
        id = text("id"),
        kind = Kind.of(text("kind")),
        text = text("text"),
        summary = text("summary"),
        made = long("made"),
        offset = getIntOrNull(getColumnIndexOrThrow("offset_minutes")),
        started = getLongOrNull(getColumnIndexOrThrow("started")),
        stopped = getLongOrNull(getColumnIndexOrThrow("stopped")),
        origin = textOrNull("origin"),
        savedBy = textOrNull("saved_by"),
        copyOf = textOrNull("copy_of"),
        here = long("here") == 1L,
        state = NoteState.of(text("state")),
        remark = textOrNull("remark"),
        failure = textOrNull("failure"),
        sound = textOrNull("sound")?.let { File(sounds, it) }?.takeIf(File::exists),
        seconds = doubleOrNull("seconds"),
        refused = textOrNull("refused"),
    )

    // Recording

    /**
     * The entry is there before its sound is, so whatever happens next, the sound belongs to something. It is a
     * transcription until the owner says that it is a note ([setKind]). How long it is never decides that.
     */
    @Synchronized
    fun startRecording(id: String): File {
        live = id
        sounds.mkdirs()
        val made = now()
        val file = File(sounds, "$id.wav")
        db.insertOrThrow(
            "entries", null,
            contentValuesOf(
                "id" to id, "kind" to Kind.DICTATION.key, "made" to made, "started" to made,
                "offset_minutes" to TimeZone.getDefault().getOffset(made) / 60_000,
                "origin" to "spoken", "here" to 1, "state" to NoteState.RECORDING.key, "sound" to file.name,
            ),
        )
        return file
    }

    /** [silent] when not one sound was heard: then there is nothing to write down. Without any sound there is no note. */
    @Synchronized
    fun stopRecording(id: String, remark: String?, silent: Boolean = false) {
        settle(id, if (silent) NoteState.EMPTY else NoteState.WAITING, remark)
        if (live == id) live = null
        changed()
    }

    private fun settle(id: String, state: NoteState, remark: String?) {
        val file = File(sounds, "$id.wav")
        val seconds = mendWav(file)
        if (seconds == 0.0) {
            file.delete()
            db.delete("entries", "id = ?", arrayOf(id))
            return
        }
        val started = db.rawQuery("SELECT made FROM entries WHERE id = ?", arrayOf(id)).use { if (it.moveToFirst()) it.getLong(0) else now() }
        update(
            id, "state" to state.key, "seconds" to seconds, "remark" to remark,
            "stopped" to started + (seconds * 1000).toLong(),
        )
    }

    /**
     * Puts right what the end of the app or the phone left behind. Once for each start of the app, before anything
     * is written down: a recording that was cut off becomes a note, text that was being written waits again, a
     * deletion that could still be undone is done, and sound that no note knows gets one.
     */
    @Synchronized
    fun mend() {
        for (id in ids("state = 'recording'")) {
            if (id != live) settle(id, NoteState.WAITING, "This recording was cut off. What was said until then is here.")
        }
        db.execSQL(
            "UPDATE entries SET state = 'failed', failure = ? WHERE state = 'writing' AND attempts >= $MOST_ATTEMPTS",
            arrayOf("Scribe was ended $MOST_ATTEMPTS times while it wrote this."),
        )
        db.execSQL("UPDATE entries SET state = 'waiting' WHERE state = 'writing'")
        eraseDeleted()
        adoptSounds()
        changed()
    }

    /** Only after the database was lost or damaged can there be sound without a note. It is still somebody's note. */
    private fun adoptSounds() {
        for (file in sounds.listFiles { file -> file.name.endsWith(".wav") }.orEmpty()) {
            val id = file.name.removeSuffix(".wav")
            if (id == live || count("id = ?", id) > 0) continue
            val seconds = mendWav(file)
            if (seconds == 0.0 || db.rawQuery("SELECT 1 FROM removals WHERE id = ?", arrayOf(id)).use(Cursor::moveToFirst)) {
                file.delete()
                continue
            }
            val stopped = file.lastModified()
            val made = stopped - (seconds * 1000).toLong()
            db.insertOrThrow(
                "entries", null,
                contentValuesOf(
                    "id" to id, "kind" to Kind.DICTATION.key, "made" to made, "started" to made, "stopped" to stopped,
                    "origin" to "spoken", "here" to 1, "state" to NoteState.WAITING.key, "sound" to file.name,
                    "seconds" to seconds,
                ),
            )
        }
    }

    private fun ids(where: String): List<String> =
        db.rawQuery("SELECT id FROM entries WHERE $where", emptyArray()).use { row ->
            buildList { while (row.moveToNext()) add(row.getString(0)) }
        }

    // Writing down

    /** Takes the newest waiting note, because that is the one somebody is waiting for. Null when none is left. */
    fun startWriting(): Entry? {
        val id = ids("state = 'waiting' AND deleted IS NULL ORDER BY made DESC, id DESC LIMIT 1").firstOrNull() ?: return null
        db.execSQL("UPDATE entries SET state = 'writing', attempts = attempts + 1 WHERE id = ?", arrayOf(id))
        changed()
        return get(id)
    }

    /** The text of the first [to] samples of a recording. */
    class Written(val text: String, val to: Int)

    /** What was written down before the phone or the engine stopped. Writing goes on from there. */
    fun written(id: String): Written =
        db.rawQuery("SELECT written, written_to FROM entries WHERE id = ?", arrayOf(id)).use {
            if (it.moveToFirst()) Written(it.getString(0), it.getInt(1)) else Written("", 0)
        }

    /** Saves how far it got. Only starts in a row that get no further count, or a long recording might never be done. */
    fun wrotePart(id: String, all: Written) {
        db.update(
            "entries", contentValuesOf("written" to all.text, "written_to" to all.to, "attempts" to 1),
            "id = ? AND state = 'writing'", arrayOf(id),
        )
    }

    /** The text, unless the owner wrote one himself in the meantime. */
    fun wrote(id: String, text: String) {
        val words = tidy(text)
        val values = if (words.isEmpty()) {
            contentValuesOf("state" to NoteState.EMPTY.key, "failure" to null)
        } else {
            contentValuesOf("state" to NoteState.DONE.key, "failure" to null, "text" to words, "find" to fold(words))
        }
        values.putAll(NOTHING_WRITTEN)
        db.transaction {
            if (update("entries", values, "id = ? AND state = 'writing'", arrayOf(id)) > 0 && words.isNotEmpty()) touch(id)
        }
        changed()
    }

    fun notWritten(id: String, why: String) {
        db.update(
            "entries", contentValuesOf("state" to NoteState.FAILED.key, "failure" to why),
            "id = ? AND state = 'writing'", arrayOf(id),
        )
        changed()
    }

    /** Stopped for a reason that has nothing to do with the note, so it does not count as a try. */
    fun writeLater(id: String) {
        db.execSQL("UPDATE entries SET state = 'waiting', attempts = attempts - 1 WHERE id = ? AND state = 'writing'", arrayOf(id))
        changed()
    }

    fun tryAgain(id: String) {
        db.update(
            "entries", contentValuesOf("state" to NoteState.WAITING.key, "failure" to null, "attempts" to 0),
            "id = ? AND state IN ('failed', 'empty') AND sound IS NOT NULL", arrayOf(id),
        )
        changed()
    }

    // The owner's own changes

    /** Also while it is being recorded or written down. */
    fun setKind(id: String, kind: Kind) {
        db.transaction {
            if (update("entries", contentValuesOf("kind" to kind.key), "id = ? AND kind <> ?", arrayOf(id, kind.key)) > 0) touch(id)
        }
        changed()
    }

    /** Text that is only spaces is not saved: the hub would refuse it, and deleting is another button. */
    fun edit(id: String, text: String): Boolean {
        val words = tidy(text)
        if (words.isEmpty()) return false
        db.transaction {
            val before = rawQuery("SELECT text, summary FROM entries WHERE id = ?", arrayOf(id)).use {
                if (it.moveToFirst()) it.getString(0) to it.getString(1) else return@transaction
            }
            if (before.first == words) return@transaction
            update(
                "entries",
                contentValuesOf(
                    "text" to words, "find" to fold(words + "\n" + before.second),
                    "state" to NoteState.DONE.key, "failure" to null,
                ).apply { putAll(NOTHING_WRITTEN) },
                "id = ?", arrayOf(id),
            )
            touch(id)
        }
        changed()
        return true
    }

    /** Hides it. [undelete] brings it back until [eraseDeleted] or the next start of the app. */
    fun delete(id: String) {
        update(id, "deleted" to now())
        changed()
    }

    fun undelete(id: String) {
        update(id, "deleted" to null)
        changed()
    }

    fun eraseDeleted() {
        for (id in ids("deleted IS NOT NULL")) {
            remember(id)
            erase(id)
        }
    }

    /** For the hub, which has to hear of it even if it never saw the entry: an answer may have been lost. */
    private fun remember(id: String) = db.execSQL("INSERT OR IGNORE INTO removals (id) VALUES (?)", arrayOf(id))

    /** The sound goes first: cut off in between, the entry is still marked as deleted and erased at the next start. */
    private fun erase(id: String) {
        File(sounds, "$id.wav").delete()
        db.delete("entries", "id = ?", arrayOf(id))
    }

    // The age of sound

    /** How many notes would lose their sound if it were kept for [days]. The text always stays. */
    fun soundOlderThan(days: Int): Int = count("$OLD_SOUND AND deleted IS NULL", tooOld(days))

    /** A note without its text keeps its sound, however old it is. */
    fun deleteSoundOlderThan(days: Int) {
        val old = db.rawQuery("SELECT id FROM entries WHERE $OLD_SOUND", arrayOf(tooOld(days))).use { row ->
            buildList { while (row.moveToNext()) add(row.getString(0)) }
        }
        for (id in old) {
            File(sounds, "$id.wav").delete()
            update(id, "sound" to null)
        }
        if (old.isNotEmpty()) changed()
    }

    private fun tooOld(days: Int) = (now() - days * DAY_MILLIS).toString()

    fun soundBytes(): Long = sounds.listFiles().orEmpty().sumOf(File::length)

    // Syncing

    /** What goes out in one request, and what is needed to understand the answer. */
    class Batch(val after: String?, val entries: List<Outgoing>, internal val counts: Map<String, Int>)

    fun toSend(most: Int): Batch {
        val out = mutableListOf<Outgoing>()
        val counts = mutableMapOf<String, Int>()
        db.rawQuery("SELECT id FROM removals LIMIT $most", emptyArray()).use { row ->
            while (row.moveToNext()) out += Outgoing.Removal(row.getString(0))
        }
        // One by one, because many long texts do not fit in one answer of the database.
        var bytes = 0
        for (id in ids("$TO_SEND ORDER BY made, id LIMIT ${most - out.size}")) {
            db.rawQuery("SELECT * FROM entries WHERE id = ?", arrayOf(id)).use { row ->
                if (!row.moveToFirst()) return@use
                val entry = row.entry()
                bytes += entry.text.toByteArray().size + entry.summary.toByteArray().size
                if (bytes > MOST_BYTES && out.isNotEmpty()) return Batch(cursor(), out, counts)
                val edits = row.long("changed").toInt()
                counts[id] = edits
                out += Outgoing.Version(
                    id = id, base = row.long("rev").toInt(), again = edits == 0, kind = entry.kind,
                    text = entry.text, summary = entry.summary, made = entry.made, offset = entry.offset,
                    started = entry.started, stopped = entry.stopped, origin = entry.origin, savedBy = entry.savedBy,
                )
            }
        }
        return Batch(cursor(), out, counts)
    }

    /** All of an answer or nothing of it, with its cursor. Returns whether to send more at once. */
    fun apply(batch: Batch, answer: SyncAnswer): Boolean {
        val gone = mutableListOf<String>()
        db.transaction {
            for (result in answer.results) take(result, batch.counts[result.id] ?: 0, gone)
            if (answer.startOver) execSQL("UPDATE entries SET again = 1 WHERE changed = 0 AND rev > 0")
            for (change in answer.changes) take(change, gone)
            execSQL("INSERT OR REPLACE INTO state (name, value) VALUES ('after', ?)", arrayOf(answer.after))
        }
        for (id in gone) File(sounds, "$id.wav").delete()
        changed()
        // An answer that settled nothing would be asked for again and again.
        val settled = answer.startOver || answer.results.isNotEmpty()
        return settled && (count(TO_SEND) > 0 || db.rawQuery("SELECT 1 FROM removals LIMIT 1", emptyArray()).use(Cursor::moveToFirst))
    }

    /** [sent] is how often the entry had been changed when it was sent: if it is more now, it stays changed. */
    private fun SQLiteDatabase.take(result: SyncResult, sent: Int, gone: MutableList<String>) {
        val unchanged = arrayOf(result.id, sent.toString())
        when (result) {
            is SyncResult.Saved -> {
                update("entries", contentValuesOf("rev" to result.rev), "id = ?", arrayOf(result.id))
                update("entries", contentValuesOf("changed" to 0, "again" to 0), "id = ? AND changed = ?", unchanged)
            }
            is SyncResult.Settled -> {
                // Changed again meanwhile: it keeps its old revision, so that the next round keeps both versions.
                val free = update("entries", contentValuesOf("changed" to 0, "again" to 0), "id = ? AND changed = ?", unchanged)
                if (free > 0) put(result.entry)
                result.copy?.let { take(it, gone) }
            }
            is SyncResult.Removed -> {
                delete("removals", "id = ?", arrayOf(result.id))
                if (delete("entries", "id = ?", arrayOf(result.id)) > 0) gone += result.id
            }
            is SyncResult.Aged ->
                update("entries", contentValuesOf("changed" to 0, "again" to 0), "id = ? AND changed = ?", unchanged)
            is SyncResult.Refused -> {
                // A deletion that the hub can't store would otherwise be sent again for good.
                delete("removals", "id = ?", arrayOf(result.id))
                update("entries", contentValuesOf("changed" to 0, "again" to 0, "refused" to result.why), "id = ? AND changed = ?", unchanged)
            }
        }
    }

    private fun SQLiteDatabase.take(change: Incoming, gone: MutableList<String>) {
        val own = rawQuery("SELECT changed, rev FROM entries WHERE id = ?", arrayOf(change.id)).use {
            if (it.moveToFirst()) it.getInt(0) to it.getInt(1) else null
        }
        // A change of its own is settled by the next round.
        if (own != null && own.first > 0) return
        when (change) {
            is Incoming.Removal -> if (delete("entries", "id = ?", arrayOf(change.id)) > 0) gone += change.id
            is Incoming.Version -> {
                val removed = rawQuery("SELECT 1 FROM removals WHERE id = ?", arrayOf(change.id)).use(Cursor::moveToFirst)
                if (!removed && own?.second != change.rev) put(change)
            }
        }
    }

    /** What belongs to this phone, such as the sound, stays as it is. */
    private fun SQLiteDatabase.put(entry: Incoming.Version) {
        val values = contentValuesOf(
            "kind" to entry.kind.key, "text" to entry.text, "summary" to entry.summary,
            "find" to fold(entry.text + "\n" + entry.summary), "made" to entry.made, "offset_minutes" to entry.offset,
            "started" to entry.started, "stopped" to entry.stopped, "origin" to entry.origin,
            "saved_by" to entry.savedBy, "copy_of" to entry.copyOf, "rev" to entry.rev,
            "state" to NoteState.DONE.key, "failure" to null, "refused" to null, "again" to 0,
        )
        if (update("entries", values, "id = ?", arrayOf(entry.id)) == 0) {
            insertOrThrow("entries", null, values.apply { put("id", entry.id) })
        }
    }

    private fun cursor(): String? = db.rawQuery("SELECT value FROM state WHERE name = 'after'", emptyArray()).use {
        if (it.moveToFirst()) it.getString(0) else null
    }

    /** Marks a change for the hub. Always in the same transaction as the change. */
    private fun SQLiteDatabase.touch(id: String) =
        execSQL("UPDATE entries SET changed = changed + 1, refused = NULL WHERE id = ?", arrayOf(id))

    private fun update(id: String, vararg values: Pair<String, Any?>) {
        db.update("entries", contentValuesOf(*values), "id = ?", arrayOf(id))
    }

    fun close() = helper.close()

    private class Helper(context: Context, name: String?) : SQLiteOpenHelper(context, name, null, VERSION) {
        override fun onConfigure(db: SQLiteDatabase) {
            // What is deleted is overwritten in the file, not only marked as free.
            db.rawQuery("PRAGMA secure_delete = ON", emptyArray()).use(Cursor::moveToFirst)
        }

        override fun onCreate(db: SQLiteDatabase) {
            db.execSQL(
                """
                CREATE TABLE entries (
                  id TEXT PRIMARY KEY,
                  kind TEXT NOT NULL,
                  text TEXT NOT NULL DEFAULT '',
                  summary TEXT NOT NULL DEFAULT '',
                  made INTEGER NOT NULL,
                  offset_minutes INTEGER,
                  started INTEGER,
                  stopped INTEGER,
                  origin TEXT,
                  saved_by TEXT,
                  copy_of TEXT,
                  -- Text and summary as they are searched: see fold().
                  find TEXT NOT NULL DEFAULT '',

                  -- Only on this phone.
                  here INTEGER NOT NULL DEFAULT 0,
                  state TEXT NOT NULL,
                  attempts INTEGER NOT NULL DEFAULT 0,
                  -- While it is being written down: the text so far, and how many samples of the sound that covers.
                  written TEXT NOT NULL DEFAULT '',
                  written_to INTEGER NOT NULL DEFAULT 0,
                  remark TEXT,
                  failure TEXT,
                  sound TEXT,
                  seconds REAL,
                  deleted INTEGER,

                  -- For syncing: the hub's last revision, how often it was changed here since, whether it only
                  -- has to be sent once more, and why the hub would not take it.
                  rev INTEGER NOT NULL DEFAULT 0,
                  changed INTEGER NOT NULL DEFAULT 0,
                  again INTEGER NOT NULL DEFAULT 0,
                  refused TEXT
                )
                """,
            )
            db.execSQL("CREATE INDEX entries_newest ON entries (made DESC, id DESC)")
            db.execSQL("CREATE INDEX entries_newest_of_kind ON entries (kind, made DESC, id DESC)")
            // Deleted by hand, and the hub does not know it yet.
            db.execSQL("CREATE TABLE removals (id TEXT PRIMARY KEY)")
            db.execSQL("CREATE TABLE state (name TEXT PRIMARY KEY, value TEXT NOT NULL)")
        }

        override fun onUpgrade(db: SQLiteDatabase, oldVersion: Int, newVersion: Int) = Unit
    }

    private companion object {
        const val VERSION = 1
        val NOTHING_WRITTEN = contentValuesOf("written" to "", "written_to" to 0)
        const val MOST_ATTEMPTS = 3
        const val MOST_BYTES = 1_000_000
        const val DAY_MILLIS = 86_400_000L
        const val OLD_SOUND = "sound IS NOT NULL AND state = 'done' AND made < ?"
        const val TO_SEND = "(changed > 0 OR again = 1) AND text <> '' AND deleted IS NULL"
    }
}

private fun Cursor.text(name: String): String = getString(getColumnIndexOrThrow(name))
private fun Cursor.textOrNull(name: String): String? = getStringOrNull(getColumnIndexOrThrow(name))
private fun Cursor.long(name: String): Long = getLong(getColumnIndexOrThrow(name))
private fun Cursor.doubleOrNull(name: String): Double? = getColumnIndexOrThrow(name).let { if (isNull(it)) null else getDouble(it) }
