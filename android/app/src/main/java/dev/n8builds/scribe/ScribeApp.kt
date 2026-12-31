package dev.n8builds.scribe

import android.app.Application
import android.content.Context
import dev.n8builds.scribe.audio.ClipStore
import dev.n8builds.scribe.audio.Recording
import dev.n8builds.scribe.models.Downloads
import dev.n8builds.scribe.models.ModelStore
import dev.n8builds.scribe.notes.NoteStore
import dev.n8builds.scribe.notes.NoteWriter
import dev.n8builds.scribe.sync.Hub
import dev.n8builds.scribe.transcribe.WriterProcess
import dev.n8builds.scribe.widget.RecordWidget
import java.io.File
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex

/** What the parts of the app share. Also made in the speech engines' processes, where it must do no work of its own. */
class ScribeApp : Application() {
    val clips by lazy { ClipStore(assets, File(filesDir, "recordings")) }
    val models by lazy { ModelStore(File(filesDir, "models")) }
    val settings by lazy { Settings(getSharedPreferences("settings", Context.MODE_PRIVATE)) }
    val notes by lazy { NoteStore(this, File(filesDir, "notes")) }
    val downloads by lazy { Downloads(models, engineTurn) }
    val writer by lazy { NoteWriter(notes, engineTurn, { settings.model.value }, models::isInstalled) { WriterProcess(this, it) } }

    /** Held by whoever has a speech model loaded: writing notes or the speed test, never both. */
    val engineTurn = Mutex()

    val recording = MutableStateFlow<Recording>(Recording.Idle)

    /** Where notes and transcriptions of every device meet. There is none yet, so what needs one stays hidden. */
    val hub: Hub? = null

    /** For work that must be finished also when the screen that asked for it is gone. */
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

    /** Done when what an earlier end of the app left behind is put right. Nothing is written down before. */
    lateinit var mended: Job
        private set

    override fun onCreate() {
        super.onCreate()
        if (getProcessName() != packageName) {
            mended = Job().apply { complete() }
            return
        }
        mended = scope.launch(Dispatchers.IO) {
            notes.mend()
            deleteOldSound()
        }
        // The widget may still show a recording that ended with the app.
        RecordWidget.refresh(this)
    }

    /** Blocks. */
    fun deleteOldSound() {
        settings.soundDays.value?.let(notes::deleteSoundOlderThan)
    }
}
