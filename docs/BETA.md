# Stable and beta versions

Scribe has two update channels.

- **Stable** is what everyone gets: the releases on the GitHub releases page, cut with `npm run release` and published by the Release workflow.
- **Beta** is for people who want the next version early.
  A beta version is a release candidate of the next stable release, such as `0.18.0-rc.1`.
  It is the real Scribe (the same app, settings, data and folder), so it installs over the copy you already have, and the final release installs over it.

A copy is on the stable channel unless its user turns on **Get beta versions** (General, Updates).
That switch is off for every new and existing copy.

## For a user

- **Turning it on.**
  The next update check (at launch, every six hours, when the window comes to the front, or "Check for updates") reads the beta feed as well as the stable one and offers whichever version is newer.
  With "Install updates automatically" on, a beta installs at the next launch like any update.
- **While it is on.**
  Each new beta replaces the last, and the final release replaces the last beta: `0.18.0` is newer than every `0.18.0-rc.N`.
  A stable release that is newer than the newest beta (a patch, say) is offered too.
- **Turning it off.**
  Scribe goes back to reading the stable feed alone.
  It keeps the version it runs (it never installs an older one) and updates at the next stable release that is newer: a copy on `0.18.0-rc.2` stays there until `0.18.0` is out.
  One exception, on purpose: while the copy still runs a beta, safe mode (after two starts in a row that failed) reads the beta feed too, switch off or not, so a beta that cannot start can still be repaired by the next beta (see "What repairs a broken beta").
- **Where it is offered.**
  Only on Windows, in a copy installed with the setup (`Scribe_<version>_x64-setup.exe`).
  The beta release carries only that setup: an MSI copy would get a second copy from it, and macOS and Linux do not install their own updates.
  Those copies do not show the switch, and their checks never read the beta feed.

### The native beta

The beta of `0.22.0` is a new app: Scribe rebuilt to run natively on Windows, without a web view (`docs/NATIVE-PHASE4.md`).
It installs over the Scribe you have, uses the same data folder, and keeps the shortcuts, the sign-in entry and the updates.

- **What may differ.**
  Every page, the floating pill and the tray menu are drawn anew, so small things can look or respond a little differently (`docs/PARITY.md` lists the known ones).
  "Sync to GitHub" on the History page's Notes tab is not there yet; the GitHub backup page still backs notes up.
  It has no backup updater: when a download fails, Scribe tries again at a later start.
