package dev.n8builds.scribe.speedtest

import android.app.ActivityManager
import android.app.ApplicationExitInfo
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.ServiceConnection
import android.os.BatteryManager
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.Message
import android.os.Messenger
import android.os.PowerManager
import dev.n8builds.scribe.audio.Clip
import dev.n8builds.scribe.models.SpeechModel
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull

/** What the run is doing now. */
enum class Stage { STARTING, LOADING, FIRST, SECOND }

/** Runs a model on a clip in [EngineService]'s process and watches the phone's heat meanwhile. Main thread only. */
class SpeedTest(private val context: Context) {
    private val power = context.getSystemService(PowerManager::class.java)
    private val activities = context.getSystemService(ActivityManager::class.java)

    suspend fun run(model: SpeechModel, clip: Clip, onStage: (Stage) -> Unit): RunResult = coroutineScope {
        val before = heat()
        var hottest = before.status
        val watch = launch {
            while (isActive) {
                hottest = maxOf(hottest, power.currentThermalStatus)
                delay(250)
            }
        }
        onStage(Stage.STARTING)
        val outcome = try {
            measure(model, clip, onStage)
        } finally {
            watch.cancel()
        }
        val after = heat()
        RunResult(
            modelName = model.name,
            clipName = clip.name,
            clipSeconds = clip.seconds,
            clipBundled = clip.bundled,
            before = before,
            hottestStatus = maxOf(hottest, after.status),
            after = after,
            outcome = outcome,
        )
    }

    private suspend fun measure(model: SpeechModel, clip: Clip, onStage: (Stage) -> Unit): Outcome {
        val outcome = CompletableDeferred<Outcome?>()
        val ended = CompletableDeferred<Unit>()
        var connected = false
        var pid = 0

        val replies = Messenger(
            Handler(Looper.getMainLooper()) { message ->
                when (message.what) {
                    EngineService.STARTED -> pid = message.data.getInt(EngineService.PID)
                    EngineService.LOADING -> onStage(Stage.LOADING)
                    EngineService.FIRST -> onStage(Stage.FIRST)
                    EngineService.SECOND -> onStage(Stage.SECOND)
                    EngineService.DONE -> outcome.complete(Outcome.Done(Measurement.from(message.data)))
                    EngineService.FAILED ->
                        outcome.complete(Outcome.Failed(message.data.getString(EngineService.REASON).orEmpty()))
                }
                true
            },
        )
        val connection = object : ServiceConnection {
            override fun onServiceConnected(name: ComponentName, binder: IBinder) {
                connected = true
                try {
                    binder.linkToDeath({ ended.complete(Unit) }, 0)
                    Messenger(binder).send(
                        Message.obtain(null, EngineService.RUN).apply {
                            replyTo = replies
                            data = Bundle().apply {
                                putString(EngineService.MODEL, model.id)
                                putString(EngineService.CLIP, clip.id)
                            }
                        },
                    )
                } catch (_: android.os.RemoteException) {
                    ended.complete(Unit)
                    outcome.complete(null)
                }
            }

            // The process ended with no answer: null, and the reason is asked for below.
            override fun onServiceDisconnected(name: ComponentName) {
                outcome.complete(null)
            }
        }

        // BIND_IMPORTANT puts the engine's process with the app on the screen, on the cores Android gives that one.
        val bound = context.bindService(
            Intent(context, EngineService::class.java),
            connection,
            Context.BIND_AUTO_CREATE or Context.BIND_IMPORTANT,
        )
        val result = try {
            if (bound) outcome.await() else Outcome.Failed("The speech engine could not be started")
        } finally {
            // Also on cancel. The engine ends its process when nothing is bound to it any more, and the next run
            // must not land in a process that is on its way out.
            context.unbindService(connection)
            if (connected) withContext(NonCancellable) { withTimeoutOrNull(ENDING_MILLIS) { ended.await() } }
        }
        return result ?: Outcome.Failed(whyEnded(pid))
    }

    /** Why Android says the engine's process ended. Android 11 and later remember. */
    private suspend fun whyEnded(pid: Int): String {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R || pid == 0) return exitReason(null)
        // Android writes the reason down a moment after the process is gone.
        repeat(10) {
            val exit = activities.getHistoricalProcessExitReasons(context.packageName, pid, 1).firstOrNull()
            if (exit != null) return exitReason(exit.reason)
            delay(200)
        }
        return exitReason(null)
    }

    private fun heat(): Heat {
        val battery = context.registerReceiver(null, IntentFilter(Intent.ACTION_BATTERY_CHANGED))
        val tenths = battery?.getIntExtra(BatteryManager.EXTRA_TEMPERATURE, 0) ?: 0
        return Heat(power.currentThermalStatus, if (tenths == 0) null else tenths / 10.0)
    }

    private companion object {
        const val ENDING_MILLIS = 5_000L
    }
}

/** [reason] is an [ApplicationExitInfo] reason, or null when Android did not say. */
internal fun exitReason(reason: Int?): String = when (reason) {
    ApplicationExitInfo.REASON_LOW_MEMORY -> "Android ended it because the phone ran out of memory"
    ApplicationExitInfo.REASON_CRASH_NATIVE -> "The speech library crashed"
    ApplicationExitInfo.REASON_CRASH -> "The engine crashed"
    ApplicationExitInfo.REASON_SIGNALED -> "The phone ended it, most often because memory ran out"
    null -> "It ended without an answer, and Android did not say why"
    else -> "It ended without an answer (Android's reason $reason)"
}
