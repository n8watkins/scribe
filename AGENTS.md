# Agent instructions

<!-- release-kit -->
## Commits and releases

- Write every commit message as a Conventional Commit: `type(scope): subject`, with type one of feat, fix, perf, security, refactor, docs, test, build, ci, chore, style, revert. A hook and a CI check reject anything else; see RELEASING.md.
- Use `feat` and `fix` only for changes a user would notice: they become the release notes and the public build log.
- Write those subjects as patch notes, for users: what they can now do or what works better, not the file, library or test you touched. When the subject must stay technical, add a `Release-note: <plain sentence>` line to the body, or `Release-note: skip` for a change no user would notice.
- Don't bump versions, edit CHANGELOG.md or releases.json, or create tags by hand: `npm run release` does all of it.
- Land changes through pull requests: a pre-push hook blocks pushing straight to main or a release branch, force pushes and moving release tags. Don't get around it with `--no-verify` or `RELEASE_KIT_ALLOW_DIRECT_PUSH=1` (that is for emergencies the owner asks for, and a Direct push alarm reports it either way).
<!-- /release-kit -->

## Beta versions and the stable gate

- Release candidates go out through the beta channel before a stable release, and a stable tag publishes only while the repository variable `STABLE_GO` names its major.minor: see `docs/BETA.md`. `RELEASING.md` is release-kit's and is rewritten on every `apply`, so Scribe's own release steps live in `docs/BETA.md`, not in `RELEASING.md`.

## Two user interfaces

- Scribe has one UI today (Tauri, on Windows, macOS and Linux) and a Slint shell for Windows is planned (Phase 3); see `docs/PARITY.md`. A user-facing change behaves the same on all three systems and, once the Slint shell exists, is made in both shells; otherwise record the difference or gap in `docs/PARITY.md` in the same pull request.
