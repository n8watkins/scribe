package dev.n8builds.scribe.ui

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.FilledIconButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.PrimaryTabRow
import androidx.compose.material3.Surface
import androidx.compose.material3.Tab
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.n8builds.scribe.R
import dev.n8builds.scribe.audio.Recording
import dev.n8builds.scribe.models.Downloads
import dev.n8builds.scribe.models.SpeechModel
import dev.n8builds.scribe.notes.EntryLine
import dev.n8builds.scribe.notes.Kind
import dev.n8builds.scribe.notes.NoteState
import dev.n8builds.scribe.notes.NoteWriter
import kotlin.math.sqrt

data class Day(val name: String, val lines: List<EntryLine>)

data class NotesState(
    /** Null until they are read. */
    val days: List<Day>? = null,
    val query: String = "",
    val tab: Kind = Kind.NOTE,
    /** A list for notes and one for transcriptions. Without them [tab] means nothing: one list has everything. */
    val hasTabs: Boolean = false,
    val recording: Recording = Recording.Idle,
    /** How loud the last moments were, the newest last. */
    val levels: List<Float> = emptyList(),
    val writing: NoteWriter.Progress? = null,
    /** The model that is to write the notes, when it is not on the phone yet. */
    val missingModel: SpeechModel? = null,
    val download: Downloads.State = Downloads.State.Idle,
    val mayRecord: Boolean = true,
) {
    /** The one kind that is shown, or null when both are. */
    val kind: Kind? get() = tab.takeIf { hasTabs }
}

interface NotesActions {
    fun search(query: String)
    fun show(tab: Kind)
    fun open(id: String)
    fun record()
    fun stopRecording()

    /** What is being recorded becomes a note, or a transcription after all. */
    fun makeNote(yes: Boolean)
    fun dismissProblem()
    fun openPhoneSettings()
    fun download(model: SpeechModel)
    fun stopDownload()
    fun openSettings()
    fun addWidget()
}

@Composable
fun NotesScreen(state: NotesState, actions: NotesActions, list: LazyListState = rememberLazyListState(), times: Times = Times.of(LocalContext.current)) {
    Column(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background)) {
        TopLine(
            "Scribe",
            start = { Image(painterResource(R.mipmap.ic_launcher_foreground), null, Modifier.padding(end = 10.dp).size(34.dp)) },
        ) {
            IconButton(actions::openSettings) { Glyph(R.drawable.ic_settings, "Settings", 22.dp) }
        }
        if (state.hasTabs) Tabs(state.tab, actions::show)
        Search(state, actions)
        Box(Modifier.fillMaxWidth().weight(1f)) {
            Lines(state, actions, list, times)
            Bottom(state, actions, Modifier.align(Alignment.BottomCenter))
        }
    }
}

@Composable
private fun Tabs(tab: Kind, onShow: (Kind) -> Unit) {
    PrimaryTabRow(if (tab == Kind.NOTE) 0 else 1, containerColor = MaterialTheme.colorScheme.background) {
        Tab(tab == Kind.NOTE, { onShow(Kind.NOTE) }, text = { Text("Notes") })
        Tab(tab == Kind.DICTATION, { onShow(Kind.DICTATION) }, text = { Text("Transcriptions") })
    }
}

@Composable
private fun Search(state: NotesState, actions: NotesActions) {
    val focus = LocalFocusManager.current
    val what = when (state.kind) {
        null -> "Search"
        Kind.NOTE -> "Search notes"
        Kind.DICTATION -> "Search transcriptions"
    }
    OutlinedTextField(
        state.query,
        actions::search,
        Modifier
            .windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal))
            .padding(horizontal = 16.dp, vertical = 4.dp)
            .fillMaxWidth()
            .widthIn(max = WIDEST),
        placeholder = { Text(what) },
        leadingIcon = { Glyph(R.drawable.ic_search, size = 18.dp) },
        trailingIcon = if (state.query.isEmpty()) null else {
            { IconButton({ actions.search("") }) { Glyph(R.drawable.ic_x, "Clear the search", 18.dp) } }
        },
        singleLine = true,
        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
        keyboardActions = KeyboardActions(onSearch = { focus.clearFocus() }),
        shape = MaterialTheme.shapes.medium,
        colors = OutlinedTextFieldDefaults.colors(
            unfocusedContainerColor = MaterialTheme.colorScheme.surfaceContainerLow,
            focusedContainerColor = MaterialTheme.colorScheme.surfaceContainerLow,
            unfocusedBorderColor = MaterialTheme.colorScheme.outlineVariant,
        ),
    )
}

