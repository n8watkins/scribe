package dev.n8builds.scribe.sync

import dev.n8builds.scribe.notes.NoteStore
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

/**
 * Brings this phone and the hub to the same state: "One round" in `docs/HUB.md`, section 8.
 *
 * When to do so (a few seconds after a change, at the start, every few minutes while the app is open, and longer
 * pauses after failures) belongs to the change that adds the network, because it depends on it.
 */
class Sync(private val store: NoteStore, private val hub: Hub) {
    private val oneAtATime = Mutex()
    private var atOnce = MOST_AT_ONCE

    /** Goes on until nothing is left on either side. Throws [HubFailure]; what was done until then is kept. */
    suspend fun run() = oneAtATime.withLock {
        do {
            val batch = withContext(Dispatchers.IO) { store.toSend(atOnce) }
            val answer = try {
                hub.sync(SyncRequest(batch.after, batch.entries))
            } catch (e: HubFailure.TooMuch) {
                atOnce = (atOnce / 2).coerceAtLeast(1)
                throw e
            }
            val left = withContext(Dispatchers.IO) { store.apply(batch, answer) }
        } while (answer.more || left)
    }

    private companion object {
        /** The hub takes no more in one request. */
        const val MOST_AT_ONCE = 50
    }
}
