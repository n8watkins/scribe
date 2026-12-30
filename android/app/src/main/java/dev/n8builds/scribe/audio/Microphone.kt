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
        /** The entry it becomes, or null for a clip of the speed test. */
        val noteId: String? = null,
        /** It becomes a note and not a transcription, because the owner said so. */
        val isNote: Boolean = false,
        /** Android gives it silence, because a call or another app has the microphone. */
        val silenced: Boolean = false,
    ) : Recording

    /** Stopped, with [problem] in plain words when something was wrong. What was recorded is kept either way. */
    data class Stopped(val problem: String?) : Recording
}

/** How a recording ended. [silent] when not one sound was heard. */
data class Heard(val problem: String?, val silent: Boolean = false)

/**
 * One recording, from the microphone into a file, for as long as nobody calls [stop].
 *
 * It goes on through a phone call and through another app that takes the microphone: Android gives it silence for
 * that time and the sound again afterwards (developer.android.com/media/platform/sharing-audio-input).
 */
class Microphone(
    private val retryMillis: Long = 500,
    private val isSilenced: (AudioRecord) -> Boolean = ::askAndroid,
) {
    @Volatile
    private var stopping = false

    fun stop() {
        stopping = true
    }

    /**
     * Blocks until [stop]. The microphone is on before [open] is asked for the file, so that no word is lost while
     * the phone makes one. The sound goes to the disk as it is spoken ([WavWriter]).
     */
    fun record(open: () -> File, onSound: (samples: Long, level: Float, silenced: Boolean) -> Unit): Heard {
        var microphone: AudioRecord? = start() ?: return Heard("The microphone could not be opened.")
        try {
            var loudest = 0
            var silencedSamples = 0L
            var interruptions = 0
            WavWriter(open()).use { wav ->
                val buffer = ShortArray(SAMPLE_RATE / 10)
                var silenced = false
                var nextLook = 0L
                fun write(read: Int) {
                    wav.write(buffer, read)
                    var peak = 0
                    for (i in 0 until read) peak = maxOf(peak, abs(buffer[i].toInt()))
                    loudest = maxOf(loudest, peak)
                    if (silenced) silencedSamples += read
                    onSound(wav.samples, peak / 32768f, silenced)
                }
                var failures = 0
                while (!stopping) {
                    val current = microphone
                    val read = current?.read(buffer, 0, buffer.size) ?: AudioRecord.ERROR_DEAD_OBJECT
                    if (current != null && read >= 0) {
                        failures = 0
                        // About once a second.
                        if (wav.samples >= nextLook) {
                            silenced = isSilenced(current)
                            nextLook = wav.samples + SAMPLE_RATE
                        }
                        write(read)
                        continue
                    }
                    // The phone's sound system started again, for example. A new microphone goes on in the same file.
                    Log.w(TAG, "The microphone stopped by itself: $read")
                    current?.release()
                    microphone = null
                    if (failures == 0) interruptions++
                    if (++failures > MOST_FAILURES) return Heard("The microphone stopped by itself. What was said until then is here.")
                    Thread.sleep(retryMillis)
                    microphone = start()
                }
                // The last word may still be in the phone's buffer.
                for (i in 0 until BUFFER_SECONDS * 10) {
                    val read = microphone?.read(buffer, 0, buffer.size, AudioRecord.READ_NON_BLOCKING) ?: break
                    if (read <= 0) break
                    write(read)
                }
            }
            // Android gives an app silence, not an error, while it may not listen.
            if (loudest == 0) return Heard(SILENT, silent = true)
            return Heard(remark(silencedSamples / SAMPLE_RATE, interruptions))
        } catch (e: IOException) {
            Log.w(TAG, "The recording could not be saved", e)
            return Heard("The recording could not be saved to its end. Is the phone full?")
        } finally {
            microphone?.release()
        }
    }

    /** A microphone that is on, or null. */
    @SuppressLint("MissingPermission") // The service checks it; without it AudioRecord fails and says so here.
    private fun start(): AudioRecord? {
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
            return null
        }
        try {
            if (microphone.state == AudioRecord.STATE_INITIALIZED) {
                microphone.startRecording()
                return microphone
            }
        } catch (e: IllegalStateException) {
            Log.w(TAG, "The microphone did not start", e)
        }
        microphone.release()
        return null
    }

    internal companion object {
        private const val TAG = "Microphone"
        private const val BUFFER_SECONDS = 5

        /** In a row. With the time between them that is ten seconds. */
        const val MOST_FAILURES = 20
        private const val SILENT = "This recording is silent. Is the microphone turned off, or did another app use it?"

        /** Only for a line on the screen, so whatever goes wrong with the question, the recording goes on. */
        private fun askAndroid(microphone: AudioRecord): Boolean = try {
            microphone.activeRecordingConfiguration?.isClientSilenced == true
        } catch (e: RuntimeException) {
            Log.w(TAG, "Android did not say whether it silences the microphone", e)
            false
        }

        private fun remark(silencedSeconds: Long, interruptions: Int): String? {
            val length = when {
                silencedSeconds == 1L -> "1 second"
                silencedSeconds < 90 -> "$silencedSeconds seconds"
                else -> "${(silencedSeconds + 30) / 60} minutes"
            }
            return listOfNotNull(
                "About $length of this is silent, because a call or another app had the microphone.".takeIf { silencedSeconds > 0 },
                "The microphone stopped for a moment, so a few words may be missing.".takeIf { interruptions > 0 },
            ).joinToString(" ").ifEmpty { null }
        }
    }
}
