//! The macOS guard: a Unix socket in `/tmp`, as `tauri-plugin-single-instance`
//! 2.5.5 does it (`platform_impl/macos.rs`).
//!
//! - the socket is `/tmp/<identifier with . and - as _>_si.sock` (`:63`-`:74`,
//!   `/tmp` because a socket path must stay under 100 characters);
//! - a copy first tries to connect (`:31`-`:61`): success means a copy is
//!   running, and the message goes to it; `NotFound` or `ConnectionRefused`
//!   means none is (a refused connection is a stale socket file left by a copy
//!   that died), so this copy removes the file and claims it; any other error
//!   runs this copy as the first one without a socket;
//! - the message is the working directory, two NULs, then the arguments
//!   joined by single NULs, with nothing after it (`:80`-`:97`); the receiver
//!   reads until the sender closes, splits at the first double NUL and splits
//!   the arguments at each NUL (`:99`-`:136`).
//!
//! What it adds: copies that start at the same moment claim the socket one at
//! a time, through a lock file next to it (the plugin lets two of them both
//! think they are first), and a stalled sender cannot hold the receiver up for
//! more than a few seconds.

use std::{
    fs::{self, File},
    io::{self, Read, Write},
    os::unix::net::{UnixListener, UnixStream},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use super::{deliver, Callback, Claim, SecondLaunch};

/// How long the receiver waits for a sender to finish writing.
const READ_TIMEOUT: Duration = Duration::from_secs(5);

/// The socket the copy for `identifier` listens on.
fn socket_path(identifier: &str) -> PathBuf {
    let identifier = identifier.replace(['.', '-'], "_");
    PathBuf::from(format!("/tmp/{identifier}_si.sock"))
}

/// The bytes a later copy sends.
fn encode(launch: &SecondLaunch) -> Vec<u8> {
    let mut data = launch.cwd.clone().into_bytes();
    data.extend_from_slice(b"\0\0");
    data.extend_from_slice(launch.args.join("\0").as_bytes());
    data
}

/// The launch a message holds. A message without the double NUL has an empty
/// working directory and one empty argument, as in the plugin.
fn decode(bytes: &[u8]) -> SecondLaunch {
    let text = String::from_utf8_lossy(bytes);
    let (cwd, args) = text.split_once("\0\0").unwrap_or_default();
    SecondLaunch {
        args: args.split('\0').map(String::from).collect(),
        cwd: cwd.to_string(),
    }
}

/// The running copy's socket and the thread that serves it. Dropping it stops
/// the thread and removes the socket file.
pub(super) struct Lock {
    path: PathBuf,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Lock {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // The thread is blocked in accept; a connection wakes it.
        let _ = UnixStream::connect(&self.path);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        let _ = fs::remove_file(&self.path);
    }
}

/// Held while a copy decides whether it is the first, so two copies starting
/// together cannot both remove the other's socket and both claim it. Released
/// when dropped. Without the lock (the file cannot be opened) the copies race
/// as the plugin's do.
#[allow(dead_code)] // held for its lock
struct ClaimLock(Option<File>);

impl ClaimLock {
    fn take(socket: &Path) -> Self {
        let path = PathBuf::from(format!("{}.lock", socket.display()));
        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .and_then(|file| file.lock().map(|()| file));
        match file {
            Ok(file) => Self(Some(file)),
            Err(error) => {
                log::warn!(
                    "single-instance: no claim lock at {}: {error}",
                    path.display()
                );
                Self(None)
            }
        }
    }
}

pub(super) fn claim(
    identifier: &str,
    on_second: Callback,
    this_launch: &SecondLaunch,
) -> Claim<Lock> {
    let socket = socket_path(identifier);
    let _claiming = ClaimLock::take(&socket);

    match notify(&socket, this_launch) {
        Ok(()) => return Claim::Forwarded,
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) => {}
        Err(error) => {
            log::warn!(
                "single-instance: could not notify the running copy, launching normally: {error}"
            );
            return Claim::Unavailable;
        }
    }

    // None is running (or the socket is a dead copy's): claim it.
    let _ = fs::remove_file(&socket);
    let listener = match UnixListener::bind(&socket) {
        Ok(listener) => listener,
        Err(error) => {
            log::error!(
                "single-instance: could not listen at {}, launching normally: {error}",
                socket.display()
            );
            return Claim::Unavailable;
        }
    };
    let stop = Arc::new(AtomicBool::new(false));
    let thread = {
        let stop = stop.clone();
        thread::Builder::new()
            .name("single-instance".into())
            .spawn(move || serve(&listener, &stop, &on_second))
    };
    match thread {
        Ok(thread) => Claim::First(Lock {
            path: socket,
            stop,
            thread: Some(thread),
        }),
        Err(error) => {
            log::error!(
                "single-instance: could not start the listener, launching normally: {error}"
            );
            let _ = fs::remove_file(&socket);
            Claim::Unavailable
        }
    }
}