@Composable
private fun Lines(state: NotesState, actions: NotesActions, list: LazyListState, times: Times) {
    val days = state.days ?: return
    LazyColumn(
        Modifier
            .fillMaxSize()
            .windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal)),
        list,
        // The last note can be scrolled clear of the button.
        contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 160.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        if (state.missingModel != null && state.query.isEmpty()) {
            item("model") { ModelOffer(state.missingModel, state.download, actions) }
        }
        if (days.isEmpty()) item("empty") { Empty(state, actions) }
        for (day in days) {
            item(day.name, "day") { Section(day.name) }
            items(day.lines, EntryLine::id, { "note" }) { Line(it, state, times) { actions.open(it.id) } }
        }
    }
}

@Composable
private fun ModelOffer(model: SpeechModel, download: Downloads.State, actions: NotesActions) {
    Card {
        Text("One download, then your recordings become text", style = MaterialTheme.typography.titleMedium)
        Text(
            "${model.name} turns speech into text on this phone. It is ${megabytes(model.bytes)}, so Wi-Fi is best. " +
                "You can already record: the sound waits for it.",
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            style = MaterialTheme.typography.bodyMedium,
        )
        if (download is Downloads.State.Running) {
            // Perhaps another model than this one, asked for in Settings.
            if (download.model != model) Text("Downloading ${download.model.name} first", style = MaterialTheme.typography.bodyMedium)
            DownloadProgress(download.model, download.bytes, Modifier.padding(top = 8.dp))
            TextButton(actions::stopDownload) { Text("Stop") }
        } else {
            if (download is Downloads.State.Failed) {
                Text(download.problem, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodyMedium)
            }
            FlowRow(Modifier.padding(top = 4.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Button({ actions.download(model) }) { Text("Download ${megabytes(model.bytes)}") }
                TextButton(actions::openSettings) { Text("Other models") }
            }
        }
    }
}

@Composable
private fun Empty(state: NotesState, actions: NotesActions) {
    Column(
        Modifier.fillMaxWidth().padding(top = 48.dp, start = 16.dp, end = 16.dp),
        Arrangement.spacedBy(8.dp),
        Alignment.CenterHorizontally,
    ) {
        val (title, text) = when {
            state.query.isNotEmpty() -> "Nothing found" to "Nothing here has all of these words."
            state.kind == Kind.NOTE ->
                "No notes yet" to "Press \"Save as a note\" while you record, or open a transcription and make it a note."
            else -> "Nothing here yet" to "Tap the button and speak. Or put the widget on your home screen: one tap there records without opening Scribe."
        }
        Text(title, style = MaterialTheme.typography.titleMedium)
        Text(
            text,
            Modifier.widthIn(max = 340.dp),
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            textAlign = TextAlign.Center,
            style = MaterialTheme.typography.bodyMedium,
        )
        if (state.query.isEmpty() && state.kind != Kind.NOTE) TextButton(actions::addWidget) { Text("Add the widget") }
    }
}

@Composable
private fun Line(line: EntryLine, state: NotesState, times: Times, onOpen: () -> Unit) {
    Surface(
        onOpen,
        Modifier.fillMaxWidth().widthIn(max = WIDEST),
        shape = MaterialTheme.shapes.medium,
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        border = hairline(),
    ) {
        Column(Modifier.padding(horizontal = 14.dp, vertical = 12.dp), Arrangement.spacedBy(6.dp)) {
            val status = statusWords(line, state)
            if (line.preview.isNotEmpty()) {
                Text(line.preview, maxLines = 3, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodyLarge)
            } else {
                Text(
                    status.orEmpty(),
                    color = if (line.state == NoteState.FAILED) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant,
                    fontStyle = FontStyle.Italic,
                    style = MaterialTheme.typography.bodyLarge,
                )
            }
            Text(
                listOfNotNull(
                    "Note".takeIf { state.kind == null && line.kind == Kind.NOTE },
                    times.time(line.made),
                    whereFrom(line.here, line.savedBy),
                    line.seconds?.takeIf { line.preview.isEmpty() }?.let { clock(it.toInt()) },
                ).joinToString(", "),
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                style = MaterialTheme.typography.bodySmall,
            )
        }
    }
}

/** What stands in for the text of a note that has none. */
private fun statusWords(line: EntryLine, state: NotesState): String? = when (line.state) {
    NoteState.WAITING -> if (state.missingModel != null) "Waits for the download" else "Waits for its turn"
    NoteState.WRITING -> state.writing?.takeIf { it.noteId == line.id }?.let { "Writing it down, ${(it.done * 100).toInt()}%" } ?: "Writing it down"
    NoteState.EMPTY -> "No words in this recording"
    NoteState.FAILED -> "Not written down. Open it to try again"
    else -> null
}

/** The hub does not say which device something is from (`docs/HUB.md`), so this can't either. */
fun whereFrom(here: Boolean, savedBy: String?): String = when {
    here -> "this phone"
    savedBy != null -> "saved by $savedBy"
    else -> "another device"
}

@Composable
private fun Bottom(state: NotesState, actions: NotesActions, modifier: Modifier) {
    val background = MaterialTheme.colorScheme.background
    Column(
        modifier
            .fillMaxWidth()
            .background(Brush.verticalGradient(listOf(background.copy(alpha = 0f), background)))
            .windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Bottom + WindowInsetsSides.Horizontal))
            .padding(start = 16.dp, end = 16.dp, top = 24.dp, bottom = 16.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        val recording = state.recording
        if (recording is Recording.Running) {
            RecordingPanel(recording, state.levels, actions)
            return@Column
        }
        (recording as? Recording.Stopped)?.problem?.let { Problem(it, state.mayRecord, actions) }
        FilledIconButton(actions::record, Modifier.size(66.dp), shape = CircleShape) {
            Glyph(R.drawable.ic_mic, "Record", 28.dp)
        }
    }
}

