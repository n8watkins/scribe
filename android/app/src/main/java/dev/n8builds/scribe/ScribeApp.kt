package dev.n8builds.scribe

import android.app.Application
import dev.n8builds.scribe.audio.ClipStore
import dev.n8builds.scribe.models.ModelStore
import java.io.File

/** What the parts of the app share. Also made in the speech engine's process, so it does no work of its own. */
class ScribeApp : Application() {
    val clips by lazy { ClipStore(assets, File(filesDir, "recordings")) }
    val models by lazy { ModelStore(File(filesDir, "models")) }
}
