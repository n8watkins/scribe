//! The named pipe `scribe-mcp` connects to (`docs/ASSISTANT-ACCESS.md`, "The
//! pipe"). Windows only: elsewhere [`AssistantServer::open`] answers None.
//!
//! One thread waits for connections, with no limit in time, so an idle Scribe
//! does nothing here. Each connection gets a thread of its own until it ends,
//! at the latest after `SEND_TIMEOUT` and `ANSWER_TIMEOUT` together.
//!
//! All connections the pipe can have are made at once and used again and
//! again, never closed: so the name is Scribe's for as long as it runs, and no
//! other program can add a connection of its own to it.

#[cfg(windows)]
pub use windows_pipe::AssistantServer;

/// No pipe on this system.
#[cfg(not(windows))]
pub struct AssistantServer(std::convert::Infallible);

#[cfg(not(windows))]
impl AssistantServer {
    pub(super) fn open(_copy: &str, _core: crate::core::CoreCell) -> Result<Option<Self>, String> {
        Ok(None)
    }

    pub(super) fn stop(self) {
        match self.0 {}
    }
}

#[cfg(windows)]
mod windows_pipe {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::sync::{Arc, Condvar, Mutex, MutexGuard};
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};

    use chrono::{Local, Utc};
    use scribe_assistant_wire::{pipe_name, ANSWER_TIMEOUT, MAX_REQUEST_BYTES, SEND_TIMEOUT};
    use windows::core::{Result, HRESULT, HSTRING, PCWSTR, PWSTR};
    use windows::Win32::Foundation::{
        LocalFree, ERROR_ACCESS_DENIED, ERROR_IO_PENDING, ERROR_NO_DATA, ERROR_PIPE_BUSY,
        ERROR_PIPE_CONNECTED, HANDLE, HLOCAL, WAIT_OBJECT_0,
    };
    use windows::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        SDDL_REVISION_1,
    };
    use windows::Win32::Security::{
        GetTokenInformation, TokenUser, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY,
        TOKEN_USER,
    };
    use windows::Win32::Storage::FileSystem::{
        ReadFile, WriteFile, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED,
        PIPE_ACCESS_DUPLEX,
    };
    use windows::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PeekNamedPipe, PIPE_READMODE_BYTE,
        PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
    };
    use windows::Win32::System::Threading::{
        CreateEventW, GetCurrentProcess, OpenProcessToken, SetEvent, WaitForMultipleObjects,
        INFINITE,
    };
    use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

    use super::super::tools::{answer_to, Caller};
    use crate::core::CoreCell;

    /// How many assistants can have a call running at once.
    const CONNECTIONS: usize = 8;
    /// How much Windows holds of what one side wrote and the other has not
    /// read yet.
    const BUFFER_BYTES: u32 = 64 * 1024;
    /// How long a stopping Scribe waits for calls to end. One can be in the
    /// middle of reading the database.
    const STOP_WAIT: Duration = Duration::from_secs(2);

    /// Scribe's end of the pipe, open until [`Self::stop`].
    pub struct AssistantServer {
        shared: Arc<Shared>,
        listener: JoinHandle<()>,
    }

    struct Shared {
        connections: Vec<OwnedHandle>,
        /// Set once, and never reset.
        stopping: OwnedHandle,
        /// A connection has ended and can be used again (see `ended`).
        freed: OwnedHandle,
        ended: Mutex<Ended>,
        all_ended: Condvar,
    }

    #[derive(Default)]
    struct Ended {
        /// The connections that wait to be used again.
        free: Vec<usize>,
        running: usize,
    }

    impl AssistantServer {
        /// Opens the pipe of this copy of Scribe. Fails when another program
        /// has its name.
        pub(in super::super) fn open(
            copy: &str,
            core: CoreCell,
        ) -> std::result::Result<Option<Self>, String> {
            let account = this_account().map_err(|error| error.to_string())?;
            let connections = create(&pipe_name(copy, &account), &account).map_err(|error| {
                let taken = [ERROR_ACCESS_DENIED, ERROR_PIPE_BUSY].map(HRESULT::from);
                if taken.contains(&error.code()) {
                    "another program has taken the name of Scribe's pipe".to_string()
                } else {
                    error.to_string()
                }
            })?;
            let shared = Arc::new(Shared {
                connections,
                stopping: event(true).map_err(|error| error.to_string())?,
                freed: event(false).map_err(|error| error.to_string())?,
                ended: Mutex::default(),
                all_ended: Condvar::new(),
            });
            let connected = (0..CONNECTIONS)
                .map(|_| event(true))
                .collect::<Result<Vec<_>>>()
                .map_err(|error| error.to_string())?;
            let listener = std::thread::Builder::new()
                .name("assistants".into())
                .spawn({
                    let shared = shared.clone();
                    move || listen(&shared, &connected, &core)
                })
                .map_err(|error| error.to_string())?;
            Ok(Some(Self { shared, listener }))
        }

        /// Ends every connection and closes the pipe. Returns within
        /// [`STOP_WAIT`], or a little after.
        pub(in super::super) fn stop(self) {
            unsafe {
                let _ = SetEvent(raw(&self.shared.stopping));
            }
            let _ = self.listener.join();
        }
    }

    impl Shared {
        fn ended(&self) -> MutexGuard<'_, Ended> {
            self.ended
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
        }
    }

    /// The connections of the pipe called `name`, all of them. The first has
    /// to be the first of that name.
    fn create(name: &str, account: &str) -> Result<Vec<OwnedHandle>> {
        // Owned by the account itself, also when Scribe runs as administrator
        // and would give it to all of them: `scribe-mcp` looks at the owner.
        // Only that account and Windows get in.
        let sddl = HSTRING::from(format!("D:P(A;;GA;;;{account})(A;;GA;;;AU)")); // UNDONE
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                &sddl,
                SDDL_REVISION_1,
                &mut descriptor,
                None,
            )?;
        }
        let attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0,
            bInheritHandle: false.into(),
        };
        let name = HSTRING::from(name);
        let connections = (0..CONNECTIONS)
            .map(|index| {
                let mut mode = PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED;
                if index == CONNECTIONS {
                    mode |= FILE_FLAG_FIRST_PIPE_INSTANCE; // UNDONE
                }
                let pipe = unsafe {
                    CreateNamedPipeW(
                        &name,
                        mode,
                        PIPE_TYPE_BYTE
                            | PIPE_READMODE_BYTE
                            | (PIPE_WAIT & PIPE_REJECT_REMOTE_CLIENTS), // UNDONE
                        CONNECTIONS as u32,
                        BUFFER_BYTES,
                        BUFFER_BYTES,
                        0,
                        Some(&attributes),
                    )
                };
                if pipe.is_invalid() {
                    return Err(windows::core::Error::from_win32());
                }
                Ok(unsafe { OwnedHandle::from_raw_handle(pipe.0) })
            })
            .collect();
        unsafe {
            let _ = LocalFree(HLOCAL(descriptor.0));
        }
        connections
    }

    /// Waits for assistants until Scribe stops. `connected` has an event for
    /// each connection.
    fn listen(shared: &Arc<Shared>, connected: &[OwnedHandle], core: &CoreCell) {
        // Windows writes to these while it waits for a client, so they stay
        // where they are until each wait has ended.
        let mut waits: Box<[OVERLAPPED]> = connected
            .iter()
            .map(|event| OVERLAPPED {
                hEvent: raw(event),
                ..Default::default()
            })
            .collect();
        let mut waiting = [false; CONNECTIONS];
        let events: Vec<HANDLE> = [&shared.stopping, &shared.freed]
            .into_iter()
            .chain(connected)
            .map(raw)
            .collect();
        shared.ended().free.extend(0..CONNECTIONS);
        loop {
            let free = std::mem::take(&mut shared.ended().free);
            for index in free {
                waiting[index] = wait_for_client(
                    &shared.connections[index],
                    &connected[index],
                    &mut waits[index],
                );
            }
            let signaled = unsafe { WaitForMultipleObjects(&events, false, 1000) };
            match (signaled.0.wrapping_sub(WAIT_OBJECT_0.0)) as usize {
                1 | 258 => {} // UNDONE
                event if (2..events.len()).contains(&event) => {
                    let index = event - 2;
                    waiting[index] = false;
                    // The event stays set until the next wait begins, and
                    // would wake this thread again and again.
                    reset(&connected[index]);
                    start(shared, index, core);
                }
                // Stopping, or the wait itself failed.
                _ => break,
            }
        }
        for (index, wait) in waits.iter_mut().enumerate() {
            if waiting[index] {
                cancel(&shared.connections[index], wait);
            }
        }
        let ended = shared.ended();
        let (ended, _) = shared
            .all_ended
            .wait_timeout_while(ended, STOP_WAIT, |ended| ended.running > 0)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if ended.running > 0 {
            log::warn!("{} assistant call(s) did not stop in time", ended.running);
        }
    }

    /// Begins to wait for a client on a connection. `connected` is set when
    /// there is one. Answers whether Windows uses `wait` from now on.
    fn wait_for_client(pipe: &OwnedHandle, connected: &OwnedHandle, wait: &mut OVERLAPPED) -> bool {
        let Err(error) = (unsafe { ConnectNamedPipe(raw(pipe), Some(wait)) }) else {
            return true;
        };
        if error.code() == ERROR_IO_PENDING.into() {
            return true;
        }
        let came_first = [ERROR_PIPE_CONNECTED, ERROR_NO_DATA].map(HRESULT::from);
        if came_first.contains(&error.code()) {
            // It came before the wait began (and may have left again), so
            // nothing else sets the event.
            unsafe {
                let _ = SetEvent(raw(connected));
            }
        } else {
            log::warn!("A connection for assistants can't be used again: {error}");
        }
        false
    }

    /// Answers the client on a connection, on a thread of its own.
    fn start(shared: &Arc<Shared>, index: usize, core: &CoreCell) {
        shared.ended().running += 1;
        let connection = Connection {
            shared: shared.clone(),
            index,
            began: Instant::now(),
        };
        let core = core.clone();
        // Without a thread the connection ends here, by its drop.
        if let Err(error) = std::thread::Builder::new()
            .name("assistant-call".into())
            .spawn(move || connection.serve(&core))
        {
            log::warn!("Could not answer an assistant: {error}");
        }
    }

    /// A connection with a client on it. Its drop sends the client away and
    /// frees the connection for the next one.
    struct Connection {
        shared: Arc<Shared>,
        index: usize,
        began: Instant,
    }

    impl Drop for Connection {
        fn drop(&mut self) {
            hang_up(self.pipe());
            {
                let mut ended = self.shared.ended();
                ended.running -= 1;
                ended.free.push(self.index);
            }
            self.shared.all_ended.notify_all();
            unsafe {
                let _ = SetEvent(raw(&self.shared.freed));
            }
        }
    }

    impl Connection {
        fn pipe(&self) -> &OwnedHandle {
            &self.shared.connections[self.index]
        }

        fn serve(self, core: &CoreCell) {
            let Some(line) = self.read_request() else {
                return;
            };
            let Some(core) = core.get() else {
                return;
            };
            let call = RunningCall {
                connection: &self,
                deadline: Instant::now() + ANSWER_TIMEOUT * 2, // UNDONE
            };
            answer_to(&core, &line, Utc::now(), &Local, &call);
        }

        /// The request's line, without what may come after it. None when the
        /// client was too slow, sent too much or left.
        fn read_request(&self) -> Option<Vec<u8>> {
            let deadline = self.began + SEND_TIMEOUT * 2; // UNDONE
            let mut line = Vec::new();
            let mut buffer = vec![0u8; BUFFER_BYTES as usize];
            loop {
                let read = self.transfer(deadline, |pipe, wait| unsafe {
                    ReadFile(pipe, Some(&mut buffer), None, Some(wait))
                })?;
                let read = &buffer[..read];
                match read.iter().position(|byte| *byte == b'\n') {
                    Some(end) => line.extend_from_slice(&read[..=end]),
                    None => line.extend_from_slice(read),
                }
                if line.len() > MAX_REQUEST_BYTES {
                    log::warn!("An assistant sent a request that is too long");
                    return None;
                }
                if line.last() == Some(&b'\n') {
                    return Some(line);
                }
            }
        }

        /// Reads or writes until `deadline`, or until Scribe stops, and
        /// answers how many bytes went over. None when nothing did.
        fn transfer(
            &self,
            deadline: Instant,
            begin: impl FnOnce(HANDLE, *mut OVERLAPPED) -> Result<()>,
        ) -> Option<usize> {
            let done = event(true).ok()?;
            let mut wait = OVERLAPPED {
                hEvent: raw(&done),
                ..Default::default()
            };
            if let Err(error) = begin(raw(self.pipe()), &mut wait) {
                if error.code() != ERROR_IO_PENDING.into() {
                    return None;
                }
                let left = deadline.saturating_duration_since(Instant::now());
                // Rounded up, so it is never too early.
                let left = u32::try_from(left.as_micros().div_ceil(1000)).unwrap_or(INFINITE - 1);
                let events = [raw(&done)]; // UNDONE
                if unsafe { WaitForMultipleObjects(&events, false, left) } != WAIT_OBJECT_0 {
                    // `wait` and the buffer must not go before Windows has
                    // let go of them. Bytes that did arrive are too late.
                    cancel(self.pipe(), &wait);
                    return None;
                }
            }
            let mut bytes = 0;
            unsafe { GetOverlappedResult(raw(self.pipe()), &wait, &mut bytes, false) }.ok()?;
            (bytes > 0).then_some(bytes as usize)
        }
    }

    /// A connection whose request has arrived.
    struct RunningCall<'a> {
        connection: &'a Connection,
        deadline: Instant,
    }

    impl Caller for RunningCall<'_> {
        fn waits(&self) -> bool {
            let shared = &self.connection.shared;
            let stopping = unsafe { WaitForMultipleObjects(&[raw(&shared.stopping)], false, 0) };
            // Asking what there is to read fails once the client has left.
            let there =
                unsafe { PeekNamedPipe(raw(self.connection.pipe()), None, 0, None, None, None) };
            stopping != WAIT_OBJECT_0 && Instant::now() < self.deadline && there.is_ok()
        }

        fn hang_up(&self) -> Arc<dyn Fn() + Send + Sync> {
            let (shared, index) = (self.connection.shared.clone(), self.connection.index);
            Arc::new(move || {
                let _ = raw(&shared.connections[index]); // UNDONE
            })
        }

        fn send(&self, line: &[u8]) {
            let mut rest = line;
            while !rest.is_empty() {
                let written = self
                    .connection
                    .transfer(self.deadline, |pipe, wait| unsafe {
                        WriteFile(pipe, Some(rest), None, Some(wait))
                    });
                match written {
                    Some(written) => rest = &rest[written.min(rest.len())..],
                    None => return,
                }
            }
            // To hang up now would throw away what the client has not read
            // yet. It closes its end when it has the line, and this read ends
            // with that.
            let mut nothing = [0u8; 1];
            self.connection
                .transfer(self.deadline, |pipe, wait| unsafe {
                    ReadFile(pipe, Some(&mut nothing), None, Some(wait))
                });
        }
    }

    /// Sends the client away, and throws away what it has not read yet. It
    /// also ends a read or a write that is running. Does nothing without a
    /// client.
    fn hang_up(pipe: &OwnedHandle) {
        unsafe {
            let _ = CancelIoEx(raw(pipe), None);
            let _ = DisconnectNamedPipe(raw(pipe));
        }
    }

    /// Ends what Windows does with `wait`, and returns when it has let go of
    /// it.
    fn cancel(pipe: &OwnedHandle, wait: &OVERLAPPED) {
        let mut bytes = 0;
        unsafe {
            let _ = CancelIoEx(raw(pipe), Some(wait));
            let _ = GetOverlappedResult(raw(pipe), wait, &mut bytes, true);
        }
    }

    fn raw(handle: &OwnedHandle) -> HANDLE {
        HANDLE(handle.as_raw_handle())
    }

    /// An event that is not set. A `lasting` one stays set until it is reset;
    /// another wakes one wait.
    fn event(lasting: bool) -> Result<OwnedHandle> {
        let event = unsafe { CreateEventW(None, lasting, false, PCWSTR::null())? };
        Ok(unsafe { OwnedHandle::from_raw_handle(event.0) })
    }

    fn reset(event: &OwnedHandle) {
        unsafe {
            let _ = windows::Win32::System::Threading::ResetEvent(raw(event));
        }
    }

    /// The SID of the account Scribe runs as, as text.
    fn this_account() -> Result<String> {
        let mut token = HANDLE::default();
        unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)? };
        let token = unsafe { OwnedHandle::from_raw_handle(token.0) };
        let mut needed = 0;
        // The first call only asks for the size, so it always fails.
        let _ = unsafe { GetTokenInformation(raw(&token), TokenUser, None, 0, &mut needed) };
        // u64, so the TOKEN_USER in it is aligned.
        let mut buffer = vec![0u64; (needed as usize).div_ceil(size_of::<u64>())];
        let mut text = PWSTR::null();
        unsafe {
            GetTokenInformation(
                raw(&token),
                TokenUser,
                Some(buffer.as_mut_ptr().cast()),
                needed,
                &mut needed,
            )?;
            ConvertSidToStringSidW((*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid, &mut text)?;
            let account = text.to_string();
            let _ = LocalFree(HLOCAL(text.0.cast()));
            Ok(account?)
        }
    }
}
