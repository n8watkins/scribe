use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::Instant,
};

use serde::Serialize;
use uuid::Uuid;

use crate::{
    core::Core,
    error::CommandError,
    model_manager,
    whisper::{self, WhisperRequest},
};

/// Formats recent whisper-cli builds decode on their own; everything else
/// (video containers, m4a, ...) is converted with ffmpeg first.
pub const WHISPER_NATIVE_EXTENSIONS: &[&str] = &["wav", "mp3", "flac", "ogg"];

/// The video formats offered when choosing a file: ffmpeg takes the sound out
/// of each with the command below. ffmpeg reads more than this list and
/// [`CONVERTED_AUDIO_EXTENSIONS`], so a typed path of any type is still tried.
pub const CONVERTED_VIDEO_EXTENSIONS: &[&str] = &[
    "mp4", "m4v", "mov", "mkv", "webm", "avi", "wmv", "asf", "mpg", "mpeg", "ts", "mts", "m2ts",
    "3gp", "3g2", "flv", "f4v", "ogv", "vob",
];

/// The audio formats offered beside whisper-cli's own, converted by ffmpeg.
pub const CONVERTED_AUDIO_EXTENSIONS: &[&str] = &[
    "m4a", "m4b", "m4r", "aac", "wma", "opus", "oga", "aiff", "aif", "aifc", "amr", "mka", "weba",
    "ac3", "caf", "mp2", "mpga", "wv",
];

/// Every extension offered when choosing a file to transcribe, lower case and
/// without the dot.
pub fn media_extensions() -> impl Iterator<Item = &'static str> {
    WHISPER_NATIVE_EXTENSIONS
        .iter()
        .chain(CONVERTED_AUDIO_EXTENSIONS)
        .chain(CONVERTED_VIDEO_EXTENSIONS)
        .copied()
}

