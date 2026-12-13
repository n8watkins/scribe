//! GPU (Vulkan) device probe.
//!
//! whisper.cpp's ggml-vulkan backend logs the Vulkan devices it finds to stderr
//! at init, e.g.:
//!
//! ```text
//! ggml_vulkan: Found 2 Vulkan devices:
//! ggml_vulkan: 0 = AMD Radeon RX 7800 XT (AMD proprietary driver) | uma: 0 | fp16: 1 | ...
//! ggml_vulkan: 1 = AMD Radeon(TM) Graphics (AMD proprietary driver) | uma: 1 | ...
//! ```
//!
//! We run a tiny whisper-cli pass over a fraction of a second of silence and
//! parse that listing, so the UI can show the detected GPU(s) and let the user
//! pin one on a multi-GPU machine (a discrete card next to an integrated one).
//!
//! Best-effort: any failure yields an empty list and the transcription paths
//! keep using ggml's own default device selection — the probe never gates
//! dictation.
//!
//! The probe loads a model, so its answer is kept on disk
//! (`gpu-probe.json` in the cache folder) under a key of everything that can
//! change it: the whisper binaries, the graphics adapters and their drivers,
//! the acceleration setting and the Windows build. A start with the same key
//! reads the file and runs nothing; any change, a missing or unreadable file,
//! or a failed GPU start of the real engine (see [`forget`]) probes again.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::host::Host;
use crate::settings::GpuAcceleration;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VulkanDevice {
    /// ggml device index — the value to pass via `GGML_VK_VISIBLE_DEVICES`.
    pub index: u32,
    pub name: String,
    /// `uma: 1` in the ggml listing — an integrated GPU sharing system memory.
    /// The UI uses this to recommend the discrete card.
    pub integrated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuProbe {
    /// At least one Vulkan device was detected.
    pub available: bool,
    pub devices: Vec<VulkanDevice>,
    /// The probe actually ran (a model was available and the binary resolved).
    /// When false the UI shows "couldn't detect" rather than "no GPU found".
    pub probed: bool,
    /// The index the UI should suggest pinning: the first non-integrated device,
    /// else the first device. `None` when no devices were found.
    pub recommended_index: Option<u32>,
}

/// Parses ggml-vulkan's device listing out of whisper.cpp stderr. Pure so it can
/// be unit-tested against captured real output.
pub fn parse_vulkan_devices(stderr: &str) -> Vec<VulkanDevice> {
    let mut devices = Vec::new();
    for line in stderr.lines() {
        // Lines look like: "ggml_vulkan: 0 = <name> (<driver>) | uma: 0 | ...".
        let Some(rest) = line.trim().strip_prefix("ggml_vulkan:") else {
            continue;
        };
        let rest = rest.trim();
        let Some((index_str, after_eq)) = rest.split_once('=') else {
            continue;
        };
        // The "<index> =" prefix; bail unless the left side is a bare integer
        // (skips the "Found N Vulkan devices:" header and any other log lines).
        let Ok(index) = index_str.trim().parse::<u32>() else {
            continue;
        };
        // Split the name from the "| attr: val | ..." section.
        let (name_part, attrs) = match after_eq.split_once('|') {
            Some((name, attrs)) => (name, attrs),
            None => (after_eq, ""),
        };
        let name = clean_device_name(name_part);
        if name.is_empty() {
            continue;
        }
        let integrated = attrs.contains("uma: 1") || attrs.contains("uma:1");
        devices.push(VulkanDevice {
            index,
            name,
            integrated,
        });
    }
    devices
}

/// Strips a trailing "(driver ...)" tag and collapses internal whitespace, so
/// "AMD  Radeon RX 7800 XT (AMD proprietary driver)" -> "AMD Radeon RX 7800 XT".
fn clean_device_name(raw: &str) -> String {
    let mut name = raw.trim();
    if name.ends_with(')') {
        if let Some(open) = name.rfind('(') {
            name = name[..open].trim();
        }
    }
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The index to recommend pinning: first non-integrated device, else the first.
fn recommended_index(devices: &[VulkanDevice]) -> Option<u32> {
    devices
        .iter()
        .find(|device| !device.integrated)
        .or_else(|| devices.first())
        .map(|device| device.index)
}

fn probe_from_stderr(stderr: &str, probed: bool) -> GpuProbe {
    let devices = parse_vulkan_devices(stderr);
    GpuProbe {
        available: !devices.is_empty(),
        recommended_index: recommended_index(&devices),
        probed,
        devices,
    }
}

/// Writes ~0.1 s of 16 kHz mono 16-bit silence — just enough for whisper-cli to
/// reach backend init (where ggml-vulkan enumerates devices) and exit quickly.
#[cfg(windows)]
fn write_silent_wav(path: &std::path::Path) -> std::io::Result<()> {
    const SAMPLE_RATE: u32 = 16_000;
    const SAMPLES: u32 = 1_600; // 0.1 s
    let data_len = SAMPLES * 2; // 16-bit mono
    let mut buf = Vec::with_capacity(44 + data_len as usize);
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&(36 + data_len).to_le_bytes());
    buf.extend_from_slice(b"WAVE");
    buf.extend_from_slice(b"fmt ");
    buf.extend_from_slice(&16u32.to_le_bytes()); // PCM fmt chunk size
    buf.extend_from_slice(&1u16.to_le_bytes()); // PCM
    buf.extend_from_slice(&1u16.to_le_bytes()); // mono
    buf.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    buf.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes()); // byte rate
    buf.extend_from_slice(&2u16.to_le_bytes()); // block align
    buf.extend_from_slice(&16u16.to_le_bytes()); // bits/sample
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_len.to_le_bytes());
    buf.resize(44 + data_len as usize, 0); // silence
    std::fs::write(path, buf)
}

