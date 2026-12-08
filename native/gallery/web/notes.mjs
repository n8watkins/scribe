// The comparison page's words: each control's title, in the page's order,
// and what the owner should know about it (what differs and why). The
// names are the gallery's (src/lib.rs, `SPECIMENS`).

export const ORDER = [
  "button-primary", "button-secondary", "button-ghost", "button-danger", "button-stop", "icon-button", "icon-button-danger", "link",
  "toggle", "checkbox", "radio", "segmented", "slider",
  "text-field", "editor", "search-field", "settings-search", "drop-down", "date-filter", "color-field",
  "setting-row", "card", "disclosure", "dialog", "scrollbar",
  "sidebar-item", "sidebar-group", "tabs", "theme-card", "theme-card-active",
  "badge", "status-dot", "kbd", "progress", "inline-error",
];

export const TITLES = {
  "button-primary": "Button, primary",
  "button-secondary": "Button, secondary",
  "button-ghost": "Button, ghost",
  "button-danger": "Button, danger",
  "button-stop": "Button, stop (while dictating)",
  "icon-button": "Icon button and its tooltip",
  "icon-button-danger": "Icon button, delete",
  link: "Link in text (\"More\")",
  toggle: "Switch",
  checkbox: "Check box",
  radio: "Radio",
  segmented: "Segmented control",
  slider: "Slider",
  "text-field": "Text field",
  editor: "Multi-line editor",
  "search-field": "Search field (History)",
  "settings-search": "Settings search (sidebar)",
  "drop-down": "Drop-down",
  "date-filter": "Date filter",
  "color-field": "Color field",
  "setting-row": "Setting row",
  card: "Card with a heading",
  disclosure: "Disclosure (\"Advanced\")",
  dialog: "Dialog",
  scrollbar: "Scroll bar",
  "sidebar-item": "Sidebar entry",
  "sidebar-group": "Sidebar group",
  tabs: "Tabs",
  "theme-card": "Theme card",
  "theme-card-active": "Theme card, chosen",
  badge: "Badges",
  "status-dot": "Status dot",
  kbd: "Key cap",
  progress: "Level meter and progress bar",
  "inline-error": "Inline error",
};

// `note`: shown under the title. `states` and `noWeb`: for a control or a
// state with no counterpart on today's pages. Findings only: the page
// says what is, not what to decide.
export const NOTES = {
  "button-primary": { note: "Kit controls are often drawn up to 1 screen pixel wider: Slint lays text out a fraction of a pixel wider than Chromium does here, and its window size rounds up." },
  "icon-button": { note: "The tooltip is cut at the picture's edge on both sides: it is wider than the button and its padding." },
  "text-field": { note: "Today a disabled field looks the same as an enabled one (only the mouse cursor changes), and so does the Kit's. Both sides reach the focus with the Tab key, which selects the text." },
  editor: { note: "Today's text areas show no focus change at all (the focus border rule names only inputs and drop-downs), and the Kit's editor matches it. This is a finding about today's window." },
  "drop-down": { note: "Open: the list Chromium draws is a separate pop-up that a headless capture cannot photograph, so there is nothing to compare; the Kit's list uses the colors App.css gives the options (the chosen row in the strong accent)." },
  "date-filter": { note: "Open: today's calendar is Chromium's own pop-up, which a headless capture cannot photograph; the Kit's calendar is a new design in the theme's colors." },
  "color-field": { note: "A deliberate difference: today's color input becomes a swatch that opens a palette, plus the hex code to type (an invalid code turns the field's border red). Today's side shows the color input it replaces." },
  slider: { note: "No page has a slider today. The Kit's is drawn from the progress bar's track and the switch's knob.", noWeb: "No slider on today's pages" },
  tabs: { note: "The Kit's tabs are one Tab stop (the open tab; the arrow keys move between tabs). Today every tab is a stop of its own; the focus picture shows the open tab on both sides." },
  dialog: { note: "Both pictures show the dialog alone; the scrim behind it is a flat color in the Kit (Slint has no backdrop blur). The red \"Clear history\" button copies today's exactly, square corners and outset border included: today's markup gives it the stop color without the button shape, which looks like a missing class in today's markup." },
  scrollbar: { note: "History's list made 160 px tall so it scrolls, its rows hidden: the bar alone, as Chromium draws it from App.css's scrollbar rules." },
  kbd: { note: "Key caps use the browser's monospace font: Consolas on Windows; both sides here use DejaVu Sans Mono, which Chromium picks on Linux." },
  "sidebar-group": { note: "The sidebar's 20 px backdrop blur is a flat color in the Kit." },
  "inline-error": { note: "Today's markup for this error (feedback.tsx) put in place on the Transcribe a file page, since no page shows it without a real failure." },
  progress: { note: "The download bar is today's markup (Models.tsx) put in the meter's place, at 45%." },
};

