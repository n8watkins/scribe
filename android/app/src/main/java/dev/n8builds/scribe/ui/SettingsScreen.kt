package dev.n8builds.scribe.ui

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import dev.n8builds.scribe.R
import dev.n8builds.scribe.SOUND_AGES
import dev.n8builds.scribe.models.Downloads
import dev.n8builds.scribe.models.SPEECH_MODELS
import dev.n8builds.scribe.models.SpeechModel

data class SettingsState(
    val model: SpeechModel,
    val installed: Set<String> = emptySet(),
    val download: Downloads.State = Downloads.State.Idle,
    val soundDays: Int? = 30,
    val soundBytes: Long = 0,
    /** A shorter time was picked that deletes sound at once, and waits for a yes. */
    val soundQuestion: SoundQuestion? = null,
    val version: String = "",
)

data class SoundQuestion(val days: Int, val notes: Int)

interface SettingsActions {
    fun back()
    fun choose(model: SpeechModel)
    fun download(model: SpeechModel)
    fun stopDownload()
    fun delete(model: SpeechModel)
    fun keepSound(days: Int?)
    fun answerSoundQuestion(yes: Boolean)
    fun addWidget()
    fun openSpeedTest()
    fun openAbout()
}

@Composable
private fun Page(title: String, onBack: () -> Unit, content: @Composable ColumnScope.() -> Unit) {
    Column(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background)) {
        TopLine(title, onBack)
        Column(
            Modifier
                .fillMaxSize()
                .verticalScroll(rememberScrollState())
                .windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Bottom + WindowInsetsSides.Horizontal))
                .padding(start = 16.dp, end = 16.dp, bottom = 32.dp),
            content = content,
        )
    }
}

@Composable
fun SettingsScreen(state: SettingsState, actions: SettingsActions) {
    var deleting by rememberSaveable { mutableStateOf<String?>(null) }
    Page("Settings", actions::back) {
        Section("Speech to text")
        Explain("The model turns what you say into text, on this phone and without the internet.")
        Group(Modifier.selectableGroup()) {
            SPEECH_MODELS.forEachIndexed { index, model ->
                if (index > 0) HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
                ModelRow(model, state, actions) { deleting = model.id }
            }
        }

        Section("Keep the sound for")
        val taken = if (state.soundBytes < 1_000_000) "" else " The sound now takes ${megabytes(state.soundBytes)}."
        Explain("The text is kept for good.$taken")
        Group(Modifier.selectableGroup()) {
            for (days in SOUND_AGES) Choice(age(days), days == state.soundDays) { actions.keepSound(days) }
        }

        Section("More")
        Group {
            Link("Add the widget to the home screen", actions::addWidget)
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            Link("Speed test", actions::openSpeedTest)
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            Link("About Scribe", actions::openAbout)
        }
    }

    SPEECH_MODELS.firstOrNull { it.id == deleting }?.let { model ->
        Question(
            "Delete ${model.name}?",
            "This frees ${megabytes(model.bytes)}. You can download it again.",
            "Delete",
            onYes = {
                deleting = null
                actions.delete(model)
            },
            onNo = { deleting = null },
        )
    }
    state.soundQuestion?.let {
        Question(
            "Delete older sound?",
            "${if (it.notes == 1) "1 note is" else "${it.notes} notes are"} older than ${age(it.days)}. " +
                "The sound is deleted now, and the text stays.",
            "Delete the sound",
            onYes = { actions.answerSoundQuestion(true) },
            onNo = { actions.answerSoundQuestion(false) },
        )
    }
}

private fun age(days: Int?): String = when (days) {
    null -> "Forever"
    365 -> "1 year"
    else -> "$days days"
}

@Composable
private fun Explain(text: String) {
    Text(
        text,
        Modifier.padding(bottom = 10.dp),
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        style = MaterialTheme.typography.bodyMedium,
    )
}

/** Rows that belong together, on one card. */
@Composable
private fun Group(modifier: Modifier = Modifier, content: @Composable ColumnScope.() -> Unit) {
    Surface(
        Modifier.fillMaxWidth().widthIn(max = WIDEST),
        shape = MaterialTheme.shapes.medium,
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        border = hairline(),
    ) { Column(modifier, content = content) }
}