/// The model and binary of each background probe that ran and failed, so a
/// background load does not try the same probe again this session (each try
/// unloads the resident engine). A new model or binary tries again, and a
/// page asking while no model is loaded always can.
static FAILED_PROBES: std::sync::Mutex<Vec<ProbeInputs>> = std::sync::Mutex::new(Vec::new());

/// Who wants the probe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProbeAsker {
    /// A background load, before it loads the model: skips a probe that
    /// already failed with the same model and binary.
    BackgroundLoad,
    /// A page showing the graphics cards (Models, Home): answered from the
    /// file when its key still holds. Otherwise its `run` probes only while
    /// no model is loaded, and never unloads one; a failure is not
    /// remembered (it may have been a passing one).
    Page,
}

/// The probe's answer file, in the cache folder.
const CACHE_FILE: &str = "gpu-probe.json";
/// The answer file's own format; a file of another version is ignored.
const CACHE_VERSION: u32 = 1;

/// Everything that can change the probe's answer. A cached answer is used
/// only while every part is the same.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProbeKey {
    /// The whisper binaries the probe runs, each as `name size modified`.
    engine: Vec<String>,
    /// The graphics adapters, each as `name driver-version`.
    adapters: Vec<String>,
    /// The GPU acceleration setting.
    acceleration: String,
    /// The Windows build (with its update revision).
    os: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CacheFile {
    version: u32,
    key: ProbeKey,
    probe: GpuProbe,
}

fn cache_path(host: &dyn Host) -> PathBuf {
    host.paths().cache_dir().join(CACHE_FILE)
}

/// The cached answer for `key`, or None when the file is missing, unreadable,
/// of another version, written for another key or not a real probe.
fn read_cached(host: &dyn Host, key: &ProbeKey) -> Option<GpuProbe> {
    let bytes = std::fs::read(cache_path(host)).ok()?;
    let file: CacheFile = serde_json::from_slice(&bytes).ok()?;
    (file.version == CACHE_VERSION && &file.key == key && file.probe.probed).then_some(file.probe)
}

/// Keeps `probe` for `key`. Best-effort: a failed write only means the next
/// start probes again. Written to a temporary file and renamed, so a reader
/// never sees half a file.
fn write_cached(host: &dyn Host, key: &ProbeKey, probe: &GpuProbe) {
    let path = cache_path(host);
    let file = CacheFile {
        version: CACHE_VERSION,
        key: key.clone(),
        probe: probe.clone(),
    };
    let written = (|| -> std::io::Result<()> {
        let json = serde_json::to_vec_pretty(&file)
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let staging = path.with_extension(format!("json.{}.tmp", std::process::id()));
        std::fs::write(&staging, json)?;
        std::fs::rename(&staging, &path).inspect_err(|_| {
            let _ = std::fs::remove_file(&staging);
        })
    })();
    if let Err(error) = written {
        log::warn!("Could not keep the GPU probe's answer: {error}");
    }
}

