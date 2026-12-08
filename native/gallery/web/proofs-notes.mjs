// The words of the Windows proofs page (proofs-page.mjs) that are not
// numbers: findings only, never what to decide. Numbers come from the run.

export const PAGE_TITLE = "Scribe Native Proofs";

// Controls whose Kit version differs from today's on purpose (the owner's
// decisions in docs/NATIVE-PHASE3.md): left out of the box and text bars,
// still shown below.
export const APPROVED_DIFFERENT = ["color-field"];

// What the three comparison rounds on Linux found (Inter on both sides,
// Linux Chromium), for the sentence that sets Windows beside them.
export const LINUX_ROUNDS = {
  link: "https://claude.ai/artifact/5Jpi3i99cesRTAkNnyMK9p",
  textPairs: "28 to 39",
};

const names = (list) => (list ?? []).map((f) => `"${f.family}"`).join(", ");
const pct = (n, of) => (of ? `${Math.round((n / of) * 100)}%` : "n/a");

// Notes shown under a control's title, replacing the Linux page's note
// where Windows differs. `summary` builds the list under "Proof A in
// words" from the run's numbers.
export const LOOK_NOTES = {
  kbd: "Key caps use the browser's monospace font, which is Consolas on Windows, on both sides.",
  "drop-down": "Open: the list WebView2 draws is a separate pop-up window that a page capture cannot photograph, so there is nothing to compare; the Kit's list is its own design.",
  "date-filter": "Open: today's calendar is WebView2's own pop-up, which a page capture cannot photograph; the Kit's calendar is its own design. On Linux the date field's width differed by 6 to 7 px at 100%; the Position line below says what Windows draws.",
  "color-field": "A deliberate difference, decided on 2026-12-07: today's color input becomes a swatch that opens a palette, plus the hex code. It is left out of the bars in \"At a glance\".",
  summary(results, { l100, l150, fontsWeb, fontsKit, LINUX_ROUNDS }) {
    const ui = fontsWeb?.ui;
    const kit = fontsKit?.ui;
    const tried = (kit?.tried ?? []).map((t) => `"${t.family}" ${t.differsFromFallback ? "found" : "not found"}`).join(", ");
    const weights = (kit?.tried ?? []).find((t) => t.family === kit?.chosen);
    const items = [];
    items.push(
      `<b>Fonts.</b> The app's style asks for Inter first, then Segoe UI Variable (<code>${ui?.css ?? "unknown"}</code>). On this machine WebView2 drew the interface text in ${names(ui?.platform) || "an unknown font"}, with an ascent of ${ui?.ascent} and a descent of ${ui?.descent} in 2048 units to the em, and the key caps in ${names(fontsWeb?.mono?.platform) || "an unknown font"}. Slint was asked for the same families in turn (${tried || "none"}) and drew the Kit in "${kit?.chosen ?? "none"}" with the same ascent and descent.${weights ? ` In that family Slint's text is ${weights.widthAt400} px wide at weight 400, ${weights.widthAt700} at 700 and ${weights.widthAt800} at 800 for the same words, so ${weights.widthAt700 === weights.widthAt400 ? "bold is NOT being drawn" : weights.widthAt800 === weights.widthAt700 ? "weights above 700 are drawn as 700 (the font's heaviest)" : "each weight is drawn differently"}.` : ""}`,
    );
    items.push(
      `<b>Text position, the question Linux left open.</b> On Linux (<a href="${LINUX_ROUNDS.link}">round 3</a>), ${LINUX_ROUNDS.textPairs} pairs had a whole line of text one picture pixel higher or lower in the Kit, in both directions. On Windows at 100%: ${l100.shifted.length} of ${l100.texts.length} pairs with text (${pct(l100.shifted.length, l100.texts.length)}), ${l100.lower.length} lower and ${l100.higher} higher, ${l100.far.length} by more than one pixel. At 150%: ${l150.shifted.length} of ${l150.texts.length} (${pct(l150.shifted.length, l150.texts.length)}), ${l150.lower.length} lower and ${l150.higher} higher, ${l150.far.length} by more than one pixel. A pair is counted when the top and the bottom of a line of its text both moved by the same amount; one edge alone can be anti-aliasing.`,
    );
    items.push(
      `<b>Boxes.</b> At 100%, ${l100.exact.length} of ${l100.boxes.length} pairs have their outer box exactly where today's is and ${l100.beyond.length} are more than a pixel off. At 150%, ${l150.exact.length} of ${l150.boxes.length} are exact and ${l150.beyond.length} are more than a device pixel off. At 150% a 1 px border is one and a half device pixels: WebView2 draws it on whole device pixels, and the Position lines under each control show where the Kit's edge lands instead.`,
    );
    items.push(
      "<b>Letter shapes.</b> WebView2 draws text with DirectWrite; Slint draws the same font file with its own rasterizer. So the letters' edges differ everywhere, which is most of each pair's percentage; where WebView2 used colored (ClearType) edges the pictures show it.",
    );
    return items;
  },
};

