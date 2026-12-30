package dev.n8builds.scribe.ui

import android.app.Application
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.viewModelScope
import dev.n8builds.scribe.BuildConfig
import dev.n8builds.scribe.R
import dev.n8builds.scribe.ScribeApp
import dev.n8builds.scribe.ScribeService
import dev.n8builds.scribe.audio.Player
import dev.n8builds.scribe.audio.Recording
import dev.n8builds.scribe.models.SpeechModel
import dev.n8builds.scribe.notes.Entry
import dev.n8builds.scribe.notes.EntryLine
import dev.n8builds.scribe.notes.Kind
import dev.n8builds.scribe.widget.RecordWidget
import java.time.LocalDate
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.mapLatest
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** Where the app is. A note goes back to the list, the speed test and About to Settings. */
sealed interface Place {
    data object Notes : Place
    data class Note(val id: String) : Place
    data object Settings : Place
    data object SpeedTest : Place
    data object About : Place

    val parent: Place?
        get() = when (this) {
            Notes -> null
            is Note, Settings -> Notes
            SpeedTest, About -> Settings
        }

    /** As it is kept while Android has ended the app. */
    val key: String
        get() = when (this) {
            is Note -> "note $id"
            else -> toString()
        }

    companion object {
        fun of(key: String?): Place =
            if (key?.startsWith("note ") == true) Note(key.removePrefix("note "))
            else listOf(Settings, SpeedTest, About).firstOrNull { it.key == key } ?: Notes
    }
}

/** Said once at the bottom of the screen. */
sealed interface Notice {
    data class Deleted(val id: String, val kind: Kind) : Notice

    /** [number] makes the same words said again another notice. */
    data class Said(val text: String, val number: Long = System.nanoTime()) : Notice
}

@OptIn(ExperimentalCoroutinesApi::class)
class MainViewModel(application: Application, private val saved: SavedStateHandle) : AndroidViewModel(application) {
    private val app = application as ScribeApp
    private val player = Player(application, viewModelScope)

    private val mutablePlace = MutableStateFlow(Place.of(saved[PLACE]))
    val place: StateFlow<Place> = mutablePlace.asStateFlow()

    private val mutableNotice = MutableStateFlow<Notice?>(null)
    val notice: StateFlow<Notice?> = mutableNotice.asStateFlow()

    private val query = MutableStateFlow(saved[QUERY] ?: "")
    private val tab = MutableStateFlow(Kind.NOTE)
    private val today = MutableStateFlow(LocalDate.now())
    private val mayRecord = MutableStateFlow(ScribeService.mayRecord(app))
    private val levels = MutableStateFlow(emptyList<Float>())
    private val draft = MutableStateFlow<String?>(saved[DRAFT])
    private val soundQuestion = MutableStateFlow<SoundQuestion?>(null)

    /** Until there is a hub, one list shows everything, so that no recording is ever out of sight. */
    private val hasTabs = app.hub != null

    private val days: Flow<List<Day>> = combine(query, tab, today, app.notes.changes) { query, tab, today, _ -> Triple(query, tab, today) }
        .mapLatest { (query, tab, today) ->
            app.mended.join()
            withContext(Dispatchers.IO) { byDay(app.notes.list(tab.takeIf { hasTabs }, query), today, Times.of(app)) }
        }

    private val missingModel: Flow<SpeechModel?> = combine(app.settings.model, app.downloads.installed) { model, installed ->
        model.takeIf { it.id !in installed }
    }

    val notes: StateFlow<NotesState> = combine(
        days,
        combine(query, tab, mayRecord, ::Triple),
        combine(app.recording, levels, ::Pair),
        combine(missingModel, app.downloads.state, ::Pair),
        app.writer.progress,
    ) { days, (query, tab, mayRecord), (recording, levels), (missing, download), writing ->
        NotesState(
            days = days,
            query = query,
            tab = tab,
            hasTabs = hasTabs,
            recording = recording,
            levels = levels,
            writing = writing,
            missingModel = missing,
            download = download,
            mayRecord = mayRecord,
        )
    }.shared(NotesState(query = query.value, mayRecord = mayRecord.value))

    /** The note on the screen. Null while it is read, and when it was deleted on another device. */
    val note: StateFlow<OpenNote?> = combine(
        combine(place, app.notes.changes) { place, _ -> (place as? Place.Note)?.id }
            .mapLatest { id -> id?.let { withContext(Dispatchers.IO) { app.notes.get(it) } } },
        combine(draft, today, ::Pair),
        combine(player.state, app.recording, ::Pair),
        missingModel,
        app.writer.progress,
    ) { entry: Entry?, (draft, today), (playback, recording), missing, writing ->
        entry?.let {
            OpenNote(
                entry = it,
                today = today,
                draft = draft,
                playback = playback?.takeIf { playback -> playback.noteId == it.id },
                writing = writing?.takeIf { writing -> writing.noteId == it.id }?.done,
                missingModel = missing,
                isRecording = recording is Recording.Running,
            )
        }
    }.shared(null)

    val settings: StateFlow<SettingsState> = combine(
        app.settings.model,
        combine(app.downloads.installed, app.downloads.state, ::Pair),
        app.settings.soundDays,
        combine(app.notes.changes, place) { _, place -> place }.mapLatest { withContext(Dispatchers.IO) { app.notes.soundBytes() } },
        soundQuestion,
    ) { model, (installed, download), days, bytes, question ->
        SettingsState(model, installed, download, days, bytes, question, BuildConfig.VERSION_NAME)
    }.shared(SettingsState(app.settings.model.value, app.downloads.installed.value, version = BuildConfig.VERSION_NAME))

