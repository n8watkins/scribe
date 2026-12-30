package dev.n8builds.scribe

import android.Manifest
import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.Settings.ACTION_APPLICATION_DETAILS_SETTINGS
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.activity.viewModels
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.SnackbarResult
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import dev.n8builds.scribe.audio.Clip
import dev.n8builds.scribe.models.SpeechModel
import dev.n8builds.scribe.notes.Kind
import dev.n8builds.scribe.speedtest.Busy
import dev.n8builds.scribe.speedtest.SpeedTestActions
import dev.n8builds.scribe.speedtest.SpeedTestScreen
import dev.n8builds.scribe.speedtest.SpeedTestViewModel
import dev.n8builds.scribe.ui.AboutScreen
import dev.n8builds.scribe.ui.MainViewModel
import dev.n8builds.scribe.ui.NoteActions
import dev.n8builds.scribe.ui.NoteScreen
import dev.n8builds.scribe.ui.NotesActions
import dev.n8builds.scribe.ui.NotesScreen
import dev.n8builds.scribe.ui.Notice
import dev.n8builds.scribe.ui.Place
import dev.n8builds.scribe.ui.ScribeTheme
import dev.n8builds.scribe.ui.SettingsActions
import dev.n8builds.scribe.ui.SettingsScreen
import dev.n8builds.scribe.widget.RecordWidget
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch

class MainActivity : ComponentActivity() {
    private val main: MainViewModel by viewModels()
    private val speedTest: SpeedTestViewModel by viewModels()

    /** What to do once the microphone is allowed. */
    private var afterAllowed: (() -> Unit)? = null