@Composable
private fun Problem(text: String, mayRecord: Boolean, actions: NotesActions) {
    Card(Modifier.padding(bottom = 14.dp).semantics { liveRegion = LiveRegionMode.Polite }) {
        Text(text, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodyMedium)
        Row {
            if (!mayRecord) TextButton(actions::openPhoneSettings) { Text("Open phone settings") }
            TextButton(actions::dismissProblem) { Text("OK") }
        }
    }
}

@Composable
private fun RecordingPanel(recording: Recording.Running, levels: List<Float>, actions: NotesActions) {
    Card {
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Text(
                "Recording",
                Modifier.weight(1f).semantics { liveRegion = LiveRegionMode.Polite },
                style = MaterialTheme.typography.titleMedium,
            )
            Text(
                clock(recording.seconds),
                Modifier.semantics { contentDescription = spokenLength(recording.seconds) },
                color = MaterialTheme.colorScheme.primary,
                style = MaterialTheme.typography.titleMedium.copy(fontFeatureSettings = "tnum"),
            )
        }
        Bars(levels, Modifier.padding(vertical = 8.dp))
        if (recording.silenced) {
            Text(
                "A call or another app has the microphone. Until it is free again, this records silence.",
                Modifier.semantics { liveRegion = LiveRegionMode.Polite },
                style = MaterialTheme.typography.bodyMedium,
            )
        }
        FilterChip(
            recording.isNote,
            { actions.makeNote(!recording.isNote) },
            { Text("Save as a note") },
            leadingIcon = if (recording.isNote) {
                { Glyph(R.drawable.ic_check, size = 18.dp) }
            } else {
                null
            },
        )
        Button(actions::stopRecording,Modifier.fillMaxWidth().heightIn(min = 52.dp)) {
            Glyph(R.drawable.ic_square, size = 14.dp)
            Spacer(Modifier.width(ButtonDefaults.IconSpacing))
            Text("Stop and save", style = MaterialTheme.typography.titleMedium)
        }
    }
}

const val BARS = 36

@Composable
private fun Bars(levels: List<Float>, modifier: Modifier) {
    Row(
        modifier.fillMaxWidth().height(40.dp).clearAndSetSemantics {},
        Arrangement.SpaceBetween,
        Alignment.CenterVertically,
    ) {
        repeat(BARS) { index ->
            val level = levels.getOrElse(levels.size - BARS + index) { 0f }
            // The ear hears a quarter of the pressure as half as loud, roughly.
            val height = 4.dp + 36.dp * sqrt(level.coerceIn(0f, 1f))
            Box(
                Modifier.width(4.dp).height(height).clip(RoundedCornerShape(2.dp))
                    .background(if (level > 0f) MaterialTheme.colorScheme.secondary else MaterialTheme.colorScheme.outlineVariant.opaque()),
            )
        }
    }
}

private fun Color.opaque() = copy(alpha = 0.4f)
