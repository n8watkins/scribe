//! The Tauri side of the engine's seams: [`TauriHost`], the engine's
//! [`Host`] on top of Tauri, and the folders Tauri resolves, checked against
//! the engine's own [`Paths`].

use std::path::Path;

use scribe_core::{
    app_state::AppStatus,
    error::CommandError,
    events::CoreEvent,
    host::{Flavor, Host},
    paths::Paths,
    settings::AppSettings,
};
use scribe_desktop::autostart::{self, Entry};
use tauri::{AppHandle, Emitter, Manager, Runtime};
use tauri_plugin_global_shortcut::{GlobalShortcutExt as _, Shortcut};
use tauri_plugin_notification::NotificationExt as _;
use tauri_plugin_opener::OpenerExt as _;

/// The engine's host in the Tauri shell: events go to every webview through
/// `app.emit`, the tray and the main window are the shell's own.
pub struct TauriHost {
    app: AppHandle,
    paths: Paths,
    flavor: Flavor,
}

impl TauriHost {
    pub fn new(app: AppHandle, paths: Paths) -> Self {
        let flavor = Flavor::from_identifier(&app.config().identifier);
        // The startup entry is written under the product name (`package_info().name`, as the
        // autostart plugin did) but read under the flavour's
        // (`autostart::read_registration`, from the identifier); they must
        // be the same name. Checked in every build, like the folders.
        let product_name = &app.package_info().name;
        if product_name != flavor.product_name() {
            log::error!(
                "The app's product name {:?} differs from its flavour's {:?}",
                product_name,
                flavor.product_name()
            );
        }
        debug_assert_eq!(product_name, flavor.product_name());
        Self { app, paths, flavor }
    }

    /// The sign-in entry for this copy, named after the product ("Scribe",
    /// "Scribe Dev"); on Windows it starts Scribe with
    /// [`scribe_core::autostart::SIGN_IN_FLAG`].
    fn autostart_entry(&self) -> Result<Entry, String> {
        let flags: &[&str] = if cfg!(windows) {
            &[scribe_core::autostart::SIGN_IN_FLAG]
        } else {
            &[]
        };
        Entry::for_this_app(&self.app.package_info().name, flags).map_err(|error| error.to_string())
    }
}

impl Host for TauriHost {
    /// Exactly what the engine's `app.emit(name, payload)` calls send: the
    /// event serializes as its bare payload.
    fn emit(&self, event: CoreEvent) {
        let _ = self.app.emit(event.name(), &event);
    }

    fn paths(&self) -> &Paths {
        &self.paths
    }

    fn flavor(&self) -> Flavor {
        self.flavor
    }

    fn update_tray_status(&self, status: AppStatus) {
        crate::tray::update_tray_status(&self.app, status);
    }

    fn update_engine_summary(&self, summary: String) {
        crate::tray::update_engine_summary(&self.app, summary);
    }

    fn sync_settings(&self, settings: &AppSettings) {
        crate::tray::sync_settings(&self.app, settings);
    }

    fn open_dashboard(&self, route: Option<&str>) -> Result<(), CommandError> {
        crate::tray::open_dashboard(&self.app, route)
    }

    fn toggle_dashboard(&self) -> Result<(), CommandError> {
        crate::tray::toggle_dashboard(&self.app)
    }

    fn main_window_logical_size(&self) -> Option<(u32, u32)> {
        crate::window_size::current_logical(&self.app)
    }

    fn app_version(&self) -> String {
        app_version(&self.app)
    }

    /// `AppHandle::exit` only asks the event loop to exit, so it is safe from
    /// any thread; the exit path in `lib.rs` then stops the engine.
    fn exit(&self, code: i32) {
        self.app.exit(code);
    }

    fn open_path(&self, path: &Path) -> Result<(), String> {
        self.app
            .opener()
            .open_path(path.to_string_lossy(), None::<&str>)
            .map_err(|error| error.to_string())
    }

    fn open_url(&self, url: &str) -> Result<(), String> {
        self.app
            .opener()
            .open_url(url, None::<&str>)
            .map_err(|error| error.to_string())
    }

    fn notify(&self, title: &str, body: &str) -> Result<(), String> {
        self.app
            .notification()
            .builder()
            .title(title)
            .body(body)
            .show()
            .map_err(|error| error.to_string())
    }

    fn register_shortcut(&self, shortcut: Shortcut) -> Result<(), String> {
        self.app
            .global_shortcut()
            .register(shortcut)
            .map_err(|error| error.to_string())
    }

    fn unregister_shortcut(&self, shortcut: Shortcut) -> Result<(), String> {
        self.app
            .global_shortcut()
            .unregister(shortcut)
            .map_err(|error| error.to_string())
    }

    fn is_shortcut_registered(&self, shortcut: Shortcut) -> bool {
        self.app.global_shortcut().is_registered(shortcut)
    }

    fn launch_at_login(&self) -> Result<bool, String> {
        let entry = self.autostart_entry()?;
        autostart::is_enabled(&entry).map_err(|error| error.to_string())
    }

    fn set_launch_at_login(&self, enabled: bool) -> Result<(), String> {
        let entry = self.autostart_entry()?;
        let result = if enabled {
            autostart::enable(&entry)
        } else {
            autostart::disable(&entry)
        };
        result.map_err(|error| error.to_string())
    }
}

