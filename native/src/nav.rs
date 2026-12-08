//! The main window's pages and the sidebar that lists them, as today's
//! window has them (`app/src/lib/navigation.ts`): four groups and fourteen
//! pages, plus the opt-in Developer page just before About. Also the routes
//! the engine asks for (the tray's "Open History", the hotkeys), mapped to
//! pages. Plain data with no toolkit in it, tested on every system; a test
//! reads `navigation.ts` so the two cannot drift apart unseen.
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

/// The sidebar without the Developer page (`NAV_GROUPS`).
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
    /// Every page, Developer included, in the sidebar's order.
    pub const ALL: [Page; 15] = [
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

/// Whether the sidebar shows `page`: every page but Developer, and
/// Developer while developer settings are on.
pub fn shown(page: Page, developer: bool) -> bool {
    page != Page::Developer || developer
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

    /// `navigation.ts`, as the sidebar of today's window reads it.
    const NAVIGATION_TS: &str = include_str!("../../app/src/lib/navigation.ts");

    /// The quoted value after `key: ` on a line, if the line has one.
    fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
        let start = line.find(&format!("{key}: \""))? + key.len() + 3;
        let end = start + line[start..].find('"')?;
        Some(&line[start..end])
    }

    #[test]
    fn the_sidebar_is_todays() {
        // The group titles and the page labels in `NAV_GROUPS`, in order.
        let groups_ts = &NAVIGATION_TS[NAVIGATION_TS.find("export const NAV_GROUPS").unwrap()
            ..NAVIGATION_TS
                .find("export function visibleNavGroups")
                .unwrap()];
        let mut today: Vec<(String, Vec<String>)> = Vec::new();
        for line in groups_ts.lines() {
            if let Some(title) = field(line, "title") {
                today.push((title.to_string(), Vec::new()));
            } else if let Some(label) = field(line, "label") {
                today.last_mut().unwrap().1.push(label.to_string());
            }
        }
        let ours: Vec<(String, Vec<String>)> = groups(false)
            .into_iter()
            .map(|group| {
                (
                    group.title.to_string(),
                    group.pages.iter().map(|p| p.label().to_string()).collect(),
                )
            })
            .collect();
        assert_eq!(ours, today);
        assert_eq!(today.len(), 4);
        assert_eq!(today.iter().map(|g| g.1.len()).sum::<usize>(), 14);
        // Developer is an icon of its own there too.
        assert!(NAVIGATION_TS.contains("{ label: \"Developer\", Icon: MonitorCog }"));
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
    fn every_route_of_today_lands_on_its_page() {
        let routes_ts = &NAVIGATION_TS[NAVIGATION_TS.find("const ROUTES").unwrap()
            ..NAVIGATION_TS.find("export function routeToView").unwrap()];
        let mut count = 0;
        for line in routes_ts.lines() {
            let Some((route, page)) = line.trim().trim_end_matches(',').split_once(": \"") else {
                continue;
            };
            let page = page.trim_end_matches('"');
            assert_eq!(
                route_to_page(route).map(Page::label),
                Some(page),
                "route {route}"
            );
            count += 1;
        }
        assert_eq!(count, 22);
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
        assert_eq!(Page::from_index(15), None);
    }
}
