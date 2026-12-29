package dev.n8builds.scribe

import android.Manifest
import android.content.ClipData
import android.content.ClipboardManager
import android.os.Build
import android.os.Bundle
import android.view.WindowManager
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.activity.viewModels
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.getValue
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import dev.n8builds.scribe.audio.Clip
import dev.n8builds.scribe.audio.RecorderService
import dev.n8builds.scribe.models.SpeechModel
import dev.n8builds.scribe.speedtest.SpeedTestActions
import dev.n8builds.scribe.speedtest.SpeedTestScreen
import dev.n8builds.scribe.speedtest.SpeedTestViewModel
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch

class MainActivity : ComponentActivity() {
    private val viewModel: SpeedTestViewModel by viewModels()

    /** Recording works without the notification permission; Android then only hides the notification. */
    private val askForMicrophone = registerForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) {
        RecorderService.start(this)
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        lifecycleScope.launch {
            repeatOnLifecycle(Lifecycle.State.STARTED) {
                viewModel.state.map { it.busy != null }.distinctUntilChanged().collect(::keepScreenOn)
            }
        }
        val actions = Actions()
        setContent {
            val state by viewModel.state.collectAsStateWithLifecycle()
            MaterialTheme(if (isSystemInDarkTheme()) darkColorScheme() else lightColorScheme()) {
                SpeedTestScreen(state, actions)
            }
        }
    }

    /** A dark screen would stop the download and slow the run. */
    private fun keepScreenOn(on: Boolean) {
        if (on) {
            window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        } else {
            window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        }
    }

    private inner class Actions : SpeedTestActions {
        override fun choose(model: SpeechModel, chosen: Boolean) = viewModel.choose(model, chosen)
        override fun choose(clip: Clip, chosen: Boolean) = viewModel.choose(clip, chosen)
        override fun download(model: SpeechModel) = viewModel.download(model)
        override fun delete(model: SpeechModel) = viewModel.delete(model)
        override fun delete(clip: Clip) = viewModel.delete(clip)

        override fun record() {
            val permissions = buildList {
                add(Manifest.permission.RECORD_AUDIO)
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) add(Manifest.permission.POST_NOTIFICATIONS)
            }
            // Answers at once, with no question, for what was already allowed.
            askForMicrophone.launch(permissions.toTypedArray())
        }

        override fun stopRecording() = RecorderService.stop(this@MainActivity)
        override fun run() = viewModel.run()
        override fun stop() = viewModel.stop()
        override fun clearResults() = viewModel.clearResults()

        override fun copyResults() {
            getSystemService(ClipboardManager::class.java)
                .setPrimaryClip(ClipData.newPlainText("Scribe speed test", viewModel.reportText()))
            // Android 13 and later show by themselves that something was copied.
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) {
                Toast.makeText(this@MainActivity, "Copied", Toast.LENGTH_SHORT).show()
            }
        }
    }
}