fn notify(socket: &Path, launch: &SecondLaunch) -> io::Result<()> {
    let mut stream = UnixStream::connect(socket)?;
    stream.write_all(&encode(launch))?;
    stream.flush()
}

fn serve(listener: &UnixListener, stop: &AtomicBool, on_second: &Callback) {
    for stream in listener.incoming() {
        if stop.load(Ordering::SeqCst) {
            return;
        }
        match stream {
            Ok(mut stream) => {
                let _ = stream.set_read_timeout(Some(READ_TIMEOUT));
                let mut bytes = Vec::new();
                match stream.read_to_end(&mut bytes) {
                    Ok(_) => deliver(on_second, decode(&bytes)),
                    Err(error) => {
                        log::debug!("single-instance: a launch was not received: {error}")
                    }
                }
            }
            Err(error) => {
                log::debug!("single-instance: could not accept a launch: {error}");
                thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{mpsc, Barrier};

    use super::*;

    /// A name no other test or copy of Scribe uses.
    fn test_identifier(name: &str) -> String {
        format!("scribe-test-{}-{name}", std::process::id())
    }

    fn launch(cwd: &str, args: &[&str]) -> SecondLaunch {
        SecondLaunch {
            args: args.iter().map(|arg| arg.to_string()).collect(),
            cwd: cwd.to_string(),
        }
    }

    fn collecting() -> (Callback, mpsc::Receiver<SecondLaunch>) {
        let (sender, receiver) = mpsc::channel();
        (
            Box::new(move |launch| {
                let _ = sender.send(launch);
            }),
            receiver,
        )
    }

    fn first(claim: Claim<Lock>) -> Lock {
        match claim {
            Claim::First(lock) => lock,
            Claim::Unavailable => panic!("the guard was unavailable"),
            Claim::Forwarded => panic!("the guard forwarded; expected the first copy"),
        }
    }

    /// The plugin's socket name (`platform_impl/macos.rs:63`-`:74`).
    #[test]
    fn the_socket_is_named_as_the_plugin_names_it() {
        assert_eq!(
            socket_path("com.natkins.scribe.dev"),
            PathBuf::from("/tmp/com_natkins_scribe_dev_si.sock")
        );
        assert_eq!(
            socket_path("com.natkins.scribe"),
            PathBuf::from("/tmp/com_natkins_scribe_si.sock")
        );
    }

    /// The plugin's message (`platform_impl/macos.rs:80`-`:97`): the working
    /// directory, two NULs, the arguments joined by single NULs.
    #[test]
    fn the_message_is_the_plugins_message() {
        assert_eq!(
            encode(&launch("/home/me", &["Scribe", "toggle"])),
            b"/home/me\0\0Scribe\0toggle".to_vec()
        );
        assert_eq!(
            decode(b"/home/me\0\0Scribe\0toggle"),
            launch("/home/me", &["Scribe", "toggle"])
        );
        // No double NUL: the plugin's `unwrap_or_default`.
        assert_eq!(decode(b"junk"), launch("", &[""]));
    }

    #[test]
    fn a_second_copy_forwards_its_command_line_exactly() {
        let identifier = test_identifier("forward");
        let (callback, received) = collecting();
        let _lock = first(claim(&identifier, callback, &launch("/", &["first"])));

        let sent = launch(
            "/tmp/a folder/with \"quotes\" and ünïcödé 日本語",
            &[
                "/Applications/Scribe.app/Contents/MacOS/Scribe",
                "toggle",
                "two words",
                "\"quoted\"",
                "",
                "日本語 ünï",
                "--flag=a|b",
            ],
        );
        let (second_callback, none) = collecting();
        assert!(matches!(
            claim(&identifier, second_callback, &sent),
            Claim::Forwarded
        ));
        assert_eq!(received.recv_timeout(Duration::from_secs(5)).unwrap(), sent);
        assert!(none.try_recv().is_err(), "the second copy must not serve");
    }

    #[test]
    fn a_sender_that_is_not_ours_is_understood() {
        let identifier = test_identifier("raw");
        let (callback, received) = collecting();
        let _lock = first(claim(&identifier, callback, &launch("/", &["first"])));

        let mut stream = UnixStream::connect(socket_path(&identifier)).unwrap();
        stream.write_all(b"/work\0\0Scribe\0hold-start").unwrap();
        drop(stream);
        assert_eq!(
            received.recv_timeout(Duration::from_secs(5)).unwrap(),
            launch("/work", &["Scribe", "hold-start"])
        );
    }

    #[test]
    fn copies_starting_together_end_with_one_first_copy() {
        let identifier = test_identifier("race");
        let copies = 8;
        let barrier = Arc::new(Barrier::new(copies));
        let handles: Vec<_> = (0..copies)
            .map(|index| {
                let identifier = identifier.clone();
                let barrier = barrier.clone();
                thread::spawn(move || {
                    let (callback, _received) = collecting();
                    barrier.wait();
                    let claim = claim(
                        &identifier,
                        callback,
                        &launch("/", &["copy", &index.to_string()]),
                    );
                    // Hold the lock until every copy has decided.
                    barrier.wait();
                    claim
                })
            })
            .collect();
        let claims: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        let firsts = claims
            .iter()
            .filter(|c| matches!(c, Claim::First(_)))
            .count();
        let forwarded = claims
            .iter()
            .filter(|c| matches!(c, Claim::Forwarded))
            .count();
        assert_eq!((firsts, forwarded), (1, copies - 1));
    }

    #[test]
    fn a_dead_copys_socket_is_taken_over() {
        let identifier = test_identifier("stale");
        let path = socket_path(&identifier);
        // A socket file with nobody listening: what a killed copy leaves.
        drop(UnixListener::bind(&path).unwrap());
        assert!(path.exists());
        let (callback, _received) = collecting();
        let lock = first(claim(&identifier, callback, &launch("/", &["a"])));
        drop(lock);
        assert!(!path.exists(), "dropping the guard removes the socket");
    }

    #[test]
    fn dropping_the_guard_lets_the_next_copy_be_first() {
        let identifier = test_identifier("release");
        let (callback, _received) = collecting();
        let lock = first(claim(&identifier, callback, &launch("/", &["a"])));
        drop(lock);
        let (callback, _received) = collecting();
        let _again = first(claim(&identifier, callback, &launch("/", &["b"])));
    }

    #[test]
    fn a_panicking_handler_does_not_end_the_guard() {
        let identifier = test_identifier("panic");
        let (sender, received) = mpsc::channel();
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = calls.clone();
        let _lock = first(claim(
            &identifier,
            Box::new(move |launch| {
                if counted.fetch_add(1, Ordering::SeqCst) == 0 {
                    panic!("the first launch breaks the handler");
                }
                let _ = sender.send(launch);
            }),
            &launch("/", &["a"]),
        ));
        let (second, _none) = collecting();
        assert!(matches!(
            claim(&identifier, second, &launch("/", &["x"])),
            Claim::Forwarded
        ));
        let (second, _none) = collecting();
        assert!(matches!(
            claim(&identifier, second, &launch("/", &["y"])),
            Claim::Forwarded
        ));
        assert_eq!(
            received.recv_timeout(Duration::from_secs(5)).unwrap(),
            launch("/", &["y"])
        );
    }
}