/// Drops the kept answer, so the next start probes again. Called when the
/// speech engine fails to start on the GPU: the cards or drivers may have
/// changed in a way the key cannot see. The engine itself already falls back
/// to the processor, as it always has; the probe never decides that.
pub(crate) fn forget(host: &dyn Host) {
    match std::fs::remove_file(cache_path(host)) {
        Ok(()) => {
            log::info!("The speech engine failed to start on the GPU; the GPU probe runs again")
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => log::warn!("Could not drop the GPU probe's answer: {error}"),
    }
}

/// The key for a probe of `inputs` under `acceleration`, on this system.
fn probe_key(host: &dyn Host, inputs: &ProbeInputs, acceleration: GpuAcceleration) -> ProbeKey {
    let (adapters, os) = system_identity(host);
    ProbeKey {
        engine: engine_identity(&inputs.executable),
        adapters,
        acceleration: format!("{acceleration:?}"),
        os,
    }
}

/// The whisper binaries next to `executable` (whisper-cli and the ggml and
/// whisper libraries it loads), each as `name size modified-nanoseconds`,
/// sorted. A missing file reads as `name missing`.
fn engine_identity(executable: &Path) -> Vec<String> {
    let describe = |path: &Path| {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_default();
        match std::fs::metadata(path) {
            Ok(metadata) => {
                let modified = metadata
                    .modified()
                    .ok()
                    .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|since| since.as_nanos())
                    .unwrap_or_default();
                format!("{name} {} {modified}", metadata.len())
            }
            Err(_) => format!("{name} missing"),
        }
    };
    let mut files = vec![executable.to_path_buf()];
    if let Some(Ok(entries)) = executable.parent().map(std::fs::read_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if path != executable && (name.starts_with("ggml") || name.starts_with("whisper")) {
                files.push(path);
            }
        }
    }
    let mut identity: Vec<String> = files.iter().map(|path| describe(path)).collect();
    identity.sort();
    identity
}

/// The graphics adapters with their driver versions, and the OS build.
fn system_identity(host: &dyn Host) -> (Vec<String>, String) {
    #[cfg(test)]
    if let Some(identity) = fake::system(host) {
        return identity;
    }
    let _ = host;
    platform_identity()
}

/// Windows lists each display adapter under the display class key, with its
/// name and driver version; the build and its update revision sit under
/// `CurrentVersion`. A read that fails leaves its part empty, the same way
/// every time, so it never forces a probe on each start.
#[cfg(windows)]
fn platform_identity() -> (Vec<String>, String) {
    use windows_registry::LOCAL_MACHINE;
    const DISPLAY_CLASS: &str =
        r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";

    let mut adapters = Vec::new();
    if let Ok(class) = LOCAL_MACHINE.open(DISPLAY_CLASS) {
        if let Ok(keys) = class.keys() {
            for name in keys {
                // Adapters are the four-digit subkeys; "Properties" and
                // "Configuration" are not (and may refuse to open).
                if !name.chars().all(|c| c.is_ascii_digit()) {
                    continue;
                }
                let Ok(adapter) = class.open(&name) else {
                    continue;
                };
                let description = adapter.get_string("DriverDesc").unwrap_or_default();
                let version = adapter.get_string("DriverVersion").unwrap_or_default();
                if !description.is_empty() || !version.is_empty() {
                    adapters.push(format!("{description} {version}"));
                }
            }
        }
    }
    adapters.sort();

    let os = LOCAL_MACHINE
        .open(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")
        .map(|key| {
            let build = key.get_string("CurrentBuildNumber").unwrap_or_default();
            let revision = key.get_u32("UBR").unwrap_or_default();
            format!("{build}.{revision}")
        })
        .unwrap_or_default();
    (adapters, os)
}

/// Off Windows no probe runs (see [`probe_inputs`]), so only the system's
/// name is kept.
#[cfg(not(windows))]
fn platform_identity() -> (Vec<String>, String) {
    (Vec::new(), std::env::consts::OS.to_string())
}

/// What a probe runs: the bundled whisper-cli on the smallest Whisper model.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ProbeInputs {
    model: std::path::PathBuf,
    executable: std::path::PathBuf,
}

