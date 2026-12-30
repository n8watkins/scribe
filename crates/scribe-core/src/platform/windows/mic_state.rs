//! Whether Windows lets Scribe hear the microphone: the endpoint mute
//! switch and the microphone privacy switches. Read when a dictation is
//! about to start (see `crate::mic_check`), so both reads are short: one
//! registry read per switch, and one device lookup plus `GetMute`.

use windows::core::PCWSTR;
use windows::Win32::Media::Audio::{
    eCapture, eConsole, Endpoints::IAudioEndpointVolume, IMMDevice, IMMDeviceEnumerator,
    MMDeviceEnumerator,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED,
};
use windows_registry::{CURRENT_USER, LOCAL_MACHINE};

use crate::mic_check::{CaptureEndpoint, MicOff};

/// Where Windows keeps the microphone privacy switches. Under HKLM the key's
/// `Value` is the device-wide "Microphone access" switch. Under HKCU the
/// `NonPackaged` subkey is "Let desktop apps access your microphone", which
/// covers Scribe (an installed Win32 app, not a Store package).
///
/// Deliberately not read: the key's own `Value` under HKCU, which may be
/// only the switch for Store apps (a "Deny" there must not block a desktop
/// app that Windows still lets record), and the `LetAppsAccessMicrophone`
/// Group Policy, documented for Store apps with no reliable statement that it
/// stops desktop apps. A microphone either of them does block sends silence,
/// which the end-of-recording check reports.
///
/// It also says which apps use the microphone (`mic_users.rs`).
pub(super) const CONSENT_STORE: &str =
    r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone";

/// Which privacy switch, if any, stops Scribe from hearing the microphone.
/// A switch Windows never wrote (a value that is missing) counts as on,
/// which is Windows' own default.
pub fn microphone_privacy_block() -> Result<Option<MicOff>, String> {
    let device = consent(LOCAL_MACHINE.open(CONSENT_STORE));
    let desktop_apps = consent(CURRENT_USER.open(format!(r"{CONSENT_STORE}\NonPackaged")));
    Ok(privacy_block(device, desktop_apps))
}

/// The `Value` of a consent key: `Some(false)` for "Deny", `Some(true)` for
/// "Allow", `None` when the key or value is missing or unreadable.
fn consent(key: windows_registry::Result<windows_registry::Key>) -> Option<bool> {
    let value = key.ok()?.get_string("Value").ok()?;
    match value.as_str() {
        "Deny" => Some(false),
        "Allow" => Some(true),
        _ => None,
    }
}

/// The block the two switches add up to. Only an explicit "Deny" blocks.
fn privacy_block(device: Option<bool>, desktop_apps: Option<bool>) -> Option<MicOff> {
    if device == Some(false) {
        Some(MicOff::AccessOff)
    } else if desktop_apps == Some(false) {
        Some(MicOff::DesktopAppsBlocked)
    } else {
        None
    }
}

/// Whether the capture endpoint is muted in Windows (Sound settings, the
/// volume mixer, or a headset that reports its switch to Windows). `None`
/// when it can't tell which endpoint Scribe will record from.
///
/// COM: runs on the dictation worker thread, where cpal has usually already
/// initialized a single-threaded apartment. Asking for the multithreaded one
/// then returns `RPC_E_CHANGED_MODE`, which is ignored on purpose: the calls
/// below work in whichever apartment the thread has (as in
/// `audio_endpoint_ids_by_name`, called just before). On a thread with no
/// apartment yet it joins the multithreaded one. Every interface is
/// released before this returns.
pub fn capture_endpoint_muted(endpoint: CaptureEndpoint<'_>) -> Result<Option<bool>, String> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(|error| format!("could not list audio devices: {error}"))?;
        let device: IMMDevice = match endpoint {
            CaptureEndpoint::Id(id) => {
                let wide: Vec<u16> = id.encode_utf16().chain(Some(0)).collect();
                enumerator
                    .GetDevice(PCWSTR(wide.as_ptr()))
                    .map_err(|error| format!("could not open capture endpoint {id}: {error}"))?
            }
            // The device cpal records from when none is chosen.
            CaptureEndpoint::Default => enumerator
                .GetDefaultAudioEndpoint(eCapture, eConsole)
                .map_err(|error| format!("could not open the default capture endpoint: {error}"))?,
            CaptureEndpoint::Unknown => return Ok(None),
        };
        let volume: IAudioEndpointVolume = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|error| format!("could not read the endpoint volume: {error}"))?;
        let muted = volume
            .GetMute()
            .map_err(|error| format!("could not read the endpoint mute: {error}"))?;
        Ok(Some(muted.as_bool()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn only_an_explicit_deny_blocks() {
        assert_eq!(privacy_block(None, None), None);
        assert_eq!(privacy_block(Some(true), Some(true)), None);
        assert_eq!(
            privacy_block(Some(false), Some(true)),
            Some(MicOff::AccessOff)
        );
        assert_eq!(privacy_block(Some(false), None), Some(MicOff::AccessOff));
        assert_eq!(
            privacy_block(None, Some(false)),
            Some(MicOff::DesktopAppsBlocked)
        );
        // The device-wide switch off says so, not only the desktop apps one.
        assert_eq!(
            privacy_block(Some(false), Some(false)),
            Some(MicOff::AccessOff)
        );
    }

    /// The real reads, on whatever this machine has (a CI runner has no
    /// microphone, so the default endpoint is usually missing): they answer
    /// without panicking, and quickly enough to run on every key press.
    #[test]
    fn the_real_checks_answer_quickly() {
        let started = Instant::now();
        let block = microphone_privacy_block();
        let default = capture_endpoint_muted(CaptureEndpoint::Default);
        let missing =
            capture_endpoint_muted(CaptureEndpoint::Id("{0.0.1.00000000}.{not-a-device}"));
        let elapsed = started.elapsed();
        println!("privacy: {block:?}, default: {default:?}, missing: {missing:?}, in {elapsed:?}");
        assert!(block.is_ok());
        assert!(
            missing.is_err(),
            "a made-up endpoint id is an error, not a mute state"
        );
        assert_eq!(capture_endpoint_muted(CaptureEndpoint::Unknown), Ok(None));
        assert!(elapsed < Duration::from_millis(500), "took {elapsed:?}");
    }
}
