package dev.n8builds.scribe.audio

import android.content.Context
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.media.MediaPlayer
import android.util.Log
import java.io.File
import java.io.IOException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

/** In seconds. */
data class Playback(val noteId: String, val playing: Boolean, val position: Float, val length: Float)

/** Plays the sound of one note at a time, while the app is on the screen. Main thread only. */
class Player(context: Context, private val scope: CoroutineScope) {
    private val audio = context.getSystemService(AudioManager::class.java)
    private val attributes = AudioAttributes.Builder()
        .setUsage(AudioAttributes.USAGE_MEDIA)
        .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
        .build()

    /** Music pauses while a note is played, and the note while somebody calls. */
    private val focus = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT)
        .setAudioAttributes(attributes)
        .setOnAudioFocusChangeListener { if (it < 0) pause() }
        .build()

    private var player: MediaPlayer? = null
    private var ticking: Job? = null

    private val mutableState = MutableStateFlow<Playback?>(null)
    val state: StateFlow<Playback?> = mutableState.asStateFlow()

    /** Returns whether the phone could play it. */
    fun playOrPause(noteId: String, sound: File): Boolean {
        if (state.value?.noteId == noteId && player?.isPlaying == true) {
            pause()
            return true
        }
        return open(noteId, sound).also { if (it) play() }
    }

    /** Ready to play from its start, or as it is when it is open already. Returns whether the phone can play it. */
    fun open(noteId: String, sound: File): Boolean {
        if (state.value?.noteId == noteId) return true
        close()
        val opened = MediaPlayer()
        try {
            opened.setAudioAttributes(attributes)
            opened.setDataSource(sound.path)
            // At once, because a plain file of this phone needs no waiting.
            opened.prepare()
        } catch (e: IOException) {
            Log.w("Player", "The sound can't be played", e)
            opened.release()
            return false
        }
        opened.setOnCompletionListener {
            stopTicking()
            it.seekTo(0)
            show(playing = false, position = 0)
        }
        player = opened
        mutableState.value = Playback(noteId, false, 0f, opened.duration / 1000f)
        return true
    }

    private fun play() {
        val player = player ?: return
        // Refused during a phone call.
        if (audio.requestAudioFocus(focus) != AudioManager.AUDIOFOCUS_REQUEST_GRANTED) return
        player.start()
        show(playing = true)
        ticking?.cancel()
        ticking = scope.launch {
            while (isActive) {
                delay(100)
                show(playing = true)
            }
        }
    }

    fun pause() {
        val player = player ?: return
        if (!player.isPlaying) return
        player.pause()
        stopTicking()
        show(playing = false)
    }

    fun seek(seconds: Float) {
        val player = player ?: return
        player.seekTo((seconds * 1000).toLong(), MediaPlayer.SEEK_CLOSEST)
        show(playing = player.isPlaying, position = (seconds * 1000).toInt())
    }

    private fun show(playing: Boolean, position: Int = player?.currentPosition ?: 0) {
        mutableState.value = state.value?.copy(playing = playing, position = position / 1000f)
    }

    private fun stopTicking() {
        ticking?.cancel()
        ticking = null
        audio.abandonAudioFocusRequest(focus)
    }

    fun close() {
        stopTicking()
        player?.release()
        player = null
        mutableState.value = null
    }
}
