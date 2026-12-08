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
  // The Linux page's note about widths does not hold on Windows.
  "button-primary": "",
  kbd: "Key caps use the browser's monospace font, which is Consolas on Windows, on both sides.",
  "drop-down": "Open: the list WebView2 draws is a separate pop-up window that a page capture cannot photograph, so there is nothing to compare; the Kit's list is its own design.",
  "date-filter": "Open: today's calendar is WebView2's own pop-up, which a page capture cannot photograph; the Kit's calendar is its own design. On Linux the date field's width differed by 6 to 7 px at 100%; the Position line below says what Windows draws.",
  "color-field": "A deliberate difference, decided on 2026-12-07: today's color input becomes a swatch that opens a palette, plus the hex code. It is left out of the bars in \"At a glance\".",
  summary(results, { l100, l150, fontsWeb, fontsKit, machine, LINUX_ROUNDS }) {
    const ui = fontsWeb?.ui;
    const kit = fontsKit?.ui;
    const chosen = (kit?.tried ?? []).find((t) => t.family === kit?.chosen);
    const variable = (kit?.tried ?? []).find((t) => t.family === "Segoe UI Variable Text");
    const px = (n) => (typeof n === "number" ? `${Math.round(n * 10) / 10} px` : "unknown");
    const drewVariable = (ui?.platform ?? []).some((f) => /Variable/.test(f.family));
    const items = [];
    items.push(
      `<b>Which font today's app is drawn in.</b> The app's style asks for these families in order: <code>${ui?.css ?? "unknown"}</code>. This machine has ${machine?.segoeUiVariable ? "Segoe UI Variable and Segoe UI" : "Segoe UI"}, and ${machine?.inter ? "Inter" : "no Inter"}. WebView2 drew the interface in ${names(ui?.platform) || "an unknown font"} and the key caps in ${names(fontsWeb?.mono?.platform) || "an unknown font"}.${drewVariable ? "" : " It did not use Segoe UI Variable: that font's own family names are \"Segoe UI Variable Text\", \"Display\" and \"Small\", and the style's name \"Segoe UI Variable\" matches none of them, so the next family in the list is used. A PC with Inter installed would draw today's app in Inter instead."} The Kit's pictures on this page are drawn in "${kit?.chosen ?? "none"}", the same font: the same test words are ${px(chosen?.todayWidthAt400)} wide in WebView2 and ${px(chosen?.widthAt400)} in Slint, and both use an ascent of ${ui?.ascent} and a descent of ${ui?.descent} in 2048 units to the em.${variable && kit?.chosen !== "Segoe UI Variable Text" ? ` The Kit's own default font is "Segoe UI Variable Text", a different font (the same words are ${px(variable.widthAt400)} wide in it), which is what the native window's pictures further down are drawn in.` : ""}`,
    );
    if (chosen?.fixedWeights) {
      items.push(
        `<b>Bold text.</b> ${kit.chosen} has fixed weights only (regular, semibold, bold and black), and the app asks for weights between them (750 to 780 on buttons, segments and badges). DirectWrite, which draws today's app, takes the nearest one: the test words are ${px(chosen.todayWidthAt760)} wide at 760, the same as at 700 (${px(chosen.todayWidthAt700)}), which is Bold. Slint takes the next heavier one, Black (${px(chosen.widthAt800)}), which made the Kit's buttons heavier and several pixels wider in this run's first pictures. The Kit now asks for the weight DirectWrite takes when its font has fixed weights (<code>Theme.static-weights</code>), and the pictures below are drawn that way.`,
      );
    }
    items.push(
      `<b>Text position, the question Linux left open.</b> On Linux (<a href="${LINUX_ROUNDS.link}">round 3</a>), ${LINUX_ROUNDS.textPairs} pairs had a whole line of text one picture pixel higher or lower in the Kit, in both directions. On Windows at 100%: ${l100.shifted.length} of ${l100.texts.length} pairs with text (${pct(l100.shifted.length, l100.texts.length)}), ${l100.lower.length} lower and ${l100.higher} higher, ${l100.far.length} by more than one pixel. At 150%: ${l150.shifted.length} of ${l150.texts.length} (${pct(l150.shifted.length, l150.texts.length)}), ${l150.lower.length} lower and ${l150.higher} higher, ${l150.far.length} by more than one pixel. A pair is counted when the top and the bottom of a line of its text both moved by the same amount; one edge alone can be anti-aliasing.`,
    );
    items.push(
      `<b>Boxes.</b> At 100%, ${l100.exact.length} of ${l100.boxes.length} pairs have their outer box exactly where today's is and ${l100.beyond.length} are more than a pixel off. At 150%, ${l150.exact.length} of ${l150.boxes.length} are exact and ${l150.beyond.length} are more than a device pixel off. At 150% a 1 px border is one and a half device pixels: WebView2 draws it on whole device pixels, and the Position lines under each control show where the Kit's edge lands instead.`,
    );
    items.push(
      "<b>The keyboard focus ring in the dark theme: a finding about today's app.</b> In Pewter, today's buttons, switch, tabs and cards show Chromium's two-tone focus ring (a #101010 ring with a white halo) and the Kit's matches it. In Midnight, WebView2 draws the same #101010 ring with no white part: measured on today's \"Test connection\" button, 719 ring pixels are exactly #101010 on a page that is #070b14, so the ring cannot be seen. Linux Chromium draws that ring white on a dark page, which is what the Kit copies. So in the Midnight \"focused\" pictures of the buttons, the switch, the \"More\" link, the sidebar entry and the theme card, the Kit shows a white ring and today's shows none that can be seen, and their boxes differ by the ring's width; those are 10 of the pairs counted as more than 1 pixel off at 100%. Fields are not affected: their focus is the accent border, which matches. The focus was put on each control through the debugger, as DevTools' \"force state\" does; pressing Tab in today's app on a Windows PC in a dark theme would confirm it.",
    );
    items.push(
      "<b>Widths that differ on Windows.</b> Today's date field is narrower on Windows than the Kit's (the Kit's right edge is 11 px further out at 100% and 15 device px at 150%; on Linux it was 6 to 7 px), because WebView2 sizes it from the date's own text. History's search field is 7 px wider today than the Kit's copy of its Linux width. The open \"Advanced\" disclosure and the inline error differ in height by the amounts in their Position lines.",
    );
    items.push(
      "<b>How the letters are drawn.</b> WebView2 draws text with DirectWrite and ClearType: its letters have colored edges (red and blue fringes, visible in the enlarged pictures) and look a little heavier. Slint's software renderer draws the same font file itself, with gray edges, and its letters look a little thinner and lighter. This shows in every pair with text and is most of each pair's percentage. It is how the two renderers draw text, not something the Kit's layout can change.",
    );
    items.push(
      "<b>How 150% was drawn.</b> The runner's display is at 100%. For today's side the app was built a second time with WebView2 told to draw at 1.5 (<code>--force-device-scale-factor=1.5</code>), which is what it does on a display set to 150%; the Kit's side was drawn by Slint at a scale of 1.5.",
    );
    return items;
  },
};

