//! The Linux guard: a D-Bus name on the session bus, as
//! `tauri-plugin-single-instance` 2.5.5 does it (`platform_impl/linux.rs`).
//!
//! - the name is `<identifier>.SingleInstance`, and the object path is that
//!   name with dots as slashes and dashes as underscores, under a leading
//!   slash (`:49`-`:62`);
//! - the first copy owns the name without replacing or allowing the
//!   replacement of an owner, and serves the interface `org.SingleInstance.DBus`
//!   with one method, `ExecuteCallback(argv: as, cwd: s)` (`:36`-`:41`,
//!   `:63`-`:85`);
//! - a copy that finds the name taken calls that method with its own
//!   arguments and working directory (`:94`-`:118`) and, once the first copy
//!   has answered, exits;
//! - with no session bus, or one that cannot be reached, the copy runs as the
//!   first one (`:68`-`:76`, `:119`-`:126`).
//!
//! A copy that finds the name taken but cannot get an answer from its owner
//! does not run either, as the plugin's does not (its setup fails): a second
//! copy beside a stuck first one would fight it over the hotkeys and the
//! database. The reason is logged.

use std::sync::Mutex;

use zbus::{blocking::Connection, interface, names::WellKnownName};

use super::{deliver, Callback, Claim, SecondLaunch};

/// The interface, the method and the name suffix of the plugin.
const INTERFACE: &str = "org.SingleInstance.DBus";
const METHOD: &str = "ExecuteCallback";
const NAME_SUFFIX: &str = ".SingleInstance";

/// The bus name and the object path for `identifier`.
fn names(identifier: &str) -> (String, String) {
    let name = format!("{identifier}{NAME_SUFFIX}");
    let mut path = name.replace('.', "/").replace('-', "_");
    if !path.starts_with('/') {
        path = format!("/{path}");
    }
    (name, path)
}

/// Owns the name on the bus; releases it when dropped.
pub(super) struct Lock {
    connection: Connection,
    name: String,
}

impl Drop for Lock {
    fn drop(&mut self) {
        if let Ok(name) = WellKnownName::try_from(self.name.as_str()) {
            let _ = self.connection.release_name(name);
        }
    }
}

struct Receiver {
    on_second: Mutex<Callback>,
}

#[interface(name = "org.SingleInstance.DBus")]
impl Receiver {
    fn execute_callback(&self, argv: Vec<String>, cwd: String) {
        let launch = SecondLaunch { args: argv, cwd };
        match self.on_second.lock() {
            Ok(on_second) => deliver(&on_second, launch),
            Err(poisoned) => deliver(&poisoned.into_inner(), launch),
        }
    }
}

pub(super) fn claim(
    identifier: &str,
    on_second: Callback,
    this_launch: &SecondLaunch,
) -> Claim<Lock> {
    let (name, path) = names(identifier);
    let builder = match zbus::blocking::connection::Builder::session() {
        Ok(builder) => builder,
        Err(error) => {
            log::warn!(
                "single-instance: invalid D-Bus session address, launching normally: {error}"
            );
            return Claim::Unavailable;
        }
    };
    let receiver = Receiver {
        on_second: Mutex::new(on_second),
    };
    let built = builder
        .name(name.as_str())
        .and_then(|builder| {
            builder
                .replace_existing_names(false)
                .allow_name_replacements(false)
                .serve_at(path.as_str(), receiver)
        })
        .and_then(|builder| builder.build());
    match built {
        Ok(connection) => Claim::First(Lock { connection, name }),
        Err(zbus::Error::NameTaken) => forward(&name, &path, this_launch),
        // Without a session bus there is no way to find other copies.
        Err(error) => {
            log::warn!(
                "single-instance: D-Bus session bus unavailable, launching normally: {error}"
            );
            Claim::Unavailable
        }
    }
}

