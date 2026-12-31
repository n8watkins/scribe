# Scribe documentation

This index identifies the documentation that describes the current product and separates it from retained project history.
Use current source, tests, workflows, and release metadata as the final authority when they disagree with an older design document.

## Current product and operations

- [`../README.md`](../README.md) is the user-facing feature, installation, privacy, and source-build guide.
- [`../FAQ.md`](../FAQ.md) covers common product and update questions.
- [`../SECURITY.md`](../SECURITY.md) defines supported versions and private vulnerability reporting.
- [`../app/README.md`](../app/README.md) covers desktop development and GitHub App configuration.
- [`../native/README.md`](../native/README.md) covers the native Windows app: its layout, the rule for the installed copy, its known gaps, and how its checks run.
- [`NATIVE-PHASE4.md`](NATIVE-PHASE4.md) is the switch from the Tauri app to the native one: where it stands, what a user keeps, the release pipeline, and how to go back.
- [`BETA.md`](BETA.md) covers the stable and beta channels, publishing, the owner's approval, cutting a stable release, and going back from the native app.
- [`RECORDING.md`](RECORDING.md) explains how a recording is written to disk.
- [`VOICE-CHECK.md`](VOICE-CHECK.md) explains how Scribe tells whether anyone spoke, and what it keeps when nobody did.
- [`REPLACEMENTS.md`](REPLACEMENTS.md) is the user's guide to `replacements.txt`.
- [`MICROPHONE-OFF.md`](MICROPHONE-OFF.md) lists what Scribe says when it cannot hear the microphone.
- [`SETTINGS-MAP.md`](SETTINGS-MAP.md) lists every setting and what it affects.
- [`WEB-DEMO.md`](WEB-DEMO.md) covers the web demo on the build page, made from the native app.
- [`CORE-SPLIT.md`](CORE-SPLIT.md) explains the seams between the engine and the shell (`Paths`, `CoreEvent`, `Host`, `Core`), the per-domain command files, and how each domain is converted.
- [`PARITY.md`](PARITY.md) is the feature inventory: every feature and surface of Scribe, where it lives, and how the native app and the Tauri app differ on it. The two do not have to match.
- [`V1_WINDOWS_QA_CHECKLIST.md`](V1_WINDOWS_QA_CHECKLIST.md) is the active Windows acceptance checklist: what CI checks, what an end-to-end job can check next (#93), and what a person checks before a release.
- [`ROADMAP.md`](ROADMAP.md) is the plan for what comes next, and says which parts are built: notes shared between devices, an Android app, all-day listening, and Earshot becoming part of Scribe.
- [`CALLS.md`](CALLS.md) is the design for recording both sides of a PC call, and says which part is built. No user can reach any of it yet.
- [`ASSISTANT-ACCESS.md`](ASSISTANT-ACCESS.md) is the design behind the Assistants page: how Claude, Codex and other local assistants search dictations and notes, save notes and suggest replacements.
- [`BACKLOG.md`](BACKLOG.md) holds ideas that are not planned, and the open work and test plans for macOS and Linux if they come back.
- [`integrations/dictation-state-contract.md`](integrations/dictation-state-contract.md) is the frozen v1 external state contract.
- [`../cli/README.md`](../cli/README.md) and [`../integrations/mcp-server/README.md`](../integrations/mcp-server/README.md) document the current integration clients.

## Historical design and delivery records

The following documents are retained for decision history and should not be treated as current implementation instructions:

- `AGENT_ORCHESTRATION.md`
- `ASSESSMENT_PLAN_2026-10.md`, with its results in `assessment-2026-10/`
- `BUNDLE-BRIDGE.md`
- `COMPETITIVE-ANALYSIS.md`
- `EXPERIMENT_UIA_INSERT.md`
- `FILLER_SUPPRESSION_PLAN.md`
- `FRONTEND_UX_REFINEMENT_PLAN.md`
- `GOOGLE_INTEGRATION_PLAN.md`
- `GPU_SPIKE_OVERNIGHT_REPORT.md`
- `GPU_VULKAN_BUILD_PLAN.md`
- `GPU_VULKAN_SPIKE.md`
- `IMPLEMENTATION_PLAN.md`
- `NATIVE-PHASE2.md` and `NATIVE-PHASE3.md`: how the native app was built, with the owner's decisions and the results of each stage
- `PRD.md`
- `REWORK_PLAN.md`
- `UX_REFINEMENT_BACKLOG.md`
- `integrations/dictation-state-interface.md`
- `../OVERNIGHT_REPORT.md`

These records intentionally preserve old version numbers, branches, paths, experiments, and rejected approaches.
Git history and GitHub releases provide the authoritative delivery record for versions after the last generated changelog entry.
