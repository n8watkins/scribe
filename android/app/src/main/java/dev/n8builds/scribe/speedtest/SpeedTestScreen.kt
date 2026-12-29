package dev.n8builds.scribe.speedtest

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import dev.n8builds.scribe.audio.Clip
import dev.n8builds.scribe.audio.Recording
import dev.n8builds.scribe.models.SpeechModel

interface SpeedTestActions {
    fun choose(model: SpeechModel, chosen: Boolean)
    fun choose(clip: Clip, chosen: Boolean)
    fun download(model: SpeechModel)
    fun delete(model: SpeechModel)
    fun delete(clip: Clip)
    fun record()
    fun stopRecording()
    fun run()
    fun stop()
    fun copyResults()
    fun clearResults()
}

/** A plain screen on purpose: Scribe's look on the phone is chosen later. */
@Composable
fun SpeedTestScreen(state: SpeedTestState, actions: SpeedTestActions) {
    val insets = WindowInsets.safeDrawing.asPaddingValues()
    Surface {
        LazyColumn(
            Modifier.fillMaxWidth(),
            contentPadding = PaddingValues(
                start = 16.dp,
                end = 16.dp,
                top = insets.calculateTopPadding() + 16.dp,
                bottom = insets.calculateBottomPadding() + 24.dp,
            ),
        ) {
            item {
                Text("Speed test", Modifier.semantics { heading() }, style = MaterialTheme.typography.headlineMedium)
                Text(
                    "Times speech models on this phone. The sound never leaves it.",
                    style = MaterialTheme.typography.bodyMedium,
                )
            }

            item { Title("Models") }
            items(state.models, key = { it.model.id }) { ModelItem(it, state, actions) }

            item { Title("Clips") }
            items(state.clips, key = { it.clip.id }) { ClipItem(it, state, actions) }
            item { RecordButton(state, actions) }

            item { RunPart(state, actions) }

            if (state.results.isNotEmpty()) {
                item { Title("Results") }
                item {
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Button(onClick = actions::copyResults) { Text("Copy results") }
                        TextButton(onClick = actions::clearResults, enabled = state.busy == null) { Text("Clear") }
                    }
                    Text(
                        "Copies the numbers, and the text of the two clips that come with the app. " +
                            "Nothing you recorded or said is in it.",
                        Modifier.padding(top = 4.dp),
                        style = MaterialTheme.typography.bodySmall,
                    )
                }
                items(state.results) { ResultItem(it) }
            }
        }
    }
}

@Composable
private fun Title(text: String) {
    Text(
        text,
        Modifier.padding(top = 24.dp, bottom = 4.dp).semantics { heading() },
        style = MaterialTheme.typography.titleLarge,
    )
}

@Composable
private fun ModelItem(row: ModelRow, state: SpeedTestState, actions: SpeedTestActions) {
    val downloading = (state.busy as? Busy.Downloading)?.takeIf { it.modelId == row.model.id }
    Choice(
        title = row.model.name,
        chosen = row.chosen,
        enabled = row.installed && state.busy == null,
        onChoose = { actions.choose(row.model, it) },
        details = listOf("${megabytes(row.model.bytes)}. ${row.model.about}", row.model.credit),
    ) {
        when {
            downloading != null -> TextButton(onClick = actions::stop) { Text("Stop") }
            row.installed -> TextButton(onClick = { actions.delete(row.model) }, enabled = state.busy == null) { Text("Delete") }
            else -> OutlinedButton(
                onClick = { actions.download(row.model) },
                enabled = state.busy == null && !state.isRecording,
            ) { Text("Download") }
        }
    }
    if (downloading != null) {
        LinearProgressIndicator(
            progress = { downloading.bytes.toFloat() / row.model.bytes },
            Modifier.fillMaxWidth().padding(top = 4.dp),
        )
        Text(
            "${megabytes(downloading.bytes)} of ${megabytes(row.model.bytes)}. Keep Scribe open.",
            Modifier.padding(vertical = 4.dp),
            style = MaterialTheme.typography.bodySmall,
        )
    }
}

@Composable
private fun ClipItem(row: ClipRow, state: SpeedTestState, actions: SpeedTestActions) {
    Choice(
        title = if (row.clip.bundled) row.clip.name else "${row.clip.name}, ${row.clip.seconds.toInt()} seconds",
        chosen = row.chosen,
        enabled = state.busy == null,
        onChoose = { actions.choose(row.clip, it) },
    ) {
        if (!row.clip.bundled) {
            TextButton(onClick = { actions.delete(row.clip) }, enabled = state.busy == null && !state.isRecording) { Text("Delete") }
        }
    }
}