fn forward(name: &str, path: &str, launch: &SecondLaunch) -> Claim<Lock> {
    let result = Connection::session().and_then(|connection| {
        connection.call_method(
            Some(name),
            path,
            Some(INTERFACE),
            METHOD,
            &(launch.args.as_slice(), launch.cwd.as_str()),
        )
    });
    match result {
        Ok(_) => Claim::Forwarded,
        Err(error) => Claim::ForwardFailed(format!(
            "could not hand this launch to the running copy over D-Bus: {error}"
        )),
    }
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{mpsc, Arc, Barrier},
        thread,
        time::Duration,
    };

    use super::*;

    fn test_identifier(name: &str) -> String {
        format!("com.scribetest.p{}-{name}", std::process::id())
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
            Claim::Unavailable => panic!("no session bus: run under dbus-run-session"),
            _ => panic!("the guard forwarded; expected the first copy"),
        }
    }

    /// The plugin's name and object path (`platform_impl/linux.rs:49`-`:62`).
    #[test]
    fn the_name_and_path_are_the_plugins() {
        assert_eq!(
            names("com.natkins.scribe"),
            (
                "com.natkins.scribe.SingleInstance".to_string(),
                "/com/natkins/scribe/SingleInstance".to_string()
            )
        );
        assert_eq!(
            names("com.natkins.scribe.dev"),
            (
                "com.natkins.scribe.dev.SingleInstance".to_string(),
                "/com/natkins/scribe/dev/SingleInstance".to_string()
            )
        );
        // Dashes become underscores in the path only.
        assert_eq!(
            names("org.my-app"),
            (
                "org.my-app.SingleInstance".to_string(),
                "/org/my_app/SingleInstance".to_string()
            )
        );
    }

    #[test]
    #[ignore = "needs a D-Bus session bus: dbus-run-session -- cargo test -- --ignored"]
    fn a_second_copy_forwards_its_command_line_exactly() {
        let identifier = test_identifier("forward");
        let (callback, received) = collecting();
        let _lock = first(claim(&identifier, callback, &launch("/", &["first"])));

        let sent = launch(
            "/tmp/a folder/with \"quotes\" and ünïcödé 日本語",
            &[
                "/usr/bin/Scribe",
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

    /// A caller that is not this code: the plugin's call, written out with
    /// the names and the signature the plugin documents.
    #[test]
    #[ignore = "needs a D-Bus session bus: dbus-run-session -- cargo test -- --ignored"]
    fn the_plugins_call_reaches_the_receiver() {
        let identifier = test_identifier("plugin-call");
        let (callback, received) = collecting();
        let _lock = first(claim(&identifier, callback, &launch("/", &["first"])));
        let (name, path) = names(&identifier);
        let connection = Connection::session().unwrap();
        connection
            .call_method(
                Some(name.as_str()),
                path.as_str(),
                Some("org.SingleInstance.DBus"),
                "ExecuteCallback",
                &(vec!["Scribe".to_string(), "toggle".to_string()], "/work"),
            )
            .unwrap();
        assert_eq!(
            received.recv_timeout(Duration::from_secs(5)).unwrap(),
            launch("/work", &["Scribe", "toggle"])
        );
    }

    #[test]
    #[ignore = "needs a D-Bus session bus: dbus-run-session -- cargo test -- --ignored"]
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

    /// A name owner that does not serve the interface (a stuck or foreign
    /// owner): the launch cannot be handed over, and that is reported.
    #[test]
    #[ignore = "needs a D-Bus session bus: dbus-run-session -- cargo test -- --ignored"]
    fn a_copy_that_cannot_be_reached_is_a_failed_forward() {
        let identifier = test_identifier("unreachable");
        let (name, _) = names(&identifier);
        struct Other;
        #[interface(name = "org.example.Other")]
        impl Other {}
        // Owns the name but serves another object, so the call is answered
        // with an error.
        let _owner = zbus::blocking::connection::Builder::session()
            .unwrap()
            .name(name.as_str())
            .unwrap()
            .serve_at("/org/example/Other", Other)
            .unwrap()
            .build()
            .unwrap();
        let (callback, _received) = collecting();
        match claim(&identifier, callback, &launch("/", &["a"])) {
            Claim::ForwardFailed(reason) => assert!(reason.contains("D-Bus"), "{reason}"),
            Claim::Forwarded => panic!("reported a forward that never happened"),
            _ => panic!("expected a failed forward"),
        }
    }

    #[test]
    #[ignore = "needs a D-Bus session bus: dbus-run-session -- cargo test -- --ignored"]
    fn dropping_the_guard_lets_the_next_copy_be_first() {
        let identifier = test_identifier("release");
        let (callback, _received) = collecting();
        let lock = first(claim(&identifier, callback, &launch("/", &["a"])));
        drop(lock);
        let (callback, _received) = collecting();
        let _again = first(claim(&identifier, callback, &launch("/", &["b"])));
    }

    /// No session bus: the copy runs as the first one instead of failing.
    #[test]
    fn without_a_session_bus_the_copy_runs_unguarded() {
        let _one_child = crate::instance::CHILD_PROCESS_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        // A bus address nothing listens on, set for the child process only.
        let outcome = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "instance::linux::tests::child_claims_without_a_bus",
                "--exact",
                "--ignored",
            ])
            .env(
                "DBUS_SESSION_BUS_ADDRESS",
                "unix:path=/nonexistent/scribe-test-bus",
            )
            .output()
            .unwrap();
        let report = String::from_utf8_lossy(&outcome.stdout);
        assert!(
            outcome.status.success() && report.contains("1 passed"),
            "{report}"
        );
    }

    /// Run by the test above in a child process with a dead bus address.
    #[test]
    #[ignore = "run by without_a_session_bus_the_copy_runs_unguarded"]
    fn child_claims_without_a_bus() {
        // Only meaningful in the child; a plain `--ignored` run has a bus.
        if std::env::var("DBUS_SESSION_BUS_ADDRESS").as_deref()
            != Ok("unix:path=/nonexistent/scribe-test-bus")
        {
            return;
        }
        let identifier = test_identifier("nobus");
        let (callback, _received) = collecting();
        assert!(matches!(
            claim(&identifier, callback, &launch("/", &["a"])),
            Claim::Unavailable
        ));
    }
}
