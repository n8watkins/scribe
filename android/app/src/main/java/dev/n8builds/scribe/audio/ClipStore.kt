package dev.n8builds.scribe.audio

import android.content.res.AssetManager
import java.io.File
import java.time.LocalDateTime
import java.time.format.DateTimeFormatter

/** A piece of speech to transcribe. [id] is all another process needs to open it. */
data class Clip(val id: String, val name: String, val seconds: Double, val bundled: Boolean)

/** The clips that come with the app, and the recordings made on this phone. Recordings never leave the app's folder. */
class ClipStore(private val assets: AssetManager, private val recordings: File) {

    fun all(): List<Clip> = BUNDLED + recorded()

    fun samples(id: String): FloatArray =
        if (id.startsWith(BUNDLED_FOLDER)) {
            assets.open(id).use(::readWav)
        } else {
            recording(id).inputStream().use(::readWav)
        }

    fun newRecording(now: LocalDateTime = LocalDateTime.now()): File {
        recordings.mkdirs()
        return File(recordings, "recording-" + now.format(DateTimeFormatter.ofPattern("yyyyMMdd-HHmmss")) + ".wav")
    }

    fun delete(clip: Clip) {
        if (!clip.bundled) recording(clip.id).delete()
    }

    private fun recorded(): List<Clip> = recordings.listFiles { file -> file.name.endsWith(".wav") }.orEmpty()
        .sortedBy(File::getName)
        .mapIndexed { index, file ->
            Clip(file.name, "My recording ${index + 1}", secondsOf(file), bundled = false)
        }

    private fun secondsOf(file: File) = (file.length() - 44).coerceAtLeast(0) / 2.0 / SAMPLE_RATE

    private fun recording(id: String): File {
        require(id == File(id).name) { "Not a recording: $id" }
        return File(recordings, id)
    }

    private companion object {
        const val BUNDLED_FOLDER = "clips/"

        // Sources and licenses: android/README.md, "The test clips".
        val BUNDLED = listOf(
            Clip("clips/kennedy-11s.wav", "Speech, 11 seconds", 11.0, bundled = true),
            Clip("clips/gettysburg-60s.wav", "Audiobook, 60 seconds", 59.85, bundled = true),
        )
    }
}
