//! The capture itself, on a thread of its own.
//!
//! The two ways differ only in how the audio client comes to be. Both are
//! asked for the same format, which Windows converts to, because process
//! loopback can't say which one it has.

use std::{
    ffi::c_void,
    mem::size_of,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use crossbeam_channel::{bounded, Receiver, Sender, TryRecvError};
use windows::{
    core::{implement, Interface, Owned, HRESULT, PCWSTR, PROPVARIANT},
    Win32::{
        Foundation::{E_INVALIDARG, HANDLE, WAIT_OBJECT_0},
        Media::Audio::{
            eConsole, eRender, ActivateAudioInterfaceAsync, IActivateAudioInterfaceAsyncOperation,
            IActivateAudioInterfaceCompletionHandler,
            IActivateAudioInterfaceCompletionHandler_Impl, IAudioCaptureClient, IAudioClient,
            IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, AUDCLNT_BUFFERFLAGS_SILENT,
            AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
            AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_LOOPBACK,
            AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, AUDIOCLIENT_ACTIVATION_PARAMS,
            AUDIOCLIENT_ACTIVATION_PARAMS_0, AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
            AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS, PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
            VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK, WAVEFORMATEX, WAVE_FORMAT_PCM,
        },
        System::{
            Com::{
                CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
                COINIT_MULTITHREADED,
            },
            Threading::{CreateEventW, OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE},
        },
    },
};

use super::{Captures, Target, RATE};
use crate::{
    filler::Filler,
    input::{InputError, Sink},
    microphone::Downmix,
};

const CHANNELS: u16 = 2;
/// Windows keeps this much while this program is held up, in units of 100 ns.
const BUFFER: i64 = 10_000_000;
/// Longest wait for the next sound, and so for being closed.
const TURN: Duration = Duration::from_millis(50);
/// Longest wait for Windows to open the app's sound.
const PATIENCE: Duration = Duration::from_secs(5);
/// How often the fallback looks whether the default output is another one.
const OUTPUT_CHECK: Duration = Duration::from_secs(1);

/// An open capture. Dropping it returns when it is closed.
pub(super) struct Capture {
    stop: Option<Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Capture {
    pub(super) fn start(target: Target, sink: Sink) -> Result<(Captures, Self), InputError> {
        let (stop, stopped) = bounded::<()>(0);
        let (ready, started) = bounded(1);
        let thread = thread::Builder::new()
            .name("scribe-call-sound".to_string())
            .spawn(move || {
                let _com = Com::start();
                let client = Client::open(target);
                match client {
                    Ok(client) => {
                        let _ = ready.send(Ok(client.captures()));
                        if let Err(error) = client.run(&stopped, &sink) {
                            sink.failed(error);
                        }
                    }
                    Err(error) => {
                        let _ = ready.send(Err(error));
                    }
                }
            })
            .map_err(|error| InputError(error.to_string()))?;
        let capture = Self {
            stop: Some(stop),
            thread: Some(thread),
        };
        match started.recv() {
            Ok(result) => result.map(|captures| (captures, capture)),
            Err(_) => Err(InputError("the capture thread ended".to_string())),
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.stop = None;
        if let Some(thread) = self.thread.take() {
            if thread.join().is_err() {
                log::error!("The thread that captures the call panicked");
            }
        }
    }
}

/// COM for this thread, which is one of many (MTA): the answer to
/// `ActivateAudioInterfaceAsync` comes on another.
struct Com(bool);

impl Com {
    fn start() -> Self {
        // SAFETY: balanced by the drop, on the same thread.
        Self(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: only after it was started, and after everything that
            // uses it: it is the thread's first value.
            unsafe { CoUninitialize() };
        }
    }
}

/// Where the sound comes from.
enum From {
    /// The process with this number.
    App(u32),
    /// The output with this name.
    Output(String),
}

/// The call app's process, open for as long as it is captured, so that no
/// other gets its number. None when Windows doesn't let us watch it.
type Process = Option<Owned<HANDLE>>;

struct Client {
    from: From,
    /// Watched in the fallback too: once the call app has closed, what the PC
    /// plays is no call any more.
    process: Process,
    client: IAudioClient,
    capture: IAudioCaptureClient,
    /// Set when there is sound.
    event: Owned<HANDLE>,
}

impl Client {
    fn open(target: Target) -> Result<Self, InputError> {
        let process = watch(target.app)?;
        let client = match Self::open_app(target.app) {
            Err(error) if target.or_everything => {
                log::warn!("The call app's sound can't be captured alone: {error}");
                Self::open_output()
            }
            client => client,
        };
        let client = client.map_err(failed)?;
        Ok(client.watching(process))
    }

    fn watching(mut self, process: Process) -> Self {
        self.process = process;
        self
    }

    fn open_app(id: u32) -> windows::core::Result<Self> {
        Self::listen_to(app_client(id)?, From::App(id))
    }

    fn open_output() -> windows::core::Result<Self> {
        let device = default_output()?;
        // SAFETY: a plain call on a device that lives.
        let client = unsafe { device.Activate::<IAudioClient>(CLSCTX_ALL, None) }?;
        Self::listen_to(client, From::Output(name_of(&device)?))
    }

    fn listen_to(client: IAudioClient, from: From) -> windows::core::Result<Self> {
        let frame = CHANNELS * 2;
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: CHANNELS,
            nSamplesPerSec: RATE,
            nAvgBytesPerSec: RATE * u32::from(frame),
            nBlockAlign: frame,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        let flags = AUDCLNT_STREAMFLAGS_LOOPBACK
            | AUDCLNT_STREAMFLAGS_EVENTCALLBACK
            | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
            | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        // SAFETY: `format` lives through the call that reads it, and `event`
        // as long as the client, which is dropped first.
        unsafe {
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, BUFFER, 0, &format, None)?;
            let event = Owned::new(CreateEventW(None, false, false, PCWSTR::null())?);
            client.SetEventHandle(*event)?;
            let capture = client.GetService::<IAudioCaptureClient>()?;
            client.Start()?;
            Ok(Self {
                from,
                process: None,
                client,
                capture,
                event,
            })
        }
    }

    fn captures(&self) -> Captures {
        match self.from {
            From::App(_) => Captures::App,
            From::Output(_) => Captures::Everything,
        }
    }

    /// The same again, where the sound is now. The old one is closed first.
    fn again(mut self) -> Result<Self, InputError> {
        let process = self.process.take();
        let app = match self.from {
            From::App(id) => Some(id),
            From::Output(_) => None,
        };
        drop(self);
        let client = app.map_or_else(Self::open_output, Self::open_app);
        Ok(client.map_err(failed)?.watching(process))
    }

    /// Delivers until it is stopped, or until it can't any more.
    fn run(self, stopped: &Receiver<()>, sink: &Sink) -> Result<(), InputError> {
        let mut client = self;
        let clock = Instant::now();
        let mut filler = Filler::new(RATE, Duration::ZERO);
        let mut downmix = Downmix::new(usize::from(CHANNELS));
        let mut opened = Duration::ZERO;
        let mut checked = Duration::ZERO;
        while stopped.try_recv() == Err(TryRecvError::Empty) {
            // SAFETY: the event lives as long as the client.
            let _ = unsafe { WaitForSingleObject(*client.event, TURN.as_millis() as u32) };
            if client.app_is_gone() {
                return Err(gone());
            }
            let sound = client.read(&mut downmix);
            let now = clock.elapsed();
            let sound = match sound {
                Ok(sound) => sound,
                // The output was unplugged or got another format. One that
                // breaks at once again has really failed.
                Err(error) if now.saturating_sub(opened) >= OUTPUT_CHECK => {
                    log::info!("The call's sound is opened again: {error}");
                    client = client.again()?;
                    opened = now;
                    continue;
                }
                Err(error) => return Err(failed(error)),
            };
            if sound.is_empty() {
                if let Some((silence, ago)) = filler.quiet(now) {
                    sink.sound(vec![0.0; silence], ago);
                }
            } else {
                let mut samples = vec![0.0; filler.sound(sound.len(), now)];
                samples.extend(sound);
                sink.sound(samples, Duration::ZERO);
            }
            if now.saturating_sub(checked) >= OUTPUT_CHECK {
                checked = now;
                if client.output_changed() {
                    log::info!("The default output is another one now");
                    client = client.again()?;
                    opened = now;
                }
            }
        }
        Ok(())
    }

    /// Everything that is waiting, in one channel.
    fn read(&self, downmix: &mut Downmix) -> windows::core::Result<Vec<f32>> {
        let mut sound = Vec::new();
        // SAFETY: each buffer is used only until it is released, with the
        // length and the format Windows gave for it, and on one thread.
        unsafe {
            while self.capture.GetNextPacketSize()? > 0 {
                let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0, 0);
                self.capture
                    .GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                let frames_here = frames as usize;
                if frames_here == 0 {
                    break;
                }
                if data.is_null() || flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
                    sound.resize(sound.len() + frames_here, 0.0);
                } else {
                    let samples = frames_here * usize::from(CHANNELS);
                    let data = std::slice::from_raw_parts(data.cast::<i16>(), samples);
                    sound.extend(downmix.mix(data));
                }
                self.capture.ReleaseBuffer(frames)?;
            }
        }
        Ok(sound)
    }

    fn app_is_gone(&self) -> bool {
        self.process.as_ref().is_some_and(is_over)
    }

    /// Whether another output is the default one now. When there is none at
    /// all, the one it has goes on or fails by itself.
    fn output_changed(&self) -> bool {
        let From::Output(own) = &self.from else {
            return false;
        };
        default_output()
            .and_then(|device| name_of(&device))
            .is_ok_and(|now| now != *own)
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        // SAFETY: a plain call. Before the event is closed.
        let _ = unsafe { self.client.Stop() };
    }
}