// The "Where the match is off" list at the top of the page, and what was
// not checked. `{pct:control/state}` and `{worst:control}` take this run's
// numbers.
export const FINDINGS = [
  "<b>Text.</b> Most of the remaining difference is the edges of letters: Slint and Chromium anti-alias the same Inter glyphs differently, which alone accounts for about 1 to 7% of a small picture.",
  "<b>Width.</b> Many Kit pictures are 1 screen pixel wider or taller at twice the size (half a pixel at normal size): Slint lays a text out a fraction of a pixel wider than Chromium here and the picture's size rounds up. That extra row or column counts as differing pixels.",
  "<b>\"More\" link.</b> {pct:link/rest} at rest and {pct:link/focused} focused. Today's link box is 16 px tall and the Kit's 16.875 px (one line of its 1.35 line height), so the Kit picture is a screen pixel taller; the letters and underline sit on the same rows, and the focus ring matches to about a pixel.",
  "<b>Date filter width.</b> At twice the size (the main pictures) today's date field is 142 px wide and the Kit's matches it to half a pixel. At normal size (the theme thumbnails) Chromium draws today's field 136 px wide, so there the Kit's is 6 to 7 px wider and the thumbnails differ about 10 to 15%. Which width Windows draws is not known yet.",
  "<b>Icon button tooltip.</b> {pct:icon-button/hover} hovered and {pct:icon-button/focused} focused: the tooltip's letters, cut at the picture's edge on both sides.",
  "<b>Danger dialog.</b> The red \"Clear history\" button copies today's exactly, including square corners and an outset border. That is a finding about today's app: its markup gives the button the stop color without the button shape.",
  "<b>Multi-line editor.</b> It shows no focus change on either side. That is a finding about today's app: its focus rule names only inputs and drop-downs.",
  "<b>Tabs and segmented control.</b> They are one Tab stop in the Kit (the arrow keys move inside); today each tab is its own stop. The pictures look the same.",
  "<b>Kit only, nothing to compare.</b> The drop-down's open list, the calendar and the color palette are new designs: today's versions are pop-ups drawn by Chromium that a headless capture cannot photograph. The slider has no counterpart on today's pages.",
  "<b>Color field.</b> It differs on purpose: a swatch with a palette plus the hex code replaces the browser's color input ({worst:color-field} of pixels differ, and the Kit field is 36 px wider).",
];

export const NOT_CHECKED = [
  "Nothing ran on Windows. Both sides were drawn on Linux; today's window on Windows is drawn by WebView2, whose focus ring, text selection and date field can differ from Linux Chromium's.",
  "Both sides use the Inter font. Windows will draw the Kit in Segoe UI Variable, so text shapes and widths there will differ from these pictures. Key caps use DejaVu Sans Mono here and Consolas on Windows.",
  "No keyboard or screen reader test was done on the Kit beyond reaching each control with Tab for its focus picture.",
  "Pictures are still frames, so motion (hover fades, the switch sliding) is not shown.",
  "A paragraph whose link stays on its last line after wrapping (the Kit lays those out word by word) does not occur on these pictures.",
  "The position check finds edges by color: it cannot tell a gradient fill from text (the level meter and progress bar report false \"text\" edges), and a text line's first and last rows depend on how strongly each side anti-aliases them, so a single top or bottom difference of 1 can be anti-aliasing alone; a top and bottom that move together is a real shift.",
];

export const PAGE_TITLE = "Scribe Widget Kit Comparison Round 3";

// What still looks different by eye, filled in after looking at this
// run's pictures (the counts above cannot tell letter edges from a real
// difference).
export const VISIBLE = [
  "<b>Color field.</b> A different design on purpose: a swatch and palette plus the hex field instead of the browser's color input.",
  "<b>Kit-only designs.</b> The drop-down's open list, the calendar and the color palette have no Today picture, and the slider has no page today.",
  "<b>Date filter at normal size (thumbnails).</b> The Kit's field is 6 to 7 px wider than today's (136 px at normal size, 142 px at twice the size, where the main pictures match).",
  "<b>Radio, checked, at normal size (thumbnails).</b> The colors now match in every theme (a white gap between ring and dot on Violet and Pewter, dark on the others); Chromium's ring edge is a little softer than the Kit's, {pct:radio/checked} in the main picture and up to about 9% in the thumbnails.",
  "<b>\"More\" link, focused, at normal size (thumbnails).</b> The ring sits within about a pixel of today's; in a 50 by 36 pixel picture that is a large share.",
  "<b>Text one device pixel off.</b> In many pairs a line of text sits one picture pixel (half a screen pixel at normal size) higher or lower in the Kit: lower in the badges, the inline error's \"Refresh\", the setting row and the card; higher in the text field, the segmented control, the sidebar and the disclosure. The Position check under each control lists them. The cause is not found yet: moving the Kit's baselines onto whole device pixels (rounding up, down or to the nearest) did not reduce the count, so it is not one rounding rule.",
  "<b>Inline error in Pewter, a finding about today's app.</b> The \"Refresh\" button's text is unreadable on both sides: `.compact-action` keeps a fixed dark face (rgba(15, 23, 42, 0.78)) while its text takes Pewter's dark text color. The Kit copies it.",
];
