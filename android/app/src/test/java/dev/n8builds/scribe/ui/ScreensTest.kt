package dev.n8builds.scribe.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsNotSelected
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.unit.Density
import com.github.takahirom.roborazzi.ExperimentalRoborazziApi
import com.github.takahirom.roborazzi.captureScreenRoboImage
import dev.n8builds.scribe.audio.Playback
import dev.n8builds.scribe.audio.Recording
import dev.n8builds.scribe.models.Downloads
import dev.n8builds.scribe.models.SPEECH_MODELS
import dev.n8builds.scribe.models.SpeechModel
import dev.n8builds.scribe.notes.Entry
import dev.n8builds.scribe.notes.EntryLine
import dev.n8builds.scribe.notes.Kind
import dev.n8builds.scribe.notes.NoteState
import dev.n8builds.scribe.notes.NoteWriter
import java.io.File
import java.time.LocalDate
import java.time.LocalDateTime
import java.time.ZoneOffset
import java.util.Locale
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** Every screen as a Galaxy S20 FE shows it, light, dark and with the largest text. Pictures go to app/build/screenshots. */
@OptIn(ExperimentalRoborazziApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = "w411dp-h914dp-420dpi")
class ScreensTest {
    @get:Rule
    val compose = createComposeRule()

    private val pressed = mutableListOf<String>()
    private val today = LocalDate.of(2026, 12, 30)
    private val times = Times(twentyFourHours = false, zone = ZoneOffset.UTC, locale = Locale.US)
    private val model = SPEECH_MODELS[0]

    private var dark by mutableStateOf(true)
    private var textSize by mutableStateOf(1f)

    private fun show(picture: String, content: @Composable () -> Unit) {
        compose.setContent {
            val density = LocalDensity.current
            CompositionLocalProvider(LocalDensity provides Density(density.density, textSize)) {
                ScribeTheme(dark, content)
            }
        }
        for ((name, isDark, size) in listOf(Triple("dark", true, 1f), Triple("light", false, 1f), Triple("large-text", true, 2f))) {
            dark = isDark
            textSize = size
            compose.waitForIdle()
            captureScreenRoboImage("build/screenshots/$picture-$name.png")
        }
        textSize = 1f
    }

    private fun at(day: Int, hour: Int, minute: Int) =
        LocalDateTime.of(2026, 12, day, hour, minute).toInstant(ZoneOffset.UTC).toEpochMilli()

    private fun line(
        id: String, made: Long, text: String, state: NoteState = NoteState.DONE, here: Boolean = true, savedBy: String? = null,
        seconds: Double? = 42.0, kind: Kind = Kind.DICTATION,
    ) = EntryLine(id, kind, text, made, "spoken", savedBy, here, state, null, null, seconds)

    private val lines = listOf(
        line("tx_1", at(30, 9, 41), "Ask Sam about the roof before Friday, and send him the two photos from the ladder."),
        line("tx_2", at(30, 8, 15), "Idea for the site: one page that shows each project in ten seconds.", here = false),
        line("tx_3", at(29, 18, 2), "Grocery list: rice, limes, cilantro, the good olive oil.", here = false, savedBy = "Claude", kind = Kind.NOTE),
        line("tx_4", at(28, 12, 30), "Call the dentist and move the appointment to January."),
    )

    private val notes = NotesState(days = byDay(lines, today, times))

    private fun showNotes(state: NotesState, picture: String) = show(picture) { NotesScreen(state, notesActions, times = times) }

    private val notesActions = object : NotesActions {
        override fun search(query: String) { pressed += "search $query" }
        override fun show(tab: Kind) { pressed += "show $tab" }
        override fun open(id: String) { pressed += "open $id" }
        override fun record() { pressed += "record" }
        override fun stopRecording() { pressed += "stop" }
        override fun makeNote(yes: Boolean) { pressed += "note $yes" }
        override fun dismissProblem() { pressed += "ok" }
        override fun openPhoneSettings() { pressed += "phone settings" }
        override fun download(model: SpeechModel) { pressed += "download ${model.id}" }
        override fun stopDownload() { pressed += "stop download" }
        override fun openSettings() { pressed += "settings" }
        override fun addWidget() { pressed += "widget" }
    }

    @Test
    fun `the list of notes`() {
        showNotes(notes, "notes")
        for (day in listOf("Today", "Yesterday", "Monday, December 28")) compose.onNodeWithText(day).assertExists()
        compose.onNodeWithText("8:15 AM, another device").assertExists()
        compose.onNodeWithText("Note, 6:02 PM, saved by Claude").assertExists()
        compose.onNodeWithText(lines[0].preview).performClick()
        compose.onNodeWithContentDescription("Record").performClick()
        compose.onNodeWithContentDescription("Settings").performClick()
        assertEquals(listOf("open tx_1", "record", "settings"), pressed)
        // Not before there is something to put in it.
        compose.onNodeWithText("Transcriptions").assertDoesNotExist()
    }

