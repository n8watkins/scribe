#!/usr/bin/env node
// The gate of release.yml for its manual-run inputs: a manual run on a
// release tag is a release run (after the owner's approval it signs with the
// updater key and replaces the release's setup, checksums and latest.json),
// so it must build exactly what the tag push builds. It may not skip macOS
// and Linux (skip_macos_linux, for Windows-only proof runs from a branch)
// nor pick a Windows app other than the default one a tag push builds.
//
//   EVENT=workflow_dispatch REF_TYPE=tag SKIP_MACOS_LINUX=true WINDOWS_SHELL=tauri \
//     node .github/scripts/beta/release-inputs.mjs     # exits 1 with the reason
//
// Any other run (a tag push, a manual run from a branch, beta.yml's call)
// passes.

/** The Windows app a tag push builds: release.yml's `inputs.windows_shell || 'tauri'`. Change both together. */
export const TAG_DEFAULT_SHELL = "tauri";

/**
 * Why this run may not go on, or null when it may.
 * @param {{event: string, refType: string, skipMacosLinux: string, windowsShell: string}} run
 *   as GitHub gives them: `inputs.*` are empty strings when the event has no such input.
 */
export function refusal({ event, refType, skipMacosLinux, windowsShell }) {
  if (event !== "workflow_dispatch" || refType !== "tag") return null;
  const reasons = [];
  if (skipMacosLinux === "true") {
    reasons.push("skip_macos_linux is for Windows-only proof runs from a branch, never a release tag (a release builds all three systems)");
  }
  const shell = windowsShell || TAG_DEFAULT_SHELL;
  if (shell !== TAG_DEFAULT_SHELL) {
    reasons.push(`windows_shell=${shell} differs from the ${TAG_DEFAULT_SHELL} app a tag push builds`);
  }
  if (reasons.length === 0) return null;
  return `A manual run on a release tag is a release run and must build what the tag push builds: ${reasons.join("; ")}. Run it from a branch instead.`;
}

if (process.argv[1] && import.meta.url === new URL(`file://${process.argv[1]}`).href) {
  const reason = refusal({
    event: process.env.EVENT ?? "",
    refType: process.env.REF_TYPE ?? "",
    skipMacosLinux: process.env.SKIP_MACOS_LINUX ?? "",
    windowsShell: process.env.WINDOWS_SHELL ?? "",
  });
  if (reason) {
    console.log(`::error::${reason}`);
    process.exit(1);
  }
  console.log("The run's inputs build what its ref allows.");
}
