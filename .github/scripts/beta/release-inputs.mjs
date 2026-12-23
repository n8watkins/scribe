#!/usr/bin/env node
// The gate of release.yml for its inputs, before anything is built.
//
// Every run: the Windows app must be one of SHELLS. A push (a release tag, or
// its rehearsal branch) has no inputs and builds TAG_DEFAULT_SHELL. A manual
// run gets GitHub's default when nobody chose, and beta.yml always passes
// one, so a run of either kind without one is refused, not guessed.
//
// A manual run on a release tag is a release run (after the owner's approval
// it signs with the updater key and replaces the release's setup, checksums
// and latest.json), so it must build exactly what the tag push builds. It may
// not skip macOS and Linux (skip_macos_linux, for Windows-only proof runs from
// a branch) nor pick a Windows app other than the default one a tag push
// builds.
//
//   EVENT=workflow_dispatch REF_TYPE=tag SKIP_MACOS_LINUX=true WINDOWS_SHELL=native \
//     node .github/scripts/beta/release-inputs.mjs     # exits 1 with the reason

/** The apps the Windows setup can carry: the native shell (native/) and the Tauri app (app/). */
export const SHELLS = ["native", "tauri"];

/**
 * The Windows app a tag push and its rehearsal build. release.yml repeats it
 * in its `inputs.windows_shell || '...'` and both workflows in their input's
 * default: change them together (the tests compare them).
 */
export const TAG_DEFAULT_SHELL = "native";

/**
 * Why this run may not go on, or null when it may.
 * @param {{event: string, refType: string, skipMacosLinux: string, windowsShell: string}} run
 *   as GitHub gives them: `inputs.*` are empty strings when the event has no such input.
 */
export function refusal({ event, refType, skipMacosLinux, windowsShell }) {
  if (windowsShell && !SHELLS.includes(windowsShell)) {
    return `windows_shell=${windowsShell} is not a Windows app Scribe has: choose ${SHELLS.join(" or ")}.`;
  }
  if (!windowsShell && event !== "push") {
    return `No Windows app was chosen: set windows_shell to ${SHELLS.join(" or ")}.`;
  }
  if (event !== "workflow_dispatch" || refType !== "tag") return null;
  const reasons = [];
  if (skipMacosLinux === "true") {
    reasons.push("skip_macos_linux is for Windows-only proof runs from a branch, never a release tag (a release builds all three systems)");
  }
  if (windowsShell !== TAG_DEFAULT_SHELL) {
    reasons.push(`windows_shell=${windowsShell} differs from the ${TAG_DEFAULT_SHELL} app a tag push builds`);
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