    private fun <T> Flow<T>.shared(first: T) = stateIn(viewModelScope, SharingStarted.WhileSubscribed(5_000), first)

    init {
        viewModelScope.launch {
            app.recording.collect { recording ->
                if (recording is Recording.Running) {
                    // The microphone would hear it.
                    player.pause()
                    levels.update { (it + recording.level).takeLast(BARS) }
                } else {
                    levels.value = emptyList()
                }
            }
        }
    }

    /** The app is on the screen again: perhaps it is another day, or the owner was in the phone's settings. */
    fun resumed() {
        today.value = LocalDate.now()
        permissionsChanged()
        writeWaiting()
    }

    fun permissionsChanged() {
        mayRecord.value = ScribeService.mayRecord(app)
        RecordWidget.refresh(app)
    }

    /** Notes that waited for the app: Android ended it before they were written, or its time for the day was used up. */
    private fun writeWaiting() {
        viewModelScope.launch {
            app.mended.join()
            if (app.writer.canWrite()) ScribeService.write(app)
        }
    }

    fun paused() = player.pause()

    // Going around

    fun go(place: Place) {
        player.close()
        setDraft(null)
        saved[PLACE] = place.key
        mutablePlace.value = place
    }

    fun back() {
        place.value.parent?.let(::go)
    }

    fun search(text: String) {
        saved[QUERY] = text.take(200)
        query.value = text
    }

    fun show(kind: Kind) {
        tab.value = kind
    }

    fun say(text: String) {
        mutableNotice.value = Notice.Said(text)
    }

    /** Nothing was undone: what was deleted is deleted. */
    fun noticeGone(notice: Notice) {
        mutableNotice.compareAndSet(notice, null)
        if (notice is Notice.Deleted) app.scope.launch(Dispatchers.IO) { app.notes.eraseDeleted() }
    }

    fun undoDelete(notice: Notice.Deleted) {
        app.scope.launch {
            withContext(Dispatchers.IO) { app.notes.undelete(notice.id) }
            // It may have been waiting for its text.
            writeWaiting()
            noticeGone(notice)
        }
    }

    fun noMicrophone() {
        permissionsChanged()
        app.recording.value = Recording.Stopped(app.getString(R.string.no_microphone_permission))
    }

    fun dismissProblem() {
        app.recording.update { if (it is Recording.Stopped) Recording.Idle else it }
    }

    // One note

    private fun current(): Entry? = note.value?.entry

    fun playOrPause() {
        val entry = current() ?: return
        val sound = entry.sound ?: return
        if (!player.playOrPause(entry.id, sound)) say(CANNOT_PLAY)
    }

    fun seek(seconds: Float) {
        val entry = current() ?: return
        val sound = entry.sound ?: return
        if (player.open(entry.id, sound)) player.seek(seconds) else say(CANNOT_PLAY)
    }

    fun deleteNote() {
        val entry = current() ?: return
        app.scope.launch {
            withContext(Dispatchers.IO) { app.notes.delete(entry.id) }
            mutableNotice.value = Notice.Deleted(entry.id, entry.kind)
        }
        go(Place.Notes)
    }

    fun tryAgain() {
        val entry = current() ?: return
        app.scope.launch {
            withContext(Dispatchers.IO) { app.notes.tryAgain(entry.id) }
            writeWaiting()
        }
    }

    fun makeNote(yes: Boolean) {
        val entry = current() ?: return
        app.scope.launch(Dispatchers.IO) { app.notes.setKind(entry.id, if (yes) Kind.NOTE else Kind.DICTATION) }
    }

    fun edit() {
        current()?.let { setDraft(it.text) }
    }

    fun type(text: String) = setDraft(text)

    fun cancelEdit() = setDraft(null)

    fun saveEdit() {
        val entry = current() ?: return
        val text = draft.value ?: return
        app.scope.launch {
            withContext(Dispatchers.IO) { app.notes.edit(entry.id, text) }
            setDraft(null)
        }
    }

    private fun setDraft(text: String?) {
        draft.value = text
        // Android keeps this when it ends the app in the background, but only so much of it.
        saved[DRAFT] = text?.takeIf { it.length <= LONGEST_KEPT_DRAFT }
    }

    // Settings

    fun choose(model: SpeechModel) {
        app.settings.setModel(model)
        writeWaiting()
    }

    fun deleteModel(model: SpeechModel) {
        app.scope.launch { app.downloads.delete(model) }
    }

    fun keepSound(days: Int?) {
        viewModelScope.launch {
            val lost = if (days == null) 0 else withContext(Dispatchers.IO) { app.notes.soundOlderThan(days) }
            if (days != null && lost > 0) soundQuestion.value = SoundQuestion(days, lost) else app.settings.setSoundDays(days)
        }
    }

    fun answerSoundQuestion(yes: Boolean) {
        val question = soundQuestion.value ?: return
        soundQuestion.value = null
        if (!yes) return
        app.settings.setSoundDays(question.days)
        app.scope.launch(Dispatchers.IO) { app.deleteOldSound() }
    }

    override fun onCleared() = player.close()

    private companion object {
        const val CANNOT_PLAY = "This phone can't play the sound."
        const val PLACE = "place"
        const val QUERY = "query"
        const val DRAFT = "draft"
        const val LONGEST_KEPT_DRAFT = 100_000
    }
}

internal fun byDay(lines: List<EntryLine>, today: LocalDate, times: Times): List<Day> =
    lines.groupBy { times.day(it.made) }.map { (day, lines) -> Day(times.dayName(day, today), lines) }
