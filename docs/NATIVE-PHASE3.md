# Building the Slint app (Phase 3)

> **History:** Phase 3 is done and its app is published as a beta; the results, decisions and rules here still explain it, and what is left is in [`NATIVE-PHASE4.md`](NATIVE-PHASE4.md).

Scribe is moving from a Tauri app to a native Slint app on Windows.
Phase 1 split the engine from the shell (`docs/CORE-SPLIT.md`), and Phase 2 replaced the Tauri plugins with Scribe's own code (`docs/NATIVE-PHASE2.md`).
This file is the plan for Phase 3, which builds the whole Windows interface in Slint over the real engine.
The owner approved it on 2026-12-07 ("we can start phase 3") and accepted every default in "What the owner decided" below.
It follows the numbering of `docs/NATIVE-PHASE2.md`: Phase 4 is the switch and Phase 5 retires the Windows web view build.
This file gives order and scope only, with no time or effort estimates, by the owner's rule.

## What Phase 3 is and is not

Phase 3 builds every Windows window, the tray and the pill in Slint, running on the real engine (`crates/scribe-core`) and the system pieces (`crates/scribe-desktop`), until every row of the inventory in `docs/PARITY.md` is done or recorded there as an accepted gap.
Nothing ships to users in Phase 3.

It is not the switch.
Phase 4 puts the Slint build in front of real installs, Windows first, and waits for the gate below.
It is not Phase 5 either, which retires only the Windows web view build.
It changes nothing on macOS and Linux, which keep the Tauri app for good.

When this plan was written the inventory had 57 rows (Stage 3 split the settings search and the dialogs into rows of their own): 49 not started, 5 with a trial behind them (`spikes/slint-trial`, fixture data and no engine), and 3 not needed on Windows.
The engine reaches its shell through one interface of 19 calls (`trait Host` in `crates/scribe-core/src/host.rs`), and the web view reaches the engine through about 84 commands.
The Slint shell needs an answer for each.
Phase 2 gives Phase 3 the system pieces for free: logging, the single-copy guard, start at sign-in, hotkeys, notifications, opening links, sounds, and the updater with safe mode.

### What done looks like for the owner

After Phase 4, and measured on his PC:

- Task Manager shows no WebView2 process under Scribe.
- Opening the main window costs about 10 MB or less on top of idle, and closing it gives the memory back.
  The trial measured 2.0 MB idle, 7.3 MB with the window open and 3.8 MB after closing, with the software renderer (`spikes/slint-trial/RESULTS.md`, "Pass marks").
- Each screen is approved from side-by-side pictures.
- His installed copy updates onto the new build with no manual step.

The trial had no engine in it, so real idle memory will be higher than 2 MB by an amount nobody knows yet.
Stage 2 measures it.

### The standing decisions that hold

These are the owner's earlier decisions (`docs/NATIVE-PHASE2.md`, "What does not change"), and Phase 3 keeps every one: Windows first; "Minimize to tray" stays; the pill looks the same and never takes focus; Scribe keeps its custom title bar; existing installs update onto the Slint build with no manual step; the native build goes out on the beta channel first (Scribe Dev until the owner retired it on 2026-12-07; `docs/BETA.md`, `docs/DEV_BUILDS.md`); the publisher is `n8builds.dev`.
There is no separate "Scribe Native" product name.
The macOS and Linux decision (they keep the Tauri Scribe) is in `docs/NATIVE-PHASE2.md`, step 7.

## Track R: the Phase 2 stable releases

Track R runs beside everything else and starts now.
It depends on nothing, and it is the longest chain before Phase 4, because Phase 4's gate counts releases.

- The four stable releases A to D already planned in `docs/NATIVE-PHASE2.md` ("Which releases carry what"), each through the beta channel first.
- Then two more ordinary stable releases, so the native updater (not the fallback) installs twice in a row on the owner's PC.
- The owner decides each one by saying "release A", and so on, and then says "gate ok" when the log shows the two installs.

v0.17.0, published on 2026-12-07 from the `release/0.17` branch, carries steps 0 to 6 of Phase 2, so releases A, B and C went out together: logging, the single-copy guard, start at sign-in, notifications and links, hotkeys, and the native updater in verify-only mode (it checks, downloads and verifies beside the plugin, which still installs).
v0.18.0, cut from main, is release D: the native updater installs (step 7), with the plugin as the fallback, and it brings the beta channel and the end of Scribe Dev.
So the native updater's first install in the wild is the update after v0.18.0, and the gate's two consecutive stable installs come from the releases after that.

## The stages, in order

Each stage lists what the owner sees.
Every stage is one or more reviewable pull requests, and the Windows-only code in them is done only when the Windows CI job passes, since it cannot be compiled under WSL (`docs/CORE-SPLIT.md`, "Checking Windows code locally").

### Stage 0: the plan on record

- This file, plus fixing the one line of `docs/NATIVE-PHASE2.md` that said the Tauri shell would be deleted in Phase 5.
- Merging PR #205 so `docs/PARITY.md` is on main.
- The owner sees: this file and the inventory.

### Stage 1: foundations

Three lanes, the cheapest to prove and the worst if wrong.

**1a. The shell crate, wired to the real engine.**
It has its own workspace and lock file, because Slint changed the shipping app's shared dependencies in N8 Tray (`~/projects/desktop/n8tray/docs/DECISIONS.md`, D33).
It uses the software renderer only (D41: Skia added 5.3 MB for no memory gain).
It refuses to run against the owner's real data folder until the switch (D33, D47).

**1b. The widget kit and the screen gallery.**
Golden pictures per screen and state, rendered headless with a test font (D36, D37).
Theme colors for the six themes in `App.css`, plus custom colors.

**1c. Three proofs the trial left open** (`spikes/slint-trial/RESULTS.md`, "Hands-on checks"):

- the history list could not take keyboard focus (a fail);
- typing, selecting and copying in the editor was inconclusive;
- mixed screen scaling was never tested.

1a and 1b run side by side, and 1c follows 1b.
The owner sees one hosted page with the kit beside today's controls, and a go or no-go on the three proofs.

### Stage 2: pill and tray on the real engine

Two lanes, which start after 1a.
The pill has 13 states and was a near pixel copy in the trial.
The tray menu has 8 items, and the trial had only the icon.
Both are driven by real dictation.
The owner sees a hands-off test of real dictation with no web view, and the first true idle memory figure.

