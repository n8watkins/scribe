# Agent instructions

<!-- release-kit -->
## Commits and releases

- Write every commit message as a Conventional Commit: `type(scope): subject`, with type one of feat, fix, perf, security, refactor, docs, test, build, ci, chore, style, revert. A hook and a CI check reject anything else; see RELEASING.md.
- Use `feat` and `fix` only for changes a user would notice: they become the release notes and the public build log.
- Write those subjects as patch notes, for users: what they can now do or what works better, not the file, library or test you touched. When the subject must stay technical, add a `Release-note: <plain sentence>` line to the body, or `Release-note: skip` for a change no user would notice.
- Don't bump versions, edit CHANGELOG.md or releases.json, or create tags by hand: `npm run release` does all of it.
- Land changes through pull requests: a pre-push hook blocks pushing straight to main or a release branch, force pushes and moving release tags. Don't get around it with `--no-verify` or `RELEASE_KIT_ALLOW_DIRECT_PUSH=1` (that is for emergencies the owner asks for, and a Direct push alarm reports it either way).
<!-- /release-kit -->

## Beta versions and the owner's approval

- Release candidates go out through the beta channel before a stable release, and every stable release and published beta waits in GitHub for the owner's approval: the updater key is a secret of the `release` environment, which only the "Sign with the updater key" jobs name. Never approve a deployment, change that environment or move the key yourself; see `docs/BETA.md`, "The owner's approval". `RELEASING.md` is release-kit's and is rewritten on every `apply`, so Scribe's own release steps live in `docs/BETA.md`, not in `RELEASING.md`.

## CI: macOS and Linux bundles

- The macOS and Linux bundle builds and their install-and-launch smoke tests (`.github/workflows/macos.yml`, `linux.yml`) take about 17 minutes on macOS, so a pull request runs them only when it changes something that can affect them (owner decision, 2026-12-07).
- The rule is the `pull_request.paths` list in those two workflows, which must stay identical: the shared engine and desktop crates, the Tauri app, lock files, toolchain and packaging inputs, and the workflow and smoke script files. Windows-only files (the `cfg(windows)` modules, `app/e2e/`) and Markdown are excluded. If unsure whether a path can affect them, leave it in.
- Pushes to main and manual runs always run them, so main always has a build of record. They are not required checks, so a skipped run never blocks a merge.
- If you change the Windows version of something, make the matching change in the Tauri version: that change touches the listed paths, so the bundles build and are smoke-tested before merge.
- Run `node .github/scripts/check-bundle-paths.mjs` after editing the list: it checks both workflows agree and that example paths land on the right side.
- Open pull requests as drafts while work is in progress, and mark them ready for review when you want the full checks: on a draft, the heavy workflows (Windows end-to-end, Updater, Installer upgrade, the Linux and macOS bundles, and the native proofs) skip, and the quick checks (commit messages, CI's lint, tests and Windows backend build, the native shell) still run.

## CI: the native checks

- `.github/workflows/native-proofs.yml` runs on a pull request only what its native changes can affect; `.github/scripts/native-ci.mjs` decides, and `native/README.md`, "How the native checks run", has the rules.
- A pull request that adds or changes one page runs the shell, the release build, the kit's golden pictures and that page's own proof, look and comparison, and skips the rest, when its other native changes are only the registration files (`REGISTRATION_FILES` in `native-ci.mjs`) and its page's line under `NATIVE_PAGES`.
- A change to the kit (icons included), the frame, the Cargo files or any other shared file runs every native check, so land the kit changes a page needs in a pull request of their own first, then the page.
- Main always runs every native check after a change to `native/` or `crates/`, and the "Native checks" job is the alarm when anything there fails.

## Two user interfaces

- Scribe has one UI today (Tauri, on Windows, macOS and Linux) and a Slint shell for Windows is planned (Phase 3); see `docs/PARITY.md`. A user-facing change behaves the same on all three systems and, once the Slint shell exists, is made in both shells; otherwise record the difference or gap in `docs/PARITY.md` in the same pull request.
