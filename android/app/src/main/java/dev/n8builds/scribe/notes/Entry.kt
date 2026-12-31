package dev.n8builds.scribe.notes

import java.io.File
import java.text.Normalizer
import java.util.Locale
import java.util.UUID

/**
 * A dictation is what the app calls a transcription. Everything recorded on the phone starts as one, and is a note when
 * the owner says so. The names in the code say "note" for either.
 */
enum class Kind(val key: String) {
    NOTE("note"),
    DICTATION("dictation"),
    ;

    companion object {
        fun of(key: String) = entries.firstOrNull { it.key == key } ?: NOTE
    }
}

/** Where a note of this phone is on its way from sound to text. What came from elsewhere is always [DONE]. */
enum class NoteState(val key: String) {
    /** The microphone is on, or the app was ended while it was. */
    RECORDING("recording"),

    /** Has its sound, and gets its text as soon as a model is there. */
    WAITING("waiting"),
    WRITING("writing"),
    DONE("done"),

    /** The model heard no words. The sound is there to be played or tried again. */
    EMPTY("empty"),

    /** Has its sound but no text. [Entry.failure] says why. */
    FAILED("failed"),
    ;

    companion object {
        fun of(key: String) = entries.firstOrNull { it.key == key } ?: DONE
    }
}

/** One note or transcription, whole. The first half is what `docs/HUB.md` calls an entry; the rest stays on this phone. */
data class Entry(
    val id: String,
    val kind: Kind,
    val text: String,
    val summary: String,
    /** When it was made, in milliseconds UTC. Never changes. */
    val made: Long,
    /** The clock's offset from UTC then, in minutes. */
    val offset: Int?,
    val started: Long?,
    val stopped: Long?,
    /** `spoken`, `combined`, `assistant`, `typed` or null, as the hub names them. */
    val origin: String?,
    /** The assistant that saved it, if one did. */
    val savedBy: String?,
    val copyOf: String?,

    /** Recorded on this phone. */
    val here: Boolean,
    val state: NoteState,
    /** What was wrong with the recording itself, in plain words. Stays with the note. */
    val remark: String?,
    /** Why there is no text, in plain words. */
    val failure: String?,
    /** Null when it never had any, or when it was deleted because of its age. */
    val sound: File?,
    val seconds: Double?,
    /** Why the hub would not take it (`too_long`, `empty` or `not_valid`), until it changes. */
    val refused: String?,
)

/** What a list shows of an entry: the start of its text, or the place where a search found it. */
data class EntryLine(
    val id: String,
    val kind: Kind,
    val preview: String,
    val made: Long,
    val origin: String?,
    val savedBy: String?,
    val here: Boolean,
    val state: NoteState,
    val remark: String?,
    val failure: String?,
    val seconds: Double?,
)

/** Made on the phone, so that a note has its id for good before anything else knows of it. */
fun newEntryId(): String = "tx_" + UUID.randomUUID()

/** The same words are the same everywhere: these are the hub's rules (`docs/HUB.md`, section 2). */
fun tidy(text: String): String = buildString(text.length) {
    var i = 0
    while (i < text.length) {
        val c = text[i]
        when {
            c == '\r' -> {
                append('\n')
                if (i + 1 < text.length && text[i + 1] == '\n') i++
            }
            c.isHighSurrogate() && i + 1 < text.length && text[i + 1].isLowSurrogate() -> append(c).append(text[++i])
            c.isSurrogate() -> append('\uFFFD')
            c == '\n' || c == '\t' || !c.isISOControl() -> append(c)
        }
        i++
    }
}.trim { it.isWhitespace() || it == '\uFEFF' }

private val MARKS = Regex("\\p{Mn}+")

/** For searching: "Café" is found with "cafe". */
fun fold(text: String): String =
    Normalizer.normalize(text, Normalizer.Form.NFD).replace(MARKS, "").lowercase(Locale.ROOT)

/** The words somebody searches for. Every one has to be there, in any order. */
fun searchWords(query: String): List<String> = fold(query).split(Regex("\\s+")).filter(String::isNotEmpty).distinct()

const val PREVIEW_LENGTH = 240
private const val BEFORE_FOUND = 60

/** The start of [text], or when the first of [words] comes later than a preview shows, the part around it. */
fun preview(text: String, words: List<String> = emptyList()): String {
    val at = words.map { fold(text).indexOf(it) }.filter { it >= 0 }.minOrNull() ?: 0
    // Folding hardly ever changes how long a text is; when it does, the part shown is a little beside the word.
    val from = if (at <= PREVIEW_LENGTH / 2) 0 else (at - BEFORE_FOUND).coerceAtMost(text.length)
    val start = if (from == 0) 0 else text.indexOf(' ', from).let { if (it in from..at) it + 1 else from }
    val part = text.substring(start, (start + PREVIEW_LENGTH).coerceAtMost(text.length)).replace(Regex("\\s+"), " ")
    return if (start > 0) "... $part" else part
}