- **Reporting a problem.**
  On the About page click **Copy diagnostics** and paste it into [a new issue](https://github.com/n8watkins/scribe/issues/new), with what you did and what happened.
  Issues are public, so read it through first.
- **Not wanting it.**
  Follow "Going back to the release" below; installing the older version alone does not work.

### Going back to the release

These steps put [Scribe `0.21.2`](https://github.com/n8watkins/scribe/releases/tag/v0.21.2), the last release of the app before the native one, in place of a native Scribe.
The order matters: a release that still has "Get beta versions" on finds the beta at its next start and installs it again.

1. Download `Scribe_0.21.2_x64-setup.exe` from the [0.21.2 release](https://github.com/n8watkins/scribe/releases/tag/v0.21.2).
2. In Scribe, open General and find Updates.
   Turn off **Get beta versions**, then turn off **Install updates automatically**.
3. Quit Scribe from its tray icon.
4. In Windows, open Settings, Apps, Installed apps, find Scribe and choose Uninstall.
   Leave **Delete the application data** unticked: ticking it removes your settings, history, recordings and models for good.
5. Run the setup you downloaded, and start Scribe.
6. Check the version on the About page, then turn **Install updates automatically** on again.
   Leave **Get beta versions** off until you want betas again.
   If the [latest release](https://github.com/n8watkins/scribe/releases/latest) is `0.22.0` or newer, leave **Install updates automatically** off too: that release is the native app, and it would install itself again.

The uninstall is needed because an older setup does not replace a newer version by itself.

**If the beta does not open**, you cannot reach the switches in it.
Try to start it three times first: after two failed starts in a row, the next one looks for a repaired version before Scribe opens, and installs it if there is one.
If that does not help:

1. Download the release's setup (step 1 above).
2. Disconnect the PC from the network.
3. Uninstall Scribe with the data box unticked, and install the release (steps 4 and 5).
4. In the release, turn off **Get beta versions** and **Install updates automatically** (step 2).
5. Connect again, and follow step 6 above before turning automatic installs back on.

**What happens to your data.**
Both apps use the same folder and the same files, so nothing is converted and nothing is lost either way: settings, history, notes, words, recordings, models and the GitHub sign-in stay, including what you dictated and changed while on the beta.
The first time the native app starts on your data it also copies the history database and your text replacements into `%APPDATA%\com.natkins.scribe\before-native`.
You do not need that copy to go back.
Scribe removes it after 30 days, and sooner when you clear your history.

## How it works

| | Stable | Beta |
|---|---|---|
| Versions | `0.18.0` | `0.18.0-rc.1`, `0.18.0-rc.2`, ... |
| Built by | Release workflow, from a `vX.Y.Z` tag | Beta workflow, by hand, from a commit of main |
| GitHub release | one per version; the newest is "Latest" | one pre-release named `beta`, which never becomes "Latest" |
| Feed | `releases/latest/download/latest.json` | `releases/download/beta/latest-beta.json` |
| Signed with | the updater key (key ID `7578F9FB33B16926`) | the same key |
| Read by | every copy | copies with Get beta versions on, besides the stable feed |

- The engine's policy is in `crates/scribe-core/src/updates.rs` (`choose`, `read_feeds`, `beta_channel_offered`); the setting is `betaUpdates` (`crates/scribe-core/src/settings.rs`, `docs/SETTINGS-MAP.md`).
- A copy that never opted in reads exactly what it read before the beta channel existed: the same stable feed, at the same address, trusting the same key.
- Scribe reads the feed file from the release's downloads, never GitHub's REST API: that allows about 60 requests an hour without a sign-in, and when Scribe used it (before `0.5.22`) its 403 answer silently stopped update checks.
- On the beta channel the stable feed still decides whether a check failed.
  The beta feed only adds a candidate: when it cannot be read (there is none before the first beta, or it is being replaced), the check uses the stable feed alone.
- The beta feed wins only with a version strictly newer than the stable feed's, so a beta feed left behind by a final release is ignored.
  It must also name a release candidate (`X.Y.Z-rc.N`): any other version on it is ignored and logged, however new.
- A beta setup is checked like a stable one: signed by the updater key, for the version the feed announces, under a file name starting `Scribe_`.
- In the Tauri app, if the native download fails, the backup updater (the plugin) reads the stable feed its config names, never the beta feed, so it can only install a stable release.
  The native app has no backup updater: a failed download is tried again at a later start.
- Safe mode (after two failed starts) runs before the settings are read.
  A copy running a beta reads the beta feed as well, whether "Get beta versions" is on or off, so a beta that cannot start is repaired by the next beta or the final release; every other copy reads the stable feed alone.
- `.github/workflows/updater.yml` proves it on real Windows installs: a copy that never opted in never asks for the beta feed; one that opted in installs `0.99.0-rc.1`, then the final `0.99.0`; one that turns the switch off on a beta stays on it rather than going back to an older stable release.
- `.github/workflows/native-updater.yml` proves the native app's own part on real installs: a native `0.99.0-rc.1` updates itself to `0.99.0-rc.2` and to the final `0.99.0`, is repaired by the next beta after two failed starts, and gives way to the published release by the steps in "Going back to the release".

## Publishing a beta

Betas, like stable releases, are published only on the owner's word, which he gives by approving the run in GitHub (see "The owner's approval").

1. Pick a commit of main whose required checks passed (the Actions tab, or `gh run list -R n8watkins/scribe --branch main`).
   Those are the quick checks.
   The runs that use the native app as a person does are not among them, and the Beta workflow runs none of them, so look at these three yourself:

   ```sh
   gh run list -R n8watkins/scribe --workflow native-proofs.yml --event schedule --limit 1 --json headSha,conclusion,createdAt,url
   gh run list -R n8watkins/scribe --workflow native-updater.yml --branch main --limit 1 --json headSha,conclusion,createdAt,url
   gh run list -R n8watkins/scribe --workflow native-proofs.yml --commit <your commit, the full SHA> --limit 1 --json event,conclusion,createdAt,url
   ```

   - The nightly "Native proofs (Windows)" is the only run that proves the window, every page, the keyboard and screen reader round, dictation, the end-to-end test and the memory on the exe as a release builds it.
     After a merge main does not repeat what the pull request proved, so this run is also the first to see several merges together.
     It must be green, with no change to `native/` or `crates/` between its commit and yours (`git diff --stat <its commit> <your commit> -- native crates` prints nothing).
     Otherwise start one by hand, which takes about 45 minutes, and pick the commit it ran on once it is green: `gh workflow run native-proofs.yml -R n8watkins/scribe --ref main`.
   - "Native updater" proves that one native version updates itself to the next.
     It runs on main nightly, and after a merge that changes the updater's own files.
     Its newest run on main must be green, with no change to `native/` or `crates/` since, as above.
     Otherwise start one by hand, which takes about 20 minutes: `gh workflow run native-updater.yml -R n8watkins/scribe --ref main`.
   - The last command shows the newest "Native proofs (Windows)" run on your commit itself, which must be green too.
     Its "Native checks" says that the commit's own proofs passed, on its pull request or on main (`native/README.md`, "How the native checks run").
     An update that merged by itself has no such run; for that one the nightly run is enough.

2. Try it as a dry run first.
   It builds, install-tests, signs with a throwaway key, writes the feed, and publishes nothing:

   ```sh
   gh workflow run beta.yml -R n8watkins/scribe --ref main -f commit=<sha> -f version=0.18.0-rc.1 -f dry_run=true
   ```

3. Publish it:

   ```sh
   gh workflow run beta.yml -R n8watkins/scribe --ref main -f commit=<sha> -f version=0.18.0-rc.1 -f dry_run=false
   ```

   The setup carries the native app (`docs/NATIVE-PHASE4.md`, "The release pipeline at the switch"), and the build also installs it over Scribe `0.21.2` and over an older native release before anything is signed.
   `-f windows_shell=tauri` builds the Tauri app instead, for a dry run of a version older than the first native beta; any newer one is refused.

The Beta workflow (`.github/workflows/beta.yml`) refuses:

- a version that is not `X.Y.Z-rc.N`, that is not newer than the stable release, that is older than the beta the feed names, or whose `X.Y.Z` is not newer than the commit's own version;
- a commit that is not on main, or on which any check main's ruleset requires has not passed (cancelled, failed, still running or missing);
- an old commit: one that does not carry the beta channel itself (its `updates.rs` names no beta feed), or one that does not descend from the latest stable tag (`v0.17.0` and every release since are in main's history, so this applies to every beta; only a tag left on a release branch that was never merged back would be skipped, and the first rule still applies then);
- a publishing run from any branch but main (a dry run may run from a branch, never from a tag);
- a `windows_shell` that is neither `native` nor `tauri`;
- a Tauri build once a native beta of that version, or of an older one, is out, and a native build of a version before `0.22.0` (see "Once a native beta is out");
- a file the beta release already has with different bytes: a published beta is never replaced, so a new build needs a new number.

It builds with the Release workflow's own Windows build and install test (`release.yml`, called with `flavor: beta`), setup only, with no key.
Then a publishing run's job "Sign with the updater key" waits for the owner's approval in GitHub (see "The owner's approval"), and the signature is checked against the key in `tauri.conf.json` before anything is uploaded.
A dry run signs with a throwaway key instead and waits for no one.
On the `beta` release it adds `Scribe_<version>_x64-setup.exe`, its `.sig`, `scribe-<version>.cdx.json`, `Scribe_<version>_SHA256SUMS.txt` and `feed-<version>.json` (the lasting copy of that beta's feed).
Then it replaces `latest-beta.json`, the only file that is ever replaced.

To take a beta back, publish the next one (`rc.N+1`) or the final release.
Never delete a beta's files while copies may be downloading them.

A publish that fails partway is finished only with "Re-run failed jobs" on the same run: that run's files are reused, so they match what was already uploaded.
A new run with the same version builds and signs again, gets different bytes, and is refused as soon as any of its files is already on the release; give it the next number instead.

## Once a native beta is out

`0.22.0` is newer than `0.22.0-rc.1`, so a Tauri `0.22.0` would put every copy on the native beta back on the Tauri app, and the version could not be used again.
From the first published native beta on, `.github/scripts/beta/native-beta.mjs` refuses to build these as the Tauri app:

- the beta's own version (`0.22.0`) and any other beta of it (`0.22.0-rc.2`);
- every newer minor or major version (`0.23.0`), whatever has been released;
- a patch of the beta's version (`0.22.1`) while `0.22.0` itself was never released.

A version older than the beta (`0.21.3`) passes.
So does a Tauri `0.22.1` after a native `0.22.0`, but that is the last resort, not the normal way back (see "If a native stable release is bad").

It knows a native beta by its published SBOM, the only kind that lists the crates of `native/Cargo.lock`, and refuses when it cannot read one.
It runs in three places:

1. `npm run release`, before anything is written, committed or tagged (npm's `preversion` script, which gets the exact version, a forced `minor` included).
2. The first job of the Release workflow, on a release's rehearsal branch and on a tag, for a tag that was made another way.
3. The first job of the Beta workflow.

It does not choose the app: a release tag and its rehearsal build the native one (`TAG_DEFAULT_SHELL` in `.github/scripts/beta/release-inputs.mjs`), so that is the app `npm run release` is checked for.

It also refuses the native app under a version before `0.22.0`, the first native one.
`npm run release` picks a patch by itself while main has only fixes, and that would send the native app to everyone as `0.21.3`.
So a Tauri `0.21.3` needs a pull request that puts the default back to the Tauri app first.

## If a native stable release is bad

This is for after a native `0.22.0` is out; `docs/NATIVE-PHASE4.md`, "Rollback", has the details.

- **The normal answer is a native `0.22.1`** with the fix.
- Making `v0.21.2` "latest" again on GitHub stops the spread, but moves nobody back.
- One user goes back by reinstalling `v0.21.2` ("Going back to the release").
- A Tauri `0.22.1` needs a pull request that puts the default back to the Tauri app first, and the updater putting it over a native install is untested.

## Cutting a stable release

`RELEASING.md` is release-kit's; these are Scribe's own steps around it.

1. On an up-to-date `main`, run `npm ci` in the repository root, so the release-kit in `node_modules` is the version `package.json` pins.
   Do not skip it: a checkout can still hold release-kit 2.7.0, which has no rehearsal.
2. Look at the newest nightly "Native proofs (Windows)" run and the newest "Native updater" run on main, with the first two commands of "Publishing a beta", step 1.
   Both must be green, with no change to `native/` or `crates/` between their commits and main's newest; otherwise start them by hand, as described there, and wait.
   Nothing below asks for them: `npm run release:check` and the release's pull request go by the checks main requires.
3. Release through a pull request, naming the bump yourself.
   For `0.22.0`, the first native release, this is the whole command:

   ```sh
   npm run release -- minor --push --via-pr --pr-timeout 120 --summary "**This is a new Scribe.** It is the same app, rebuilt to run natively on Windows without a web view. Your settings, history, notes, words, models and GitHub sign-in stay where they are. Want the old one back? [Go back to 0.21.2](https://github.com/n8watkins/scribe/blob/main/docs/BETA.md#going-back-to-the-release)."
   ```

   `--summary` is what tells people that `0.22.0` is a new app: it opens the release notes, which otherwise list only the commits since `0.21.2`, and nothing stops a release without it.
   (`.github/native-beta-note.md` goes on betas only.)
   A later release of fixes takes `patch` instead of `minor`, and its own `--summary` or none.

   release-kit first pushes the release commit to a `release/vX.Y.Z` branch, and the Release workflow runs there as a rehearsal.
   It builds the native app, as the tag will, installs it and signs it with a throwaway key and publishes nothing, so it finds what would otherwise fail after the tag: the Vulkan build, both installers, the install over the old releases.
   If it fails, the commit and the branch are removed and nothing is tagged.
   With `--via-pr` (which does nothing without `--push`), it then opens a pull request from that branch, waits for main's required checks, merges it, and only then tags the merged commit.
   If a check fails it closes the pull request and undoes the commit, and nothing is tagged.
   A plain `--push` from an admin's login skips the pull request and its checks, because main's rules let repository admins through; two versions were lost that way before the rehearsal existed (v0.21.0 and v0.21.1).
   The release commit changes the version in the lock files and `tauri.conf.json`, so its "Desktop backend (Windows)" check also builds the setup.
   Each wait is 30 minutes unless `--pr-timeout` says otherwise, and the rehearsal takes longer than that: the build of the native app alone has taken 49 to 62 minutes, and a whole native run 65 to 69.
   So keep `--pr-timeout 120`.

Either way `npm run release:check` runs first and stops the release when:

- a check main requires has not passed on the commit being released (`.github/scripts/required-checks.mjs`);
- `npm audit` finds what the Release workflow would refuse (`npm run release:audit`, the same two commands).

An update pull request that merges by itself starts no checks on main, because GitHub starts none for a merge made with a workflow's token.
The Main checks workflow (`main-checks.yml`) starts the ones main requires a moment later, so main's newest commit can be released or built as a beta.
If it has not, run it by hand: `gh workflow run main-checks.yml -R n8watkins/scribe`.
It does not start the native proofs: the nightly run is what proves such an update.

## What repairs a broken beta

- **A beta that starts but has a problem:** publish the next beta or the final release; copies with "Get beta versions" on take it at their next check, and copies that turned it off take the final release.
- **A beta that cannot start:** after two failed starts, safe mode checks before Scribe opens and installs the newest of the stable release and the beta feed's candidate, even with "Get beta versions" or automatic installs off.
  So publishing a fixed beta (`rc.N+1`) or the final release repairs it; `.github/workflows/updater.yml` proves this on a real install (a `0.99.0-rc.1` with two failed starts installs `0.99.0-rc.2`).
- **What does not repair it:** if neither feed names anything newer than the broken beta, safe mode finds nothing and Scribe starts as before; safe mode also tries each version once.
  Then the way out is to publish a newer version, or for the user to install one from the releases page by hand.

## The owner's approval

Every stable release and every published beta waits for the owner's click in GitHub, and nothing else can sign an update.

- The updater key (`TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`) is a secret of the GitHub environment `release`, not of the repository.
  GitHub hands an environment's secrets only to a job that names the environment, and holds such a job until a required reviewer approves it.
- The environment's only required reviewer is the owner, admins cannot bypass it, and only the branch `main` and tags `v*` may use it.
- One job per workflow names it: "Sign with the updater key" in `release.yml` (a release tag's run) and in `beta.yml` (a publishing run).
  Building and the install tests run first without waiting, so the owner approves something already built and tested.
- A workflow that does not name the environment cannot read the key, so it fails at signing instead of signing: an old workflow file on another branch (such as `release/0.17`), a workflow added on a branch, or one that forgets the environment.
  A branch other than main that names the environment is refused by GitHub's deployment rule.
- The first job of a release tag's run ("The owner's approval is set up", `.github/scripts/release-environment.sh`), and the check job of a publishing beta run, refuse to go on unless the environment exists with those rules: GitHub would otherwise make an environment with no rules the first time a job named it.

### What the owner sees

1. A release tag (from `npm run release -- --push`) or a publishing beta run builds and tests as before.
2. The run then pauses at "Sign with the updater key", shown as "Waiting", and GitHub emails the owner (and notifies the GitHub mobile app).
3. Before approving, he checks what he is approving, on the run's page: the tag (a release run's name is its tag, such as `v0.18.0`) or the beta version, and the commit, which must be the one he expects on main.
   Any `v*` tag, on any commit, starts that commit's own `release.yml`, and after the click that workflow gets the key; so an approval is for this tag on this commit, not for "a release".
   For a stable release, main's "Native checks" on that commit must be green as well (on the commit's page, or with the last command of "Publishing a beta", step 1).
   The release tool does not wait for it: it merges the release's pull request once the required checks pass, and main's "Native checks" then waits for that pull request's proofs.
4. He clicks **Review deployments**, ticks `release`, and clicks **Approve and deploy**.
   One approval covers the whole run: it signs, writes the feed and publishes.
   **Reject** stops the run with nothing signed or published.
5. An approval that never comes leaves the run waiting for up to 30 days, then it fails; nothing is published, and "Re-run failed jobs" asks again.
   The built and tested files the signing job uses are kept 30 days, so an approval within that window always finds them.
   An approval later than that (after a re-run that asks again) finds them gone and fails without signing anything: start the release again (for a tag, "Re-run all jobs" builds everything again; for a beta, a new run with the next `rc.N`).
   "Re-run failed jobs" after a failed publish reuses the signed files and does not ask again; re-running the signing job asks again.

A stable release becomes GitHub's "latest" release, which the stable feed (`releases/latest/download/latest.json`) follows, only when its version is the highest stable version published: a patch of an older minor (a `v0.17.1` after `v0.18.0`) is published without taking "latest", so the feed never offers an older version.

A dry run (a beta with `dry_run=true`, or "Run workflow" on Release from any branch) signs with a throwaway key and waits for no one.

The approval replaces the repository variable `STABLE_GO`, the per-minor gate the beta channel started with: anyone who can push could set that variable, so it was a reminder rather than a gate, and a word for one minor opened every patch of it.
The click is per release and only the owner can give it.
Trying a beta over his own copy before he approves a stable release stays the rule.

### Setting it up (the owner, once)

These steps need the owner's own hands: agents are not allowed to change environments or move the key.

1. Create the environment with the owner as its only required reviewer (no other user, no team), "Prevent self-review" off (he starts the runs he approves), no admin bypass, and custom deployment rules (Settings, Environments, New environment `release`; or the API).
   `.github/scripts/release-environment.sh` refuses anything else.
2. Add the deployment rules: the branch `main` and the tag pattern `v*`.
3. Put the key and its password into the environment from `pass`, then check they are listed there.
4. Only then delete the two repository secrets of the same names, so no other workflow can read the key.

The exact commands are in the pull request that added this section ("ci(release): stable releases wait for the owner's approval in GitHub").
Until step 4, the signing jobs read the repository secrets (an environment's job sees both), so releases keep working while the key is moved.

## macOS and Linux

The beta channel is Windows only.
Scribe for macOS and Linux is paused (2026-12-13): their copies still check the stable feed, but are offered a version only when the feed lists a release for their system in its `platforms` map (macOS: `darwin-universal`, `darwin-aarch64` or `darwin-x86_64`; Linux: `linux-x86_64`, `linux-x86_64-appimage` or `linux-x86_64-deb`; `UpdateOs` in `crates/scribe-core/src/updates.rs`), which it does not today, and a feed without a `platforms` map offers them nothing; they never install updates themselves, and the beta release has no package for them.
`v0.21.2` was the last release with macOS and Linux files: the Release workflow builds and publishes Windows only, and the README and the install guides link to that release by its tag.
The engine code the beta channel adds runs on every system, and on macOS and Linux it never reads the beta feed.
Pull requests build and test Windows only (`AGENTS.md`, "CI: Windows only"): `macos.yml` and `linux.yml` are kept so both can come back, and run only when someone starts them by hand, so nothing else builds or tests a change that touches macOS or Linux.
