# Building the Slint app (Phase 3)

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

The inventory has 57 rows: 49 not started, 5 with a trial behind them (`spikes/slint-trial`, fixture data and no engine), and 3 not needed on Windows.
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

### Stage 3: the main window frame

- Custom title bar, sidebar (4 groups and 14 pages, plus Developer), settings search, close to tray, saved window size, pop-up dialogs, and destroying the window on close so its memory returns.
- It starts after 1b and Stage 2.
- The owner sees side-by-side pictures of the empty frame in each theme, and the window-open memory figure.

### Stage 4: the 14 pages

One lane per page.
History goes first as the pathfinder (list, search, date filter, editor and clip playback), because it is the page the trial failed on.
Then three batches, which can run side by side once History has settled the kit:

- **Batch A, forms (6):** General, Your data, Microphone, Dictation, Appearance, About.
- **Batch B, text-heavy (2):** Home, Words.
- **Batch C, engine flows (6):** Models and language, Hotkeys, Transcribe a file, Local AI, GitHub backup, Developer.

By source size the largest pages are Models, History and GitHub backup.
The owner sees one hosted side-by-side page per batch, and approves it before the next batch merges.

### Stage 5: update screens

One lane, beside Stage 4.
The About panel, the update overlay and the "What's new" banner, as screens only, since the engine already publishes the update state (#195).

### Stage 6: keyboard, screen reader and end to end

Three lanes, then the owner's desktop check.

- A keyboard and screen-reader test over every page, and High Contrast.
- The Windows end-to-end job run against the native exe.
- A list of every error message the web view writes itself.

The owner does one hands-on checklist, modeled on N8 Tray's `NATIVE-SWITCH.md` ("Owner step 1"), and then says "desktop ok".
That ends Phase 3.

## The gates for Phase 4 and Phase 5

**Phase 4, the switch, starts when both are true:**

- Track R's gate: the native updater (not the fallback) has installed at least two consecutive stable releases on the owner's PC, which the log shows, and one beta version installed over his real copy (`docs/NATIVE-PHASE2.md`, "Which releases carry what"); the owner's decision of 2026-12-07 replaced "one Scribe Dev update" with it.
  The owner says "gate ok".
- Stage 6 is finished and the owner has said "desktop ok".

Phase 4 then carries these jobs:

- the installer, which must empty the `bin` folder (`spikes/bundle-bridge/RESULTS.md`);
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
   Contained by proof 1c and Stage 6.
3. **Text does not match exactly.**
   Slint draws glyphs itself, and 1 to 2 percent of pixels differ.
   Contained by the Stage 1 kit page.
4. **Text entry.**
   The editor check was inconclusive, and Asian input methods are untested.
   Contained by proof 1c.
5. **Checks nobody has done by hand.**
   Tray clicks, Narrator, mixed-scale monitors and toasts.
   Contained by the Stage 6 and Phase 4 checklists.
6. **Windows-only code cannot be compiled under WSL.**
   The native Windows job becomes a required check.
7. **A check that fails only on main goes unseen.**
   The candidate build refuses a commit whose bridge job is not green, and a scheduled run opens an issue on failure.
8. **Focus stealing.**
   Slint re-activates any window it shows, so the pill must be shown through Windows calls only (`spikes/slint-trial/RESULTS.md`, surprise 1; N8 Tray D39).
9. **Two interfaces drift apart.**
   See the upkeep rule below.

## The upkeep rule

From the day the Slint shell exists, a user-facing change goes into both interfaces, or is recorded as a gap in `docs/PARITY.md`, in the same pull request.
Editing the row (or adding one) is how a gap is recorded.
Until then, a change keeps Windows, macOS and Linux behaving alike or records the difference there.

What keeping two interfaces costs afterwards:

- CI gains one required Windows job (native build, golden pictures, keyboard test) and a permanent bridge job; the frontend and Tauri jobs stay.
- Releases have one version line and two build paths, with a per-version go variable for stable.
- `native-kit` needs a tag bump for each updater fix.

## What is not known

- True idle memory with the engine in the process.
  Stage 2's measurement settles it.
- Whether Scribe Dev 0.16.4-75 includes the native updater (#195).
  The build's commit settles it.
- How many of the 84 commands the native shell needs.
- Font weights 650 to 800, which the web view uses and Slint may not match.
- The owner's earlier plan page was not readable when this plan was drafted, so any Phase 3 wording there is unchecked against this file.