// Extra words for a check, by its id in report.json, shown after its
// evidence: why it came out as it did, where the evidence alone does not say.
export const CHECK_NOTES = {};

export const NOT_CHECKED = [
  "<b>Narrator itself.</b> The keyboard proof reads the UI Automation tree, which is what Narrator and NVDA read, but nobody listened to either. Rows that are scrolled out of view are not in the tree (Slint leaves out what a scroll area clips); the list reports its item count and each row its position, which this run could not read back with the automation library it used.",
  "<b>Asian input methods</b> (Chinese, Japanese, Korean). A runner has no person to pick candidates. The owner accepted this limit on 2026-12-07. Chinese characters sent as key events did arrive; that is not the same as typing them with an input method.",
  "<b>A real move between two monitors with different scales.</b> A runner has one monitor. The window was sent the same message Windows sends on such a move, from inside its own process; the drag, the moment the window straddles both monitors, and the title bar's own scaling were not exercised.",
  "<b>A real 125%, 150% or 200% display.</b> The runner's display is at 100%. The window was drawn at each scale by telling Slint the scale; Windows itself still thought 100%, so the title bar and the mouse pointer stayed at their 100% size.",
  "<b>Text sharpness by eye.</b> The scaling checks measure sizes, positions and a border's pixels. Whether text looks crisp at each scale is in the pictures, not in a number.",
  "<b>A list with thousands of rows.</b> The proof list has 24 rows, all built at once. History will need a list that builds only the rows in view, and its keyboard path has to be proven again there.",
  "<b>Rows with their own buttons.</b> Today's History rows hold a check box and copy, edit and delete buttons. The proof rows hold text only.",
  "<b>Memory on the owner's PC, and with a speech model loaded.</b> The figures are a runner's, with the engine started and no model in memory.",
  "<b>The five themes other than Midnight and Pewter</b> on Windows, the pill, the tray and the custom title bar: later stages.",
  "<b>Motion.</b> Pictures are still frames: hover fades, the switch sliding and smooth scrolling are not shown.",
];

export const HANDS_ON = [
  "With two monitors at different scales (for example 100% and 150%): drag the window slowly across the boundary and back. Its size, text and borders should match each monitor, with no blur, no jump in position and nothing cut off; repeat with the window maximized and with it snapped to a side.",
  "Change one monitor's scale in Windows Settings while the window is open, and sign out and in again with the window's last position on the scaled monitor.",
  "Turn Narrator on (Ctrl+Win+Enter) and Tab through the window: listen for the list's name and count, each row's text and position, the switch's state, and the editor's text and selection as it is read.",
  "Type in the editor with a Japanese or Chinese input method, if Scribe is ever to be used for those: the candidate window should sit at the caret.",
  "Read Task Manager's Memory column for the native shell with the window open and after closing it, on the PC it will run on.",
];