fn failed(error: windows::core::Error) -> InputError {
    InputError(error.to_string())
}

fn gone() -> InputError {
    InputError("the call app has closed".to_string())
}

/// A handle that tells when the process is over; None when it runs and may
/// not be watched (it was started as administrator).
fn watch(id: u32) -> Result<Option<Owned<HANDLE>>, InputError> {
    // SAFETY: the handle is new, and `Owned` closes it.
    match unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, id).map(|own| Owned::new(own)) } {
        Ok(process) if is_over(&process) => Err(gone()),
        Ok(process) => Ok(Some(process)),
        // What Windows says to a number no process has.
        Err(error) if error.code() == E_INVALIDARG => Err(gone()),
        Err(error) => {
            log::info!("The call app can't be watched: {error}");
            Ok(None)
        }
    }
}

fn is_over(process: &Owned<HANDLE>) -> bool {
    // SAFETY: the handle is open.
    unsafe { WaitForSingleObject(**process, 0) == WAIT_OBJECT_0 }
}

/// The default output for everything but calls. Browsers play there.
fn default_output() -> windows::core::Result<IMMDevice> {
    // SAFETY: plain calls, on a thread with COM.
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        devices.GetDefaultAudioEndpoint(eRender, eConsole)
    }
}

fn name_of(device: &IMMDevice) -> windows::core::Result<String> {
    // SAFETY: Windows allocates the name, and it is freed once.
    unsafe {
        let name = device.GetId()?;
        let own = name.to_string();
        CoTaskMemFree(Some(name.0.cast::<c_void>()));
        Ok(own?)
    }
}