/// Whether `path` is named as one of [`media_extensions`]. The name only: the
/// file is not opened.
pub fn is_known_media(path: &Path) -> bool {
    path.extension().is_some_and(|extension| {
        let extension = extension.to_string_lossy().to_ascii_lowercase();
        media_extensions().any(|known| known == extension)
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscribeFileResult {
    pub text: String,
    /// Known only when the audio fed to whisper-cli is a WAV (the source
    /// itself, or the ffmpeg conversion output).
    pub duration_ms: Option<u64>,
    pub latency_ms: u32,
}

/// Transcribes a user-provided audio/video file with whisper-cli directly
/// (never the warm server, which is tuned for short dictation segments).
/// Long files are expected; the caller runs this on a worker thread.
pub fn transcribe_file(core: &Core, path: &str) -> Result<TranscribeFileResult, CommandError> {
    let source = typed_path(path);
    if !source.is_file() {
        return Err(CommandError::new(
            "file_not_found",
            format!(
                "No file found at {}. Check the path and try again.",
                source.display()
            ),
        ));
    }

    let state = core.backend();
    let (settings, model_id, model_path) = {
        let db = state.db()?;
        let settings = db.get_settings()?;
        let (model_id, model_path) = model_manager::selected_model_path(core.host().as_ref(), &db)?;
        (settings, model_id, model_path)
    };

    let work_dir = work_dir(&core.backend().dirs().cache_dir)?;
    let started = Instant::now();

    // Owns the converted temp WAV (when one exists) for the whole
    // transcription; Drop removes it on every exit path.
    let converted = if needs_ffmpeg(&source) {
        Some(convert_with_ffmpeg(&source, &work_dir)?)
    } else {
        None
    };
    let input_path = converted
        .as_ref()
        .map(|temp| temp.path.clone())
        .unwrap_or_else(|| source.clone());
    let duration_ms = wav_duration_ms(&input_path);

    let request = WhisperRequest::for_settings(&model_id, model_path, input_path, &settings);
    let output_prefix = work_dir.join(format!("file-{}", Uuid::new_v4().simple()));
    // A one-off whisper-cli run loads its own copy of the model, so the
    // resident one is unloaded first: never two models in memory.
    let transcription = core.warm_transcriber().run_exclusive(|| {
        whisper::transcribe_with_output_prefix(core.host().as_ref(), &request, &output_prefix)
    })?;
    drop(converted);

    Ok(TranscribeFileResult {
        text: transcription.text,
        duration_ms,
        latency_ms: started.elapsed().as_millis().min(u32::MAX as u128) as u32,
    })
}

/// Writes `text` to `<source>.txt` (extension appended, so the source can
/// never be overwritten; an earlier output artifact can). Returns the path
/// written.
pub fn save_text_file(path: &str, text: &str) -> Result<String, CommandError> {
    let source = typed_path(path);
    let target = text_target_for_source(&source)?;
    fs::write(&target, text).map_err(|error| {
        CommandError::new(
            "save_text_failed",
            format!("Could not write {}. {}", target.display(), error),
        )
    })?;
    Ok(target.to_string_lossy().into_owned())
}

/// The path as the user typed or pasted it: spaces around it trimmed, and one
/// pair of double quotes around it dropped (Windows Explorer's "Copy as path"
/// adds them), then spaces inside those quotes trimmed too.
pub fn typed_path(path: &str) -> PathBuf {
    let path = path.trim();
    let path = path
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .map_or(path, str::trim);
    PathBuf::from(path)
}

fn text_target_for_source(source: &Path) -> Result<PathBuf, CommandError> {
    let mut file_name = source
        .file_name()
        .ok_or_else(|| {
            CommandError::new(
                "save_text_failed",
                format!("{} is not a file path.", source.display()),
            )
        })?
        .to_os_string();
    file_name.push(".txt");
    Ok(source.with_file_name(file_name))
}

fn needs_ffmpeg(source: &Path) -> bool {
    let extension = source
        .extension()
        .map(|extension| extension.to_string_lossy().to_ascii_lowercase());
    !matches!(
        extension.as_deref(),
        Some(extension) if WHISPER_NATIVE_EXTENSIONS.contains(&extension)
    )
}

fn convert_with_ffmpeg(source: &Path, work_dir: &Path) -> Result<TempFile, CommandError> {
    let target = TempFile {
        path: work_dir.join(format!("ffmpeg-{}.wav", Uuid::new_v4().simple())),
    };

    let mut command = Command::new("ffmpeg");
    command
        .arg("-y")
        .arg("-i")
        .arg(source)
        .args(["-vn", "-ar", "16000", "-ac", "1", "-f", "wav"])
        .arg(&target.path);
    whisper::suppress_console_window(&mut command);

    let output = command.output().map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            CommandError::new(
                "ffmpeg_required",
                "This file format needs ffmpeg to decode. Install ffmpeg and add it to PATH, or provide a WAV, MP3, FLAC, or OGG file.",
            )
        } else {
            CommandError::new(
                "ffmpeg_conversion_failed",
                format!("Could not start ffmpeg. {}", error),
            )
        }
    })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        // ffmpeg banners are long; the failure reason is at the end.
        let detail = stderr
            .lines()
            .rev()
            .find(|line| !line.trim().is_empty())
            .unwrap_or_default()
            .trim()
            .to_string();
        return Err(CommandError::new(
            "ffmpeg_conversion_failed",
            format!(
                "ffmpeg could not extract audio from {}. {}",
                source.display(),
                detail
            ),
        ));
    }

    Ok(target)
}

