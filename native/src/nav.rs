//! The main window's pages and the sidebar that lists them: four groups and
//! fourteen pages, plus the opt-in Developer page just before About. Also
//! the routes the engine asks for (the tray's "Open History", the hotkeys),
//! mapped to pages. Plain data with no toolkit in it, tested on every
//! system: every page is in the sidebar and has a route, except one still
//! being built ([`unfinished`]), which has neither. It began as a copy
//! of the Tauri app's `app/src/lib/navigation.ts`, which may differ.
#![forbid(unsafe_code)]

/// A page of the main window, in the sidebar's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Page {
    Home,
    History,
    TranscribeFile,
    Dictation,
    Words,
    Microphone,
    ModelsLanguage,
    Hotkeys,
    LocalAi,
    GitHubBackup,
    Assistants,
    YourData,
    Appearance,
    General,
    Developer,
    About,
}

/// One group of the sidebar: its heading and its pages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub title: &'static str,
    pub pages: Vec<Page>,
}

/// The sidebar without the Developer page (`NAV_GROUPS`) and without a page
/// still being built ([`unfinished`]).
const GROUPS: [(&str, &[Page]); 4] = [
    ("Use", &[Page::Home, Page::History, Page::TranscribeFile]),
    (
        "Dictation setup",
        &[
            Page::Dictation,
            Page::Words,
            Page::Microphone,
            Page::ModelsLanguage,
            Page::Hotkeys,
        ],
    ),
    ("Connections", &[Page::LocalAi, Page::GitHubBackup]),
    (
        "App",
        &[Page::YourData, Page::Appearance, Page::General, Page::About],
    ),
];

impl Page {
    /// Every page, Developer and the unfinished ones included, in the
    /// sidebar's order.
    pub const ALL: [Page; 16] = [
        Page::Home,
        Page::History,
        Page::TranscribeFile,
        Page::Dictation,
        Page::Words,
        Page::Microphone,
        Page::ModelsLanguage,
        Page::Hotkeys,
        Page::LocalAi,
        Page::GitHubBackup,
        Page::Assistants,
        Page::YourData,
        Page::Appearance,
        Page::General,
        Page::Developer,
        Page::About,
    ];

    /// The page's name: its sidebar entry and its heading.
    pub fn label(self) -> &'static str {
        match self {
            Page::Home => "Home",
            Page::History => "History",
            Page::TranscribeFile => "Transcribe a file",
            Page::Dictation => "Dictation",
            Page::Words => "Words",
            Page::Microphone => "Microphone",
            Page::ModelsLanguage => "Models & language",
            Page::Hotkeys => "Hotkeys",
            Page::LocalAi => "Local AI",
            Page::GitHubBackup => "GitHub backup",
            Page::Assistants => "Assistants",
            Page::YourData => "Your data",
            Page::Appearance => "Appearance",
            Page::General => "General",
            Page::Developer => "Developer",
            Page::About => "About",
        }
    }

    /// The page by its name.
    pub fn from_label(label: &str) -> Option<Page> {
        Page::ALL.into_iter().find(|page| page.label() == label)
    }

    /// The page's number in [`Page::ALL`], which the window uses.
    pub fn index(self) -> usize {
        Page::ALL
            .iter()
            .position(|page| *page == self)
            .unwrap_or_default()
    }

    pub fn from_index(index: usize) -> Option<Page> {
        Page::ALL.get(index).copied()
    }

    /// The Lucide icon of its sidebar entry, by the kit's name for it
    /// (`IconName` in `ui/kit/base.slint`).
    pub fn icon(self) -> &'static str {
        match self {
            Page::Home => "gauge",
            Page::History => "history",
            Page::TranscribeFile => "file-audio",
            Page::Dictation => "mic",
            Page::Words => "book-open",
            Page::Microphone => "radio",
            Page::ModelsLanguage => "database",
            Page::Hotkeys => "keyboard",
            Page::LocalAi => "sparkles",
            Page::GitHubBackup => "cloud",
            Page::Assistants => "plug",
            Page::YourData => "shield-check",
            Page::Appearance => "palette",
            Page::General => "sliders",
            Page::Developer => "monitor-cog",
            Page::About => "info",
        }
    }
}

/// The sidebar's groups, with the Developer page just before About when
/// developer settings are on (`visibleNavGroups`).
pub fn groups(developer: bool) -> Vec<Group> {
    GROUPS
        .iter()
        .map(|(title, pages)| {
            let mut pages = pages.to_vec();
            if developer && *title == "App" {
                pages.insert(pages.len() - 1, Page::Developer);
            }
            Group { title, pages }
        })
        .collect()
}

/// Whether `page` is still being built: in no group and without a route, so
/// no user can open it. Only a test copy started with `--unfinished-pages`
/// shows it (`this_copy::ThisCopy::unfinished_pages`). A finished page goes
/// into `GROUPS`, gets its route and is no longer named here or in
/// [`groups_with_unfinished`].
pub fn unfinished(page: Page) -> bool {
    page == Page::Assistants
}

/// [`groups`] with the unfinished pages where they will stand: Assistants
/// under Connections, after GitHub backup.
pub fn groups_with_unfinished(developer: bool) -> Vec<Group> {
    let mut groups = groups(developer);
    for group in &mut groups {
        if group.title == "Connections" {
            group.pages.push(Page::Assistants);
        }
    }
    groups
}

/// Whether the sidebar shows `page` to a user: every finished page but
/// Developer, and Developer while developer settings are on.
pub fn shown(page: Page, developer: bool) -> bool {
    !unfinished(page) && (page != Page::Developer || developer)
}