/// The probe's model and binary, or None when it cannot run here: not on
/// Windows (the only platform whose bundled whisper-cli lists Vulkan
/// devices), no Whisper model downloaded, or no whisper-cli.
fn probe_inputs(host: &dyn Host) -> Option<ProbeInputs> {
    #[cfg(test)]
    if let Some(inputs) = fake::inputs(host) {
        return Some(inputs);
    }
    if !cfg!(windows) {
        return None;
    }
    let model = crate::model_manager::smallest_downloaded_model_path(host)?;
    let executable = crate::whisper::resolve_bundled_executable(host, "whisper-cli.exe").ok()?;
    Some(ProbeInputs { model, executable })
}

/// The Vulkan GPUs, for a page, with the resources and models of `host`:
/// the kept answer when its key still holds. Otherwise a probe runs only
/// while `warm` (when given) has no model loaded, and never unloads one: with
/// a model loaded the answer is "not probed" until the next start, whose
/// background load probes before it loads.
/// Blocking (may load a model in whisper-cli); callers should run it off the
/// main thread. Callers pass `warm` only where the probe really runs.
pub fn probe(
    host: &dyn Host,
    warm: Option<&crate::whisper_server::WarmTranscriber>,
    acceleration: GpuAcceleration,
) -> GpuProbe {
    probe_using(host, ProbeAsker::Page, acceleration, |probe| match warm {
        Some(warm) => warm.run_if_idle(probe),
        None => Some(probe()),
    })
}

/// [`probe`] for the running app: the Models page's `probe_gpu_devices` and
/// the native Home page. Only Windows runs a probe (the bundled whisper-cli
/// loads a model), through the app's warm transcriber. Blocking, as
/// [`probe`].
pub fn probe_app(core: &crate::core::Core) -> GpuProbe {
    let acceleration = core
        .backend()
        .db()
        .ok()
        .and_then(|db| db.get_settings().ok())
        .map(|settings| settings.gpu_acceleration)
        .unwrap_or_default();
    probe(
        core.host().as_ref(),
        cfg!(windows).then_some(core.warm_transcriber()),
        acceleration,
    )
}

/// "Not probed": the result when no probe ran.
pub(crate) fn not_probed() -> GpuProbe {
    probe_from_stderr("", false)
}

/// The probe, with `run` choosing how the model run is fenced off from the
/// resident engine. `run` is called only when a probe can really run (see
/// [`probe_inputs`]), no kept answer holds for this key and, for a
/// background load, the probe has not already failed with the same model
/// and binary, so a probe that cannot succeed never unloads the engine for
/// it. A real answer is kept on disk for the next start.
pub(crate) fn probe_using(
    host: &dyn Host,
    asker: ProbeAsker,
    acceleration: GpuAcceleration,
    run: impl FnOnce(&mut dyn FnMut() -> GpuProbe) -> Option<GpuProbe>,
) -> GpuProbe {
    let Some(inputs) = probe_inputs(host) else {
        return not_probed();
    };
    let key = probe_key(host, &inputs, acceleration);
    if let Some(cached) = read_cached(host, &key) {
        return cached;
    }
    let background = asker == ProbeAsker::BackgroundLoad;
    if background {
        let already_failed = FAILED_PROBES
            .lock()
            .map(|failed| failed.contains(&inputs))
            .unwrap_or(false);
        if already_failed {
            return not_probed();
        }
    }
    // None: `run` chose not to probe now (a model is loaded, or Scribe is
    // quitting). That is no failure, so nothing is remembered.
    let Some(result) = run(&mut || run_probe(&inputs)) else {
        return not_probed();
    };
    if result.probed {
        write_cached(host, &key, &result);
    } else if background {
        if let Ok(mut failed) = FAILED_PROBES.lock() {
            log::warn!(
                "The GPU probe failed with {}; background loads will not try it again this \
                 session",
                inputs.model.display()
            );
            if !failed.contains(&inputs) {
                failed.push(inputs);
            }
        }
    }
    result
}