// Extra words for a check, by its id in report.json, shown after its
// evidence: why it came out as it did, where the evidence alone does not say.
export const CHECK_NOTES = {};

export const NOT_CHECKED = [
  "<b>Which font today's app shows on the owner's PC.</b> On the runner it is Segoe UI. A PC with the Inter font installed shows Inter instead, because the app's style asks for Inter first; nobody checked which the owner's PC has.",
  "<b>The native window in Segoe UI.</b> The comparison pictures draw the Kit in Segoe UI, as today's app is drawn. The proof window itself (proofs B, C and D) is drawn in the Kit's default font, Segoe UI Variable Text, which is not the font today's app uses on this machine.",
  "<b>Hover on the scroll bar's thumb</b> on today's side: the capture puts hover and focus on an element as DevTools does, and a scroll bar's thumb is not an element.",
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
  "Look in Windows Settings, Personalization, Fonts for Inter. If it is installed, today's app on that PC is drawn in Inter, and the native window would have to be compared in Inter too.",
  "With two monitors at different scales (for example 100% and 150%): drag the window slowly across the boundary and back. Its size, text and borders should match each monitor, with no blur, no jump in position and nothing cut off; repeat with the window maximized and with it snapped to a side.",
  "Change one monitor's scale in Windows Settings while the window is open, and sign out and in again with the window's last position on the scaled monitor.",
  "In today's app, in the default dark theme, press Tab until a button has the focus: is a ring visible around it? On the runner it was drawn in a near-black that cannot be seen on the dark page.",
  "Turn Narrator on (Ctrl+Win+Enter) and Tab through the window: listen for the list's name and count, each row's text and position, the switch's state, and the editor's text and selection as it is read.",
  "Type in the editor with a Japanese or Chinese input method, if Scribe is ever to be used for those: the candidate window should sit at the caret.",
  "Read Task Manager's Memory column for the native shell with the window open and after closing it, on the PC it will run on.",
];
