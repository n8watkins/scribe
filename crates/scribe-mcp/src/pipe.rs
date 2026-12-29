//! The way to Scribe, behind a trait so the tests can stand in for it.

use std::future::Future;

use scribe_assistant_wire::ToolError;

/// One request and its answer, on a connection of their own.
pub trait Pipe: Send + Sync + 'static {
    /// Sends `request`, a whole line, and returns the answer's line. Dropping
    /// the future closes the connection, which is how a call is cancelled.
    fn exchange(&self, request: Vec<u8>)
        -> impl Future<Output = Result<Vec<u8>, ToolError>> + Send;
}

/// The running Scribe's pipe.
#[cfg(windows)]
pub fn to_scribe() -> impl Pipe {
    let copy = crate::copy::copy_name(std::env::var_os(scribe_assistant_wire::COPY_VARIABLE));
    crate::windows_pipe::WindowsPipe::new(copy)
}

/// Scribe answers assistants on Windows only.
#[cfg(not(windows))]
pub fn to_scribe() -> impl Pipe {
    struct NoPipe;

    impl Pipe for NoPipe {
        async fn exchange(&self, _request: Vec<u8>) -> Result<Vec<u8>, ToolError> {
            Err(ToolError::not_running())
        }
    }

    NoPipe
}
