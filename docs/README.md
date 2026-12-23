# Scribe documentation

This index identifies the documentation that describes the current product and separates it from retained project history.
Use current source, tests, workflows, and release metadata as the final authority when they disagree with an older design document.

## Current product and operations

- [`../README.md`](../README.md) is the user-facing feature, installation, privacy, and source-build guide.
- [`../FAQ.md`](../FAQ.md) covers common product and update questions.
- [`../SECURITY.md`](../SECURITY.md) defines supported versions and private vulnerability reporting.
- [`../app/README.md`](../app/README.md) covers desktop development and GitHub App configuration.
- [`HANDOFF.md`](HANDOFF.md) starts with the current state, open problems, owner blockers and next steps (its "Historical record" part below that is not current).
- [`STATUS_AND_NEXT_STEPS.md`](STATUS_AND_NEXT_STEPS.md) records the current release state and remaining opportunities.
- [`ASSESSMENT_PLAN_2026-10.md`](ASSESSMENT_PLAN_2026-10.md) is the plan for the full code, security and UX assessment.
- [`CORE-SPLIT.md`](CORE-SPLIT.md) explains the seams between the engine and the shell (`Paths`, `CoreEvent`, `Host`, `Core`), the per-domain command files, and how each domain is converted.
- [`PARITY.md`](PARITY.md) is the feature inventory: every feature and surface of Scribe, where it lives, and how the native app and the Tauri app differ on it. The two do not have to match.
- [`NATIVE-PHASE3.md`](NATIVE-PHASE3.md) is the approved plan for building the Windows interface in Slint (Phase 3): the stages, the gates for Phase 4 and Phase 5, the owner's decisions and the upkeep rule; the feature inventory it works through is [`PARITY.md`](PARITY.md).
- [`V1_WINDOWS_QA_CHECKLIST.md`](V1_WINDOWS_QA_CHECKLIST.md) is the active Windows acceptance checklist: what CI checks, what an end-to-end job can check next (#93), and what a person checks before a release.
- [`integrations/dictation-state-contract.md`](integrations/dictation-state-contract.md) is the frozen v1 external state contract.
- [`../cli/README.md`](../cli/README.md) and [`../integrations/mcp-server/README.md`](../integrations/mcp-server/README.md) document the current integration clients.

## Historical design and delivery records

The following documents are retained for decision history and should not be treated as current implementation instructions:

- `AGENT_ORCHESTRATION.md`
- `BUNDLE-BRIDGE.md`
- `COMPETITIVE-ANALYSIS.md`
- `EXPERIMENT_UIA_INSERT.md`
- `FILLER_SUPPRESSION_PLAN.md`
- `FRONTEND_UX_REFINEMENT_PLAN.md`
- `GOOGLE_INTEGRATION_PLAN.md`
- `GPU_SPIKE_OVERNIGHT_REPORT.md`
- `GPU_VULKAN_BUILD_PLAN.md`
- `GPU_VULKAN_SPIKE.md`
- `HANDOFF.md` (the "Historical record" part only)
- `IMPLEMENTATION_PLAN.md`
- `PRD.md`
- `REWORK_PLAN.md`
- `UX_REFINEMENT_BACKLOG.md`
- `integrations/dictation-state-interface.md`
- `../OVERNIGHT_REPORT.md`

These records intentionally preserve old version numbers, branches, paths, experiments, and rejected approaches.
Git history and GitHub releases provide the authoritative delivery record for versions after the last generated changelog entry.
