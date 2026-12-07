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
- On the beta channel the stable feed still decides whether a check failed.
  The beta feed only adds a candidate: when it cannot be read (there is none before the first beta, or it is being replaced), the check uses the stable feed alone.
- The beta feed wins only with a version strictly newer than the stable feed's, so a beta feed left behind by a final release is ignored.
  It must also name a release candidate (`X.Y.Z-rc.N`): any other version on it is ignored and logged, however new.
- A beta setup is checked like a stable one: signed by the updater key, for the version the feed announces, under a file name starting `Scribe_`.
- If the native download fails, the backup updater (the plugin) reads the stable feed its config names, never the beta feed, so it can only install a stable release.
- Safe mode (after two failed starts) runs before the settings are read.
  A copy running a beta reads the beta feed as well, whether "Get beta versions" is on or off, so a beta that cannot start is repaired by the next beta or the final release; every other copy reads the stable feed alone.
- `.github/workflows/updater.yml` proves it on real Windows installs: a copy that never opted in never asks for the beta feed; one that opted in installs `0.99.0-rc.1`, then the final `0.99.0`; one that turns the switch off on a beta stays on it rather than going back to an older stable release.

## Publishing a beta

Betas, like stable releases, are published only on the owner's word.

1. Pick a commit of main whose required checks passed (the Actions tab, or `gh run list -R n8watkins/scribe --branch main`).
2. Try it as a dry run first.
   It builds, install-tests, signs with a throwaway key, writes the feed, and publishes nothing:

   ```sh
   gh workflow run beta.yml -R n8watkins/scribe --ref main -f commit=<sha> -f version=0.18.0-rc.1 -f dry_run=true
   ```

3. Publish it:

   ```sh
   gh workflow run beta.yml -R n8watkins/scribe --ref main -f commit=<sha> -f version=0.18.0-rc.1 -f dry_run=false
   ```

The Beta workflow (`.github/workflows/beta.yml`) refuses:

- a version that is not `X.Y.Z-rc.N`, that is not newer than the stable release, that is older than the beta the feed names, or whose `X.Y.Z` is not newer than the commit's own version;
- a commit that is not on main, or on which any check main's ruleset requires has not passed (cancelled, failed, still running or missing);
- an old commit: one that does not carry the beta channel itself (its `updates.rs` names no beta feed), or one that does not descend from the latest stable tag (`v0.17.0` and every release since are in main's history, so this applies to every beta; only a tag left on a release branch that was never merged back would be skipped, and the first rule still applies then);
- a publishing run from any branch but main (a dry run may run from a branch, never from a tag);
- a file the beta release already has with different bytes: a published beta is never replaced, so a new build needs a new number.

It builds with the Release workflow's own Windows build and install test (`release.yml`, called with `flavor: beta`), setup only.
Only a publishing run passes the updater key to it, and the signature is checked against the key in `tauri.conf.json` before anything is uploaded.
On the `beta` release it adds `Scribe_<version>_x64-setup.exe`, its `.sig`, `scribe-<version>.cdx.json`, `Scribe_<version>_SHA256SUMS.txt` and `feed-<version>.json` (the lasting copy of that beta's feed).
Then it replaces `latest-beta.json`, the only file that is ever replaced.

To take a beta back, publish the next one (`rc.N+1`) or the final release.
Never delete a beta's files while copies may be downloading them.

A publish that fails partway is finished only with "Re-run failed jobs" on the same run: that run's files are reused, so they match what was already uploaded.
A new run with the same version builds and signs again, gets different bytes, and is refused as soon as any of its files is already on the release; give it the next number instead.

## What repairs a broken beta

- **A beta that starts but has a problem:** publish the next beta or the final release; copies with "Get beta versions" on take it at their next check, and copies that turned it off take the final release.
- **A beta that cannot start:** after two failed starts, safe mode checks before Scribe opens and installs the newest of the stable release and the beta feed's candidate, even with "Get beta versions" or automatic installs off.
  So publishing a fixed beta (`rc.N+1`) or the final release repairs it; `.github/workflows/updater.yml` proves this on a real install (a `0.99.0-rc.1` with two failed starts installs `0.99.0-rc.2`).
- **What does not repair it:** if neither feed names anything newer than the broken beta, safe mode finds nothing and Scribe starts as before; safe mode also tries each version once.
  Then the way out is to publish a newer version, or for the user to install one from the releases page by hand.

## The stable gate

A stable release reaches every copy, so it waits for the owner's go word, given after he has run a beta of that version over his own copy.
The Release workflow on main and on any branch cut from it after this change publishes a tag only while the repository variable `STABLE_GO` is the tag's major.minor: `0.18` for `v0.18.0` and its patches `v0.18.1` and so on.
There, a tag for any other version fails its first job ("Stable go word") with the reason, and nothing is built or published.
A go word for one minor version never opens the next.
The gate lives in the workflow file of the tagged commit, so it binds only tags on commits that carry it: a tag cut from an older branch, such as `release/0.17`, runs that branch's own `release.yml`, which has no gate and publishes without looking at `STABLE_GO`.

The owner sets it once per minor version, in the repository's Settings (Secrets and variables, Actions, Variables) or with:

```sh
gh variable set STABLE_GO -R n8watkins/scribe --body 0.18
```

If a tag was pushed before the word, set the variable and re-run the failed Release run.

## macOS and Linux

The beta channel is Windows only for now.
macOS and Linux copies check for updates and link to the release page; they do not install updates themselves, and the beta release has no package for them.
Their builds are unchanged: the Release workflow still builds and tests the macOS and Linux bundles for every stable release, and a beta run skips them.
The engine code the beta channel adds runs on every system, and on macOS and Linux it never reads the beta feed; the pull request's macOS and Linux jobs build and test those bundles.