fn run_probe(inputs: &ProbeInputs) -> GpuProbe {
    #[cfg(test)]
    if let Some(result) = fake::run(inputs) {
        return result;
    }
    probe_uncached(inputs)
}

/// A probe that can run on any platform, failing or finding a card, for
/// tests of what the engine does around the probe, with a system (adapters
/// and OS build) the test sets. Keyed by the host's data folder, so tests
/// running at the same time never see each other's.
#[cfg(test)]
pub(crate) mod fake {
    use std::{
        path::{Path, PathBuf},
        sync::{
            atomic::{AtomicUsize, Ordering},
            Arc, Mutex,
        },
    };

    use super::{GpuProbe, ProbeInputs};
    use crate::host::Host;

    pub(crate) struct FakeProbe {
        data_dir: PathBuf,
        /// How many times the probe has run.
        pub runs: Arc<AtomicUsize>,
        outcome: GpuProbe,
        /// The adapters and OS build the key reads.
        pub system: Mutex<(Vec<String>, String)>,
    }

    impl FakeProbe {
        /// The fake whisper-cli the key fingerprints (created by the test
        /// when it wants one).
        pub fn executable(&self) -> PathBuf {
            self.data_dir.join("engine").join("whisper-cli")
        }

        pub fn runs(&self) -> usize {
            self.runs.load(Ordering::SeqCst)
        }
    }

    static FAKES: Mutex<Vec<Arc<FakeProbe>>> = Mutex::new(Vec::new());

    fn add(data_dir: &Path, outcome: GpuProbe) -> Arc<FakeProbe> {
        let fake = Arc::new(FakeProbe {
            data_dir: data_dir.to_path_buf(),
            runs: Arc::new(AtomicUsize::new(0)),
            outcome,
            system: Mutex::new((vec!["Test GPU 31.0.1".into()], "26100.1".into())),
        });
        FAKES.lock().unwrap().push(fake.clone());
        fake
    }

    /// Makes the probe for hosts with `data_dir` runnable and failing.
    /// Returns how many times it has run.
    pub(crate) fn failing_probe(data_dir: &Path) -> Arc<AtomicUsize> {
        add(data_dir, super::not_probed()).runs.clone()
    }

    /// Makes the probe for hosts with `data_dir` runnable, finding one card.
    pub(crate) fn working_probe(data_dir: &Path) -> Arc<FakeProbe> {
        add(
            data_dir,
            super::probe_from_stderr("ggml_vulkan: 0 = Test GPU (drv) | uma: 0", true),
        )
    }

    fn find(data_dir: &Path) -> Option<Arc<FakeProbe>> {
        FAKES
            .lock()
            .unwrap()
            .iter()
            .find(|fake| fake.data_dir == data_dir)
            .cloned()
    }

    pub(super) fn inputs(host: &dyn Host) -> Option<ProbeInputs> {
        let fake = find(host.paths().data_dir())?;
        Some(ProbeInputs {
            model: fake.data_dir.join("fake-probe-model.bin"),
            executable: fake.executable(),
        })
    }

    pub(super) fn system(host: &dyn Host) -> Option<(Vec<String>, String)> {
        let fake = find(host.paths().data_dir())?;
        let system = fake.system.lock().unwrap().clone();
        Some(system)
    }

    pub(super) fn run(inputs: &ProbeInputs) -> Option<GpuProbe> {
        let fake = find(inputs.model.parent()?)?;
        fake.runs.fetch_add(1, Ordering::SeqCst);
        Some(fake.outcome.clone())
    }
}