/// The page a route names (`routeToView`): the tray, the hotkeys and the
/// engine ask by route, and older names still land on the page that now
/// holds what they meant. Any case, surrounding spaces ignored.
pub fn route_to_page(route: &str) -> Option<Page> {
    let page = match route.trim().to_lowercase().as_str() {
        "home" | "dashboard" | "stats" => Page::Home,
        "history" | "notes" => Page::History,
        "transcribe" => Page::TranscribeFile,
        "dictation" | "settings" => Page::Dictation,
        "words" | "dictionary" => Page::Words,
        "microphone" | "audio" => Page::Microphone,
        "models" => Page::ModelsLanguage,
        "hotkeys" => Page::Hotkeys,
        "ai" => Page::LocalAi,
        "sync" => Page::GitHubBackup,
        "data" | "privacy" => Page::YourData,
        "appearance" | "themes" => Page::Appearance,
        "general" => Page::General,
        "about" => Page::About,
        _ => return None,
    };
    Some(page)
}

/// The route the engine's "open the window" means when it names none: the
/// Tauri shell's `open_dashboard` sends `dashboard`, which is Home.
pub const DEFAULT_ROUTE: &str = "dashboard";

#[cfg(test)]
mod tests {
    use super::*;

    /// Every route something asks by, older names included, and its page. A
    /// route taken away here is one the tray, a hotkey or an older shortcut
    /// may still ask for.
    const ROUTES: [(&str, Page); 22] = [
        ("home", Page::Home),
        ("dashboard", Page::Home),
        ("stats", Page::Home),
        ("history", Page::History),
        ("notes", Page::History),
        ("transcribe", Page::TranscribeFile),
        ("dictation", Page::Dictation),
        ("settings", Page::Dictation),
        ("words", Page::Words),
        ("dictionary", Page::Words),
        ("microphone", Page::Microphone),
        ("audio", Page::Microphone),
        ("models", Page::ModelsLanguage),
        ("hotkeys", Page::Hotkeys),
        ("ai", Page::LocalAi),
        ("sync", Page::GitHubBackup),
        ("data", Page::YourData),
        ("privacy", Page::YourData),
        ("appearance", Page::Appearance),
        ("themes", Page::Appearance),
        ("general", Page::General),
        ("about", Page::About),
    ];

    /// The sidebar lists every page once, in the order of [`Page::ALL`], so
    /// a page added there and to no group cannot go unreached; an unfinished
    /// one only in the sidebar that has those. That each entry opens its
    /// page is `tests/window.rs`.
    #[test]
    fn every_page_is_in_the_sidebar() {
        let listed: Vec<Page> = groups_with_unfinished(true)
            .into_iter()
            .flat_map(|g| g.pages)
            .collect();
        assert_eq!(listed, Page::ALL);
        for developer in [false, true] {
            for page in Page::ALL {
                let entries = groups(developer)
                    .iter()
                    .flat_map(|g| g.pages.clone())
                    .filter(|p| *p == page)
                    .count();
                assert_eq!(
                    entries,
                    usize::from(shown(page, developer)),
                    "{}",
                    page.label()
                );
            }
        }
        assert!(groups(true).iter().all(|g| !g.title.is_empty()));
    }

    /// Assistants is still being built: no user's sidebar has it, with or
    /// without developer settings, and no route leads to it.
    #[test]
    fn assistants_is_hidden_and_stands_after_github_backup() {
        assert!(unfinished(Page::Assistants));
        for developer in [false, true] {
            assert!(!shown(Page::Assistants, developer));
            assert!(
                !groups(developer)
                    .iter()
                    .any(|g| g.pages.contains(&Page::Assistants))
            );
            // With it, the sidebar is the user's own but for that entry.
            let mut with = groups_with_unfinished(developer);
            assert_eq!(with[2].title, "Connections");
            assert_eq!(
                with[2].pages,
                [Page::LocalAi, Page::GitHubBackup, Page::Assistants]
            );
            with[2].pages.pop();
            assert_eq!(with, groups(developer));
        }
        for route in ["assistants", "assistant", "Assistants", "mcp", "plug"] {
            assert_eq!(route_to_page(route), None, "route {route}");
        }
    }

    #[test]
    fn developer_sits_just_before_about() {
        let app = groups(true).pop().unwrap();
        assert_eq!(
            app.pages,
            [
                Page::YourData,
                Page::Appearance,
                Page::General,
                Page::Developer,
                Page::About
            ]
        );
        assert_eq!(
            groups(true).iter().map(|g| g.pages.len()).sum::<usize>(),
            15
        );
        assert!(
            !groups(false)
                .iter()
                .any(|g| g.pages.contains(&Page::Developer))
        );
        assert!(shown(Page::Developer, true) && !shown(Page::Developer, false));
        assert!(shown(Page::About, false));
    }

    #[test]
    fn every_route_lands_on_its_page() {
        for (route, page) in ROUTES {
            assert_eq!(route_to_page(route), Some(page), "route {route}");
        }
        // Every page has a route but Developer, which is only shown while
        // developer settings are on, and a page still being built.
        for page in Page::ALL {
            assert_eq!(
                ROUTES.iter().any(|(_, to)| *to == page),
                page != Page::Developer && !unfinished(page),
                "{}",
                page.label()
            );
        }
        assert_eq!(route_to_page("  History "), Some(Page::History));
        assert_eq!(route_to_page(DEFAULT_ROUTE), Some(Page::Home));
        assert_eq!(route_to_page("nowhere"), None);
    }

    #[test]
    fn pages_round_trip_by_label_and_index() {
        for page in Page::ALL {
            assert_eq!(Page::from_label(page.label()), Some(page));
            assert_eq!(Page::from_index(page.index()), Some(page));
        }
        assert_eq!(Page::from_index(Page::ALL.len()), None);
    }
}
