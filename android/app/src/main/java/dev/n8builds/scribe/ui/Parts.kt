package dev.n8builds.scribe.ui

import androidx.annotation.DrawableRes
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.n8builds.scribe.R
import dev.n8builds.scribe.models.SpeechModel

/** Text lines longer than this are hard to read on a tablet or a phone held sideways. */
val WIDEST = 640.dp

@Composable
fun Glyph(@DrawableRes icon: Int, name: String? = null, size: Dp = 20.dp) {
    Icon(painterResource(icon), name, Modifier.size(size))
}

/** The line at the top of every screen, below the phone's own. */
@Composable
fun TopLine(title: String, onBack: (() -> Unit)? = null, start: @Composable () -> Unit = {}, end: @Composable RowScope.() -> Unit = {}) {
    Row(
        Modifier
            .fillMaxWidth()
            .windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Top + WindowInsetsSides.Horizontal))
            .heightIn(min = 60.dp)
            .padding(start = if (onBack == null) 16.dp else 4.dp, end = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (onBack != null) IconButton(onBack) { Glyph(R.drawable.ic_arrow_left, "Back", 22.dp) }
        start()
        Text(
            title,
            Modifier.weight(1f).padding(vertical = 8.dp).semantics { heading() },
            style = MaterialTheme.typography.titleLarge,
        )
        end()
    }
}

@Composable
fun Section(text: String, modifier: Modifier = Modifier) {
    Text(
        text,
        modifier.padding(top = 20.dp, bottom = 8.dp).semantics { heading() },
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        style = MaterialTheme.typography.labelLarge,
    )
}

@Composable
fun Card(modifier: Modifier = Modifier, content: @Composable ColumnScope.() -> Unit) {
    Surface(
        modifier.fillMaxWidth().widthIn(max = WIDEST),
        shape = MaterialTheme.shapes.medium,
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        border = hairline(),
    ) {
        Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(4.dp), content = content)
    }
}

/** How far the download of [model] is, with its numbers. */
@Composable
fun DownloadProgress(model: SpeechModel, bytes: Long, modifier: Modifier = Modifier) {
    Column(modifier) {
        LinearProgressIndicator({ bytes.toFloat() / model.bytes }, Modifier.fillMaxWidth())
        Text(
            "${megabytes(bytes)} of ${megabytes(model.bytes)}. It goes on when you leave Scribe.",
            Modifier.padding(top = 6.dp),
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            style = MaterialTheme.typography.bodySmall,
        )
    }
}

@Composable
fun Question(title: String, text: String, yes: String, no: String = "Cancel", onYes: () -> Unit, onNo: () -> Unit, onDismiss: () -> Unit = onNo) {
    AlertDialog(
        onDismissRequest = onDismiss,
        // Never from one edge of the phone to the other.
        modifier = Modifier.padding(horizontal = 16.dp),
        title = { Text(title) },
        text = { Text(text) },
        confirmButton = { TextButton(onYes) { Text(yes) } },
        dismissButton = { TextButton(onNo) { Text(no) } },
        containerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
    )
}

fun megabytes(bytes: Long): String = "${bytes / 1_000_000} MB"
