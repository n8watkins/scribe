//! Which apps are browsers. Windows can only be asked for the sound of a whole
//! browser, so a call in one is recorded with every other tab that plays, and
//! the question about it has to say so (docs/CALLS.md).
//!
//! A browser that is missing here is recorded all the same, and asked about
//! without that line. An app that only has a browser's engine inside (Discord,
//! Teams, Slack) is none: it plays its own sound alone.

/// The programs, by file name. Browsers that are made from another one and
/// keep its name, as Tor Browser does, are there by that name.
const PROGRAMS: [&str; 32] = [
    "360chrome.exe",
    "arc.exe",
    "avastbrowser.exe",
    "avgbrowser.exe",
    "basilisk.exe",
    "brave.exe",
    "ccleanerbrowser.exe",
    "chrome.exe",
    "chromium.exe",
    "comet.exe",
    "dia.exe",
    "dragon.exe",
    "duckduckgo.exe",
    "epic.exe",
    "falkon.exe",
    "firefox.exe",
    "floorp.exe",
    "helium.exe",
    "iexplore.exe",
    "iridium.exe",
    "librewolf.exe",
    "maxthon.exe",
    "min.exe",
    "msedge.exe",
    "opera.exe",
    "palemoon.exe",
    "seamonkey.exe",
    "thorium.exe",
    "vivaldi.exe",
    "waterfox.exe",
    "whale.exe",
    "zen.exe",
];

/// Yandex Browser and Coc Coc call their program only "browser", so its
/// folders have to say the rest.
const UNNAMED: &str = "browser.exe";
const ITS_FOLDERS: [&str; 2] = ["yandexbrowser", "coccoc"];

/// Apps from the Store, by what their package begins with.
const PACKAGES: [&str; 8] = [
    "bravesoftware.",
    "duckduckgo.",
    "microsoft.microsoftedge",
    "mozilla.",
    "operasoftware.",
    "thebrowsercompany.",
    "torproject.",
    "vivaldi",
];

/// Whether an app is a browser. `app` is as Windows' list of who has the
/// microphone names it (`scribe_ambient::MicrophoneUser::app`).
pub(crate) fn is_browser(app: &str) -> bool {
    let app = app.to_ascii_lowercase();
    if super::is_packaged(&app) {
        return PACKAGES.iter().any(|package| app.starts_with(package));
    }
    let mut parts = app.rsplit('#');
    let program = parts.next().unwrap_or_default();
    PROGRAMS.contains(&program)
        || program == UNNAMED && parts.any(|folder| ITS_FOLDERS.contains(&folder))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_browser_is_told_by_its_program_or_its_package() {
        for browser in [
            "C:#Program Files#Google#Chrome#Application#chrome.exe",
            "C:#Program Files (x86)#Microsoft#Edge#Application#msedge.exe",
            "C:#Program Files#Mozilla Firefox#FIREFOX.EXE",
            "C:#Users#me#AppData#Local#Programs#Opera GX#opera.exe",
            "C:#Users#me#AppData#Local#Yandex#YandexBrowser#Application#browser.exe",
            "Mozilla.Firefox_n80bbvh6b1yt2",
            "TheBrowserCompany.Arc_ttt1ap7aakyb4",
            "Microsoft.MicrosoftEdge_8wekyb3d8bbwe",
        ] {
            assert!(is_browser(browser), "{browser}");
        }
    }

    #[test]
    fn an_app_that_plays_only_its_own_sound_is_none() {
        for app in [
            "C:#Users#me#AppData#Local#Discord#app-1.0.9#Discord.exe",
            "C:#Users#me#AppData#Roaming#Zoom#bin#Zoom.exe",
            // A browser's folder alone says nothing.
            "C:#Program Files#Google#Chrome#Application#notes.exe",
            "C:#Tools#Other#browser.exe",
            "MSTeams_8wekyb3d8bbwe",
            "Microsoft.SkypeApp_kzf8qxf38zg5c",
            // Nobody knows who it is.
            "",
        ] {
            assert!(!is_browser(app), "{app}");
        }
    }

    #[test]
    fn the_lists_are_in_order_and_in_small_letters() {
        assert!(PROGRAMS.is_sorted() && PACKAGES.is_sorted());
        let mut names = PROGRAMS.iter().chain(&PACKAGES);
        assert!(names.all(|name| *name == name.to_ascii_lowercase()));
    }
}