Status: built in one lane (pull request #217) and proven on a hosted Windows runner; the hands-on checks a runner cannot do are listed under "Stage 2 results".

### Stage 3: the main window frame

- Custom title bar, sidebar (4 groups and 14 pages, plus Developer), settings search, close to tray, saved window size, pop-up dialogs, and destroying the window on close so its memory returns.
- It starts after 1b and Stage 2.
- The owner sees side-by-side pictures of the empty frame in each theme, and the window-open memory figure.

Status: built in one lane (pull request #221) and proven on a hosted Windows runner; see "Stage 3 results".

### Stage 4: the 14 pages

One lane per page.
History goes first as the pathfinder (list, search, date filter, editor and clip playback), because it is the page the trial failed on.
Then three batches, which can run side by side once History has settled the kit:

- **Batch A, forms (6):** General, Your data, Microphone, Dictation, Appearance, About.
- **Batch B, text-heavy (2):** Home, Words.
- **Batch C, engine flows (6):** Models and language, Hotkeys, Transcribe a file, Local AI, GitHub backup, Developer.

By source size the largest pages are Models, History and GitHub backup.
The owner sees one hosted side-by-side page per batch, and approves it before the next batch merges.

Status: History is built (pull request #224); see "Stage 4, History", whose "Pattern for the other pages" the batches follow.

### Stage 5: update screens

One lane, beside Stage 4.
The About panel, the update overlay and the "What's new" banner, as screens only, since the engine already publishes the update state (#195).

### Stage 6: keyboard, screen reader and end to end

Three lanes, then the owner's desktop check.

- A keyboard and screen-reader test over every page, and High Contrast.
- The Windows end-to-end job run against the native exe.
- A list of every error message the web view writes itself.
- About's Release notes on the owner's PC: Task Manager's Memory for Scribe with Home open, with Release notes open, after going back to Home, and 5 s after closing the window.
  On a runner with the segment heap (run 48485939443), Home kept 1.52 MB more after Release notes, a second visit added 0.7 MB, and the closed window held 5.2 MB.
  Since the notes hold less per word (#291, run 49075420682), Release notes open is 17.07 MB (21.95 MB before), five reopenings add 0.77 MB and the closed window holds 6.02 MB, judged at every page's limits (20, 2 and 8 MB).
  The closed figures are not like for like: 5.12 MB before was after two visits to Release notes, 6.02 MB after seven (the proof now reopens them five times); the Rust heap closed was 0.99 MB before and 1.05 MB after.
  The proof's own UI Automation searches over the open list added memory in the app; a screen reader reading the list may do the same, so watch the figures with Narrator on too (`docs/PARITY.md`, "About, behavior by behavior").

The owner does one hands-on checklist, modeled on N8 Tray's `NATIVE-SWITCH.md` ("Owner step 1"), and then says "desktop ok".
That ends Phase 3.

Status: the list of messages is `docs/WEBVIEW-MESSAGES.md` (pull request #266); the keyboard, screen-reader, High Contrast and end-to-end checks, what they found and the owner's checklist are in "Stage 6 results" below (pull request #281).

## The gates for Phase 4 and Phase 5

**Phase 4, the switch, starts when both are true:**

- Track R's gate: the native updater (not the fallback) has installed at least two consecutive stable releases on the owner's PC, which the log shows, and one beta version installed over his real copy (`docs/NATIVE-PHASE2.md`, "Which releases carry what"); the owner's decision of 2026-12-07 replaced "one Scribe Dev update" with it.
  The owner says "gate ok".
- Stage 6 is finished and the owner has said "desktop ok".

Phase 4 then carries these jobs:

- the installer, which must empty the `bin` folder (`docs/BUNDLE-BRIDGE.md`);
- the bridge job on the real app;
- deleting the leftover WebView data folder (N8 Tray D47);
- a release pipeline that builds the native app for Windows and the Tauri app for macOS and Linux;
- the order: a beta version over the owner's own copy first, then stable behind the owner's approval of each release run in GitHub (`docs/BETA.md`, "The owner's approval").

**Phase 5 retires only the Windows web view build.**
It removes the Windows Tauri build and the updater plugin fallback after a stable stretch on the native build.
The Tauri shell, and the plugin-free code that serves it, stays for macOS and Linux for good.

## What the owner decided

All of the following were decided on 2026-12-07, when the owner said "we can start phase 3" and accepted every recommended default.

| Decision | Decided 2026-12-07 | Why |
| --- | --- | --- |
| Start now or later | Start Track R and Stages 0 and 1 now. | Stage 1 is the cheap go or no-go, and Track R gates the switch whatever else happens. |
| Ship beside the Tauri app under its own name | No. | The native build goes out on the beta channel first (`docs/BETA.md`; Scribe Dev until it was retired the same day). |
| How screens are approved | A hosted side-by-side page per batch: default theme at full size, the other five as thumbnails. | Six themes times every page is too many full pictures. |
| Pages that may be simplified | None. The Developer page may use plain widgets. | He asked for an exact match. |
| First-run flow | Nothing to decide yet. | The inventory says "No wizard; Home prompts Download a model". |
| Backdrop blur (sidebar, dialog dimming) | Flat color. | Slint has no backdrop blur. |
| Color picker (3 in Appearance) | A hex field plus swatches. | Slint has no native color picker. |
| Date filter and the 12 drop-downs | Built in the kit to match. | Chromium draws them today. |
| Clip playback (History, Microphone test) | Through the engine's existing sound path. | Today it uses the browser's audio player. |
| Chinese, Japanese and Korean typing | A known limit. | His note of 2026-11-25. |
| Beta channel for Scribe | Add one before Phase 4 (built: `docs/BETA.md`). Later the same day: retire Scribe Dev and move to beta in the same release ("we're dropping dev, so we can drop dev and move to beta in the same release"). | Scribe Dev is a separate install, so it cannot rehearse an update over his real copy. |
| A Windows runner for screen tests | No new runner. | Golden pictures render headless on Linux. |

No decision is needed for rich text, an audio waveform or a markdown library, since none was found in the code.

## Risks, ranked

1. **The upgrade strands installed copies.**
   Contained by Track R's gate, the bridge job, a beta version over his copy first, safe mode, and keeping the Windows Tauri build publishable until Phase 5.
2. **Keyboard and screen reader.**
   The trial's history list was unreachable by keyboard.
   Contained by proof 1c and Stage 6 (every page's Tab round, names and live regions, "Stage 6 results").
3. **Text does not match exactly.**
   Slint draws glyphs itself, and 1 to 2 percent of pixels differ.
   Contained by the Stage 1 kit page.
4. **Text entry.**
   The editor check was inconclusive, and Asian input methods are untested.
   Contained by proof 1c.
5. **Checks nobody has done by hand.**
   Tray clicks, Narrator, mixed-scale monitors and toasts.
   Contained by the Stage 6 checklist ("Stage 6 results", "The owner's checklist") and Phase 4's.
6. **Windows-only code cannot be compiled under WSL.**
   The native Windows job becomes a required check.
7. **A check that fails only on main goes unseen.**
   The candidate build refuses a commit whose bridge job is not green.
   Main's "Native checks" is red when the proofs of a merged pull request did not pass, and the nightly run on main, which does every proof, is read before a beta or a release (`docs/BETA.md`).
8. **Focus stealing.**
   Slint re-activates any window it shows, so the pill must be shown through Windows calls only (`spikes/slint-trial/RESULTS.md`, surprise 1; N8 Tray D39).
9. **Two interfaces drift apart.**
   See the upkeep rule below.

## The upkeep rule

The native app leads on Windows, and the Tauri app may differ from it.
A user-facing change goes into the native app, and its row in `docs/PARITY.md`, the feature inventory, is updated in the same pull request.
The engine and the data format stay common to both.
Until 2026-12-22 the rule was that every change went into both interfaces or was recorded as a gap.

What keeping two interfaces costs afterwards:

- CI gains one required Windows job (native build, golden pictures, keyboard test) and a permanent bridge job; the frontend and Tauri jobs stay.
- Releases have one version line and two build paths, with a per-version go variable for stable.
- `native-kit` needs a tag bump for each updater fix.

## How the native checks run, and how to add a page's checks

All native checks are in `.github/workflows/native-proofs.yml`; `native/README.md`, "How the native checks run, and how to add a page's checks", has the rules in full.
The release exe is built once per run and shared by every proof but dictation's, which builds its own with the test audio input.
A pull request runs the native shell's lint and tests and the kit's golden pictures every time, and once it is ready for review also the release build and smoke, a page's proof when that page's own files change, dictation and the end-to-end test when `crates/` changes, and every proof but the memory one when shared code (the kit, the frame, the host, `native/src` outside one page, the Cargo files, shared scripts, the workflow) changes.
Since #370 main does not repeat that after the merge: a push runs the lint, the tests and the kit's pictures, and its "Native checks" passes only when the pull request's did.
A push that came from no pull request runs every proof but the memory one, unless nothing native changed.
A nightly run on main runs everything, on the exe as a release builds it, with the memory proof and two long repeats no other run has: the memory trips with a UI Automation walk, and High Contrast on every page.
On every run the "Native checks" job fails when anything failed or did not run.
A native-only pull request skips the app's jobs in `ci.yml`.
Adding a page's checks is one line under `NATIVE_PAGES` in the workflow plus files named after the page (`native/scripts/<page>.ps1` and the others the README lists), so the 13 page pull requests touch the workflow by a line each.

## The comparisons ended

While the native app was being built, CI set it beside the Tauri app: every page, the kit, the frame and the update screens, as pictures and as measured boxes, on Windows at 100, 125 and 150 percent and in Chromium on Linux.
They ended on 2026-12-22.
The port is done, the native app leads on Windows, and the owner does not want the two apps held identical if he returns to the Tauri app.
The results sections below keep what the comparisons found; the scripts they name (`native/gallery/web/*.mjs` but `icons.mjs`, `native/scripts/today-baseline.ps1`, `look-gate.ps1` and each script's `-Look`) are in the history before that date.

What guards the look now:

- Each page's golden pictures, at 100 percent in every scene and, new with this change, one scene at 125 percent (1120 x 760) and at 150 percent (960 x 660), where only the comparisons had checked the layout (`native/tests/*_pictures.rs`).
- The update screens' rich notes at the same two scales, and the kit's golden pictures in every theme (`native/gallery`).
- The Windows proofs, which still press every key, read every name and take their pictures as artifacts.

What nothing checks any more:

- The layout in Segoe UI, the font Windows draws: the golden pictures are drawn in the bundled Inter.
  A text too long in Segoe UI alone shows only in the pictures the Windows proofs upload, which show the pages at 100 percent.
- The frame in all seven themes on Windows.
- A page's other scenes at 125 and 150 percent.
- The kit's controls in every state at 150 percent.

The native tests that read the Tauri app's source (the page list, the settings search, the error sentences, the prompt limit) check the native app on its own terms since the same day.

## What is not known

- True idle memory with the engine in the process on the owner's PC.
  Stage 2 measured it on a runner ("Stage 2 results", "Memory"); his PC's figure comes with the Stage 6 checklist (step 3 of "The owner's checklist").
- Whether Scribe Dev 0.16.4-75 includes the native updater (#195).
  The build's commit settles it.
- How many of the 84 commands the native shell needs.
- Font weights 650 to 800, which the web view uses and Slint may not match.
- The owner's earlier plan page was not readable when this plan was drafted, so any Phase 3 wording there is unchecked against this file.

## Stage 1c results (2026-12-08)

The three proofs the trial left open, and a look comparison, were run on a GitHub-hosted Windows runner (Windows Server 2025, build 26100), never on the owner's PC.
The workflow is "Native proofs (Windows)" (`.github/workflows/native-proofs.yml`); `native/README.md`, "The Windows proofs", says how it works.
Each run uploaded two artifacts, `native-proofs-window` and `native-proofs-look` (gone since "The comparisons ended"), and `native/gallery/web/proofs-page.mjs` built the owner's page from them.
The figures below are from the runs of pull request #214; the page has every check with its evidence.

### B. Keyboard: pass (11 of 11 checks)

The trial's failure was that the History list could not take keyboard focus at all.
In the native shell's real window, with real synthesized keys (SendInput) and UI Automation reading the result:

- Tab reaches the list in one stop, after the search field, the switch and the button, and lands on its current row.
- The arrow keys, Home and End move between rows, and a row reached this way scrolls into view (End reached row 24 of 24).
- Enter and Space open the focused row in the editor, and the focus stays on the row.
- The focused row shows the kit's focus ring.
- Tab leaves the list in one step for the editor, and Shift+Tab returns to the row it left.
- UI Automation names the list ("Transcripts", list), its rows (list items with their text, selectable), the search field and the editor (edit), the switch (button with a toggle state) and the button.

How it is built: the list is one Tab stop, each row is a kit `Pressable` that is a Tab stop only while it is the current row, and an arrow key makes the next row take the focus (`native/ui/proofs.slint`).
The trial used Slint's own `ListView`, which is not in the Tab order.

What does not work as one would wish, in Slint as shipped (1.19):

- Rows scrolled out of view are not in the accessibility tree; the list gives its item count and each row its index instead.
- A switch reports that it cannot take keyboard focus until it has it, though Tab reaches it.
- Every use of a component whose root sets `accessible-role: none` became a nameless "region" in the tree: 31 of the window's 46 elements at first.
  The kit no longer does that (`native/ui/kit/README.md`, "Accessibility"), the tree has 15 named elements, and the proof fails if a nameless one comes back.

### C. Text entry: pass (12 of 12 checks)

In the kit's editor, with real keys: typing with Shift for capitals; Shift+arrows, Shift+End and Ctrl+A select; Ctrl+C and Ctrl+V go through the real clipboard; Ctrl+Z undoes and Ctrl+Y redoes; Enter starts a line; a double-click selects a word; the caret is drawn (1 px wide, blinking) and so is the selection.
Dead keys work: on the US-International layout the apostrophe key and then E gave "é".
Accented and Chinese characters sent as key events arrive and are drawn.

One difference from Windows' own text boxes: Ctrl+Right stops at the end of a word, where Windows stops at the start of the next one.
Input methods for Chinese, Japanese and Korean cannot be tested on a runner and stay the accepted limit.

### D. Scaling: pass (7 of 7 checks)

The window was started at 100, 125, 150 and 200 percent (Slint told the scale; the runner's display stays at 100%).
At each scale the client area is exactly the logical size times the scale, every measured part lies inside it, the layout in logical pixels is within 0.7 px of the 100% layout, and the list's 1 px border is drawn on whole device pixels in one flat color (1 px wide at 100, 125 and 150%, 2 px at 200%).
The process is per-monitor DPI aware, version 2.
A change of scale while the window is open also works: the shell sent its own window the message Windows sends when a window lands on a monitor with another scale (`WM_DPICHANGED`), for 125, 150, 200 and back to 100 percent, and each time the window laid out again at the same size as a window started at that scale and kept its keyboard focus.

A runner has one monitor, so a real drag between two monitors with different scales was not done; that stays a hands-on check.

### Memory

Private working set is Task Manager's "Memory" column; private bytes (commit) is larger.
On the runner, with the real engine started and no speech model loaded:

| When | Private working set | Private bytes (commit) |
| --- | --- | --- |
| Started as at sign-in, window never opened | about 2.2 MB | about 3.3 MB |
| Proof window open | about 6.3 MB | about 7.5 MB |
| Window closed (destroyed) | 4.1 to 4.6 MB | 5.3 to 6.0 MB |

Opening the window costs about 4 MB and closing it gives about 2 MB back; three open and close cycles did not grow it.
The window is destroyed on close (no window of that title is left in the process).
The proof window is smaller than the main window will be, and these are a runner's figures, not the owner's PC's.

### A. The look on Windows

Every kit control and state was captured from today's real app in WebView2 and from the kit drawn by Slint's software renderer, at 100% and 150%, in Midnight and Pewter: 420 pairs, none missing.
Today's side is the real Scribe Dev program with its debugging port open; its backend's answers are replaced by the gallery's fixture so every state exists, and hover and focus are put on each control as DevTools' "force state" does.
For 150% the app is built a second time with WebView2 told to draw at 1.5.

What the runs found:

- **Today's app is drawn in Segoe UI on Windows, not Segoe UI Variable.**
  The style asks for `Inter, "Segoe UI Variable", "Segoe UI"`, but the variable font's family names are "Segoe UI Variable Text", "Display" and "Small", so Chromium does not find it and takes Segoe UI.
  A PC with Inter installed shows Inter.
  The comparison draws the kit in Segoe UI too.
  The owner decided on 2026-12-08 that the native font is Segoe UI, what today's app draws in, and Stage 3 made it the kit's default (`Theme.font-family`, with `Theme.static-weights` on).
- **Bold weights.** Segoe UI has fixed weights.
  For the kit's 750 to 780, DirectWrite takes Bold and Slint takes Black, which made the kit's buttons, segments and badges heavier and several pixels wider.
  `Theme.static-weights` now makes the kit ask for the weight DirectWrite takes.
- **Text position, the open question from Linux.** On Linux 28 to 39 pairs had a whole line of text one pixel off.
  On Windows it is 13 of 159 comparable pairs at 100% (12 lower in the kit, 1 higher) and 10 of 159 at 150%, none by more than one pixel.
  At 100% they are the text field, the drop-down, the icon buttons and the "More" link.
- **Boxes.** At 100%, 131 of 204 pairs have their outer box exactly on today's, 44 more are within a pixel and 29 are further off.
  At 150%, 47 are exact, 77 within a device pixel and 80 further off, mostly by 2 to 4 device pixels on the right edge.
- **Today's keyboard focus ring cannot be seen in the dark theme on Windows.**
  WebView2 draws it in #101010 on a page that is #070b14 (measured), where Linux Chromium draws it white; the kit draws it white.
  Those "focused" pairs are 10 of the 29; the date field is 8 more and the search field 4.
  This is a finding about today's app.
- **Widths.** Today's date field is 11 px narrower than the kit's at 100%, and History's search field 7 px wider.
- **Letters.** WebView2 draws text with DirectWrite and ClearType (colored edges, a little heavier); Slint draws the same font with gray edges, a little lighter.
  The median pair differs in about 5% of its pixels at 100% and about 7% at 150%.

By the page's bars (no box and no text line more than a pixel from today's) the two box checks fail and the other four pass.

### How Windows rendering is pinned

The golden pictures stay the Linux ones: bundled fonts, the same on every machine, and they gate every pull request.
The Windows pictures are a comparison, not goldens: Segoe UI and Consolas come from the runner's Windows image, cannot be bundled, and would change under the pictures when the image changes.
The window job is a gate (it fails when a keyboard, text entry, scaling or memory check fails); the look job fails only when a pair is missing a picture or the kit could not be drawn in today's font.

### Also changed in the kit

- The check mark is today's size (it was two thirds): Slint's software renderer cuts a stroked path off at the path's own bounds, so the mark is drawn as a filled outline.
- `native/gallery` joined the `native/` workspace: one lock file.

### Not checked

Narrator or NVDA by ear; Asian input methods; a real move between monitors with different scales, and a real 125, 150 or 200 percent display; a list with thousands of rows (History needs one that builds only the rows in view) and rows with their own buttons; which font today's app shows on the owner's PC; memory on the owner's PC and with a model loaded; the five other themes on Windows.

## Stage 2 results (2026-12-08)

The floating pill and the tray were built in `native/` on the real engine (pull request #217) and proven with real dictation on a GitHub-hosted Windows runner (Windows Server 2025, build 26100), never on the owner's PC.
The job is "Native proofs, dictation (Windows)" in `.github/workflows/native-proofs.yml`; it runs `native/scripts/dictation.ps1` and uploads `report.json`, pictures, the accessibility trees and the shell's logs as the `native-proofs-dictation` artifact.
There is no web view in the process: the shell is the Slint exe, and the speech engine runs in `whisper-server` beside it, as in an installed Scribe.
The figures below are from run 48012726438 of that job (head `de7f661`), where all 19 checks passed; every check has its evidence in the artifact.

### How the run works

The release exe is built with the test-only audio input (`--features e2e-audio`, as the Windows end-to-end job builds the Tauri app), so a recording reads the JFK clip (`app/src-tauri/tests/fixtures/jfk.wav`) instead of a microphone.
The default speech model (Whisper Small English, checked against the catalog's SHA-256) does the transcribing.
The shell starts as at sign-in (`--minimized`), in a data folder of its own.
A stand-in app (`app/e2e/windows/target.ps1`) holds the focus and receives the pasted words.
Dictations are started and stopped by a second launch's `toggle`, as a hotkey helper or a shortcut does, and from the tray menu.
Clicks, drags and key presses are real input (SendInput); the pill, the menu and the taskbar are read back through Windows and UI Automation; a thread samples the foreground window every 50 ms while dictations run.

### Dictation: pass (2 of 2 checks)

- Whisper transcribed the clip, the pill showed "Transcribed" with the words and Copy, and the words were pasted into the stand-in app, which kept the focus.
- Three dictations from `toggle` and one from the tray menu all ended in a transcript.

### The pill: pass (9 of 9 checks)

- It shows for a dictation as a tool window that is never activated and is always on top (extended style `0x08000198`: tool window, no-activate, topmost, no app window), and the stand-in app keeps the focus.
- Recording in the default text layout: 320 by 80 px, the amber waveform moving with the clip, "Listening..." and then the live words.
- The confirmation: "Transcribed", Copy and the transcript, the window fitted to the three lines (320 by 110 px), and gone after its 8 seconds.
- Copy puts the transcript on the clipboard and says "Copied", and the focus stays.
- A click on the pill stops the dictation, and the focus stays.
- A drag moves it by exactly the mouse's 120 by 60 px without stopping the dictation, and saves the spot; the next start puts the pill there.
- In three dictations the pill never took the foreground.

### The tray: pass (6 of 6 checks)

- The icon is registered with Windows and shown in the notification area.
  A new app's icon goes under "Show Hidden Icons" on Windows 11 and Server 2025, so the run opens that flyout with a click, as a person does, and finds the icon by its tooltip ("Scribe Dev - Idle" and the speech model line).
- A real right-click on it opens the menu with the eight items in today's order, "Launch at startup" unticked.
- Start Dictation and Stop Dictation, chosen with real clicks, start and stop a dictation; Open Scribe brings the window to the front.
- Ticking "Launch at startup" is refused before the switch and the tick goes back.
- Quit ends the shell with exit code 0, and the icon is gone from Windows and from the flyout.

### Memory

These are a runner's figures, not the owner's PC's.
Private working set is Task Manager's "Memory" column; private bytes (commit) is larger.
They are the shell's own process; the speech engine (`whisper-server`, with the model loaded) is a process of its own and is listed apart, never added in.

| When | Private working set | Private bytes (commit) | `whisper-server` (private working set) |
| --- | --- | --- | --- |
| Started as at sign-in: engine and tray, no window, pill never made | 8.63 MB | 10.12 MB | 289.6 MB |
| Recording, the pill drawing the waveform | 11.70 MB | 14.07 MB | 289.6 MB |
| Idle again after three dictations, the pill made and hidden | 10.16 MB | 12.58 MB | 344.5 MB |

Over the seven runs of this job on this pull request the idle figure (private working set) stayed between 8.60 and 8.72 MB, and over the six that got that far the figure after three dictations was between 8.88 and 10.92 MB.
Recording with the pill on screen costs about 3 MB; idle again, with the pill made and hidden and three dictations behind it, the shell stays 0.3 to 2.2 MB above its first idle figure.
The earlier lane's single idle figure (8.71 MB and 10.11 MB) is in the same range.
The idle figure is about four times Stage 1c's 2.2 MB: this build adds the tray icon and its menu, the test audio input and a loaded model to talk to, and the run did not measure those apart.

### What the runs found

- **The tray icon was never missing.**
  The previous round's "no tray icon" came from the run asking Windows about icon number 1: `tray-icon` takes the icon's number from the counter it also numbers icon ids from, so the first icon is number 2.
  Asked about number 2, Windows knew the icon from the first second.
- **Windows reports the "Show Hidden Icons" arrow's place for a hidden icon.**
  Every run's icon was under the arrow, and `Shell_NotifyIconGetRect` returned the arrow's rectangle; a right-click there opens nothing of Scribe's.
  The shell's log now says "The tray icon is in the notification area (Windows reports ...)" instead of calling that place the icon's.
- **winit put the pill in the taskbar.**
  winit writes the whole extended style again from its own flags whenever one of them changes, which dropped the tool window and no-activate bits and added the app window bit.
  The pill's window is now subclassed so every change of its extended style keeps those bits (`native/src/win.rs`).
  One run after that still saw the pill shown with winit's style; why was not found (that run did not yet log every pill window and every correction).
  The style is now also set again before every show, the log records the style each show leaves, and later runs saw no rewrite at all.
- **One line of live text made the pill 82 px tall, where today's is 80.**
  Slint rounds a text's height up to a whole pixel and the browser rounds `offsetHeight` to the nearest, and the line height depended on the font's metrics.
  Every line is now CSS's 17.4 px in any font, and the window is sized from the browser's rounding.
- **The confirmation stayed 150 px tall for a three-line transcript.**
  The pill measured its text before the window had its text layout's width (at 158 px wide the transcript is six lines) and did not measure again.
  It now fits itself again whenever its text's height changes.
- **The "Launch at startup" tick stayed on after a refused change.**
  The menu flips the tick itself, and a refusal changes nothing the tray follows; the tick is now set back from the stored value once the change is done or refused.
- **A tray menu left open stops the pill from appearing.**
  While the menu is open, the shell's UI thread is in the menu's own message loop (`TrackPopupMenu`), and the pill was not made until the menu closed; the dictation itself ran and pasted.
  A person closes the menu by choosing an item or clicking elsewhere; the run had left one open, which Esc could not reach when the menu was opened without the foreground.
  Today's app was not checked for the same.

### Differences from today's pill and tray

Recorded in `docs/PARITY.md` (the pill and tray rows) and `native/README.md` ("Known gaps"):

- The pill has no hover tooltip; its words are the accessible description instead.
- The pill saves its position after a drag only, where the Tauri pill also saves the moves it makes to grow upward.
- When the engine cannot copy a transcript the pill logs it; the Tauri pill falls back to the web view's clipboard.
- Until the switch, "Launch at startup" cannot be ticked on, the tick is not re-read from Windows' Startup apps switch when the mouse comes over the icon, and Open History and Settings open the one window there is.

### Not checked

- Anything on the owner's PC: memory, the look of the pill over his desktop and wallpaper (transparency, the rounded corners and the shadow), and the icon in his taskbar.
- A real microphone: the run reads a WAV clip.
- The hotkeys: the run starts dictations with `toggle` and the tray, and the shell registers hotkeys only with `--hotkeys`.
- Narrator reading the pill; a drag between monitors with different scales; a display above 100 percent.
- The pill's other display modes (dot and bar) on Windows; the headless test covers all 13 states.
- A left click on the icon (it opens Scribe in the code), "Paste Last Transcript", the tooltip as a person sees it on hover, and the menu with the icon promoted onto the taskbar.

A hands-on check on a real PC needs the native exe started with a data folder of its own (`native/README.md`, "It runs only in a data folder of its own") and `--hotkeys`, a microphone, and the owner at the keyboard for a few dictations into Notepad: watching that the pill appears without taking the focus, looks like today's over his wallpaper, can be dragged and copied from, and that the tray icon's menu works from where Windows put it.
It is in the Stage 6 checklist (steps 5, 6 and 10 of "The owner's checklist").

## Stage 3 results (2026-12-08)

The main window's frame was built in `native/` (pull request #221): `native/ui/frame/` and `native/src/window.rs`, with the pages and routes (`nav.rs`), the settings search (`settings_search.rs`) and the size and place (`placement.rs`) copied from today's window.
Tests read `navigation.ts` and `settingsSearch.ts`, so a page, a route or a searchable setting added there and not here fails the build.
Every page is an empty, titled placeholder until Stage 4.
It was proven on a GitHub-hosted Windows runner (Windows Server 2025, build 26100), never on the owner's PC: the job is "Native proofs, frame (Windows)", which runs `native/scripts/frame.ps1` with real keys and mouse (SendInput), UI Automation and screen pictures, and uploads `report.json`, pictures, accessibility trees and logs as `native-proofs-frame`.
The figures below are from run 48048191446, where all 26 checks passed.
A headless test (`native/tests/window.rs`) walks the same paths on every pull request.

### What was proven

- **The title bar.** A real drag moves the window by exactly the pointer's 150 by 60 px; a double click maximizes it to the work area and another restores it; Maximize, Minimize and their restore work; the close button turns red under the pointer; a drag 2 px inside the right edge resizes the window by the drag's 80 px.
- **The frame's edges.** Every pixel on the four edges of what is seen of the window (the corners Windows 11 rounds left out) is the frame's own, at 100, 125 and 150 percent, restored and maximized (4,328 to 5,832 pixels each time, none off); maximized, the client area is exactly the work area (0,0 1920 x 1032).
- **The sidebar by keyboard.** From nothing focused, Tab stops on Minimize, Maximize, Close, the search, then each of the 14 entries in order, and Enter or Space opens each one's page; one more Tab reaches Start. The focused entry shows the focus ring.
- **The sidebar by mouse.** A real click on each of the 14 entries, in a random order, opens its page.
- **Developer.** With developer settings on, the entry appears between General and About and opens its page; turned off while its page is open, the entry goes and the window goes to Home, as today.
- **The settings search.** Ctrl+K focuses the field from anywhere, typing "tray" lists "Minimize to tray" first, Enter opens General and the page says which setting it went to; Down picks the second result; a click on a result goes to it; Escape empties the field and leaves it.
- **The dialogs.** A dialog opens with the focus on its confirm button, Tab and Shift+Tab stay on its two buttons, Ctrl+K does not reach the search behind it, Escape cancels, Enter confirms, a click on the panel keeps it open and a click on the scrim cancels; an information dialog opens on Close.
- **Closing to the tray.** A real click on the title bar's X destroys the window (no window of that title is left) and the shell keeps running; a second launch opens it again in front, where it was moved to and at the size it was dragged to, on the page it showed. A window closed maximized opens maximized. A window moved where no monitor is (as one left on an unplugged monitor) opens again in the middle of the main monitor's work area.
- **The foreground.** A second launch brings the window to the front; a plain start with Notepad in front shows the window and leaves Notepad in front.
- **Scaling.** At 100, 125 and 150 percent a first opening has the size `placement.rs` works out for the work area (1320 x 880, 1120 x 760 and 960 x 660 logical), the measured parts are within 0.6 logical px of their 100 percent places, and keyboard and mouse open pages.
- **High Contrast.** With High Contrast Black on, the window draws, keyboard and mouse open pages, and a dialog takes the focus and closes with Escape. The frame keeps its own theme; it does not take High Contrast's colors (whether it should is a question at the end of the Stage 6 checklist). Stage 6 runs the same on every page ("Stage 6 results").

### Memory

A runner's figures, not the owner's PC's, for the shell's own process (Task Manager's "Memory" column is the private working set), with no speech model loaded:

| When | Private working set | Private bytes (commit) |
| --- | --- | --- |
| Started as at sign-in, window never opened | 2.35 MB | 3.33 MB |
| Window open (first opening, then three more) | 9.14, 10.83, 10.56, 10.44 MB | 10.46 MB (first) |
| Window closed, 5 s after (four closes) | 6.63, 6.68, 6.46, 6.38 MB | 8.42 MB (first) |
| 25 s after the last close | 6.07 MB | 8.79 MB |

Opening the window costs about 7 to 8 MB, under the plan's 10 MB, and closing it gives back about 4 MB; four open and close cycles did not grow it.
(Earlier runs of the same job measured 4.4 to 4.9 MB 25 s after the last close, as Windows trimmed the working set more.)

### The look beside today's

The Look job draws the frame in all seven themes at today's size beside today's window in WebView2, with the page's own content hidden on today's side (the native pages are empty), at 100 percent (1120 x 760) and 150 percent (960 x 660), into `frame/` of `native-proofs-look`: each pair side by side with the differing pixels in red, the share of differing pixels per region, and where the frame's parts are.
A pixel differs when a channel is more than 24 of 255 apart.

| Region | 100 percent (7 themes) | 150 percent (7 themes) |
| --- | --- | --- |
| Whole window | 0.53 to 0.55% | 0.72 to 0.76% |
| Title bar | 0.42 to 0.51% | 0.64 to 0.75% |
| Sidebar | 2.87 to 3.04% | 3.34 to 3.53% |
| Top bar | 0.66 to 0.77% | 0.89 to 0.96% |
| Page | 0.00% | 0.00% |

Before the frame and text fixes below, the run the first review looked at had the whole window at 0.9 to 1.1 percent and the sidebar at 3.3 to 4.1 (100 percent).

- Every sidebar entry, the three window buttons and Start are within 0.64 logical px of today's at 100 percent; at 150 percent the entries and buttons are 0.66 px (one device pixel) shorter or narrower, and Start 1.31 px to the right.
- The "Ctrl K" key cap's left edge is about a pixel from today's.

#### The sidebar's text, measured

Today's computed style (from the page itself, `frame-capture.mjs`) and the frame's are the same for every piece of the sidebar's text: entries `#cbd5e1`, 12.5 px, weight 400, no letter spacing; the open entry `#f8fafc`; group headings `#7e8ea4`, 10 px, weight 700, 0.8 px letter spacing, capitals; the search's placeholder `#757575`, 12 px; the "Ctrl K" cap `#7e8ea4`, 9.5 px, weight 700, monospace (Consolas).
Both pictures were also measured the same way: each line's ink (pixels more than 40 of 255 from the line's background), its leftmost and rightmost column, how many pixels and how bright.

- **Widths.** No run is wider than today's. At 100 percent 9 of the 19 lines are exactly as wide and 9 are 1 px narrower; "Home" (the open entry) is 2 px narrower and starts 1 px later, and "Use" is 1 px narrower and starts 1 px later: Slint places glyphs at quarter pixels, so a first column that is only partly covered can fall under the 40 level. So the text is not set wider.
- **Weight.** It was dimmer: the entries had 67 percent of today's ink pixels at 100 percent and 79 percent at 150, and their ink was 9 percent darker. Slint's software renderer draws outlines unhinted at quarter-pixel positions and blends their edges without gamma; DirectWrite snaps stems to whole pixels and draws light-on-dark text heavier. The group headings, at 700, already had today's ink (105 and 93 percent).
- **The fix.** The kit can now stroke regular-weight text in its own color (`Theme.text-stroke`), and the main window sets half a device pixel below 125 percent and three eighths from there up (`window::text_stroke`). The look job measures 0, 0.25, 0.375 and 0.5 logical px each run; the chosen widths give the entries 97 percent of today's ink at 100 percent and 102 percent at 150, with the same brightness (155 against 156), and leave every width as it was.
- **What remains.** The sidebar's 2.9 to 3.5 percent are the glyphs' pixels sitting where an unhinted, quarter-pixel outline puts them rather than where a hinted one does: the same letters, a fraction of a pixel apart. The stroke moved that share by a tenth of a point at most. Closing it would take hinting in Slint's renderer (its `swash` scaler is built without it), which is Slint's to change.

What the comparison found and this pull request fixed: the window buttons drawn on the left, the sidebar 10 px too wide, the group headings not in capitals, the Compact window's tighter page padding (`@media (max-height: 660px)`), Ctrl+K arriving from Windows as a control character, a scrim only as big as its dialog, a window opened behind instead of in front (winit makes the window a turn of the event loop after `show`), Slint's `WindowMoveArea` letting the window trail the pointer by its 8 px drag threshold (the title bar now hands the press to Windows at once, as Tauri's drag region does), a clicked button wearing the keyboard focus ring after the window was minimized and restored (the kit's `Pressable` took the window's return as keyboard focus), and, after the first review, two more:

- **The frame's last row was cut off.** winit's frameless window with a shadow moves the client area one device pixel down, so its bottom row lay outside the window (the desktop showed through there) and the top row was dark. The shell now handles `WM_NCCALCSIZE` itself, as Tauri's tao does (`win::frame_window`): invisible resize borders on three sides and, on Windows 11, one pixel on top, so Windows draws the shadow, the rounded corners and the border, and the whole client area is seen; maximized, the client area is the monitor's work area, a pixel short of a taskbar that hides itself. winit sizes such a window as if it had no borders, so the shell gives it the borders too (placement, the minimum size in `WM_GETMINMAXINFO`), and the window is made unseen and shown once it has its frame.
- **The text was dimmer** (above).

### Differences from today's frame

Recorded in `docs/PARITY.md` (the main window, settings search, dialogs and close-to-tray rows):

- Closing destroys the window and remembers its place, size, maximized state and page while the shell runs; today's hides it. A place on no monitor any more opens in the middle of the main monitor.
- Tab and Shift+Tab stay inside a dialog; today's lets the focus walk out behind the scrim.
- A search result opens its page and says which setting it went to (to a screen reader), but cannot scroll to the setting and flash it until the pages exist.
- The window title is "Scribe" on a stable build, where today's is empty.
- The sidebar entries are tab items to a screen reader; today's are buttons marked as the current page.
- The title bar's mark has no glow (`drop-shadow` on an image).
- Text is unhinted (above); regular-weight text has a stroke of a fraction of a pixel to match today's weight.
- The search field's placeholder and typed text are a `TextInput`, which takes no stroke: the placeholder has 93 percent of today's ink and is 1 px narrower.

### For Stage 5: the slots

`native/ui/frame/slots.slint` keeps three places in the frame, each empty and taking no room until filled: `TopbarBanner` (between the page's name and its buttons, for the "What's new" banner), `TopbarUpdate` (first among the top bar's buttons, for "Update v…") and `UpdateOverlay` (over the whole window, title bar included).
The global `FrameSlots` (exported from `shell.slint`) carries `open-about`, `open-general` and `overlay-shown`; while `overlay-shown` is set, Ctrl+K does not move the focus.
Stage 5 compiles its screens as a unit of their own (`ui/update/screens.slint`), so filling a slot means importing those components into `slots.slint` as well.

### Not checked

- Anything on the owner's PC: memory, the look over his desktop (the shadow and the rounded corners), his monitors.
- A real drag between monitors with different scales, a real 125 or 150 percent display (the runs set Slint's scale), and Windows' snap layouts flyout on the maximize button.
- Narrator by ear, and whether the frame should follow High Contrast's colors: steps 1 and 2 of the Stage 6 checklist and its closing question ("Stage 6 results").
- "Minimize to tray" off on a real window (the headless test covers that closing then quits).
- The Start, Stop and Discard buttons with a real dictation (they submit the same requests as the tray).
- The frame in Inter, on a PC that has it installed (today's window draws in Inter there).

## Stage 5 results (2026-12-08)

Pull request #222.
The update screens are built as screens only, on the engine's update state (#195): `native/ui/update/` (the Slint components), `native/src/update_view.rs` (the engine's `UpdateSnapshot` turned into what they show, in today's words, and the user's actions sent to the engine's commands), and `native/src/bin/scribe-update-proof.rs` (a proof program that draws each state in a real window).
`native/README.md` lists the files.

### What is built

- **The Updates card** (`panel.slint`): checking, up to date, update available with notes, downloading with progress, waiting for a dictation, installing and restarting, failed with the engine's reason (Install is the retry), a failed check with its reason, automatic checks off, "Get beta versions" (only when the engine offers it), and the MSI copy that downloads instead of installing.
  Today's web view shows it in General, under Updates, not in About; the About tab only holds the release notes, which are Stage 4's.
- **The full-window update screen** (`overlay.slint`): preparing, downloading (with and without a size), restarting, and a failure with Continue.
  It blocks the pointer for everything under it, the title bar's buttons included, as today's does, and its background is a drag region (`drag-window`, which the frame answers).
- **The "What's new" line** (`banner.slint`) with "See what changed" and its close button.
- **Release notes** (`notes.slint`), shared by the card and the screen, in today's box (180 px at most, scrolled behind today's scroll bar, one Tab stop when it scrolls).
- Every state is a fixture (`update_view/fixtures.rs`): 21 states, no network, no engine.

### Proofs

- 102 unit tests in the library, among them 37 for the rules and the actions (`update_view/tests.rs`: the notes parser, the wording of every state, which button, which phase, and the actions reaching a fake engine's commands: check, install, open the release page, the three switches with their refusal, the "What's new" dismissal and the focus check).
- 147 golden pictures, 21 states in 7 themes (`native/tests/update-goldens/`, checked by `tests/update_pictures.rs` in the native shell's job; Inter, as the kit's gallery).
- A keyboard and accessibility test (`tests/update_screens.rs`): Tab reaches every control in reading order, Enter and Space activate each, Escape does nothing, a busy button stays quiet, the buttons wrap onto a second row in a narrow card, the screen blocks the pointer, and the controls have the names a screen reader reads.
  It runs on Slint's headless platform; the Windows run (`scribe-update-proof`) draws real windows but does not press real keys, which is not checked (see below).
- The comparison with today's screens (`native/gallery/web/update-compare.mjs`, the job "Native proofs, update screens beside today's (Linux)", artifact `native-proofs-update-compare`): today's frontend in headless Chromium, fed the same state, at today's default window (1120 by 760 CSS pixels; the card 445 wide), in Inter on both sides.
  It writes a side-by-side picture of every state and theme and a report.

Measured on the pull request's own pictures (share of pixels that differ by more than 24 of 255 in a channel; 147 pairs, none missing):

| Screen | States | Share of pixels | Size |
| --- | --- | --- | --- |
| Updates card with notes and a long list | available | 2.5% to 3.2% | 1 px taller |
| Updates card, one-paragraph notes | available-short, downloading, waiting, installing, failed, beta on, MSI | 0.2% to 0.6% | same |
| Updates card, nothing on offer | idle, checking, up to date, bare, check failed, checks off, beta offered | 1.4% to 2.5% | same or 1 px taller |
| Full-window screen | preparing, downloading, unsized, restarting, failed | 0.1% to 0.5% | same |
| "What's new" line | one | 6.8% to 7.7% | 1 px wider |

### Differences from today's screens

- **Inline marks in the notes.** `**bold**`, `` `code` `` and `[links](https://...)` show as plain text in the same color (a Slint text has one style). Built since: "Rich release notes" below.
  This is the largest visible difference (the card with the long notes is where it shows, and a link in a note is no longer clickable).
  The way to close it is a text made of one piece per word, as the kit's `FlowText` does, for the notes (a later change).
- **Headings** are capitalized in Rust (`text-transform: uppercase` has no Slint property).
- **Text positions.** Where the card has no notes, the text from the switches down sits a pixel lower than today's in most themes, and the card is a pixel taller: today's browser snaps each box to a pixel from its own fractional heights (18.85, 15.39 lines), and Slint rounds each nested element on its own.
  The same shows in the notes box in two states (a line count of 17 against 16, from the code chip) and in the full-window screen's hint line (1 px).
- **The "What's new" line** is 1 px wider and its text 1 px to the left of today's, because a Slint text's measured width is rounded up to a whole pixel.
- **"Continue" takes the focus when the failure screen shows.**
  Today's screen is the first element of the page, so one Tab reaches Continue; in Slint the screen is drawn over the page and so comes last in the Tab order, and the failure screen's button takes the focus itself instead (with the kit's focus ring showing, which today's does not until Tab).
  The installing screens have nothing to focus, as today's.
  Nothing else is trapped: the keyboard reaches what is under the screen, as today's does (not blocked, only the pointer).
- **The logo's pulse and the bar's sweep** are linear loops (today's ease in and out); the pictures pin both at 625 ms into the loop.
- **"Last checked"** is the 12-hour en-US form ("12:03:41 PM"); today's is the browser's own `toLocaleTimeString`, in the user's regional format.
  Windows' own format would come from the system, which the shell does not read yet.
- **A heading's text weight** is 600 in notes and Slint's 600 is drawn from the font's variable axis; with Segoe UI (fixed weights) it falls to 700. Not checked on Windows against today's.

### What the engine does not provide

Nothing was missing for the screens.
Three things come from the shell instead, as the web view does: the bundled CHANGELOG (`include_str!`, for "What's new"), the three switches (a settings patch through `settings_store::patch_settings_now`) and the release page (`Host::open_url`, `https://github.com/n8watkins/scribe/` only).
Not part of the screens: the shell's side of an install, which takes the verified setup on exit (`updates::launch_pending`); the shell still logs an error and exits if the engine hands one over ("Known gaps", `native/README.md`).

### Placing them in the frame (done for the line and the screen, see "Update screens in the frame" below; the card waits for Stage 4)

- `UpdateOverlay` goes over the whole window, first in what is drawn (`z`), with `drag-window` starting the window drag.
- `WhatsNewBanner` goes in the title bar row, 16 px after the page title, taking the free space; `open` opens About's release notes.
- `UpdatesPanel` is a row of General's grid.
- `update_view::bind` shows the three for one window (`UpdateProofWindow`); the frame's own window needs the same few lines with its own generated types (`show`, in `update_view.rs`, and the setters it calls).
- The window's focus event calls `UpdateScreens::focus_check`, which is the engine's background check.
- The frame calls `UpdateScreens::load` once off the interface thread and `on_event` for every `CoreEvent`.

### Not checked

- Real keys on a real window: Tab, Enter, Space in the Windows run (the headless test covers the same paths).
- The screens in Segoe UI against today's in WebView2: `scribe-update-proof` draws every state in a real Windows window (artifact `native-proofs-update-windows`), but no comparison with today's app in Windows fonts was made.
- The screens at 125, 150 and 200 percent.
- High Contrast and a screen reader reading the screens: Stage 6's rounds cover the pages, not the update screens ("Stage 6 results", "Not checked").
- A real update: nothing here checks, downloads or installs anything.

## Stage 4, History (2026-12-08)

Pull request #224.
The History page is built in the native main window: today's `HistoryPage` (`app/src/views/pages.tsx`) with its Dictations and Notes tabs and `HistoryView` (`views/History.tsx`, `components/transcript.tsx`), on the real engine through a trait (`HistoryEngine`; `CoreHistory` runs the bodies of the Tauri commands it stands for), with a fixture engine for the proofs.
`docs/PARITY.md`, "History, behavior by behavior", lists every behavior of today's page and what the native page does: all are done except one left out ("Sync to GitHub", until the shell's GitHub credential is its own) and four that differ (clips play through the shell's own player, the date fields take keys rather than typed digits, the combine preview keeps the keyboard, dates are always en-US).

### What today's page is, read from the code

- It has **no in-app editor**: editing an entry is "Open in external editor", which writes a copy to the engine's editor folder and opens it in the system's text app.
  The plan's "editor" was the Slint trial's; the native page does what today's does.
  "An entry open" is See more, and the only text area on the page is the combine preview's.
- It has **no date groups**: one list, 25 entries a page, with Previous and Next.
  So a long history is paged, not scrolled through: no list on the page ever holds more than 25 rows, and the native page needs no virtualized list.
- The Dictations tab lists every entry, notes included (the engine's search filters only for the Notes tab), and "Clear all" there keeps the notes.
- The list is a grid that fills its card: with few entries each row grows by the same amount, content centered.

### How it is built

- `native/ui/pages/history.slint`: the page and the `HistoryData` global it draws from and calls back through; `ui/pages/host.slint` shows it in the frame's page area by `PageKind`, and its combine preview over the whole window (`PageOverlays`: Slint draws nothing of an element outside its parent's box, so a page cannot cover the window itself).
- `native/src/pages/history.rs`: `HistoryController`, the model and one engine thread per open page that runs every engine call in order, so the interface never waits on the database; a newer search makes an older answer moot; typing waits today's 180 ms.
  `engine.rs` (the trait, `CoreHistory`), `model.rs` (today's words: dates, counts, durations, the details line, the dialogs' text), `show.rs` (onto Slint; the rows are one `VecModel` updated in place, so a row keeps its element and its focus across a reload), `player.rs` (clips on cpal and hound, the engine's libraries), `fixtures.rs` (invented transcripts, a fixture engine and player that write what they hear to `history-calls.txt`).
- Since 2026-12-22 a row with a recording also has "Copy audio", between Play and Copy, which today's app does not have: the recording on the clipboard as a file (`output::copy_transcript_audio`, `voice_files.rs` and `platform::set_clipboard_file` in the engine; Windows only).
  Analyze then has a column of its own, so the buttons every row has stand in the same place in all of them.
  Its files go with their entry when the user deletes it (`docs/PARITY.md`, "History, behavior by behavior"), and it is proven on a real clipboard by `native/scripts/dictation.ps1`, group A.
- `window.rs` builds the controller when History opens and drops it when another page opens or the window closes; a confirm dialog can now stay open showing "Working…" until the page's action is done, as today's.
- For the page as it was first built the engine gave everything it needs; only "Copy audio" added to `crates/`.
  The clip player is the shell's because the engine's sound path plays only its cues.

### Proofs

- **Windows, real keys and mouse** ("Native proofs, History", `native/scripts/history.ps1`), run 48121370055: 19 of 19 checks passed.
  Every behavior by keyboard or mouse (list, search, date filter, From and To limiting each other's calendar, sort, See more, selection and combine with Save and Copy, Copy, Open, Insert, playback with its end, delete and Clear all with their dialogs, the error line, the Notes tab and Analyze, Settings), every control and row named for a screen reader, and Tab through the whole page: 74 stops in today's order (the tabs, the search, Clear all, Settings, From, To, Sort, Select all, then each row's check box, See more, Play, Copy, Open, Insert and Delete), each row's control inside the list's view when it had the focus, and the last Tab leaving the page.
- **Headless**: `native/tests/history.rs` (the page in the main window on the testing platform, through the accessibility tree and keys), `native/tests/history_engine.rs` (`CoreHistory` on the real engine in a temporary folder: search with its filters and paging, the clip, combine and save, delete, clearing notes and history), 15 unit tests (`src/pages/history/tests.rs`), and 14 golden pictures (`native/tests/history_pictures.rs`, `tests/history-goldens/`).
- **5,000 entries** (the fixture engine, the same run): History opened on "1-25 of 5000" in 748 ms and each Next in 484 to 500 ms, both counted from the click and including about 440 ms of the script's own pauses around a click; 30 wheel notches scrolled the list in 958 ms; "kite workshop" typed key by key found 996 entries, shown 19 ms after the last key's pause; the window answered every one of 48 messages sent while it paged, scrolled and searched within 0 ms (none waited); the engine's 53 searches took at most 1 ms.

### Memory

The same run, the shell's own process, private working set (Task Manager's "Memory"), on the fixture engine with no speech model:

| When | MB | Commit MB |
| --- | --- | --- |
| Started as at sign-in, window never opened | 2.31 | 3.30 |
| Window open on Home | 8.54 | 9.71 |
| Home, the 50-entry fixture loaded | 8.51 | 9.66 |
| History open, 50 entries | 13.35 | 14.70 |
| Home, the 5,000-entry fixture loaded, History left | 12.82 | 14.32 |
| History open, 5,000 entries | 16.31 | 17.76 |
| After leaving History again | 14.08 | 15.47 |
| Window closed, 5 s after | 8.97 | 10.52 |

- Controlled: one process, one data folder, no model and no dictation, the window at its first size, the pointer away from it, each point sampled five times 0.6 s apart (the median).
  Not controlled: the fixture engine keeps its invented transcripts in this process (a real history stays in the database file), so the 5,000-entry points carry the fixture's own few megabytes; the 5,000 are sampled with History closed to show it.
- Opening History costs about 4.8 MB (50 entries, 25 rows shown) and about 3.5 MB with 5,000 (still 25 rows); leaving it gives back about 2.2 MB at once, and closing the window brings the process to 8.97 MB, the 5,000-entry fixture still loaded.
- Never opened stays at 2.31 MB (2.25 in the first run), inside the 2.27 to 2.35 MB measured before: the page, its player and its clipboard library cost nothing until History opens.

### The look beside today's

The Look job draws the page in each pictured state beside today's real app in WebView2 fed the same invented transcripts (`frame-capture.mjs --history`, `history.ps1 -Look`), in Midnight and Pewter, at 100 percent (1120 x 760), 125 percent (1120 x 760) and 150 percent (960 x 660, the Compact size, whose tighter cards the page follows).
Both windows are the same size at every scale (at 150 percent 1440 x 990 device pixels each).
Share of pixels more than 24 of 255 apart in a channel, run 48115047542, the range over the two themes:

| State | Whole, 100% | Whole, 125% | Whole, 150% | First row, 100% | First row, 150% |
| --- | --- | --- | --- | --- | --- |
| Empty | 1.23% | 1.39 to 1.42% | 1.53 to 1.56% | | |
| Filled | 3.98 to 4.01% | 3.95 to 4.02% | 2.61 to 2.97% | 6.56 to 6.78% | 3.50 to 4.65% |
| Search, two found | 2.28 to 2.29% | 2.49 to 2.51% | 2.75 to 2.76% | 2.85 to 2.87% | 3.23 to 3.36% |
| Search, none | 1.23 to 1.24% | 1.40 to 1.43% | 1.54 to 1.57% | | |
| An entry open | 1.66 to 1.67% | 1.80 to 1.81% | 1.78 to 1.86% | 1.32 to 1.35% | 0.93 to 1.22% |
| Combine preview | 2.43 to 2.97% | 2.65 to 2.99% | 2.51 to 2.74% | 2.82 to 6.18% | 2.93 to 3.41% |
| Delete dialog | 2.74 to 2.80% | 2.54 to 2.57% | 2.77 to 2.85% | 2.30 to 2.31% | 4.94 to 5.12% |

- **Every box within a device pixel.** The Look job also lays the page out headless in the shell's own font (Segoe UI) at each scale and window size (`tests/history_pictures.rs`, `SCRIBE_HISTORY_FONT=system`) and compares 17 boxes with today's, edge by edge in device pixels: the tab strip, the open tab, both cards, the search field, Clear all, Settings, From, To, Sort and its drop-down, Combine, Select all, the list, the first two rows and Previous.
  The worst edge is 0.24 device px at 100 percent, 1.00 at 125 (the rows' right edge) and 0.39 at 150; the check fails above one device pixel.
  UI Automation's boxes (whole pixels) are kept beside them in the report.
- **What was wrong at 150 percent, and why.** WebView2 draws a 1 CSS px border as one whole device pixel at 125 and 150 percent (0.8 and 0.67 px), so every box that counts its border is smaller: today's tab strip is 39.33 px tall where the native one was 40, its toolbar card 82.67 where the native one was 84, its search field 29.33 where it was 30, and every button 0.67 px narrower.
  On top of that the Compact window puts today's two cards 6 px apart (`.view-grid { gap: 6px }`), where the native page kept 8.
  Before (run 48090810612, the reviewed pull request): Select all was 4 px and the list 4.7 px lower than today's at 150 percent, the toolbar card about 2.7 px taller, Clear all and Settings up to 2.3 device px off.
  The kit now draws a border as `Theme.hairline` (one device pixel, at least one; 1 px at 100 and 200 percent, so no golden picture changed) and counts it in every size and padding that includes a border (`Button`, `IconButton`, `TextField`, `Editor`, `SearchField`, `DateFilter`, `DropDown`, `Tabs`, `Card`, `SettingRow`, `SettingBlock`, `ListRow`, `InlineNotice`), and the page's own cards, rows, chip and preview do the same; the shell sets `Theme.device-scale`.
  In headless Chromium the same borders are not snapped (its 125 and 150 percent are emulated), which is why the Linux comparison stays at 100 percent.
- What still differs: the letters (unhinted and gray-edged here, ClearType there, as in Stage 3), the date field's calendar glyph (Chromium draws Windows' own), and under the preview and the dialog the scrim, which is a flat color where today's blurs (approved).
- In headless Chromium with the same font on both sides (Inter; `native/gallery/web/history-compare.mjs`, the job "Native proofs, History beside today's (Linux)") the whole window differs in 0.54 to 2.13% of its pixels, every state and theme, and the boxes are within 0.05 px.

What the comparisons found and this pull request fixed: the list's rows centered one pixel right (a Slint element with a width and no `x` is centered), a row's text at its top where today's centers it beside its buttons, rows that did not grow to fill the list as today's grid does, the note's model label on its own line height instead of the row's 13 px line, a text with line breaks measured one line high and a clamped text measured one line high (both now drawn per line), the combine preview's scrim cut to the page's box, the Compact window's tighter cards and the frame's 8 px under the top bar there, and the kit's `TextButton`, which a screen reader could not click.

### Pattern for the other pages

- **Read today's page first and list its behaviors** in `docs/PARITY.md` before building: History's plan named an editor that today's page does not have.
- **One Slint file and one global per page**: `ui/pages/<page>.slint` draws only what `<Page>Data` holds and calls back through it; add a `PageKind` and one line to `PageHost` (and to `PageOverlays` for a pop-up over the window).
- **Engine behind a trait, one module**: `src/pages/<page>/engine.rs` with the real engine's answers copying the Tauri command bodies, a fixture engine in `fixtures.rs` that writes what it hears to a journal, invented data only.
- **A model with no toolkit** (`model.rs`) holding today's words and rules, unit-tested; a controller with one engine thread per open page, dropped when the page closes; `show.rs` updates list models in place.
- **Kit first**: a control the page needs goes in the kit with its README line; page-only pieces (History's select-all chip, its rows) stay in the page's file.
- **Borders are whole device pixels**: draw a 1 px border with `Theme.hairline` and count `Theme.hairline` in any size or padding that includes the border, never a literal `1px`; check every page at 125 and 150 percent, not only 100.
- **Known Slint traps**: give an element in a layout or flickable its `x` and `y`; a component's own layout caps its height (set `max-height` to let a list row stretch); `WrapLabel` with `max-lines` and a text with line breaks measure one line high; nothing is drawn outside a parent's box.
- **Proofs per page**: headless (`tests/<page>.rs`), the real engine (`tests/<page>_engine.rs`), golden pictures (`tests/<page>_pictures.rs`), a Windows script on `scripts/proof-kit.ps1` with requests through `--frame-proof`, and the pictures beside today's: `gallery/web/<page>-scenes.mjs` reaches each state in today's app for both the Windows capture and the headless comparison.
- **Measure, then look**: dump the native boxes (`SCRIBE_HISTORY_PICTURES` writes them) beside today's geometry before reading pictures; most of History's differences were found as numbers first.

### Found, not fixed

- UI Automation places the days of a date field's calendar as if the pop-up sat at the window's top left corner: Slint leaves the pop-up's offset out of its children's bounds (the month arrows, oddly, are placed right). A screen reader's "where is this" and a click on those bounds miss; the proof clicks where the days are drawn. This is Slint's to fix, and it will touch every page with a pop-up.

### Not checked

- A clip heard through a real sound device: the runner's player is the fixture's, and the real player's decoding and resampling are unit-tested only.
- The real engine in the Windows proof (it runs the fixture engine); `CoreHistory` is proven headless on the real engine instead, without the commands that reach the system (copy, insert, open in an editor).
- A new dictation reloading the open page, a reload keeping the scrolled position and the focused control, a page past the end after rows went elsewhere, and "History is disabled": built, not proven.
- The other four themes and custom colors on Windows; Narrator by ear; the page on a real 150 percent display (the runs set Slint's scale).
- Anything on the owner's PC.

## Update screens in the frame (2026-12-08)

Pull request #223.
Stage 3's three slots (`native/ui/frame/slots.slint`) now hold Stage 5's components, fed by the real engine (`CoreUpdates`, started in `main.rs` through `MainWindow::start_updates`): the "What's new" line beside the page's name, an "Update v…" button first in the top bar (opens General; today's `title` is its accessible description), and the full-window screen over everything.
The screen keeps the keyboard: it takes the focus from the page when it appears and again when its phase changes, Tab and Shift+Tab stay on its one stop (Continue on a failure, the notes box while it scrolls), Escape does nothing, and Ctrl+K does not reach the search; when it goes, the window takes the focus back.
The failure screen no longer focuses Continue by itself: today's does not, and one Tab reaches it.
(Since pull request #241, Tab and Shift+Tab walk the screen's stops, the links in the notes included: "Rich release notes", "Review fixes".)
The window coming to the front asks the engine for a check, as today's `focus` event does.
The update screens are now in `shell.slint`'s compile unit (`build.rs`), so the frame and the proof window share one set of generated types.
A proof run (`--frame-proof`) gets `FixtureEngine` instead of the real engine: no network, its state set by requests (`update <state>`, `whats-new on|off`), every command it hears written to `update-calls.txt`.

### Proofs

- Headless (`native/tests/window.rs`): the button and the line, their places and actions, the screen taking and keeping the keyboard, Escape, Continue, and closing to the tray mid-install.
- Windows, "Native proofs, frame" (`frame.ps1`, checks U), run 48064443529, all 32 checks passed (26 of Stage 3 and 6 new): the line and the button placed as today, a real click on each does what today's does and reaches the engine; Tab reaches See what changed, the close button, Update and Start in that order after the sidebar; every phase of the screen shows, blocks clicks on the sidebar and the title bar, and drags the window from its background; with the search focused before it appears, eight Tabs never leave it and Ctrl+K does not reach the search; on a failure nothing is focused at first, Escape and Enter do nothing, Tab reaches Continue and stays, Enter or a real click dismisses it; Alt+F4 during an install closes to the tray and a second launch opens on the screen again.

### The look beside today's

The Look job draws the line and the button (`topbar`) and each phase of the screen in Midnight and Daylight beside today's window fed the same engine states (`frame-capture.mjs --update-states`), at 100 percent (1120 x 760) and 150 percent (960 x 660); share of pixels more than 24 of 255 apart in a channel:

| Region | 100 percent | 150 percent |
| --- | --- | --- |
| Whole window, line and button | 0.74 to 1.07% | 1.07 to 1.47% |
| Top bar | 4.32 to 7.90% | 6.12 to 10.11% |
| The line | 15.8 to 16.1% | 16.8 to 17.6% |
| The button | 8.6 to 10.1% | 14.7 to 15.6% |
| Whole window, a screen | 0.38 to 1.52% | 0.42 to 2.07% |
| The screen's card | 2.8 to 5.9% | 2.3 to 5.8% |
| Its title | 16.5 to 18.2% | 12.9 to 14.6% |
| Its logo | 8.7 to 9.8% | 5.4 to 6.1% |
| Its notes box | 10.9 to 11.5% | 9.7 to 10.7% |
| Its progress bar | 0 to 0.13% | 0.13 to 0.25% |
| Continue | 4.3 to 4.9% | 3.8 to 4.5% |

- The line, the button and Continue are within 0.7 logical px of today's places (at 150 percent today's line is 25.33 px tall, the native one 26).
- The first run found the line 12 px left of today's (the top bar's own 12 px gap was missing) and the failure message on 3 lines where today has 4 (the `34ch` measure was rounded up per character); both are fixed.
- What remains: glyphs (unhinted, as in Stage 3); the title is Segoe UI Bold where today's 600 is Segoe UI Semibold; the logo pulses on its own clock (today's is stopped at the start of its loop for the picture) and has no glow. (The notes showed inline marks as plain text at the time; they show bold, code and links since "Rich release notes" below.)

### Memory

The same run, private working set, the shell's own process, no speech model, on the fixture engine:

| When | MB |
| --- | --- |
| Started as at sign-in, window never opened | 2.27 (Stage 3's run: 2.32 in this run, 2.35 when measured first) |
| Window open, nothing on offer (first opening) | 8.54 |
| Window open, nothing on offer, after the proofs | 11.64 |
| Window open, the line and the button | 11.68 |
| Window open, the full-window screen (downloading, with notes) | 11.76 |
| Window open, nothing on offer again | 11.66 |

An update pending costs about 0.1 MB with the window open.
The figures after the proofs are higher than the first opening's because the window had been driven through every state, opened twice and dragged; the four last points are comparable with each other only.

### Not done

- **Inline marks in the notes.** Slint 1.19's `StyledText` draws bold, code and links, but has no line height, so the notes would lose today's 1.5 line spacing; doing it right needs a flow of one styled text per word (as the kit's `FlowText`), which is a change of its own. Built since: "Rich release notes" below.

### Not checked

- The real engine's update state in the window on a runner: the proofs use the fixture engine; `CoreUpdates` is the same code Stage 5 tested through a fake.
- The button's accessible description through UI Automation: the proof read an empty `HelpText`, so Slint may not pass the description on; Narrator by ear was not tried.
- Today's in-app toast for a new version: the native window's notices (`native/src/toasts.rs`, 2026-12-08) show it once per announced version; no Windows proof covers them yet.
- Anything on the owner's PC.

## Rich release notes (2026-12-08)

The release notes in the Updates card (General and on its own) and on the full-window update screen now show **bold**, `code` and links as today's do, where Stage 5 showed them as plain text.

### How it is built

- `update_view::parse_inline` reads a line's marks exactly as today's `parseInline` pattern does (first match from the left, no nesting, https links only, anything else stays as written).
- `update_view::words` splits the line into words at the places the browser may break a line: Unicode line breaking (UAX 14, the `unicode-linebreak` crate Slint already builds with) on the line's text with white space collapsed and each link as one object character, as Chromium treats an inline button.
  So a line breaks after a space, after a hyphen before a letter and around a link, and never between a mark and the punctuation glued to it.
  The white space it collapses is CSS's own (space, tab, line breaks): a no-break space (U+00A0), a narrow one (U+202F) and a figure space (U+2007) stay in the text and keep the words around them together, as in the browser ("10 MB" with a no-break space never breaks).
- `ui/update/flow.slint` lays the words out in a `FlexboxLayout`, one item per word, a space's width apart; each word's runs are drawn with their own style (bold at 600 in the text color, code as today's chip in the monospace font with its accent border, links as underlined buttons).
  A word's box leaves out the space after it, so a space at the end of a line takes no room, as in the browser, while a bold or code space keeps its own width.
  The flexbox rounds every box to a whole pixel, which moved words by up to half a pixel and wrapped some lines early; it lays the words out 8 times larger than they are drawn, so the rounding is a sixteenth of a pixel.
  A line's height is its lines counted, each 1.5 lines tall as today's.
- `StyledText` was not used: Slint 1.19's has no line height (today's notes are 1.5 lines apart) and no keyboard focus for its links.
- Links: a button named by its text, its address the description (today's `title`), opened in the default browser through the same command as the release page (`UpdateScreens::open_note_link`; only a page of Scribe's repository on GitHub, `scribe_desktop::open::release_link`, which both shells' release page command runs, and a refusal is only logged, as today's says nothing).
  Tab reaches each link after the notes box (in reading order), in the Updates card and on the full-window screen, Enter and Space open it, and a focused link is scrolled into the box's view.
  The `NoteLinks` global carries the press to the shell, so the General page needed no change.
- The notes box's border is `Theme.hairline` now (it was 1 logical px).
- Today's: a `code` piece in the notes was drawn as a block on its own line, a full-width box, because the global `code` rule in `App.css` sets `display: block`; `release-notes.css` now keeps it in the line (`display: inline`), as the notes' own rule meant (a 1 x 5 px padded chip), and both shells show it so (the Tauri change landed on its own in pull request #230).

### Proofs

- Unit tests (`src/update_view/tests.rs`): the marks, malformed marks checked against today's `parseInline` (unclosed, empty, non-https, spaces in an address, HTML), marks that do not nest, where lines may break (spaces, hyphens, punctuation glued to a mark, a space inside bold or code), a link as one word, a code piece over several words with one left and one right edge, capitals in a heading, a long word.
- Keyboard, pointer and screen reader (`tests/update_screens.rs`): links are buttons with their text and address, the mouse, Enter, Space and the default action open them, Tab reaches the link inside the notes after the notes box and scrolls it into view, a click on plain words does nothing, and each line reads as one text.
- Golden pictures: two new scenes in every theme, `panel-notes-rich` (a heading with code, bold, code over two words, two links, a hyphen, a 64-character checksum) and `panel-notes-paragraph` (one long paragraph with marks and text that must not be read as markup); the other scenes with notes, and General's Updates card, were refreshed.
- Word by word beside today's (`native/gallery/web/notes-boxes.mjs` with `SCRIBE_NOTES_BOXES` from `tests/update_pictures.rs`): today's card in headless Chromium and the native card, both in Inter, at 100, 125 and 150 percent, the notes box let out to hold every line.
  For every run: where its text starts and the top of its line; for every line of notes: its box; and the box.
  Headless Chromium draws a 1 px border as 1 CSS px at every scale (WebView2 and the shell draw one device pixel), so the native boxes are measured with 1 logical px borders for this comparison.

| Scene | Runs | 100% | 125% | 150% |
| --- | --- | --- | --- | --- |
| `panel-available` (the Stage 5 notes) | 82 | all within 0.47 device px | 0.59 | 0.70 |
| `panel-notes-rich` | 103 | 72 within 0.78; 31 differ (below) | 72 within 0.98 | 65 within 0.89 |
| `panel-notes-long` | 126 | 70 within 0.50; 56 differ (below) | 70 within 0.63 | 70 within 0.75 |
| `panel-notes-paragraph` | 82 | 72 within 0.45; 10 differ (below) | 72 within 0.57 | 72 within 0.68 |

Measured again for pull request #241, after the review fixes: a long word is listed one character at a time, so `panel-notes-rich` has 103 runs (its 64-character checksum is 64 of them) where it had 40, and `panel-notes-long` is new.
Every line of notes and the box are within 0.5 device px, but for the long words below.
What differs: the runs after a long word on its line (the long-word tail: 5 in the rich scene, and in the long scene "and", the bold name and the words after it, which sit one or two lines lower), the plain checksum's and the bold name's characters (up to 2.1 device px at 100 percent, 3.1 at 150, below), and the paragraph's asterisk line (below).
The code checksum's characters are all within 1 device px.
Pictures at each scale: `docs/native-release-notes/` (the rich notes at 100 and 125 percent, the paragraph at 150).

### Differences left

- **A word wider than a whole line** (the 64-character checksum) wraps across lines as today's does, at the same places, but the words after it start on a new line; today's go on after it on its last line (`overflow-wrap: anywhere`).
  Since the review fixes below the word is drawn one character at a time in its own style, but it is still one item of the line's flow, so the next word still cannot start on its last line.
  It needs an unbroken word of about 45 characters or more at today's width; the notes of every release so far have none.
  Accepted difference (2026-12-08): closing it would mean laying out such a word's characters in the line's own flow, a redesign that is not worth it for notes that never have one.
- **A long word's characters are shaped one by one.** Kerning between them is lost, so in Inter the plain checksum's characters drift up to 2.1 device px from today's along a line (3.1 at 150 percent) and the bold name's up to 1.6 (2.3); the monospace code checksum has no kerning and stays within 1 device px.
  The line breaks inside the word are today's in the pictures; a word so close to a line's width that the drift changes where it breaks has not been seen.
  A long word in a script that joins its letters or reorders them (Arabic, Hebrew, Devanagari and the other Indic scripts) loses that: each character is drawn alone, left to right. Notes in those scripts have no words that long so far.
- **Contextual forms across words.** Inter draws an asterisk between digits wider in a line shaped as a whole ("2 * 3 * 4"); the native flow shapes each word alone, so the words after it on that line sit 1.5 to 2.6 device px to the left.
  Only that line of the paragraph fixture shows it, and only in Inter: Segoe UI, the shell's font on Windows (Regular, Semibold and Bold), has `calt` and `rclt` lookups, but none of them names the asterisk (read from the font files' GSUB tables, the same reading finds the asterisk in Inter's), so on Windows this difference does not occur.
- A space between two words is the line's own (a regular space), also inside bold (today's: a bold space, about 0.1 px wider).
- A code piece broken across two lines keeps its chip's trailing space at the end of the first line (today's drops it).
- A word past 256 characters (`update_view::LONG_CAP`) wraps as one plain text, without its bold or code style, so such a token does not build an element per character.
- A link wider than a whole line stays one line and runs past the line's end (today's button wraps its text); no link in the notes so far is half that long.
- A link's address is its accessible description (today's `title`); no tooltip shows it on hover.

### Review fixes (2026-12-08)

An independent review of pull request #228 found six problems, and a review of the fix found ten more; pull request #241 fixes them all.

- **A link could leave the repository.** Both shells' release page command checked only that an address started with `https://github.com/n8watkins/scribe/`, so `https://github.com/n8watkins/scribe/../../other/repo` passed and the browser opened `github.com/other/repo`.
  The rule is now one function both shells call, `scribe_desktop::open::release_link`: the address is parsed as the browser parses it (the `url` crate, WHATWG), must be https on `github.com` with no user information and no port but https's own, must not hold `%2e`, `%2f`, `%5c` or a backslash, and its resolved path must be under `/n8watkins/scribe/`; the resolved address is what opens.
  The bare repository address is refused, as before.
- **Tab did not reach the links on the full-window screen.** The frame's focus trap sent every Tab to the screen's one stop.
  It now lets the window's own Tab order walk the screen's stops (the notes box while it scrolls, each link, Continue) and sends the walk round at either end through two empty focus guards around the screen; from the trap itself, Tab goes to the first stop and Shift+Tab to the last.
  Each link has its number among the notes' links, so the screen can focus the first or the last one.
  Notes that did not change are handed to the screens as the same Slint model: before, every state change (a download's percent) rebuilt every line, and a focused link lost the focus.
  On Windows Shift+Tab arrives as a Tab with Shift held (winit never sends `Key.Backtab`), so the trap reads both; new notes within a phase (a focused link is gone) give the focus back to the trap.
  `tests/update_trap.rs` walks the screen in the main window over General, with Shift held as Windows sends it, and fails on the old trap, without the model kept, without the Shift reading and without the notes rule.
  The other `Key.Backtab` checks in `native/ui` (the dialogs' traps, the combine preview) already cover Shift: the dialogs toggle between two buttons or keep one, so the direction does not matter, and History reads `event.modifiers.shift`.
- **A code or bold piece longer than a line lost its style.** The long word is now laid out one character (grapheme) at a time, each drawn as a run of its own style, so a `code` checksum keeps its chip (one left edge, one right edge) and a long bold name its weight.
  The characters are measured at 64 times their size, so the per-character rounding adds up to under a pixel a line and the plain checksum breaks where it broke before.
  Each character draws its slice of the chip with its left edge rounded down and its right edge up to a whole device pixel, so the slices meet and the chip's top and bottom borders show no gap at 100, 125 and 150 percent (looked at zoomed in the pictures at each scale).
  The space after the word hangs at the end of its line, so its last character is never wrapped alone by it.
  Only a word of at least 20 characters (`LONG_FROM`; a shorter one always fits the narrowest notes) and at most 256 (`LONG_CAP`) gets its characters; a word past the cap wraps as one plain text, so a 2,000-character token builds a few elements, not thousands (`tests/update_screens.rs`).
  New scene `panel-notes-long` (a backticked 64-character checksum and a long bold name), in every theme.
- **A no-break space was a break.** See "How it is built" above.
- **A fixture link the real engine refused** (`https://github.com/n8watkins/scribe`) is now a page the rule accepts, and a unit test runs every fixture link through the real rule.
- **The notes-boxes writer asserted nothing in CI.** `the_notes_boxes_are_written_for_the_web_comparison` is `#[ignore]` with its reason; run it with `SCRIBE_NOTES_BOXES=<folder> cargo test --test update_pictures -- --ignored the_notes_boxes`.
- New unit tests: a link in a heading, empty and marks-only lines (`** **`, `****`, `` ` ` ``), `words` with non-ASCII text (accents, a word that grows in capitals, emoji, combining marks, CJK).

### Not checked

- Windows: the notes in Segoe UI and Consolas were not measured beside today's in WebView2. The two new scenes were looked at in Segoe UI and Consolas in real windows on the runner (`scribe-update-proof`, artifact `native-proofs-update-windows`, Midnight and Daylight): bold, the code chips (one chip over "Check now"), the underlined links and the paragraph draw as in Inter, and the long-word tail shows as described above. Beside today's on Linux (`update-compare.mjs`, Inter) the paragraph has the same lines as today's, and the rich scene has one line more (the long-word tail), which fills the 180 px box so it scrolls where today's does not. Nothing was run on the owner's PC (a proof there takes focus).
- The review fixes: the long `code` and bold words and the trap's walk were not looked at on Windows (Segoe UI, Consolas, real keys); the table above was measured again in Inter on Linux.
- Real keys in a real window (the headless test presses them through Slint's testing backend), Narrator by ear, and a link's description through UI Automation: no Windows job reads a note link through UI Automation (the frame proof's trees list the window's buttons, not the notes'), and Stage 5 found a button's description empty there, so the link's address may not reach a screen reader as its description.
- The Tauri change (`display: inline`) in the About page's release history: the same `.release-notes` rule applies there; it was checked in the Updates card only.

## Stage 6 results

Pull request #281.
Every Stage 6 item a runner can check is a check in "Native proofs (Windows)", and every item only a person can check is in the owner's checklist below.
The pages are one table at the top of `native/scripts/stage6.ps1` (`$STAGE6_PAGES`): all 15 sidebar pages (Developer's entry shows with developer settings on); GitHub backup (#260) is checked connected, as its own proof opens it, with its 6 stops.
`K every-page-listed` fails as soon as a page with a control to focus has no line, so a new page cannot go unchecked.

### What runs on the runner

- "Native proofs, Stage 6 keyboard, screen reader and High Contrast (Windows)" runs `native/scripts/stage6.ps1` on the release exe with `--frame-proof` (each page on its fixture engine) and uploads `native-proofs-stage6`.
  It runs for every page on a pull request that changes shared native code and in the nightly run, and on a pull request that changes only pages for those pages alone (`-Pages`, the names of `.github/scripts/native-ci.mjs`'s `pages`), so a page change is checked by Stage 6 too, not only by its own proof.
  Since 2026-12-22 the High Contrast round runs on one page (History, which has the most kinds of controls) on pull requests, and on every page in the nightly run; the report names each page left to that run.
- "Native proofs, end to end (Windows)" runs the Windows end-to-end test, `app/e2e/windows/run.py`, against the dictation job's exe (built with the test audio input) in a data folder of its own (`--native-data-dir`), and uploads `native-proofs-e2e`.
  It runs on a pull request that changes shared native code, `crates/`, the runner or its fixtures, and in the nightly run.

| Stage 6 item | Check | What it reads |
| --- | --- | --- |
| Every page reached by keyboard and by mouse | `K reach-<page>`, `K mouse-<page>` | the page's name after Ctrl+K, Escape, Tab to its sidebar entry and Enter; after a click on the entry |
| A sane Tab order, every control reached, in view, no keyboard trap | `K tab-<page>` | Tab one key at a time round the whole window back to the stop it started on: every stop named and a control a person can operate, every page stop inside the window when it has the focus, every enabled control a person can operate among the stops (one stop for a radio group or a page's tab list, which arrows move inside; a list's rows act through their buttons; a date field opens its calendar with Space or F4), exactly the page's number of stops, and no stop met twice before the start comes back |
| Shift+Tab walks back the same way | `K back-<page>` | the Shift+Tab round, stop by stop (UI Automation's runtime ids), equal to the Tab round reversed |
| The focus can be seen | `K ring-<page>` | a picture of each page stop (and the 4 px around it, 12 px around a field) with the focus and after the focus left: at least 40 pixels change by more than 16 in a channel (a caret alone is about 19); a stop that moved as the focus left (the page scrolled) is counted apart |
| Escape closes a dialog and the focus goes back to the control that opened it | `K dialog-<page>` (History's Clear all, Your data's All history, Words' Format), `K dialog-<page>-mouse` | the dialog's focused control after Enter, then after Escape the dialog gone and the focus on the opener; then the same dialog opened by a click and closed by a click on its scrim: the focus back on the opener with no ring (pictures of the opener: its ring after the keyboard close differs from it unfocused by 40 pixels or more, after the click close by fewer) |
| Every control has a name and a role | `S names-<page>` | every element in the page's control view; the tree is written as `tree-<page>.txt` |
| Headings | `S headings` | heading levels through UI Automation's COM client, on every page; there is no positive control (no element can have a heading role in Slint 1.19), so a broken reader would look the same as the known fault |
| Live regions | `S names-<page>` (the list), `S announce` | each element's live setting through the COM client; Home's error line heard as a LiveRegionChanged event, as Narrator hears it, and nothing of it before |
| High Contrast Black | `H mouse-`, `reach-`, `tab-`, `ring-`, `drawn-`, `dialog-<page>-hc` | the same rounds with High Contrast Black on, and the window drawn |
| Keys after a page that leaves Slint's focus at none (pull request #236) | `K lost-keys` | #236's sequence: keyboard Enter into Models & language, then Slint's focus put at none on purpose (the `focus-none` proof request, read back as `focus: none` from `focus-report`), clicks into GitHub backup and About, twelve Tabs, Enter into About again, the focus at none again and one more Tab; each click and Enter judged by the page it opened, each Tab by the focus moving (only Tab keys are counted as lost or resent) |
| Every page with controls is checked | `K every-page-listed` | the sidebar's entries with developer settings on: each is a page the script knows, each page of `$STAGE6_PAGES` has one, and each page not on the list, opened by a click, has nothing to focus (a placeholder); a page that landed without its line fails |
| The pill over a full-screen app | the end-to-end "Over a full-screen game" scenarios | the pill's window styles (never activated, click-through over the game), the layered pill still drawn with see-through corners, the game keeping the foreground and getting the click's and the drag's press and release, the pill getting neither and staying put, the dictation recording until the hotkey, nothing of Scribe's becoming foreground, active or keyboard focus at any moment; the drag runs straight after the click; then, over a normal window, the pill drawn whole again with its click and drag, and "A game brought to the front while the pill shows" for the decision at a foreground change, both ways |
| End to end | the end-to-end scenarios | as for the Tauri app; each scenario a native run leaves out is listed as SKIP with its own reason (`NATIVE_SKIPS` in `run.py`), and the gaps that leaves are under "Not checked" |

Every check must run: a check over the time limit or stopped is "not run", and the script fails on any.

Every Tab and Shift+Tab of a round, and every Tab of the lost-keys check, is sent once and judged by its effect; other keys (Enter, Escape, Ctrl+K) are judged by what they should do (a page opened, a dialog closed), not counted.
A counted key that moved nothing is counted as lost, with what Windows said at that moment (the foreground, the thread's active and focus windows, capture, menu loop, modifiers, and whether a low-level keyboard hook saw the key enter the system's input stream), sent once more and counted as resent.
The counts are in each check's evidence and in `report.json` (`keys`), and any lost key fails its check.

A check that fails on a fault another lane owns is listed in `$STAGE6_KNOWN` (and a scenario in `run.py`'s `NATIVE_KNOWN`, with the words its failure must contain and the words it must not, so a worse shape of the fault fails) with the fault: it is reported as "known" rather than failed only while it fails that way, and it fails once it passes, so the list stays true.
`NATIVE_KNOWN` is empty since the pill's click and drag over a full-screen game were fixed ("Found").
A unit test (`.github/scripts/native-ci.test.mjs`) checks that every name in `NATIVE_SKIPS` and `NATIVE_KNOWN` is a scenario of the runner, and that the runner's copies of the default hotkeys (`SHIPPED_HOTKEYS`, `DEV_HOTKEYS`) are still scribe-core's; a change to the runner or its fixtures runs every proof a pull request can have.
The default hotkey scenarios run on the native shell: the runner writes the shipped or this build's defaults into its settings and starts it again (`set_bindings`), and fails on any "Hotkey registration failed" line; only the live rebind needs the hotkey commands.

### The owner's checklist

Only a person can do these.
Do them on the native build from the newest nightly run of main ("Native proofs (Windows)", the `native-release` artifact, `scribe-native.exe`), never on a test build or on a pull request's artifact, which is not optimized as a release is.
Before starting, quit the installed Scribe (its tray icon, Quit): the test copy's hotkeys would answer the installed Scribe's keys.
Start the test copy in PowerShell with a folder of its own, using the installed Scribe's speech models where they are (read only, nothing is copied):

```powershell
$env:SCRIBE_MODEL_DIR = "$env:APPDATA\com.natkins.scribe\models"
.\scribe-native.exe --data-dir C:\ScribeNativeTest --hotkeys
```

Afterwards quit the test copy from its tray icon and start the installed Scribe again; the folder `C:\ScribeNativeTest` can be deleted.
Each step takes a few minutes and says what passes; a step that does not pass is a fail, and a note of what happened is enough.

1. **Narrator, a short route.**
   Turn Narrator on (Ctrl + Windows key + Enter) and click the Scribe window.
   Tab to the History entry and press Enter, then Tab through History; then the same for Words and General.
   Pass: every control is read with a name and its kind (button, switch, edit, check box); nothing is read as "unlabeled", "button" alone or "group" alone, and the control being read has a ring around it.
   History's check boxes have a faint ring, and History's search, Words' Custom words and Filler words have none, as in today's app (a question at the end).
   On History, Tab to Clear all, press Enter, then Escape.
   Pass: the dialog is read as it opens, and after Escape Narrator reads Clear all again.
   Turn Narrator off (Ctrl + Windows key + Enter).
2. **Narrator and memory.**
   Open Task Manager, Details, and find `scribe-native.exe` (the "Memory (active private working set)" column).
   With Narrator on, note the figure with Home open, then click every page in the sidebar from top to bottom and back to Home, three times over (a few minutes), noting the figure back on Home after each round; turn Narrator off.
   Pass: the second and third rounds each add under 2 MB to the round before (a UI Automation client such as Narrator made the window keep memory in the runner's round trips; this is that check with a real screen reader).
3. **Memory without Narrator.**
   Quit the test copy from its tray icon and start it again with `--minimized` added (the window never opens), and read the figure after 30 seconds; open the window on Home and read it; close the window with its X and read it 30 seconds later.
   Pass: under 12 MB, under 25 MB and under 20 MB.
   The runner's figures with the speech engine and the tray (Stage 2, "Memory") are 8.6 to 8.7 MB started that way and 10.2 MB idle after three dictations; it has no figure for the open window with the engine, so the two last limits are the fixture runs' (8.5 MB on Home, 5.2 to 9 MB closed, on the segment heap and the classic heap) plus the 6.4 MB the engine and tray add when started that way, with room left.
4. **The default hotkeys.**
   Open General, turn on developer settings, open Developer and press Load production defaults; open Notepad.
   Pass: holding Ctrl + Windows key records while held and pastes on release; a tap of the toggle key (~) starts and a second tap stops, and no ` character is typed into Notepad, only the words; holding ~ and tapping Q records a note, and afterwards Q types q in Notepad as usual.
5. **A full-screen game** (or a video in full screen, F11 in a browser), with those hotkeys still loaded and the Scribe window open behind it.
   Tap ~, say a sentence, tap ~ again; then the same with Ctrl + Windows key held.
   Pass: the pill shows over the game, the game stays full screen and in front, the game does not react to ~, and the Scribe window does not come forward.
   Then tap ~, click the pill while it records, try to drag it a little way, and tap ~ again.
   Pass: the click and the drag go to the game, as in today's app (the pill lets the mouse through while a full-screen app is in front), the pill stays where it is and keeps recording, the game stays full screen and in front, and the second ~ stops the dictation (the runner checks this on a stand-in game, not on a real one on a real graphics card).
   Afterwards set the hotkeys back on the Hotkeys page (Reset to defaults).
6. **A real dictation** with your microphone into Notepad, three times.
   Pass: the pill appears without taking the focus from Notepad, looks like today's over your wallpaper, and the words land in Notepad.
7. **The microphone unplugged and back** (a USB or Bluetooth microphone): unplug it, dictate once, plug it back, dictate again.
   Pass: the first says the microphone is missing (no crash, no stuck pill); the second works without restarting Scribe.
8. **Sleep, then a locked screen**: with the window open, put the PC to sleep, wake it and dictate; then lock it (Windows key + L), unlock and dictate.
   Pass: the window is drawn right, the hotkeys still answer and both dictations work.
9. **Display scale**: Settings, Display, Scale, from 100% to 125% with the window open, then back; with two monitors at different scales, also drag the window from one to the other.
   Pass: the window redraws sharp at once and the text stays the same size to the eye.
10. **The tray icon** in the taskbar: hover, right-click, Open Scribe.
    Pass: hover shows "Scribe Dev" and the speech model; the menu has eight items; Open Scribe opens the window.
11. **Switching engines** on Models and language: choose a Parakeet model, then a Whisper one again, and dictate after each.
    Pass: each dictation uses the engine just chosen (Home says which) and transcribes.

When all are done, say "desktop ok", with anything that looked or sounded wrong.
Two questions to answer with it: History's check boxes have a faint ring and five text fields have none, as in today's app (step 1): is that good enough?
And the window keeps Scribe's own colors in High Contrast (the runner checks it draws and shows the focus there): should it follow High Contrast's colors instead?
Headings are not a step: the native window has none (Slint 1.19 has no heading role), which the runner reports as a known fault.

### Found

Run 48429165818 (the branch, the shell's exe from main 6a80109 with this branch's scripts), artifacts `native-proofs-stage6` and `native-proofs-e2e`:

- **A click on the pill over a full-screen app takes the foreground.**
  The native pill has `WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE` and is drawn over the stand-in game; a click on it stops the dictation and the game gets no click, but 16 ms after the click the pill is the foreground window, Scribe's active window and the keyboard focus ("Over a full-screen game: a click on the pill goes to the game", its focus timeline).
  Over a real full-screen game that can drop the game out of full screen.
  The drag scenario after it first stopped at its precondition (the click had left the pill as Scribe's active window), so the native drag never ran.
  **Fixed by the pill lane (branch `fix/native-pill-click`).**
  The cause: `WS_EX_NOACTIVATE` only keeps a clicked window from becoming the foreground window.
  Windows still asks the window `WM_MOUSEACTIVATE` on each press, winit does not answer it, and `DefWindowProc` says `MA_ACTIVATE`, so the pill was made its thread's active window and keyboard focus, with a foreground event, on every click and at the start of every drag.
  `GetForegroundWindow` never named the pill (the 2 ms sampling saw no change and the stand-in game was not deactivated), which is likely why Stage 2's check, which reads only the foreground window, passed.
  The pill's window procedure (`pill_proc` in `native/src/win.rs`, the subclass that already kept its style) now answers `WM_MOUSEACTIVATE` with `MA_NOACTIVATE`, and `WM_POINTERACTIVATE` with `PA_NOACTIVATE` for a pen or a touch: no activation at all, and the press still reaches the pill, so the click stops the dictation and the drag moves it (pull request #282's drag and saved place unchanged).
  Both scenarios are off `NATIVE_KNOWN` and pass on the native exe, and the drag now runs straight after the click, so its precondition also proves the click left no activation behind.
  **Not enough over a real game, and replaced by today's answer.**
  On the build of main 4bc44af the owner clicked the pill over League of Legends and the game still minimized; the trial's log shows the paste skipped with `FocusChanged`, so the foreground did move, which the stand-in game (which only reacts to a lost activation) does not show.
  The native pill now does what today's pill does (`app/src-tauri/src/pill_window.rs`): while a full-screen app is in front it is click-through (`WS_EX_TRANSPARENT | WS_EX_LAYERED`), so a click or a drag lands in the game and the hotkey stops the dictation; over a normal window it takes clicks and drags, still with `MA_NOACTIVATE`.
  The same full-screen test (`SHQueryUserNotificationState` says a Direct3D app is in exclusive full screen, or the window in front has no title bar and covers its monitor), decided at each show and each foreground change while the pill is shown (`native/src/win.rs`, `show_pill`); the style guard in `pill_proc` keeps the bits.
  A window made layered or not again loses what was drawn and the software renderer draws only what changed, so each change of mode also has the whole pill drawn again (`restyled` in `native/src/pill_window.rs`).
  The "Over a full-screen game" scenarios now check that on the native exe as on today's: the game gets the press and the release, the pill gets neither and stays put, the dictation keeps recording until the hotkey, nothing of Scribe's becomes foreground, active or focused, and the layered pill is still drawn with its corners showing the game.
- **Escape gives the focus to the window, not to the control that opened the dialog**, on History (Clear all), Your data (All history) and Words (Format), with and without High Contrast: after Escape the focus is on Window 'Scribe Dev'.
  The frame calls `keys.focus()` as a dialog closes (`native/ui/frame/frame.slint`), and Words' Format is the page's own `InfoDialog`, which does the same.
  Today's window does the same: its `ConfirmDialog` and `InfoDialog` (`app/src/components/modal.tsx`) focus their own button as they open and simply unmount as they close, so the focus falls to the page's body; it is a gap of both windows, not a regression.
  **Fixed in the kit, for every page, by pull request #286** (split out of this one; it merges first).
  Every `Pressable` tells a new global, `FocusReturn` (`native/ui/kit/buttons.slint`), when it gains and loses the focus; each dialog and overlay keeps the control that had it as it opens, and gives it back as it closes, with the ring only if that control's last press was a key's or a screen reader's.
  Its own description and headless tests are in #286.
  Here, the three dialog checks are off `$STAGE6_KNOWN`, and each dialog is also opened by a click and closed by a click on its scrim (`K dialog-<page>-mouse`): the focus comes back with no ring.
  The ring follows how the dialog closed (#286's review): Escape after a click open gives the ring, as Chromium's `:focus-visible` does.
- **No headings.** None of the 11 pages has a heading through UI Automation, where today's window has the page's title at level 1 and each card's title at level 2.
  Slint 1.19's `AccessibleRole` has no heading, so it waits on Slint; listed in `$STAGE6_KNOWN`.
- **Dictation's "After dictation" choice had no name**: its tab list (the kit's `Segmented`) was read as a nameless tab.
  Fixed here: the page now gives it its `label` (one line in `dictation_page.slint`).
- **The switches and Appearance's cards say they cannot take the keyboard focus**, though Tab reaches every one of them: every kit switch (a 38 x 20 Button, on General, Dictation, Your data, Words and Microphone) and every Appearance theme and size card report `IsKeyboardFocusable` false in UI Automation, because the kit's `Toggle` and the cards forward their focus to an inner element.
  A screen reader that lists focusable controls may leave them out; the kit lane owns it (`native/ui/kit/choices.slint`).

Run 48434059877 (with every Tab round running): 1174 keys sent, 0 lost, 0 resent; every page's Tab round comes back to its start with no trap, every stop named and a control, and in view; every page's Shift+Tab round is its Tab round reversed, stop by stop; the counts of stops are now exact in `$STAGE6_PAGES`.
What it found, and what this branch changed after it:

- **Three text fields show no focus at all, as in today's window**: History's search, and Words' Custom words and Filler words (and, once Local AI joined, its two text areas: five in all).
  The pictures (`ring-History-1.png`, `ring-Words-1.png` and `-2.png` in run 48440298357's artifact: with the focus, after it left, and the difference) show the box's border the same in both, and only the caret: 17 and 19 pixels change.
  Today's `App.css` gives them none either: `textarea` and `.search-field input` have `outline: none`, the focus rule names only `input` and `select`, and `.search-field input` sets `border: 0; box-shadow: none`; the kit's `Editor` and unboxed `SearchField` copy that on purpose (`native/ui/kit/fields.slint`).
  So the kit is not weaker than today's, and every other field (the kit's `TextField`, Words' boxed search, the date fields) draws its accent border and ring.
  It is a gap of both windows (WCAG 2.4.7, focus visible) for the owner to decide: these three are listed by name in `$STAGE6_NO_RING` and judged apart, so a missing focus anywhere else still fails, and a ring that appears on one of them fails until it is taken off the list.
- **History's row check boxes draw a faint focus**: today's ring, the accent at 12 to 14 percent (`--scribe-accent-ring`), which changes a channel by about 20 to 25 over the dark themes; the first run's measure (a change of more than 40) did not see it.
  The measure now counts a pixel when a channel changes by more than 16, needs 40 such pixels (a caret alone is about 19; the smallest ring, a check box's, is about 130), and looks 12 px around a field, whose ring is around its box, outside its text's padding.
  As faint as today's, not a regression; whether it is enough to see is a question at the end of the owner's checklist.
- Controls Tab passes by: disabled buttons (Words' Add, Transcribe, Play test, Load production defaults, Keep the current size, Combine (0)) were counted as missed; they are no longer counted.
  Dictation's Copy only and Save only and History's Notes are reached with the arrows from their tab list's one stop, a list's rows act through their buttons, and History's Show calendar opens with Space or F4 in its date field: these are listed in each Tab check's evidence as "not stops by design".
- Words: one element went away on each of three reads of the page's tree (the page's assertive live region is empty, and its polite one is the "56 / 450" count); it is now reported in the names check's evidence and not judged.
- Home's error line is announced: its LiveRegionChanged event is heard, assertive, as it appears, and nothing before it.
- The lost keys of pull request #236 did not come back: Enter into Models and language, clicks into Local AI and GitHub backup, then 12 Tabs and a Tab after Enter into GitHub backup: 13 keys sent, 0 lost, 0 resent.
- End to end on the native exe: 30 scenarios passed, 15 skipped with a reason each (see "Not checked" for what that leaves out), and the two pill scenarios above failed.
  The DPI scenario read the Tauri single-copy plugin's window; on the native shell it now reads every top-level window of the process.

Run 48445434937 (this branch with main at c30b8f0): the Stage 6 job passes, 130 checks, 123 passed, 0 failed, 7 known (the three dialogs with and without High Contrast, and headings); 1174 keys sent, 0 lost, 0 resent.
The end-to-end job passes: 31 scenarios passed, the two pill scenarios known, 15 skipped with why.
That run's log printed 7 lines starting "FAIL" although it passed: each known fault was first written as a failure and only then relabeled known.
`S6-Check` now writes a known fault as "KNOWN" from the start (and a listed check that passes as "FAIL", with "take it off"), so a passing run prints no FAIL line.
After it the dialog fix took three of the known faults off, and Local AI (#258, on main at 89ebd08) joined `$STAGE6_PAGES` with the 8 stops of its own proof's Tab order.

Run 48456790677 (main at 89ebd08, the dialog fix, Local AI): 141 checks, 138 passed, 2 failed, 1 known (headings); 1258 keys sent, 0 lost, 0 resent.
Every dialog check passes on the runner, with and without High Contrast: Escape gives the focus back to History's Clear all, Your data's All history and Words' Format.
Local AI has exactly its 8 stops, all named and in view, and its Shift+Tab round is its Tab round reversed.
The two failures were Local AI's Notes analysis prompt and Transform instruction showing no focus (19 pixels each, the caret alone): both are `textarea`s in today's window too (`BlurSavedTextArea`, `.transform-instruction`), which no focus rule names, so they join the three fields in `$STAGE6_NO_RING`.
The same run's frame proof failed: a click on the title bar's Minimize no longer minimized the window (7 of 7 clicks; main's run 48458482418 passes it).
The first `FocusReturn` timed the opener with `animation-tick()`, and reading it marks an animation running (`i-slint-core` 1.19.1, `animations.rs`); with one running, the winit loop reads the window's real state back over the `minimized` the button had just set (`is_minimized_on_screen`, `event_loop.rs`), so it was undone.
#286's `FocusReturn` uses neither a clock nor a timer.

Run 48462505589 (5c7927c): every job passed; Stage 6 141 checks, 140 passed, 1 known (headings); 1258 keys sent, 0 lost, 0 resent; end to end 31 passed, 2 known, 15 skipped.
A review after it found what this branch then changed:

- A dialog opened by a click gave the focus back with the ring, and a screen reader's action recorded no opener: fixed in #286, where the ring now follows how the dialog closed; the click case is a check here.
- The native end-to-end run left out 10 scenarios without a line (the default hotkey group returned when its connection was skipped): each now appears, Open Dashboard runs on the native window (it is destroyed on close, so the hotkey builds it again), and the other nine are SKIP with their own reasons.
- `keep_loaded_off` and the window-open-behind-a-game scenario now run on native (their skip reasons were wrong); the other skips name their real reason, and those that leave a gap are under "Not checked".
- A known end-to-end fault now counts only when the scenario fails with that fault's words.
- The lost-keys check needed three placeholder pages and would have gone "not run" once a page landed; it now uses #236's three entries whatever they hold, and any check that does not run fails the script.
- A change to the end-to-end runner or its fixtures now runs every native check (`.github/scripts/native-ci.mjs`).
- Models and language (#259, main at 08cf59a) joined `$STAGE6_PAGES` on its own proof's scene, with the 12 stops of that proof's Tab walk.

A second review (at 75a5f1d) found what this branch then changed:

- About (#236, on main at b2a4c4a) joined `$STAGE6_PAGES` on App details with 4 stops (the tab list, Open General, Copy diagnostics, Made with Slint), and `K every-page-listed` fails on a page with controls that is not on the list, where before it was logged as a placeholder.
- With no placeholder left on the route, the lost-keys check passed by construction; it now puts Slint's focus at none on purpose (the `focus-none` proof request) and reads it back, so #236's trigger is reproduced and stated, and each click and Enter is a fact of its own.
- The default hotkey scenarios were SKIP with a false reason (the native shell takes its hotkeys from the settings at startup, as the runner's own setup does); they now run on the native shell through the settings and a restart.
- The log file scenario runs on native (the same logger and format, the native startup line); the other skips say what each would really need.
- Stage 6 ran only on shared changes; it now runs on page pull requests for those pages (`-Pages`).
- The pill's known faults must name 'Scribe Pill' and refuse "deactivated", "minimized" and 'Scribe Dev'.
- GitHub backup (#260, on main at b0b265b) joined `$STAGE6_PAGES`, connected, with the 6 stops of its own proof's Tab order; no sidebar page is a placeholder any more, and the lost-keys clicks into GitHub backup now open a real page.
- About's first Stage 6 run found a nameless image: the Slint badge inside the "Made with Slint" button was its own element in the tree; it now has no role of its own (`about.slint`), and the button keeps the name.
- The owner's checklist is cut to what only a person can check, with memory limits from the figures with the engine and tray and a memory step with Narrator on.

### Not checked

- Narrator by ear, memory with a screen reader attached, a real full-screen game, memory on the owner's PC, two monitors with different scales, the tray on his taskbar and a real microphone: the checklist above.
- GitHub backup is checked connected only: its sign-in, not-connected and failed states were not walked by Tab (its own proof walks them).
- About is checked on App details only (its first tab); Release notes, What Scribe does and Setup were not walked by Tab.
- Each page on its fixture's first scene only: other states (an error showing, a download running, an empty history) were not walked by Tab.
- The light theme (Daylight) and the update screens: the rounds ran on the default theme, and in High Contrast.
- Every dialog: the three with a button on a page's first scene (History's Clear all, Your data's All history, Words' Format); not dialogs that open from other states (a row's delete, a failed save).
- Native coverage gaps of the end-to-end run, each a SKIP with its reason in `run.py`:
  - **Rebinding while watched:** a live rebind of the toggle key while its watcher runs needs the Hotkeys page (`native/scripts/hotkeys.ps1` rebinds there, without the watcher check); through the settings a rebind needs a restart.
  - **Taken keys:** rebinding to a key another app already holds is not pressed by any native proof.
  - **Parakeet:** dictation through Parakeet is not run, because the native jobs build no Parakeet sidecar and fetch no model; the owner's checklist switches engines (step 11).
  - **Windows notifications:** Windows accepting the native shell's notifications is checked from its log (a paste that did not happen, a failed copy, a failed Transform); their sending as the installed app is not.
  - **Open logs folder:** the button on Your data is not pressed on a runner (the runner presses keys and reads windows, but drives no UI Automation to reach a button).
  - **Sign-in entry and updates:** moving the sign-in entry the Tauri autostart plugin wrote, and an update waiting for a dictation, are the installed copy's and the `--updates` build's; the native job has no signed native test update.
- Follow-ups the review listed, not done here:
  - **Ring measure:** it does not mask the next stop's box (a stop whose neighbor redraws can look focused) and does not cap the share of stops left unjudged because they moved.
  - **Live regions:** they are listed for every page, but only Home's is heard as an event.
  - **List focus:** a recycled list row could carry the focus to another row; not checked.
