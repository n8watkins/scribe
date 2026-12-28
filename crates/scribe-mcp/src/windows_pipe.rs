//! The named pipe on Windows. Its name can be taken by any program while
//! Scribe is closed, so nothing is sent before the pipe's owner is known to
//! be this program's own Windows account.

use std::io;
use std::os::windows::io::AsRawHandle;
use std::time::Duration;

use scribe_assistant_wire::{
    pipe_name, ToolError, ANSWER_TIMEOUT, MAX_RESPONSE_BYTES, SEND_TIMEOUT,
};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient};
use tokio::time::timeout;
use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, LocalFree, ERROR_PIPE_BUSY, HANDLE, HLOCAL};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, GetSecurityInfo, SE_KERNEL_OBJECT,
};
use windows::Win32::Security::{
    GetTokenInformation, TokenUser, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
    TOKEN_QUERY, TOKEN_USER,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

use crate::pipe::Pipe;

/// How long to wait before trying again when every connection is taken.
const BUSY_RETRY: Duration = Duration::from_millis(50);

pub struct WindowsPipe {
    /// `None` when there is no copy of Scribe to look for.
    copy: Option<String>,
}

impl WindowsPipe {
    pub fn new(copy: Option<String>) -> Self {
        Self { copy }
    }
}

impl Pipe for WindowsPipe {
    async fn exchange(&self, request: Vec<u8>) -> Result<Vec<u8>, ToolError> {
        let copy = self.copy.as_deref().ok_or_else(ToolError::not_running)?;
        let account = this_account().map_err(|_| ToolError::failed())?;
        let name = pipe_name(copy, &account);

        let send = async {
            let mut pipe = open(&name).await?;
            if owner_of(&pipe).ok().as_ref() != Some(&account) {
                return Err(ToolError::wrong_owner());
            }
            pipe.write_all(&request)
                .await
                .map_err(|_| ToolError::not_running())?;
            Ok(pipe)
        };
        let pipe = timeout(SEND_TIMEOUT, send)
            .await
            .map_err(|_| ToolError::busy())??;
        timeout(ANSWER_TIMEOUT, read_answer(pipe))
            .await
            .map_err(|_| ToolError::busy())?
    }
}

/// Connects, and waits while all of Scribe's connections are taken.
async fn open(name: &str) -> Result<NamedPipeClient, ToolError> {
    loop {
        // Tokio's default lets the other side see who this is, but not act as
        // this account (`SECURITY_IDENTIFICATION`).
        match ClientOptions::new().open(name) {
            Ok(pipe) => return Ok(pipe),
            Err(error) if error.raw_os_error() == Some(ERROR_PIPE_BUSY.0 as i32) => {
                tokio::time::sleep(BUSY_RETRY).await;
            }
            // Scribe's pipe lets this account in, so this one is not Scribe's.
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
                return Err(ToolError::wrong_owner());
            }
            Err(_) => return Err(ToolError::not_running()),
        }
    }
}

/// The answer's line. A connection that ends without one means Scribe closed,
/// or the user disconnected this assistant during the call.
async fn read_answer(pipe: NamedPipeClient) -> Result<Vec<u8>, ToolError> {
    let mut answer = Vec::new();
    let read = BufReader::new(pipe.take(MAX_RESPONSE_BYTES as u64))
        .read_until(b'\n', &mut answer)
        .await;
    if answer.last() == Some(&b'\n') {
        Ok(answer)
    } else if read.is_ok() && answer.len() >= MAX_RESPONSE_BYTES {
        Err(ToolError::failed())
    } else {
        Err(ToolError::not_running())
    }
}

/// The SID of the account this program runs as, as text.
fn this_account() -> windows::core::Result<String> {
    let mut token = HANDLE::default();
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)? };
    let account = account_of(token);
    unsafe {
        let _ = CloseHandle(token);
    }
    account
}

fn account_of(token: HANDLE) -> windows::core::Result<String> {
    let mut needed = 0;
    // The first call only asks for the size, so it always fails.
    let _ = unsafe { GetTokenInformation(token, TokenUser, None, 0, &mut needed) };
    // u64, so the TOKEN_USER in it is aligned.
    let mut buffer = vec![0u64; (needed as usize).div_ceil(size_of::<u64>())];
    unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            Some(buffer.as_mut_ptr().cast()),
            needed,
            &mut needed,
        )?;
        sid_text((*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid)
    }
}

/// The SID of the account that owns the other end's pipe, as text.
fn owner_of(pipe: &NamedPipeClient) -> windows::core::Result<String> {
    let mut owner = PSID::default();
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    unsafe {
        GetSecurityInfo(
            HANDLE(pipe.as_raw_handle()),
            SE_KERNEL_OBJECT,
            OWNER_SECURITY_INFORMATION,
            Some(&mut owner),
            None,
            None,
            None,
            Some(&mut descriptor),
        )
        .ok()?;
        // `owner` points into the descriptor, so read it before the free.
        let text = sid_text(owner);
        let _ = LocalFree(HLOCAL(descriptor.0));
        text
    }
}

/// # Safety
///
/// `sid` must point to a valid SID.
unsafe fn sid_text(sid: PSID) -> windows::core::Result<String> {
    let mut text = PWSTR::null();
    unsafe {
        ConvertSidToStringSidW(sid, &mut text)?;
        let owned = text.to_string();
        let _ = LocalFree(HLOCAL(text.0.cast()));
        Ok(owned?)
    }
}
