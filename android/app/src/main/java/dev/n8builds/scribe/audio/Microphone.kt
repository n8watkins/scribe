package dev.n8builds.scribe.audio

import android.annotation.SuppressLint
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import android.util.Log
import java.io.File
import java.io.IOException
import kotlin.math.abs

/** What the app's one microphone is doing. */
sealed interface Recording {
    data object Idle : Recording

    data class Running(
        val seconds: Int,
        /** How loud the last tenth of a second was, from 0 to 1. */
        val level: Float = 0f,
        /** On the clock of `SystemClock.elapsedRealtime`, for the time in the widget and the notification. */
        val startedAt: Long = 0,
        /** The note it becomes, or null for a clip of the speed test. */
        val noteId: String? = null,
    ) : Recording

    /** Stopped, with [problem] in plain words when something was wrong. What was recorded is kept either way. */
    data class Stopped(val problem: String?) : Recording
}

/** How a recording ended. [silent] when not one sound was heard. */
data class Heard(val problem: String?, val silent: Boolean = false)

/** One recording, from the microphone into a file, for as long as nobody calls [stop]. */
class Microphone {
    @Volatile
    private var stopping = false

    fun stop() {
        stopping = true
    }

    /**
     * Blocks until [stop]. The microphone is on before [open] is asked for the file, so that no word is lost while
     * the phone makes one. The sound goes to the disk as it is spoken ([WavWriter]).
     */
    @SuppressLint("MissingPermission") // The service checks it; without it AudioRecord fails and says so here.
    fun record(open: () -> File, onSound: (samples: Long, level: Float) -> Unit): Heard {
        val microphone = try {
            AudioRecord(
                // Meant for speech recognition: no effects that are made for phone calls.
                MediaRecorder.AudioSource.VOICE_RECOGNITION,
                SAMPLE_RATE,
                AudioFormat.CHANNEL_IN_MONO,
                AudioFormat.ENCODING_PCM_16BIT,
                // Room for seconds, for when the phone's storage is slow to answer.
                maxOf(
                    AudioRecord.getMinBufferSize(SAMPLE_RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT),
                    SAMPLE_RATE * 2 * BUFFER_SECONDS,
                ),
            )
        } catch (e: IllegalArgumentException) {
            Log.w(TAG, "No microphone", e)
            return Heard("This phone does not record in the way the speech models need.")
        }
        try {
            if (microphone.state != AudioRecord.STATE_INITIALIZED) return Heard("The microphone could not be opened.")
            microphone.startRecording()
            var loudest = 0
            WavWriter(open()).use { wav ->
                val buffer = ShortArray(SAMPLE_RATE / 10)
                fun write(read: Int) {
                    wav.write(buffer, read)
                    var peak = 0
                    for (i in 0 until read) peak = maxOf(peak, abs(buffer[i].toInt()))
                    loudest = maxOf(loudest, peak)
                    onSound(wav.samples, peak / 32768f)
                }
                while (!stopping) {
                    val read = microphone.read(buffer, 0, buffer.size)
                    if (read < 0) return Heard("The microphone stopped by itself (error $read). What was said until then is here.")
                    write(read)
                }
                // The last word may still be in the phone's buffer.
                for (i in 0 until BUFFER_SECONDS * 10) {
                    val read = microphone.read(buffer, 0, buffer.size, AudioRecord.READ_NON_BLOCKING)
                    if (read <= 0) break
                    write(read)
                }
            }
            // Android gives an app silence, not an error, while it may not listen.
            return if (loudest == 0) Heard(SILENT, silent = true) else Heard(null)
        } catch (e: IllegalStateException) {
            Log.w(TAG, "The microphone did not start", e)
            return Heard("The microphone could not be started.")
        } catch (e: IOException) {
            Log.w(TAG, "The recording could not be saved", e)
            return Heard("The recording could not be saved to its end. Is the phone full?")
        } finally {
            microphone.release()
        }
    }

    private companion object {
        const val TAG = "Microphone"
        const val BUFFER_SECONDS = 5
        const val SILENT = "This recording is silent. Is the microphone turned off, or did another app use it?"
    }
}