@Composable
private fun ModelRow(model: SpeechModel, state: SettingsState, actions: SettingsActions, onDelete: () -> Unit) {
    val downloading = (state.download as? Downloads.State.Running)?.takeIf { it.model == model }
    val chosen = model == state.model
    Column(Modifier.padding(bottom = 10.dp)) {
        Row(
            Modifier
                .fillMaxWidth()
                .selectable(chosen, role = Role.RadioButton) { actions.choose(model) }
                .padding(start = 14.dp, end = 14.dp, top = 12.dp),
            Arrangement.spacedBy(12.dp),
        ) {
            RadioButton(chosen, null, Modifier.padding(top = 2.dp))
            Column {
                Text(model.name, style = MaterialTheme.typography.bodyLarge)
                Text(
                    model.about,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    style = MaterialTheme.typography.bodyMedium,
                )
            }
        }
        Column(Modifier.padding(start = 46.dp, end = 14.dp)) {
            when {
                downloading != null -> {
                    DownloadProgress(model, downloading.bytes, Modifier.padding(top = 10.dp))
                    TextButton(actions::stopDownload) { Text("Stop") }
                }
                model.id in state.installed -> Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(
                        "On this phone, ${megabytes(model.bytes)}",
                        Modifier.weight(1f),
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        style = MaterialTheme.typography.bodySmall,
                    )
                    TextButton(onDelete, Modifier.semantics { contentDescription = "Delete ${model.name}" }) { Text("Delete") }
                }
                else -> OutlinedButton(
                    { actions.download(model) },
                    Modifier.padding(top = 6.dp).semantics { contentDescription = "Download ${model.name}, ${megabytes(model.bytes)}" },
                    enabled = state.download !is Downloads.State.Running,
                ) { Text("Download ${megabytes(model.bytes)}") }
            }
            val failed = state.download as? Downloads.State.Failed
            if (failed?.model == model) {
                Text(failed.problem, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodyMedium)
            }
        }
    }
}

@Composable
private fun Choice(text: String, chosen: Boolean, onChoose: () -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .selectable(chosen, role = Role.RadioButton, onClick = onChoose)
            .heightIn(min = 48.dp)
            .padding(horizontal = 14.dp, vertical = 8.dp),
        Arrangement.spacedBy(12.dp),
        Alignment.CenterVertically,
    ) {
        RadioButton(chosen, null)
        Text(text, style = MaterialTheme.typography.bodyLarge)
    }
}

@Composable
private fun Link(text: String, onClick: () -> Unit) {
    Text(
        text,
        Modifier.fillMaxWidth().clickable(role = Role.Button, onClick = onClick).padding(horizontal = 16.dp, vertical = 16.dp),
        style = MaterialTheme.typography.bodyLarge,
    )
}

@Composable
fun AboutScreen(version: String, onBack: () -> Unit) {
    Page("About Scribe", onBack) {
        Row(
            Modifier.padding(vertical = 12.dp),
            Arrangement.spacedBy(14.dp),
            Alignment.CenterVertically,
        ) {
            Image(painterResource(R.mipmap.ic_launcher_foreground), null, Modifier.size(56.dp))
            Column {
                Text("Scribe for Android", style = MaterialTheme.typography.titleMedium)
                Text("Version $version", color = MaterialTheme.colorScheme.onSurfaceVariant, style = MaterialTheme.typography.bodyMedium)
            }
        }
        Section("Your notes stay here")
        Paragraph(
            "What you say is recorded, turned into text and kept on this phone. " +
                "Scribe uses the internet for one thing: downloading a speech model when you ask for it.",
        )
        Paragraph("There is no copy anywhere else yet. If you remove Scribe from this phone, your recordings and their text are gone.")
        Section("Made with")
        for ((name, license) in MADE_WITH) {
            Paragraph("$name. $license")
        }
        Section("Speech models")
        for (model in SPEECH_MODELS) Paragraph("${model.name}. ${model.credit}")
    }
}

private val MADE_WITH = listOf(
    "sherpa-onnx, by the k2-fsa project" to "Apache License 2.0, github.com/k2-fsa/sherpa-onnx",
    "ONNX Runtime, by Microsoft" to "MIT License, github.com/microsoft/onnxruntime",
    "Kotlin and Kotlin coroutines, by JetBrains" to "Apache License 2.0, kotlinlang.org",
    "AndroidX and Jetpack Compose, by the Android Open Source Project" to "Apache License 2.0, developer.android.com/jetpack",
    "Icons by Lucide" to "ISC License, lucide.dev",
)

@Composable
private fun Paragraph(text: String) {
    Text(text, Modifier.widthIn(max = WIDEST).padding(bottom = 10.dp), style = MaterialTheme.typography.bodyMedium)
}