    @Test
    fun `no notes and no model yet`() {
        showNotes(NotesState(days = emptyList(), missingModel = model), "first-start")
        compose.onNodeWithText("Download 671 MB").performClick()
        compose.onNodeWithText("Add the widget").performClick()
        assertEquals(listOf("download ${model.id}", "widget"), pressed)
    }

    @Test
    fun `the model is being downloaded`() {
        showNotes(
            notes.copy(missingModel = model, download = Downloads.State.Running(model, 240_000_000)),
            "downloading",
        )
        compose.onNodeWithText("Stop").performClick()
        assertEquals(listOf("stop download"), pressed)
    }

    @Test
    fun `notes on their way to text`() {
        val waiting = listOf(
            line("tx_1", at(30, 9, 41), "", NoteState.WRITING),
            line("tx_2", at(30, 9, 30), "", NoteState.WAITING),
            line("tx_3", at(30, 9, 20), "", NoteState.FAILED, seconds = 3725.0),
            line("tx_4", at(30, 9, 10), "", NoteState.EMPTY, seconds = 4.0),
        )
        showNotes(NotesState(byDay(waiting, today, times), writing = NoteWriter.Progress("tx_1", 0.4f)), "waiting")
        compose.onNodeWithText("Writing it down, 40%").assertExists()
        compose.onNodeWithText("9:20 AM, this phone, 1:02:05").assertExists()
    }

    @Test
    fun `while it records`() {
        val levels = List(30) { listOf(0.02f, 0.2f, 0.5f, 0.3f, 0.08f)[it % 5] }
        showNotes(notes.copy(recording = Recording.Running(83, 0.3f), levels = levels), "recording")
        compose.onNodeWithContentDescription("1 minute 23 seconds").assertExists()
        compose.onNodeWithText("Save as a note").assertIsNotSelected().performClick()
        compose.onNodeWithText("Stop and save").performClick()
        assertEquals(listOf("note true", "stop"), pressed)
    }

    @Test
    fun `while it records a note and a call has the microphone`() {
        val recording = Recording.Running(2483, 0f, isNote = true, silenced = true)
        showNotes(notes.copy(recording = recording, levels = List(36) { if (it < 20) 0.2f else 0f }), "recording-note-silenced")
        compose.onNodeWithText("A call or another app has the microphone", substring = true).assertExists()
        compose.onNodeWithText("Save as a note").assertIsSelected().performClick()
        assertEquals(listOf("note false"), pressed)
    }

    @Test
    fun `without the microphone`() {
        showNotes(
            notes.copy(recording = Recording.Stopped("Scribe needs the microphone permission to record."), mayRecord = false),
            "no-microphone",
        )
        compose.onNodeWithText("Open phone settings").performClick()
        compose.onNodeWithText("OK").performClick()
        assertEquals(listOf("phone settings", "ok"), pressed)
    }

    @Test
    fun `a search that finds nothing`() {
        showNotes(notes.copy(days = emptyList(), query = "submarine"), "search-nothing")
        compose.onNodeWithContentDescription("Clear the search").performClick()
        assertEquals(listOf("search "), pressed)
    }

    @Test
    fun `transcriptions have a tab once there is a hub`() {
        showNotes(notes.copy(hasTabs = true, tab = Kind.DICTATION, days = emptyList()), "transcriptions")
        compose.onNodeWithText("Transcriptions").assertIsSelected()
        compose.onNodeWithText("Search transcriptions").assertExists()
    }

    private fun entry(text: String = "Ask Sam about the roof before Friday, and send him the two photos from the ladder.") = Entry(
        id = "tx_1", kind = Kind.NOTE, text = text, summary = "", made = at(30, 9, 41), offset = 0, started = null, stopped = null,
        origin = "spoken", savedBy = null, copyOf = null, here = true, state = NoteState.DONE, remark = null, failure = null,
        sound = File("x.wav"), seconds = 42.0, refused = null,
    )

    private val noteActions = object : NoteActions {
        override fun back() { pressed += "back" }
        override fun playOrPause() { pressed += "play" }
        override fun seek(seconds: Float) = Unit
        override fun copy() { pressed += "copy" }
        override fun share() { pressed += "share" }
        override fun delete() { pressed += "delete" }
        override fun tryAgain() { pressed += "again" }
        override fun makeNote(yes: Boolean) { pressed += "note $yes" }
        override fun edit() { pressed += "edit" }
        override fun type(text: String) { pressed += "type $text" }
        override fun save() { pressed += "save" }
        override fun cancelEdit() { pressed += "cancel" }
    }

    private fun showNote(state: OpenNote, picture: String) = show(picture) { NoteScreen(state, noteActions, times) }