/// Runs the bundled whisper-cli against a sliver of silence and parses the
/// Vulkan device listing from its stderr. Windows-only (the bundled binaries are
/// Windows); elsewhere it reports "not probed".
#[cfg(windows)]
fn probe_uncached(inputs: &ProbeInputs) -> GpuProbe {
    use std::process::Command;

    let model_path = &inputs.model;
    let executable = &inputs.executable;

    let wav_path = std::env::temp_dir().join("scribe-gpu-probe.wav");
    if write_silent_wav(&wav_path).is_err() {
        return probe_from_stderr("", false);
    }

    // Homogeneous Vec<String> (mixing &str + Cow<str> in one array won't compile).
    let args = vec![
        "-m".to_string(),
        model_path.to_string_lossy().to_string(),
        "-f".to_string(),
        wav_path.to_string_lossy().to_string(),
        "--no-timestamps".to_string(),
    ];
    let mut command = Command::new(executable);
    command.args(&args);
    crate::whisper::suppress_console_window(&mut command);

    let output = crate::child_guard::output(command);
    let _ = std::fs::remove_file(&wav_path);

    match output {
        Ok(output) => probe_from_stderr(&String::from_utf8_lossy(&output.stderr), true),
        Err(_) => probe_from_stderr("", false),
    }
}