/** A ticked or unticked row; the whole of it is the switch, except what [end] puts beside it. */
@Composable
private fun Choice(
    title: String,
    chosen: Boolean,
    enabled: Boolean,
    onChoose: (Boolean) -> Unit,
    details: List<String> = emptyList(),
    end: @Composable () -> Unit,
) {
    Row(
        Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Row(
            Modifier
                .weight(1f)
                .toggleable(value = chosen, enabled = enabled, role = Role.Checkbox, onValueChange = onChoose)
                .padding(vertical = 8.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Checkbox(checked = chosen, onCheckedChange = null, enabled = enabled)
            Column {
                Text(title, style = MaterialTheme.typography.bodyLarge)
                for (detail in details) Text(detail, style = MaterialTheme.typography.bodySmall)
            }
        }
        end()
    }
}

@Composable
private fun RecordButton(state: SpeedTestState, actions: SpeedTestActions) {
    val recording = state.recording
    if (recording is Recording.Running) {
        Button(onClick = actions::stopRecording) { Text("Stop recording (${recording.seconds} s)") }
    } else {
        OutlinedButton(onClick = actions::record, enabled = state.busy == null) { Text("Record a clip") }
        val problem = (recording as? Recording.Stopped)?.problem
        if (problem != null) Problem(problem)
    }
}

@Composable
private fun RunPart(state: SpeedTestState, actions: SpeedTestActions) {
    Spacer(Modifier.height(24.dp))
    val busy = state.busy
    if (busy is Busy.Running) {
        Text("Run ${busy.run} of ${busy.runs}: ${busy.modelName}, ${busy.clipName}", style = MaterialTheme.typography.bodyLarge)
        Text(stageWords(busy.stage), style = MaterialTheme.typography.bodyMedium)
        LinearProgressIndicator(Modifier.fillMaxWidth().padding(vertical = 8.dp))
        Text("Keep Scribe open: Android slows an app that is not on the screen.", style = MaterialTheme.typography.bodySmall)
        OutlinedButton(onClick = actions::stop, Modifier.padding(top = 8.dp)) { Text("Stop") }
    } else {
        Button(onClick = actions::run, Modifier.fillMaxWidth(), enabled = state.canRun) { Text("Run") }
        Text(
            when {
                state.models.none(ModelRow::installed) -> "Download a model first."
                state.runs == 0 -> "Tick at least one model and one clip."
                else -> "Runs each ticked model on each ticked clip, twice: with nothing loaded, then again."
            },
            Modifier.padding(top = 4.dp),
            style = MaterialTheme.typography.bodySmall,
        )
    }
    state.problem?.let { Problem(it) }
}

@Composable
private fun Problem(text: String) {
    Text(
        text,
        Modifier.padding(top = 8.dp),
        color = MaterialTheme.colorScheme.error,
        style = MaterialTheme.typography.bodyMedium,
    )
}

@Composable
private fun ResultItem(result: RunResult) {
    HorizontalDivider(Modifier.padding(vertical = 12.dp))
    Text(result.modelName, style = MaterialTheme.typography.titleMedium)
    Text("${result.clipName} (${seconds(result.clipSeconds)} of sound)", style = MaterialTheme.typography.bodyMedium)
    Spacer(Modifier.height(8.dp))
    when (val outcome = result.outcome) {
        is Outcome.Failed -> Problem("Failed. ${outcome.reason}.")
        is Outcome.Done -> {
            val m = outcome.measurement
            Fact("Cold", "${seconds(m.coldSeconds)}, of which ${seconds(m.loadSeconds)} to load the model")
            Fact("Warm", "${seconds(m.secondSeconds)}, ${timesFaster(result.clipSeconds, m.secondSeconds)}")
            Fact("Peak memory", memoryWords(m))
        }
    }
    Fact("Heat", heatWords(result))
    val text = (result.outcome as? Outcome.Done)?.measurement?.text
    if (text != null) {
        SelectionContainer {
            Text(
                text.ifEmpty { "(no text)" },
                Modifier.padding(top = 8.dp),
                style = MaterialTheme.typography.bodyMedium,
            )
        }
    }
}

@Composable
private fun Fact(name: String, value: String) {
    Row(Modifier.fillMaxWidth().padding(vertical = 2.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(name, Modifier.weight(0.3f), style = MaterialTheme.typography.labelLarge)
        Text(value, Modifier.weight(0.7f), style = MaterialTheme.typography.bodyMedium)
    }
}

private fun megabytes(bytes: Long) = "${bytes / 1_000_000} MB"

private fun stageWords(stage: Stage) = when (stage) {
    Stage.STARTING -> "Starting"
    Stage.LOADING -> "Loading the model"
    Stage.FIRST -> "First time"
    Stage.SECOND -> "Second time"
}
