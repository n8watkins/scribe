// One page's capture of today's app (frame-capture.mjs), into <out>/<name>/,
// only when the page's own flag is given (a page captured at 125 percent is
// given its flag beside --only-history). A failure is tried once more in an
// emptied folder; a second failure is written to
// <out>/<name>/capture-failed.txt, which the page's -Look reports as failed
// checks (Today-Pictures in native/scripts/proof-kit.ps1) and which keeps
// the baseline job from caching the pictures, and it never stops the
// frame's or the other pages' captures (native/README.md, lesson 22).
//
// Gives "skipped", "captured", "captured on the second try" or "failed".
// Tested by capture-page.test.mjs.
import { mkdirSync, rmSync, writeFileSync } from "node:fs";
import path from "node:path";

export const FAILED_FILE = "capture-failed.txt";

export async function capturePage(out, name, flag, fn, log = console) {
  if (!flag) return "skipped";
  const dir = path.join(out, name);
  const errors = [];
  for (let attempt = 1; attempt <= 2; attempt++) {
    rmSync(dir, { recursive: true, force: true });
    mkdirSync(dir, { recursive: true });
    try {
      await fn(dir);
      if (errors.length === 0) return "captured";
      log.log(`::warning::today's ${name} page was captured on the second try; the first failed: ${String(errors[0]).split("\n")[0]}`);
      return "captured on the second try";
    } catch (error) {
      errors.push(error?.stack ?? String(error));
      log.error(`today's ${name} page could not be captured (try ${attempt} of 2): ${error?.stack ?? error}`);
    }
  }
  log.log(`::warning::today's ${name} page failed to capture twice: its look fails, and the baseline job does not cache these pictures`);
  writeFileSync(path.join(dir, FAILED_FILE), errors.map((e, i) => `try ${i + 1}: ${e}`).join("\n\n"));
  return "failed";
}
