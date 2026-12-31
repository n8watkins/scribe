package dev.n8builds.scribe

import android.content.SharedPreferences
import androidx.core.content.edit
import dev.n8builds.scribe.models.DEFAULT_MODEL
import dev.n8builds.scribe.models.SPEECH_MODELS
import dev.n8builds.scribe.models.SpeechModel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

/** The choices of the PC app, in days. Null is for good. */
val SOUND_AGES: List<Int?> = listOf(7, 30, 90, 365, null)

/** What the owner chose. */
class Settings(private val saved: SharedPreferences) {
    private val mutableModel = MutableStateFlow(readModel())
    private val mutableSoundDays = MutableStateFlow(readSoundDays())

    /** Writes the notes. Until one is picked it is [DEFAULT_MODEL], also when an update changes which one that is. */
    val model: StateFlow<SpeechModel> = mutableModel.asStateFlow()

    /** How long the sound of a note is kept once it has its text. The text stays for good. */
    val soundDays: StateFlow<Int?> = mutableSoundDays.asStateFlow()

    fun setModel(model: SpeechModel) {
        saved.edit { putString(MODEL, model.id) }
        mutableModel.value = model
    }

    fun setSoundDays(days: Int?) {
        saved.edit { putInt(SOUND_DAYS, days ?: FOR_GOOD) }
        mutableSoundDays.value = days
    }

    private fun readModel(): SpeechModel {
        val id = saved.getString(MODEL, null)
        return SPEECH_MODELS.firstOrNull { it.id == id } ?: SPEECH_MODELS.single { it.id == DEFAULT_MODEL }
    }

    private fun readSoundDays(): Int? = saved.getInt(SOUND_DAYS, DEFAULT_SOUND_DAYS).takeIf { it != FOR_GOOD }

    private companion object {
        const val MODEL = "model"
        const val SOUND_DAYS = "sound_days"
        const val FOR_GOOD = 0
        const val DEFAULT_SOUND_DAYS = 30
    }
}