    @Test
    fun `one note`() {
        showNote(OpenNote(entry(), today, playback = Playback("tx_1", true, 12f, 42f)), "note")
        compose.onNodeWithText("Today, 9:41 AM").assertExists()
        compose.onNodeWithContentDescription("Pause").performClick()
        for (button in listOf("Copy", "Edit", "Share")) compose.onNodeWithText(button).performClick()
        assertEquals(listOf("play", "copy", "edit", "share"), pressed)
    }

    @Test
    fun `a transcription can become a note`() {
        val part = "About 3 minutes of this is silent, because a call or another app had the microphone."
        showNote(OpenNote(entry().copy(kind = Kind.DICTATION, remark = part), today), "transcription")
        compose.onNodeWithText("Transcription from this phone.").assertExists()
        compose.onNodeWithText("Make it a note").performClick()
        assertEquals(listOf("note true"), pressed)
    }

    @Test
    fun `deleting asks first`() {
        val state = OpenNote(entry(), today)
        compose.setContent { ScribeTheme(dark) { NoteScreen(state, noteActions, times) } }
        compose.onNodeWithText("Delete").performClick()
        for (isDark in listOf(true, false)) {
            dark = isDark
            compose.waitForIdle()
            captureScreenRoboImage("build/screenshots/note-delete-${if (isDark) "dark" else "light"}.png")
        }
        compose.onNodeWithText("Cancel").performClick()
        assertEquals(emptyList<String>(), pressed)
        compose.onNodeWithText("Delete").performClick()
        compose.onAllNodes(hasText("Delete"))[1].performClick()
        assertEquals(listOf("delete"), pressed)
    }

    @Test
    fun `a note that failed can be tried again`() {
        val failed = entry("").copy(
            state = NoteState.FAILED, failure = "Android ended it because the phone ran out of memory.",
            remark = "This recording was cut off. What was said until then is here.",
        )
        showNote(OpenNote(failed, today), "note-failed")
        compose.onNodeWithText("Copy").assertDoesNotExist()
        compose.onNodeWithText("Try again").performClick()
        assertEquals(listOf("again"), pressed)
    }

    @Test
    fun `editing a note`() {
        showNote(OpenNote(entry(), today, draft = "Ask Sam about the roof"), "note-edit")
        compose.onNode(hasSetTextAction()).performTextInput("!")
        compose.onNodeWithText("Save").assertIsEnabled().performClick()
        assertEquals("save", pressed.last())
        // Changed and not saved: it asks.
        compose.onNodeWithContentDescription("Back").performClick()
        compose.onNodeWithText("Keep your changes?").assertExists()
        compose.onNodeWithText("Discard").performClick()
        assertEquals("cancel", pressed.last())
    }

    @Test
    fun `an empty note can't be saved`() {
        compose.setContent { ScribeTheme { NoteScreen(OpenNote(entry(), today, draft = "  "), noteActions, times) } }
        compose.onNodeWithText("Save").assertIsNotEnabled()
    }

    private val settingsActions = object : SettingsActions {
        override fun back() = Unit
        override fun choose(model: SpeechModel) { pressed += "choose ${model.id}" }
        override fun download(model: SpeechModel) { pressed += "download ${model.id}" }
        override fun stopDownload() = Unit
        override fun delete(model: SpeechModel) { pressed += "delete ${model.id}" }
        override fun keepSound(days: Int?) { pressed += "keep $days" }
        override fun answerSoundQuestion(yes: Boolean) { pressed += "answer $yes" }
        override fun addWidget() = Unit
        override fun openSpeedTest() { pressed += "speed test" }
        override fun openAbout() = Unit
    }

    @Test
    @Config(qualifiers = "w411dp-h1500dp-420dpi")
    fun settings() {
        val state = SettingsState(
            model, setOf(model.id), Downloads.State.Running(SPEECH_MODELS[2], 60_000_000), 30, 41_000_000, null, "0.2.0",
        )
        show("settings") { SettingsScreen(state, settingsActions) }
        compose.onNodeWithText("Forever").performScrollTo().performClick()
        compose.onNodeWithText("Whisper small").performScrollTo().performClick()
        compose.onNodeWithText("Speed test").performScrollTo().performClick()
        assertEquals(listOf("keep null", "choose whisper-small-en-int8", "speed test"), pressed)
        compose.onNodeWithContentDescription("Delete Parakeet v3").performScrollTo().performClick()
        compose.onNodeWithText("Delete Parakeet v3?").assertExists()
    }

    @Test
    fun `a shorter time for sound asks before it deletes`() {
        val state = SettingsState(model, soundQuestion = SoundQuestion(7, 12))
        show("settings-sound-question") { SettingsScreen(state, settingsActions) }
        compose.onNodeWithText("Delete the sound").performClick()
        assertEquals(listOf("answer true"), pressed)
    }

    @Test
    @Config(qualifiers = "w411dp-h1200dp-420dpi")
    fun about() = show("about") { AboutScreen("0.2.0") {} }
}
