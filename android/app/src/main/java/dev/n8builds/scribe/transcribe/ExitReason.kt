package dev.n8builds.scribe.transcribe

import android.app.ActivityManager
import android.app.ApplicationExitInfo
import android.content.Context
import android.os.Build
import kotlinx.coroutines.delay

/** Why Android says the process [pid] of this app ended. Android 11 and later remember. */
suspend fun whyEnded(context: Context, pid: Int): String {
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R || pid == 0) return exitReason(null)
    val activities = context.getSystemService(ActivityManager::class.java)
    // Android writes the reason down a moment after the process is gone.
    repeat(10) {
        val exit = activities.getHistoricalProcessExitReasons(context.packageName, pid, 1).firstOrNull()
        if (exit != null) return exitReason(exit.reason, exit.description)
        delay(200)
    }
    return exitReason(null)
}

/** `ApplicationExitInfo.REASON_MEMORY_LIMITER`, which came after Android 17's first version. */
private const val MEMORY_LIMITER = 17

/** [reason] is an [ApplicationExitInfo] reason, or null when Android did not say. */
internal fun exitReason(reason: Int?, description: String? = null): String = when {
    reason == ApplicationExitInfo.REASON_LOW_MEMORY -> "Android ended it because the phone ran out of memory"
    // Android 17 ends an app that uses more than its share, and at first had no reason of its own for that.
    reason == MEMORY_LIMITER || description?.startsWith("MemoryLimiter") == true ->
        "Android ended it because it used more memory than this phone allows"
    reason == ApplicationExitInfo.REASON_CRASH_NATIVE -> "The speech library crashed"
    reason == ApplicationExitInfo.REASON_CRASH -> "The engine crashed"
    reason == ApplicationExitInfo.REASON_SIGNALED -> "The phone ended it, most often because memory ran out"
    reason == null -> "It ended without an answer, and Android did not say why"
    else -> "It ended without an answer (Android's reason $reason)"
}
