# Agent instructions

<!-- release-kit -->
## Commits and releases

- Write every commit message as a Conventional Commit: `type(scope): subject`, with type one of feat, fix, perf, security, refactor, docs, test, build, ci, chore, style, revert. A hook and a CI check reject anything else; see RELEASING.md. Keep it to 100 characters or fewer; longer only warns.
- Use `feat` and `fix` only for changes a user would notice: they become the release notes and the public build log.
- Write those subjects as patch notes, for users: what they can now do or what works better, not the file, library or test you touched. When the subject must stay technical, add a `Release-note: <plain sentence>` line to the body, or `Release-note: skip` for a change no user would notice.
- Don't bump versions, edit CHANGELOG.md or releases.json, or create tags by hand: `npm run release` does all of it.
- Land changes through pull requests: a pre-push hook blocks pushing straight to main or a release branch, force pushes and moving release tags. Don't get around it with `--no-verify` or `RELEASE_KIT_ALLOW_DIRECT_PUSH=1` (that is for emergencies the owner asks for).
<!-- /release-kit -->

## Beta versions and the owner's approval

- Release candidates go out through the beta channel before a stable release, and every stable release and published beta waits in GitHub for the owner's approval: the updater key is a secret of the `release` environment, which only the "Sign with the updater key" jobs name. Never approve a deployment, change that environment or move the key yourself; see `docs/BETA.md`, "The owner's approval". `RELEASING.md` is release-kit's and is rewritten on every `apply`, so Scribe's own release steps live in `docs/BETA.md`, not in `RELEASING.md`.

## CI: Windows only

- Scribe is Windows-only (owner decision, 2026-12-12): pull requests and pushes to main build and test only the Windows app and the native Windows shell. No macOS or Linux app job runs on them.
- `.github/workflows/macos.yml` and `linux.yml` stay so the paused macOS and Linux versions can be built and tested by hand and come back later; `release.yml` does not call them (`v0.21.2` was the last release with their files), and they have no pull request or push trigger. Do not add one back.
- Open pull requests as drafts while work is in progress, and mark them ready for review when you want the full checks: on a draft, the heavy workflows (Windows end-to-end, Updater, Installer upgrade, Native installer, Native updater, and the native release build with its proofs) skip, and the quick checks (commit messages, CI's lint, tests and Windows backend build, the native shell's tests, the web demo) still run.

## CI: after a merge

- The Windows end-to-end, Updater and Web demo workflows do not run on a push to main: the pull request already ran them, and a nightly run on main tests the day's merges together and saves the Rust caches pull requests start from. Do not add the push back. Betas and releases read only the checks main's ruleset requires (`.github/scripts/required-checks.mjs`), which come from `ci.yml` and `commits.yml`, so those two stay on the push.

## CI: the native checks

- `.github/workflows/native-proofs.yml` runs on a pull request only what its native changes can affect; `.github/scripts/native-ci.mjs` decides, and `native/README.md`, "How the native checks run", has the rules.
- A pull request that adds or changes one page runs the shell, the release build, the kit's golden pictures and that page's own proof and Stage 6 round, and skips the rest, when its other native changes are only the registration files (`REGISTRATION_FILES` in `native-ci.mjs`) and its page's line under `NATIVE_PAGES`.
- A change to the kit (icons included), the frame, the Cargo files or any other shared file runs every proof but the memory one, so land the kit changes a page needs in a pull request of their own first, then the page.
- A change to `crates/` also runs the two proofs on the real speech engine, dictation and end to end.
- Before merging a pull request that is ready for review, wait for its "Native checks" to pass, and for "Native installer" and "Native updater" when they ran: GitHub requires none of them.
  A result with something in brackets after that name, such as a draft's "Native checks (draft, no proofs)", does not count.
- Main does not repeat the proofs after the merge: its own "Native checks" passes only when the pull request's did, and waits for that one when the merge came first.
  A push that came from no pull request runs every proof but the memory one, unless nothing native changed.
- What a pull request leaves out, the optimized exe's memory, and the updates that merge by themselves are proved by the nightly run on main, so a red nightly run is a fault to fix, not noise.
  A run by hand (`gh workflow run native-proofs.yml -R n8watkins/scribe --ref <branch>`) does the same on any branch.

## Two user interfaces

- Scribe has two UIs: the native Windows app (`native/`, Slint), which a release builds from `0.22.0` on, and the Tauri app (`app/`), which the stable releases up to `v0.21.2` ship. The native app leads on Windows, and the Tauri app may differ from it: a user-facing change is made in the native app, and nothing has to be copied to the other one or checked against it.
- The engine (`crates/scribe-core`, `crates/scribe-desktop`) and the data format stay common to both: a change there must keep both apps working on the same settings, history and files.
- `docs/PARITY.md` is a feature inventory for anyone who picks the Tauri app up again, not a list the two must match. When a change adds, removes or alters a feature, update its row in the same pull request.