    private val askForMicrophone = registerForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) {
        val next = afterAllowed
        afterAllowed = null
        main.permissionsChanged()
        if (ScribeService.mayRecord(this)) next?.invoke() else main.noMicrophone()
    }

    /** Asks for the notification too. Recording works without it: Android then only hides it. */
    private fun withMicrophone(next: () -> Unit = {}) {
        val permissions = buildList {
            add(Manifest.permission.RECORD_AUDIO)
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) add(Manifest.permission.POST_NOTIFICATIONS)
        }
        afterAllowed = next
        // Answers at once, with no question, for what was already allowed.
        askForMicrophone.launch(permissions.toTypedArray())
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        lifecycleScope.launch {
            repeatOnLifecycle(Lifecycle.State.STARTED) {
                // A dark screen would slow the run.
                speedTest.state.map { it.busy is Busy.Running }.distinctUntilChanged().collect(::keepScreenOn)
            }
        }
        setContent { ScribeTheme { Screens() } }
        if (savedInstanceState == null) answer(intent)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        answer(intent)
    }

    /** The widget can't ask for the microphone itself. */
    private fun answer(intent: Intent) {
        if (intent.action == ALLOW_MICROPHONE) withMicrophone()
    }

    override fun onResume() {
        super.onResume()
        main.resumed()
    }

    override fun onStop() {
        super.onStop()
        if (!isChangingConfigurations) main.paused()
    }

    private fun keepScreenOn(on: Boolean) {
        if (on) {
            window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        } else {
            window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        }
    }

    @Composable
    private fun Screens() {
        val place by main.place.collectAsStateWithLifecycle()
        val notice by main.notice.collectAsStateWithLifecycle()
        val snackbar = remember { SnackbarHostState() }
        // Here and not in the list's screen, so that it is still where it was after a note was opened.
        val list = rememberLazyListState()
        BackHandler(place.parent != null) { main.back() }
        Surface(Modifier.fillMaxSize()) {
            Box {
                when (place) {
                    Place.Notes -> {
                        val state by main.notes.collectAsStateWithLifecycle()
                        NotesScreen(state, notesActions, list)
                    }
                    is Place.Note -> {
                        val state by main.note.collectAsStateWithLifecycle()
                        state?.let { NoteScreen(it, noteActions) }
                    }
                    Place.Settings -> {
                        val state by main.settings.collectAsStateWithLifecycle()
                        SettingsScreen(state, settingsActions)
                    }
                    Place.SpeedTest -> {
                        val state by speedTest.state.collectAsStateWithLifecycle()
                        SpeedTestScreen(state, speedTestActions, main::back)
                    }
                    Place.About -> AboutScreen(BuildConfig.VERSION_NAME, main::back)
                }
                SnackbarHost(
                    snackbar,
                    Modifier
                        .align(Alignment.BottomCenter)
                        .windowInsetsPadding(WindowInsets.safeDrawing)
                        // Above the record button.
                        .padding(bottom = if (place == Place.Notes) 92.dp else 8.dp),
                )
            }
        }
        LaunchedEffect(notice) {
            when (val now = notice) {
                null -> Unit
                is Notice.Said -> {
                    snackbar.showSnackbar(now.text)
                    main.noticeGone(now)
                }
                is Notice.Deleted -> {
                    val what = if (now.kind == Kind.NOTE) "Note deleted" else "Transcription deleted"
                    val result = snackbar.showSnackbar(what, "Undo", duration = SnackbarDuration.Long)
                    if (result == SnackbarResult.ActionPerformed) main.undoDelete(now) else main.noticeGone(now)
                }
            }
        }
    }

    private fun toClipboard(label: String, text: String) {
        getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText(label, text))
        // Android 13 and later show by themselves that something was copied.
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) main.say("Copied")
    }

    private fun offerWidget() {
        if (!RecordWidget.offer(this)) main.say("Hold a free place on your home screen, then pick Widgets and Scribe.")
    }

    private val notesActions = object : NotesActions {
        override fun search(query: String) = main.search(query)
        override fun show(tab: Kind) = main.show(tab)
        override fun open(id: String) = main.go(Place.Note(id))
        override fun record() = withMicrophone { ScribeService.recordNote(this@MainActivity) }
        override fun stopRecording() = ScribeService.stopRecording(this@MainActivity)
        override fun dismissProblem() = main.dismissProblem()
        override fun download(model: SpeechModel) = ScribeService.download(this@MainActivity, model)
        override fun stopDownload() = ScribeService.stopDownload(this@MainActivity)
        override fun openSettings() = main.go(Place.Settings)
        override fun addWidget() = offerWidget()

        override fun openPhoneSettings() =
            startActivity(Intent(ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", packageName, null)))
    }

    private val noteActions = object : NoteActions {
        override fun back() = main.back()
        override fun playOrPause() = main.playOrPause()
        override fun seek(seconds: Float) = main.seek(seconds)
        override fun delete() = main.deleteNote()
        override fun tryAgain() = main.tryAgain()
        override fun edit() = main.edit()
        override fun type(text: String) = main.type(text)
        override fun save() = main.saveEdit()
        override fun cancelEdit() = main.cancelEdit()

        override fun copy() {
            main.note.value?.let { toClipboard("Scribe", it.entry.text) }
        }

        override fun share() {
            val text = main.note.value?.entry?.text ?: return
            val send = Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, text)
            try {
                startActivity(Intent.createChooser(send, null))
            } catch (_: ActivityNotFoundException) {
                main.say("No app on this phone takes text.")
            }
        }
    }

    private val settingsActions = object : SettingsActions {
        override fun back() = main.back()
        override fun choose(model: SpeechModel) = main.choose(model)
        override fun download(model: SpeechModel) = ScribeService.download(this@MainActivity, model)
        override fun stopDownload() = ScribeService.stopDownload(this@MainActivity)
        override fun delete(model: SpeechModel) = main.deleteModel(model)
        override fun keepSound(days: Int?) = main.keepSound(days)
        override fun answerSoundQuestion(yes: Boolean) = main.answerSoundQuestion(yes)
        override fun addWidget() = offerWidget()
        override fun openSpeedTest() = main.go(Place.SpeedTest)
        override fun openAbout() = main.go(Place.About)
    }

    private val speedTestActions = object : SpeedTestActions {
        override fun choose(model: SpeechModel, chosen: Boolean) = speedTest.choose(model, chosen)
        override fun choose(clip: Clip, chosen: Boolean) = speedTest.choose(clip, chosen)
        override fun download(model: SpeechModel) = ScribeService.download(this@MainActivity, model)
        override fun delete(model: SpeechModel) = speedTest.delete(model)
        override fun delete(clip: Clip) = speedTest.delete(clip)
        override fun record() = withMicrophone { ScribeService.recordClip(this@MainActivity) }
        override fun stopRecording() = ScribeService.stopRecording(this@MainActivity)
        override fun run() = speedTest.run()
        override fun stop() = speedTest.stop()
        override fun clearResults() = speedTest.clearResults()
        override fun copyResults() = toClipboard("Scribe speed test", speedTest.reportText())
    }

    companion object {
        /** Opened by the widget while Scribe may not use the microphone. */
        const val ALLOW_MICROPHONE = "dev.n8builds.scribe.ALLOW_MICROPHONE"
    }
}
