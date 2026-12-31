package dev.n8builds.scribe.speedtest

import android.app.ActivityManager
import android.app.Application
import android.os.Build
import android.speech.SpeechRecognizer
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import dev.n8builds.scribe.BuildConfig
import dev.n8builds.scribe.ScribeApp
import dev.n8builds.scribe.ScribeService
import dev.n8builds.scribe.audio.Clip
import dev.n8builds.scribe.audio.Recording
import dev.n8builds.scribe.models.Downloads
import dev.n8builds.scribe.models.SPEECH_MODELS
import dev.n8builds.scribe.models.SpeechModel
import dev.n8builds.scribe.transcribe.SPEECH_THREADS
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.withLock

data class ModelRow(val model: SpeechModel, val installed: Boolean, val chosen: Boolean)

data class ClipRow(val clip: Clip, val chosen: Boolean)

/** The one thing the app is busy with. Never two at once: a download or a recording would slow a run. */
sealed interface Busy {
    data class Downloading(val modelId: String, val bytes: Long) : Busy
    data class Running(val run: Int, val runs: Int, val modelName: String, val clipName: String, val stage: Stage) : Busy
}

data class SpeedTestState(
    val models: List<ModelRow>,
    val clips: List<ClipRow>,
    val recording: Recording = Recording.Idle,
    val busy: Busy? = null,
    /** What went wrong last, in plain words. */
    val problem: String? = null,
    val results: List<RunResult> = emptyList(),
) {
    val isRecording: Boolean get() = recording is Recording.Running
    val runs: Int get() = models.count { it.chosen && it.installed } * clips.count(ClipRow::chosen)
    val canRun: Boolean get() = busy == null && !isRecording && runs > 0
}

class SpeedTestViewModel(application: Application) : AndroidViewModel(application) {
    private val app = application as ScribeApp
    private val speedTest = SpeedTest(application)
    private var job: Job? = null

    private val mutableState = MutableStateFlow(
        SpeedTestState(
            models = SPEECH_MODELS.map { model ->
                val installed = app.models.isInstalled(model)
                ModelRow(model, installed, chosen = installed)
            },
            clips = app.clips.all().map { ClipRow(it, chosen = it.bundled) },
        ),
    )
    val state: StateFlow<SpeedTestState> = mutableState.asStateFlow()

    init {
        viewModelScope.launch {
            app.downloads.installed.collect { installed ->
                mutableState.update { state ->
                    // One that has just arrived comes in ticked.
                    state.copy(models = state.models.map {
                        val here = it.model.id in installed
                        if (here == it.installed) it else it.copy(installed = here, chosen = here)
                    })
                }
            }
        }
        viewModelScope.launch {
            app.downloads.state.collect { download ->
                mutableState.update {
                    when (download) {
                        is Downloads.State.Running ->
                            if (it.busy is Busy.Running) it else it.copy(busy = Busy.Downloading(download.model.id, download.bytes), problem = null)
                        is Downloads.State.Failed -> it.copy(busy = it.busy as? Busy.Running, problem = download.problem)
                        Downloads.State.Idle -> it.copy(busy = it.busy as? Busy.Running)
                    }
                }
            }
        }
        viewModelScope.launch {
            app.recording.collect { recording ->
                mutableState.update { it.copy(recording = recording) }
                if (recording is Recording.Stopped) reloadClips()
            }
        }
    }

    /** Keeps what was ticked; a new recording comes in ticked. */
    private fun reloadClips() = mutableState.update { state ->
        val before = state.clips.associate { it.clip.id to it.chosen }
        state.copy(clips = app.clips.all().map { ClipRow(it, before[it.id] ?: true) })
    }

    fun choose(model: SpeechModel, chosen: Boolean) = updateModel(model) { it.copy(chosen = chosen) }

    fun choose(clip: Clip, chosen: Boolean) = mutableState.update { state ->
        state.copy(clips = state.clips.map { if (it.clip.id == clip.id) it.copy(chosen = chosen) else it })
    }

    private fun updateModel(model: SpeechModel, change: (ModelRow) -> ModelRow) = mutableState.update { state ->
        state.copy(models = state.models.map { if (it.model.id == model.id) change(it) else it })
    }

    /** When it is not in use any more: notes may be being written with it. */
    fun delete(model: SpeechModel) {
        if (state.value.busy == null) app.scope.launch { app.downloads.delete(model) }
    }

    fun delete(clip: Clip) {
        if (state.value.busy != null) return
        app.clips.delete(clip)
        reloadClips()
    }

    fun run() {
        val now = state.value
        if (!now.canRun) return
        val models = now.models.filter { it.chosen && it.installed }.map(ModelRow::model)
        val clips = now.clips.filter(ClipRow::chosen).map(ClipRow::clip)
        val runs = models.flatMap { model -> clips.map { clip -> model to clip } }
        fun show(index: Int, stage: Stage) {
            val (model, clip) = runs[index]
            mutableState.update { it.copy(busy = Busy.Running(index + 1, runs.size, model.name, clip.name, stage)) }
        }
        work {
            show(0, Stage.WAITING)
            app.engineTurn.withLock {
                runs.forEachIndexed { index, (model, clip) ->
                    val result = speedTest.run(model, clip) { show(index, it) }
                    mutableState.update { it.copy(results = it.results + result) }
                }
            }
        }
    }

    fun stop() {
        if (state.value.busy is Busy.Downloading) ScribeService.stopDownload(app) else job?.cancel()
    }

    fun clearResults() = mutableState.update { it.copy(results = emptyList()) }

    private fun work(block: suspend () -> Unit) {
        if (job?.isActive == true || state.value.isRecording) return
        mutableState.update { it.copy(problem = null) }
        job = viewModelScope.launch {
            try {
                block()
            } finally {
                mutableState.update { it.copy(busy = null) }
            }
        }
    }

    fun reportText(): String = report(
        phone = phone(),
        app = "Scribe ${BuildConfig.VERSION_NAME}",
        library = BuildConfig.SPEECH_LIBRARY,
        threads = SPEECH_THREADS,
        results = state.value.results,
    )

    private fun phone(): Phone {
        val memory = ActivityManager.MemoryInfo()
        app.getSystemService(ActivityManager::class.java).getMemoryInfo(memory)
        val since12 = Build.VERSION.SDK_INT >= Build.VERSION_CODES.S
        return Phone(
            model = "${Build.MANUFACTURER} ${Build.MODEL}",
            chip = if (since12) "${Build.SOC_MANUFACTURER} ${Build.SOC_MODEL}" else Build.HARDWARE,
            android = Build.VERSION.RELEASE,
            memoryMb = (memory.totalMem / 1024 / 1024).toInt(),
            ownRecognizer = if (since12) SpeechRecognizer.isOnDeviceRecognitionAvailable(app) else null,
        )
    }
}
