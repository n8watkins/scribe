//! `scribe-mcp`: what Claude, Codex and other assistants start to use Scribe.
//! They speak MCP on stdin and stdout; each call goes on to the running
//! Scribe over its named pipe (`docs/ASSISTANT-ACCESS.md`, section 1). It
//! holds no data and decides nothing about access: Scribe checks the key and
//! the levels on every call.
//!
//! It always starts and always lists its tools. When Scribe is closed or the
//! key is missing, the calls say so.
//!
//! Only MCP goes to stdout. Anything else would break the connection, so
//! whatever has to be said goes to stderr.

use std::process::ExitCode;

use rmcp::service::ServerInitializeError;
use rmcp::ServiceExt;
use scribe_assistant_wire::{Call, KEY_VARIABLE};

#[cfg(any(windows, test))]
mod copy;
mod pipe;
mod server;
#[cfg(windows)]
mod windows_pipe;

fn main() -> ExitCode {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("scribe-mcp could not start: {error}");
            return ExitCode::FAILURE;
        }
    };
    let result = runtime.block_on(run());
    // Without this, a read of stdin that is still waiting would hold the exit.
    runtime.shutdown_background();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("scribe-mcp stopped: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Serves until the assistant closes stdin.
async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let key = std::env::var(KEY_VARIABLE).ok();
    let server = server::Server::new(key, pipe::to_scribe());

    // Lets Scribe show the assistant as connected before its first call. If
    // Scribe is closed there is nobody to tell.
    let scribe = server.scribe();
    tokio::spawn(async move {
        let _ = scribe
            .call(Call::Hello {
                program_version: env!("CARGO_PKG_VERSION").into(),
            })
            .await;
    });

    match server.serve(rmcp::transport::stdio()).await {
        Ok(running) => {
            running.waiting().await?;
            Ok(())
        }
        // Started and stopped without a request, as a client may do to test it.
        Err(ServerInitializeError::ConnectionClosed(_)) => Ok(()),
        Err(error) => Err(error.into()),
    }
}
