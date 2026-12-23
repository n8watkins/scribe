# Scribe status and next steps

> **History:** written for v0.8.0 (July 2026) and not kept up; the [documentation index](README.md) lists what is current.

Status: Shipping as a public MIT-licensed project.

Current release: **0.8.0**, published on 2026-07-14.
`main` has unreleased changes since then, most importantly the dependency security fixes from #40; the next release waits on the owner's go-ahead because releases auto-update installed copies.

The current open work, owner blockers and next steps are in the start-here section of [HANDOFF.md](HANDOFF.md); this page records the release state and longer-term opportunities only.

Repository: <https://github.com/n8watkins/scribe>

Website: <https://n8builds.dev/builds/scribe> (the separate scribe.n8builds.dev site was retired on 2026-12-02)

## Current product state

The [root README](../README.md) is the authoritative product, platform, privacy, installation, update, and source-build guide.
The [app README](../app/README.md) owns desktop development and GitHub App configuration.

## Release health

The [release workflow](../.github/workflows/release.yml) is authoritative for build, validation, packaging, signing, and publication mechanics.
The [Windows QA checklist](V1_WINDOWS_QA_CHECKLIST.md) owns release acceptance, split into automated and manual checks.
Releases are cut with release-kit (`npm run release -- --push`); see [RELEASING.md](../RELEASING.md).
Only the updater artifacts are signed; Authenticode signing of the installers needs a code-signing certificate from the owner.

## Remaining opportunities

- Add literal spoken punctuation and voice-editing commands.
- Explore inserting stable transcript segments before dictation stops.
- Add a focused first-run onboarding flow.
- Revisit automatic private-repository creation only if its additional GitHub administration permission and user experience are explicitly approved.

Google Drive backup was replaced by private GitHub backup.

## Documentation note

The [documentation index](README.md) identifies current operating guidance and historical project records.
Older plans remain useful for design rationale, but their version numbers, paths, status labels, and proposed work are not current.
