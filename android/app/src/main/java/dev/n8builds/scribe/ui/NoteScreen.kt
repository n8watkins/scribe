package dev.n8builds.scribe.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilledTonalIconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Slider
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.unit.dp
import dev.n8builds.scribe.R
import dev.n8builds.scribe.audio.Playback
import dev.n8builds.scribe.models.SpeechModel
import dev.n8builds.scribe.notes.Entry
import dev.n8builds.scribe.notes.Kind
import dev.n8builds.scribe.notes.NoteState
import java.time.LocalDate

data class OpenNote(
    val entry: Entry,
    val today: LocalDate,
    /** What is in the text field while it is being edited. */
    val draft: String? = null,
    /** Null while its sound was not played. */
    val playback: Playback? = null,
    /** How much of it is written down, from 0 to 1, while that happens. */
    val writing: Float? = null,
    val missingModel: SpeechModel? = null,
    /** The microphone would hear what is played. */
    val isRecording: Boolean = false,
)

interface NoteActions {
    fun back()
    fun playOrPause()
    fun seek(seconds: Float)
    fun copy()
    fun share()
    fun delete()
    fun tryAgain()
    fun makeNote(yes: Boolean)
    fun edit()
    fun type(text: String)
    fun save()
    fun cancelEdit()
}

@Composable
fun NoteScreen(state: OpenNote, actions: NoteActions, times: Times = Times.of(LocalContext.current)) {
    val entry = state.entry
    var askDelete by rememberSaveable { mutableStateOf(false) }
    var askUnsaved by rememberSaveable { mutableStateOf(false) }
    val leave = {
        when {
            state.draft == null -> actions.back()
            state.draft == entry.text -> actions.cancelEdit()
            else -> askUnsaved = true
        }
    }
    BackHandler(state.draft != null) { leave() }
    Column(
        Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background).imePadding(),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        TopLine("${times.dayName(times.day(entry.made), state.today)}, ${times.time(entry.made)}", onBack = leave) {
            if (state.draft != null) TextButton(actions::save, enabled = state.draft.isNotBlank()) { Text("Save") }
        }
        if (state.draft != null) {
            Editor(state.draft, actions::type)
        } else {
            Reader(state, actions) { askDelete = true }
        }
    }
    val what = if (entry.kind == Kind.NOTE) "note" else "transcription"
    if (askDelete) {
        Question(
            "Delete this $what?",
            if (entry.sound != null) "Its text and its sound are deleted." else "Its text is deleted.",
            "Delete",
            onYes = {
                askDelete = false
                actions.delete()
            },
            onNo = { askDelete = false },
        )
    }
    if (askUnsaved) {
        Question(
            "Keep your changes?",
            "You changed this $what and did not save it.",
            yes = if (state.draft.isNullOrBlank()) "Go on editing" else "Save",
            no = "Discard",
            onYes = {
                askUnsaved = false
                if (!state.draft.isNullOrBlank()) actions.save()
            },
            onNo = {
                askUnsaved = false
                actions.cancelEdit()
            },
            onDismiss = { askUnsaved = false },
        )
    }
}

@Composable
private fun Editor(draft: String, onType: (String) -> Unit) {
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { focus.requestFocus() }
    OutlinedTextField(
        draft,
        onType,
        Modifier
            .fillMaxSize()
            .widthIn(max = WIDEST)
            .windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Bottom + WindowInsetsSides.Horizontal))
            .padding(horizontal = 16.dp, vertical = 8.dp)
            .focusRequester(focus)
            .semantics { contentDescription = "Text" },
        textStyle = MaterialTheme.typography.bodyLarge,
        keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Sentences),
        shape = MaterialTheme.shapes.medium,
        colors = OutlinedTextFieldDefaults.colors(
            unfocusedContainerColor = MaterialTheme.colorScheme.surfaceContainerLow,
            focusedContainerColor = MaterialTheme.colorScheme.surfaceContainerLow,
        ),
    )
}

@Composable
private fun Reader(state: OpenNote, actions: NoteActions, onDelete: () -> Unit) {
    val entry = state.entry
    val paragraphs = remember(entry.text) { screenfuls(entry.text) }
    LazyColumn(
        Modifier
            .fillMaxSize()
            .widthIn(max = WIDEST)
            .windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal)),
        contentPadding = PaddingValues(
            start = 16.dp, end = 16.dp, top = 4.dp,
            bottom = 32.dp + WindowInsets.safeDrawing.bottom(),
        ),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        if (entry.sound != null) item("sound") { PlayBar(state, actions) }
        entry.remark?.let { item("remark") { Remark(it) } }
        if (entry.text.isEmpty()) item("status") { Status(state, actions) }
        items(paragraphs) { SelectionContainer { Text(it, style = MaterialTheme.typography.bodyLarge) } }
        if (entry.summary.isNotEmpty()) {
            item("summary") {
                Section("Summary")
                SelectionContainer { Text(entry.summary, style = MaterialTheme.typography.bodyMedium) }
            }
        }
        item("buttons") { Buttons(entry, actions, onDelete) }
        item("about") {
            Text(
                about(entry),
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                style = MaterialTheme.typography.bodySmall,
            )
        }
    }
}