/// Temp WAVs written under the app cache survive nothing: Drop removes them
/// on success, error, and panic alike.
struct TempFile {
    path: PathBuf,
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// `<cache_dir>/file-transcribe`, created when missing. `cache_dir` is the
/// app cache folder.
fn work_dir(cache_dir: &Path) -> Result<PathBuf, CommandError> {
    let dir = cache_dir.join("file-transcribe");
    fs::create_dir_all(&dir).map_err(|error| {
        CommandError::new(
            "app_data_dir_unavailable",
            format!("Could not create {}. {}", dir.display(), error),
        )
    })?;
    Ok(dir)
}

fn wav_duration_ms(path: &Path) -> Option<u64> {
    let reader = hound::WavReader::open(path).ok()?;
    let sample_rate = reader.spec().sample_rate;
    if sample_rate == 0 {
        return None;
    }
    Some(u64::from(reader.duration()) * 1000 / u64::from(sample_rate))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_work_folder_is_made_inside_the_cache_folder() {
        let cache = std::env::temp_dir().join(format!(
            "scribe-file-transcribe-cache-{}",
            Uuid::new_v4().simple()
        ));
        let dir = work_dir(&cache).unwrap();
        assert_eq!(dir, cache.join("file-transcribe"));
        assert!(dir.is_dir());
        let _ = fs::remove_dir_all(&cache);
    }

    #[test]
    fn native_formats_skip_ffmpeg() {
        for name in ["a.wav", "b.MP3", "c.flac", "d.Ogg"] {
            assert!(!needs_ffmpeg(Path::new(name)), "{name} should be native");
        }
    }

    #[test]
    fn other_formats_need_ffmpeg() {
        for name in ["a.mp4", "b.mkv", "c.m4a", "d.webm", "noextension"] {
            assert!(needs_ffmpeg(Path::new(name)), "{name} should need ffmpeg");
        }
    }

    #[test]
    fn known_media_is_what_whisper_reads_and_what_ffmpeg_converts() {
        for name in [
            "a.wav", "b.MP3", "c.flac", "d.Ogg", "e.mp4", "f.M4A", "g.mkv", "h.ts", "i.3G2",
            "j.asf", "k.mpga", "l.m4r",
        ] {
            assert!(is_known_media(Path::new(name)), "{name}");
        }
        for name in ["a.docx", "b.txt", "c.mp4.lnk", "noextension", ".mp3", ""] {
            assert!(!is_known_media(Path::new(name)), "{name}");
        }
        // Each is written as it is compared, once, and in the right list.
        let all: Vec<&str> = media_extensions().collect();
        for (at, extension) in all.iter().enumerate() {
            assert_eq!(*extension, extension.to_ascii_lowercase());
            assert!(!all[..at].contains(extension), "{extension} is there twice");
            assert_eq!(
                needs_ffmpeg(Path::new(&format!("a.{extension}"))),
                !WHISPER_NATIVE_EXTENSIONS.contains(extension)
            );
        }
    }

    #[test]
    fn text_target_appends_txt_to_full_name() {
        assert_eq!(
            text_target_for_source(Path::new("/tmp/meeting.mp4")).unwrap(),
            Path::new("/tmp/meeting.mp4.txt")
        );
        assert_eq!(
            text_target_for_source(Path::new("clip.wav")).unwrap(),
            Path::new("clip.wav.txt")
        );
    }

    #[test]
    fn text_target_rejects_non_file_paths() {
        assert!(text_target_for_source(Path::new("/")).is_err());
    }

    #[test]
    fn a_path_in_quotes_is_read_without_them() {
        let expected = PathBuf::from(r"C:\Users\you\Videos\team meeting.mp4");
        for typed in [
            r"C:\Users\you\Videos\team meeting.mp4",
            r#""C:\Users\you\Videos\team meeting.mp4""#,
            r#"  "C:\Users\you\Videos\team meeting.mp4"  "#,
            r#"" C:\Users\you\Videos\team meeting.mp4 ""#,
        ] {
            assert_eq!(typed_path(typed), expected, "{typed}");
        }
        // Only a whole pair goes: a lone quote, or quotes inside, stay.
        assert_eq!(typed_path(r#""a.wav"#), PathBuf::from(r#""a.wav"#));
        assert_eq!(typed_path(r#"a "b".wav"#), PathBuf::from(r#"a "b".wav"#));
        assert_eq!(typed_path(r#"""#), PathBuf::from(r#"""#));
        assert_eq!(typed_path(r#""""#), PathBuf::from(""));
    }

    #[test]
    fn a_quoted_path_saves_beside_the_file_itself() {
        let dir = std::env::temp_dir().join(format!("ld-test-{}", Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        let source = dir.join("team meeting.m4a");
        fs::write(&source, b"fake").unwrap();

        let quoted = format!("\"{}\"", source.display());
        let written = save_text_file(&quoted, "hello").unwrap();
        assert_eq!(Path::new(&written), dir.join("team meeting.m4a.txt"));
        assert_eq!(fs::read_to_string(&written).unwrap(), "hello");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_text_file_writes_next_to_source() {
        let dir = std::env::temp_dir().join(format!("ld-test-{}", Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        let source = dir.join("audio.m4a");
        fs::write(&source, b"fake").unwrap();

        let written = save_text_file(source.to_str().unwrap(), "hello").unwrap();
        assert_eq!(Path::new(&written), dir.join("audio.m4a.txt"));
        assert_eq!(fs::read_to_string(&written).unwrap(), "hello");

        let _ = fs::remove_dir_all(&dir);
    }
}
