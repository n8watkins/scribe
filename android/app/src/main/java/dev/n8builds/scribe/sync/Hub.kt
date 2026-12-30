package dev.n8builds.scribe.sync

import dev.n8builds.scribe.notes.Kind

/**
 * The place where notes and transcriptions of every device meet: `docs/HUB.md`, section 3.
 *
 * There is no code for the network yet, only this and a fake for the tests, so the app has none and hides what
 * needs one (`ScribeApp.hub`). What is here has the shape of the hub's one request, `POST /sync/v1`.
 */
fun interface Hub {
    /** Sends and fetches in one go. Safe to repeat. Throws [HubFailure]. */
    suspend fun sync(request: SyncRequest): SyncAnswer
}

/** Nothing was lost: whatever got no answer is sent again. */
sealed class HubFailure(message: String) : Exception(message) {
    /** 401: the key was taken away or never existed. Stop, and tell the owner. */
    class UnknownKey : HubFailure("The hub does not know this phone")

    /** 503: not set up, or its free amount for today is used up. Try later. */
    class NotNow : HubFailure("The hub is not available now")

    /** Cloudflare stopped the hub half way, and answered in its place. Send less at a time. */
    class TooMuch : HubFailure("The hub could not finish")

    class NoConnection(why: String) : HubFailure(why)
}

/** [after] is the cursor of the last answer, null at first. */
data class SyncRequest(val after: String?, val send: List<Outgoing>)

sealed interface Outgoing {
    val id: String

    /** An entry as it is now, whole. [base] is the revision the hub last gave for it, 0 for none. */
    data class Version(
        override val id: String,
        val base: Int,
        /** Not changed here, only sent once more because the hub asked to start over. */
        val again: Boolean,
        val kind: Kind,
        val text: String,
        val summary: String,
        val made: Long,
        val offset: Int?,
        val started: Long?,
        val stopped: Long?,
        val origin: String?,
        val savedBy: String?,
    ) : Outgoing

    /** Deleted by hand on this phone. */
    data class Removal(override val id: String) : Outgoing
}

/** An entry or a removal from the hub. */
sealed interface Incoming {
    val id: String

    data class Version(
        override val id: String,
        val rev: Int,
        val kind: Kind,
        val text: String,
        val summary: String,
        val made: Long,
        val offset: Int?,
        val started: Long?,
        val stopped: Long?,
        val origin: String?,
        val savedBy: String?,
        val copyOf: String?,
    ) : Incoming

    data class Removal(override val id: String) : Incoming
}

sealed interface SyncResult {
    val id: String

    data class Saved(override val id: String, val rev: Int) : SyncResult
    data class Settled(override val id: String, val entry: Incoming.Version, val copy: Incoming.Version?) : SyncResult
    data class Removed(override val id: String) : SyncResult
    data class Aged(override val id: String) : SyncResult
    data class Refused(override val id: String, val why: String) : SyncResult
}

data class SyncAnswer(
    val results: List<SyncResult>,
    /** This is not the database [SyncRequest.after] came from: send everything again. */
    val startOver: Boolean,
    val changes: List<Incoming>,
    val after: String,
    val more: Boolean,
)