#[cfg(not(windows))]
fn probe_uncached(inputs: &ProbeInputs) -> GpuProbe {
    // Never reached: `probe_inputs` is None off Windows.
    let _ = (&inputs.model, &inputs.executable);
    // The bundled whisper binaries are Windows-only, so there's nothing to probe
    // on other platforms (dev/CI on Linux).
    probe_from_stderr("", false)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With no Whisper model and no whisper-cli the probe cannot run, so it
    /// must not unload the speech engine for nothing (and, from a background
    /// load, start the load and unload loop).
    #[test]
    fn a_probe_that_cannot_run_never_touches_the_engine() {
        use crate::host::{Flavor, RecordingHost};
        let root = std::env::temp_dir().join(format!("scribe-gpu-noprobe-{}", std::process::id()));
        let host = RecordingHost::new(
            crate::paths::Paths::from_parts(
                root.join("data"),
                root.join("cache"),
                root.join("logs"),
                None,
                None,
            ),
            Flavor::Stable,
        );
        for asker in [ProbeAsker::BackgroundLoad, ProbeAsker::Page] {
            let mut fenced = false;
            let result = probe_using(&host, asker, GpuAcceleration::Auto, |probe| {
                fenced = true;
                Some(probe())
            });
            assert!(
                !fenced,
                "the engine was unloaded for a probe that cannot run ({asker:?})"
            );
            assert!(!result.probed);
            assert!(result.devices.is_empty());
        }
    }

    /// A background load does not retry a probe that failed with the same
    /// model and binary; a page asking while nothing is loaded always can.
    #[test]
    fn only_background_loads_skip_a_probe_that_already_failed() {
        use crate::host::{Flavor, RecordingHost};
        let root =
            std::env::temp_dir().join(format!("scribe-gpu-failedprobe-{}", std::process::id()));
        let host = RecordingHost::new(
            crate::paths::Paths::from_parts(
                root.join("data"),
                root.join("cache"),
                root.join("logs"),
                None,
                None,
            ),
            Flavor::Stable,
        );
        let runs = fake::failing_probe(&root.join("data"));
        let probe = |asker| probe_using(&host, asker, GpuAcceleration::Auto, |probe| Some(probe()));

        // A page's failures are not remembered.
        assert!(!probe(ProbeAsker::Page).probed);
        assert!(!probe(ProbeAsker::Page).probed);
        assert_eq!(runs.load(std::sync::atomic::Ordering::SeqCst), 2);
        // The first background failure is, for background loads only.
        assert!(!probe(ProbeAsker::BackgroundLoad).probed);
        assert!(!probe(ProbeAsker::BackgroundLoad).probed);
        assert_eq!(runs.load(std::sync::atomic::Ordering::SeqCst), 3);
        assert!(!probe(ProbeAsker::Page).probed);
        assert_eq!(runs.load(std::sync::atomic::Ordering::SeqCst), 4);
        // A failure is never kept on disk.
        assert!(!root.join("cache").join(CACHE_FILE).exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A host on a fresh folder with a working fake probe, whose whisper-cli
    /// and one ggml library exist.
    fn kept_probe_host() -> (
        tempfile::TempDir,
        crate::host::RecordingHost,
        std::sync::Arc<fake::FakeProbe>,
    ) {
        let root = tempfile::tempdir().unwrap();
        let host = crate::host::RecordingHost::new(
            crate::paths::Paths::from_parts(
                root.path().join("data"),
                root.path().join("cache"),
                root.path().join("logs"),
                None,
                None,
            ),
            crate::host::Flavor::Stable,
        );
        let fake = fake::working_probe(&root.path().join("data"));
        let executable = fake.executable();
        std::fs::create_dir_all(executable.parent().unwrap()).unwrap();
        std::fs::write(&executable, b"whisper-cli").unwrap();
        std::fs::write(executable.with_file_name("ggml-vulkan.dll"), b"vulkan").unwrap();
        (root, host, fake)
    }

    /// One start of the app's background load: the probe step, as
    /// `WarmTranscriber::prewarm` runs it (nothing kept in memory between
    /// calls, so each call is what a fresh start does).
    fn start(host: &crate::host::RecordingHost, acceleration: GpuAcceleration) -> GpuProbe {
        probe_using(host, ProbeAsker::BackgroundLoad, acceleration, |probe| {
            Some(probe())
        })
    }

    /// The probe's answer outlives the run: a second start with the same key
    /// reads it from disk and starts no whisper-cli.
    #[test]
    fn a_second_start_with_the_same_key_does_not_probe() {
        let (_root, host, fake) = kept_probe_host();
        let first = start(&host, GpuAcceleration::Auto);
        assert!(first.probed && first.available);
        assert_eq!(fake.runs(), 1);

        let second = start(&host, GpuAcceleration::Auto);
        assert_eq!(second, first, "the kept answer is the probe's own");
        assert_eq!(fake.runs(), 1, "the second start ran the probe");
        // A page reads the same answer and runs nothing either.
        let page = probe_using(&host, ProbeAsker::Page, GpuAcceleration::Auto, |_| {
            panic!("a page probed although the answer was kept")
        });
        assert_eq!(page, first);
    }

    /// Each part of the key, changed on its own, makes the next start probe
    /// again (once: the new answer is kept under the new key).
    #[test]
    fn each_key_part_that_changes_probes_again() {
        let (_root, host, fake) = kept_probe_host();
        start(&host, GpuAcceleration::Auto);
        assert_eq!(fake.runs(), 1);

        // The engine binaries: whisper-cli replaced by an update.
        std::fs::write(fake.executable(), b"a newer whisper-cli").unwrap();
        start(&host, GpuAcceleration::Auto);
        assert_eq!(fake.runs(), 2, "a new whisper-cli did not probe again");
        // A library next to it.
        std::fs::write(
            fake.executable().with_file_name("ggml-vulkan.dll"),
            b"a newer vulkan backend",
        )
        .unwrap();
        start(&host, GpuAcceleration::Auto);
        assert_eq!(fake.runs(), 3, "a new ggml library did not probe again");
        // A new card or driver.
        fake.system.lock().unwrap().0 = vec!["Test GPU 32.0.0".into()];
        start(&host, GpuAcceleration::Auto);
        assert_eq!(fake.runs(), 4, "a new driver did not probe again");
        // The acceleration setting.
        start(&host, GpuAcceleration::Off);
        assert_eq!(
            fake.runs(),
            5,
            "a new acceleration setting did not probe again"
        );
        // A Windows update.
        fake.system.lock().unwrap().1 = "26100.2".into();
        start(&host, GpuAcceleration::Off);
        assert_eq!(fake.runs(), 6, "a new Windows build did not probe again");

        // And with nothing changed, nothing runs.
        start(&host, GpuAcceleration::Off);
        assert_eq!(fake.runs(), 6);
    }

    /// A file that cannot be read as an answer is ignored and replaced; so is
    /// one of another format version, and a missing one.
    #[test]
    fn a_corrupt_or_missing_file_is_ignored() {
        let (root, host, fake) = kept_probe_host();
        let file = root.path().join("cache").join(CACHE_FILE);
        start(&host, GpuAcceleration::Auto);
        assert_eq!(fake.runs(), 1);

        std::fs::write(&file, b"{ not json").unwrap();
        assert!(start(&host, GpuAcceleration::Auto).probed);
        assert_eq!(fake.runs(), 2, "a corrupt file was trusted");
        let kept: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(kept["version"], CACHE_VERSION);

        let mut other_version = kept.clone();
        other_version["version"] = (CACHE_VERSION + 1).into();
        std::fs::write(&file, other_version.to_string()).unwrap();
        start(&host, GpuAcceleration::Auto);
        assert_eq!(fake.runs(), 3, "a file of another version was trusted");

        std::fs::remove_file(&file).unwrap();
        start(&host, GpuAcceleration::Auto);
        assert_eq!(fake.runs(), 4);
        start(&host, GpuAcceleration::Auto);
        assert_eq!(fake.runs(), 4);
    }

    /// A failed GPU start of the engine drops the kept answer, so the next
    /// start probes again.
    #[test]
    fn forgetting_the_answer_probes_again() {
        let (root, host, fake) = kept_probe_host();
        start(&host, GpuAcceleration::Auto);
        forget(&host);
        assert!(!root.path().join("cache").join(CACHE_FILE).exists());
        // Forgetting twice is harmless.
        forget(&host);
        start(&host, GpuAcceleration::Auto);
        assert_eq!(fake.runs(), 2);
    }

    const REAL_7800XT: &str = "\
whisper_init_with_params_no_state: use gpu    = 1
ggml_vulkan: Found 2 Vulkan devices:
ggml_vulkan: 0 = AMD  Radeon RX 7800 XT (AMD proprietary driver) | uma: 0 | fp16: 1 | bf16: 1 | warp size: 64 | matrix cores: KHR_coopmat
ggml_vulkan: 1 = AMD Radeon(TM) Graphics (AMD proprietary driver) | uma: 1 | fp16: 1 | bf16: 0 | warp size: 32 | matrix cores: none
whisper_backend_init_gpu: using Vulkan0 backend";

    #[test]
    fn parses_the_real_7800xt_listing() {
        let devices = parse_vulkan_devices(REAL_7800XT);
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0].index, 0);
        // Driver tag stripped, doubled space collapsed.
        assert_eq!(devices[0].name, "AMD Radeon RX 7800 XT");
        assert!(!devices[0].integrated); // uma: 0 = discrete
        assert_eq!(devices[1].index, 1);
        assert_eq!(devices[1].name, "AMD Radeon(TM) Graphics");
        assert!(devices[1].integrated); // uma: 1 = integrated
    }

    #[test]
    fn recommends_the_discrete_card_over_the_igpu() {
        let probe = probe_from_stderr(REAL_7800XT, true);
        assert!(probe.available);
        assert!(probe.probed);
        // The discrete 7800 XT (index 0, uma:0) is recommended, not the iGPU.
        assert_eq!(probe.recommended_index, Some(0));
    }

    #[test]
    fn recommends_discrete_even_when_igpu_enumerates_first() {
        // If the integrated device were index 0, the discrete one (index 1)
        // must still be the recommendation.
        let stderr = "\
ggml_vulkan: 0 = Intel Integrated (foo) | uma: 1 | fp16: 1
ggml_vulkan: 1 = NVIDIA GeForce RTX 4080 (bar) | uma: 0 | fp16: 1";
        let probe = probe_from_stderr(stderr, true);
        assert_eq!(probe.recommended_index, Some(1));
    }

    #[test]
    fn no_devices_found_is_available_false_but_probed_true() {
        let probe = probe_from_stderr("ggml_vulkan: No devices found.", true);
        assert!(!probe.available);
        assert!(probe.probed);
        assert!(probe.devices.is_empty());
        assert_eq!(probe.recommended_index, None);
    }

    #[test]
    fn header_line_and_noise_are_ignored() {
        let stderr = "\
ggml_vulkan: Found 1 Vulkan devices:
some other log line
ggml_vulkan: 0 = Test GPU (drv) | uma: 0";
        let devices = parse_vulkan_devices(stderr);
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].name, "Test GPU");
    }

    #[test]
    fn name_without_driver_paren_is_kept_whole() {
        let devices = parse_vulkan_devices("ggml_vulkan: 0 = Bare Name | uma: 0");
        assert_eq!(devices[0].name, "Bare Name");
    }
}