private fun about(entry: Entry): String = buildList {
    val what = if (entry.kind == Kind.NOTE) "Note" else "Transcription"
    val from = whereFrom(entry.here, entry.savedBy)
    add(if (!entry.here && entry.savedBy != null) "$what $from" else "$what from $from")
    if (entry.here && entry.sound == null && entry.state == NoteState.DONE) add("The sound was deleted because of its age")
    if (entry.copyOf != null) add("Another version of one that was changed on two devices")
    when (entry.refused) {
        null -> Unit
        "too_long" -> add("Too long to be on your other devices")
        else -> add("Your other devices can't have this one")
    }
}.joinToString(". ", postfix = ".")

@Composable
private fun WindowInsets.bottom() = with(androidx.compose.ui.platform.LocalDensity.current) { getBottom(this).toDp() }

@Composable
private fun Remark(text: String) {
    Card {
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Glyph(R.drawable.ic_circle_alert, size = 18.dp)
            Text(text, style = MaterialTheme.typography.bodyMedium)
        }
    }
}

/** Why there is no text, and what can be done about it. */
@Composable
private fun Status(state: OpenNote, actions: NoteActions) {
    val entry = state.entry
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        val text = when (entry.state) {
            NoteState.WRITING -> "Scribe is writing it down."
            NoteState.EMPTY -> "Scribe heard no words in this recording."
            NoteState.FAILED -> "It could not be written down. ${entry.failure.orEmpty()}"
            else -> if (state.missingModel != null) {
                "It is written down as soon as ${state.missingModel.name} is on this phone. You can download it on Scribe's first page."
            } else {
                "It is written down soon."
            }
        }
        Text(
            text,
            color = if (entry.state == NoteState.FAILED) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant,
            style = MaterialTheme.typography.bodyLarge,
        )
        if (entry.state == NoteState.WRITING) LinearProgressIndicator({ state.writing ?: 0f }, Modifier.fillMaxWidth())
        if (entry.state in setOf(NoteState.FAILED, NoteState.EMPTY) && entry.sound != null) {
            Button(actions::tryAgain) {
                Glyph(R.drawable.ic_rotate_ccw, size = 18.dp)
                Spacer(Modifier.width(ButtonDefaults.IconSpacing))
                Text("Try again")
            }
        }
    }
}

@Composable
private fun PlayBar(state: OpenNote, actions: NoteActions) {
    val length = (state.playback?.length ?: state.entry.seconds?.toFloat() ?: 0f).coerceAtLeast(0.1f)
    val position = (state.playback?.position ?: 0f).coerceIn(0f, length)
    val playing = state.playback?.playing == true
    Card {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            FilledTonalIconButton(actions::playOrPause, enabled = !state.isRecording) {
                if (playing) Glyph(R.drawable.ic_pause, "Pause", 18.dp) else Glyph(R.drawable.ic_play, "Play the sound", 18.dp)
            }
            Slider(
                position,
                actions::seek,
                Modifier.weight(1f).semantics {
                    contentDescription = "Place in the sound"
                    stateDescription = "${spokenLength(position.toInt())} of ${spokenLength(length.toInt())}"
                },
                enabled = !state.isRecording,
                valueRange = 0f..length,
            )
            Text(
                clock((if (state.playback == null) length else position).toInt()),
                Modifier.semantics { contentDescription = "" },
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                style = MaterialTheme.typography.bodyMedium.copy(fontFeatureSettings = "tnum"),
            )
        }
    }
}

@Composable
private fun Buttons(entry: Entry, actions: NoteActions, onDelete: () -> Unit) {
    FlowRow(Modifier.padding(top = 8.dp), Arrangement.spacedBy(8.dp), Arrangement.spacedBy(4.dp)) {
        if (entry.text.isNotEmpty()) {
            Action(R.drawable.ic_copy, "Copy", actions::copy)
            Action(R.drawable.ic_notebook_pen, "Edit", actions::edit)
            Action(R.drawable.ic_share_2, "Share", actions::share)
        }
        if (entry.kind == Kind.NOTE) {
            Action(R.drawable.ic_mic, "Make it a transcription") { actions.makeNote(false) }
        } else {
            Action(R.drawable.ic_notebook, "Make it a note") { actions.makeNote(true) }
        }
        // Not while the engine reads its sound: it would write into nothing.
        if (entry.state != NoteState.WRITING) Action(R.drawable.ic_trash_2, "Delete", onDelete)
    }
}

@Composable
private fun Action(icon: Int, name: String, onClick: () -> Unit) {
    // Narrow enough for the four of them to fit beside each other on a phone.
    FilledTonalButton(onClick, contentPadding = PaddingValues(start = 12.dp, end = 14.dp)) {
        Glyph(icon, size = 18.dp)
        Spacer(Modifier.width(6.dp))
        Text(name)
    }
}

private const val SCREENFUL = 1_500

/**
 * A long note in parts, so that the phone lays out only those on the screen. A part ends where a line does, or else
 * a sentence, or else a word.
 */
internal fun screenfuls(text: String): List<String> = buildList {
    var start = 0
    while (text.length - start > SCREENFUL * 2) {
        val window = text.substring(start, start + SCREENFUL * 2)
        val cut = listOf("\n", ". ", " ").firstNotNullOfOrNull { end -> window.indexOf(end, SCREENFUL).takeIf { it >= 0 }?.plus(end.length) }
            ?: window.length
        add(window.substring(0, cut).trimEnd())
        start += cut
    }
    if (start < text.length) add(text.substring(start))
}