/// Tells the waiting thread that Windows is done.
#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Done(Sender<()>);

#[allow(non_snake_case)]
impl IActivateAudioInterfaceCompletionHandler_Impl for Done_Impl {
    fn ActivateCompleted(
        &self,
        _: Option<&IActivateAudioInterfaceAsyncOperation>,
    ) -> windows::core::Result<()> {
        let _ = self.0.send(());
        Ok(())
    }
}

/// A `PROPVARIANT` that holds a `BLOB`, as Windows lays it out. The one of
/// the `windows` crate can't be made from a blob, and would free it as if
/// Windows had allocated it.
#[repr(C)]
struct BlobVariant {
    kind: u16,
    reserved: [u16; 3],
    size: u32,
    data: *const c_void,
}

/// `VT_BLOB`.
const BLOB: u16 = 65;

const _: () = assert!(size_of::<BlobVariant>() == size_of::<PROPVARIANT>());

/// The audio client for what a process and those below it play.
fn app_client(id: u32) -> windows::core::Result<IAudioClient> {
    let parameters = AUDIOCLIENT_ACTIVATION_PARAMS {
        ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
            ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                TargetProcessId: id,
                ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
            },
        },
    };
    // Windows may still read both when nobody waits any longer, so they are
    // given away then.
    let parameters = Box::new(parameters);
    let blob = Box::new(BlobVariant {
        kind: BLOB,
        reserved: [0; 3],
        size: size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
        data: (&raw const *parameters).cast(),
    });
    let (done, finished) = bounded(1);
    let handler: IActivateAudioInterfaceCompletionHandler = Done(done).into();
    // SAFETY: `blob` has the layout of a PROPVARIANT (checked above for its
    // size), and it and what it points to live until Windows is done.
    unsafe {
        let operation = ActivateAudioInterfaceAsync(
            VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
            &IAudioClient::IID,
            Some((&raw const *blob).cast::<PROPVARIANT>()),
            &handler,
        )?;
        if finished.recv_timeout(PATIENCE).is_err() {
            Box::leak(blob);
            Box::leak(parameters);
            return Err(windows::core::Error::new(
                windows::Win32::Foundation::E_FAIL,
                "Windows did not answer",
            ));
        }
        let (mut result, mut client) = (HRESULT(0), None);
        operation.GetActivateResult(&mut result, &mut client)?;
        result.ok()?;
        client
            .ok_or_else(windows::core::Error::empty)?
            .cast::<IAudioClient>()
    }
}