/// The running app's version (`package_info().version`): the configs' version,
/// or the one a Dev or installer-upgrade build overrides it with.
pub fn app_version<R: Runtime, M: Manager<R>>(app: &M) -> String {
    app.package_info().version.to_string()
}

/// Resolves the engine's folders for this app (its identifier and product
/// name), the same folders `app.path()` gives.
pub fn resolve_paths<R: Runtime, M: Manager<R>>(
    app: &M,
) -> Result<Paths, scribe_core::paths::UnknownFolder> {
    Paths::resolve(&app.config().identifier, &app.package_info().name)
}

/// Every folder where `paths` and Tauri's resolver disagree, as
/// "folder: engine vs Tauri" lines. Empty when they agree.
pub fn paths_mismatches<R: Runtime, M: Manager<R>>(app: &M, paths: &Paths) -> Vec<String> {
    let resolver = app.path();
    let folders = [
        (
            "data",
            Some(paths.data_dir().to_path_buf()),
            resolver.app_data_dir().ok(),
        ),
        (
            "cache",
            Some(paths.cache_dir().to_path_buf()),
            resolver.app_cache_dir().ok(),
        ),
        (
            "log",
            Some(paths.log_dir().to_path_buf()),
            resolver.app_log_dir().ok(),
        ),
        (
            "resource",
            paths.resource_dir().map(|dir| dir.to_path_buf()),
            resolver.resource_dir().ok(),
        ),
        (
            "home",
            paths.home_dir().map(|dir| dir.to_path_buf()),
            resolver.home_dir().ok(),
        ),
    ];
    folders
        .into_iter()
        .filter(|(_, ours, tauris)| ours != tauris)
        .map(|(name, ours, tauris)| format!("{name}: {ours:?} vs {tauris:?}"))
        .collect()
}

// The tests that build a Tauri mock app (the folders against Tauri's
// resolver, the emitted payloads) are in tests/tauri_host.rs: on Windows a
// test executable that builds an app needs the Common Controls manifest,
// which build.rs embeds into integration tests only.
#[cfg(test)]
mod tests {
    /// Tauri can move the app folders through `app > appDirectoriesOverride`;
    /// the engine's `Paths` does not follow it, so no config may set it.
    #[test]
    fn no_config_overrides_the_app_folders() {
        for source in [
            include_str!("../tauri.conf.json"),
            include_str!("../tauri.dev-flavor.conf.json"),
            include_str!("../tauri.e2e.conf.json"),
            include_str!("../tauri.linux.conf.json"),
            include_str!("../tauri.macos.conf.json"),
            include_str!("../tauri.unsigned-build.conf.json"),
        ] {
            assert!(
                !source.contains("appDirectoriesOverride"),
                "a Tauri config overrides the app folders"
            );
        }
    }

    /// Only the two base configs name the product and the identifier, so
    /// every build's product name is its flavour's (`TauriHost::new` checks
    /// it at run time). Reads the folder, so a new overlay is checked too.
    #[test]
    fn only_the_base_configs_set_the_product_name_and_identifier() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut overlays = 0;
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if !(name.starts_with("tauri") && name.ends_with(".json")) {
                continue;
            }
            let config: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            if name == "tauri.conf.json" || name == "tauri.dev-flavor.conf.json" {
                assert!(config["productName"].is_string(), "{name}");
                assert!(config["identifier"].is_string(), "{name}");
                continue;
            }
            overlays += 1;
            assert!(
                config.get("productName").is_none(),
                "{name} sets productName"
            );
            assert!(config.get("identifier").is_none(), "{name} sets identifier");
        }
        assert!(overlays >= 4, "found only {overlays} config overlays");
    }

    /// Only the e2e overlay may fetch updates over plain HTTP or from this
    /// machine, and only the base config names the update key: every other
    /// config is one a shipped build is made from (release.yml checks the
    /// built executable as well). Reads the folder,
    /// so a new overlay is checked too.
    #[test]
    fn only_the_e2e_config_fetches_updates_insecurely() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut checked = 0;
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if !(name.starts_with("tauri") && name.ends_with(".json")) {
                continue;
            }
            let config: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            let updater = &config["plugins"]["updater"];
            if name != "tauri.conf.json" {
                // The e2e build's throwaway key comes from a config made per
                // run, outside the repo.
                assert!(
                    updater.get("pubkey").is_none(),
                    "{name} replaces the production update key"
                );
            }
            let insecure = updater["dangerousInsecureTransportProtocol"] == true;
            let endpoints: Vec<&str> = updater["endpoints"]
                .as_array()
                .map(|list| list.iter().filter_map(|e| e.as_str()).collect())
                .unwrap_or_default();
            if name == "tauri.e2e.conf.json" {
                assert!(
                    endpoints.iter().all(|e| e.starts_with("http://127.0.0.1:")),
                    "{name} must only fetch from the local test server"
                );
                continue;
            }
            checked += 1;
            assert!(!insecure, "{name} allows updates over plain HTTP");
            for endpoint in endpoints {
                assert!(
                    endpoint.starts_with("https://github.com/n8watkins/scribe/"),
                    "{name} fetches updates from {endpoint}"
                );
            }
        }
        assert!(checked >= 5, "checked only {checked} configs");
    }
}
