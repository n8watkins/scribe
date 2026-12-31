package dev.n8builds.scribe.models

import android.util.Log
import java.io.IOException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

/** Which models are here and how the one download at a time is going, for every screen that shows it. */
class Downloads(
    private val store: ModelStore,
    /** Held while a model is loaded, so that it isn't deleted under it. */
    private val inUse: Mutex,
) {
    sealed interface State {
        data object Idle : State
        data class Running(val model: SpeechModel, val bytes: Long) : State

        /** [problem] is in plain words. What has arrived is kept for the next try. */
        data class Failed(val model: SpeechModel, val problem: String) : State
    }

    private val mutableState = MutableStateFlow<State>(State.Idle)
    val state: StateFlow<State> = mutableState.asStateFlow()

    private val mutableInstalled = MutableStateFlow(installedNow())

    /** The ids of the models that are here, whole. */
    val installed: StateFlow<Set<String>> = mutableInstalled.asStateFlow()

    private fun installedNow() = SPEECH_MODELS.filter(store::isInstalled).map(SpeechModel::id).toSet()

    /** Returns when it is here, has failed or was cancelled. */
    suspend fun download(model: SpeechModel) {
        mutableState.value = State.Running(model, 0)
        var end: State = State.Idle
        try {
            withContext(Dispatchers.IO) {
                var shown = 0L
                store.download(model) { bytes ->
                    ensureActive()
                    if (bytes - shown >= STEP_BYTES || bytes < shown) {
                        shown = bytes
                        mutableState.value = State.Running(model, bytes)
                    }
                }
            }
        } catch (e: IOException) {
            Log.w("Downloads", "The download failed", e)
            val reason = e.message ?: "The connection was lost"
            end = State.Failed(model, "${model.name} was not downloaded. $reason. Download again to carry on.")
        } finally {
            mutableInstalled.value = installedNow()
            mutableState.value = end
        }
    }

    suspend fun delete(model: SpeechModel) = inUse.withLock {
        withContext(Dispatchers.IO) { store.delete(model) }
        mutableInstalled.value = installedNow()
    }

    private companion object {
        const val STEP_BYTES = 1_000_000L
    }
}
