/**
 * Takes away one safeguard at a time, in a copy, and makes sure that the
 * tests notice. `npm run mutants` runs it.
 */
import { spawn } from "node:child_process";
import { cpSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { stripVTControlCharacters } from "node:util";

const here = join(import.meta.dirname, "..");
const AT_ONCE = 4;

const MUTANTS = [
  ["any redirect address signs in", "signin.ts", "redirects.length !== 1 || !redirectAllowed(redirects[0]!, settings.redirects)", "false"],
  ["two redirect addresses are fine", "signin.ts", "redirects.length !== 1 || ", ""],
  ["other websites may send the form", "signin.ts", 'request.headers.get("origin") !== url.origin', "false"],
  ["any password", "signin.ts", "!(await same(tidyPassword(await typedPassword(request)), settings.password))", "false"],
  ["guesses are not limited", "signin.ts", "!taken.ok", "false as boolean"],
  ["no limit for one place", "signin.ts", "most: GUESSES.here", "most: 1000"],
  ["no limit for everywhere", "signin.ts", "most: GUESSES.everywhere", "most: 1000"],
  ["right passwords count too", "signin.ts", "await gate.giveBack(tries.map(({ key }) => key));", ""],
  ["a new password keeps the lockout", "signin.ts", 'await mark(settings.password, "guesses")', '"fixed-mark"'],
  ["one more guess than allowed", "gate.ts", "used >= most", "used > most"],
  ["a lockout never ends", "gate.ts", 'sql.exec("DELETE FROM tries WHERE ends <= ?", now);', ""],
  ["old password's access tokens stay good", "oauth.ts", "(await current(valid.props))", "true"],
  ["old password's refresh tokens stay good", "oauth.ts", "!(await current(props))", "false"],
  ["any scope may read", "oauth.ts", "valid.scope?.includes(SCOPE)", "true"],
  ["apps may register any address", "oauth.ts", "!uris.every((uri) => redirectAllowed(String(uri), settings.redirects))", "false"],
  ["any number of new apps", "oauth.ts", "!taken.ok", "false as boolean"],
  ["access tokens last a day", "oauth.ts", "accessTokenTTL: HOUR", "accessTokenTTL: DAY"],
  ["pages of other websites may ask", "app.ts", "!knownOrigin(request, origin, settings)", "false"],
  ["errors are logged whole", "app.ts", "error instanceof Error ? error.name", "error instanceof Error ? error.message"],
  ["tool errors are logged whole", "mcp.ts", "error instanceof Error ? error.name", "error instanceof Error ? error.message"],
  ["dictations are always asked for", "mcp.ts", "!settings.shareDictations || ", ""],
  ["a careless store gives dictations away", "mcp.ts", "if (!kinds.includes(entry.kind)) continue;", ""],
  ["a cursor works for another question", "mcp.ts", "|| parts.data[1] !== filter", ""],
  ["bodies of any size", "mcp.ts", "maxRequestBodySize: LIMITS.body,", ""],
  ["removed notes come back", "memory-store.ts", "!this.removed.has(id)", "true"],
  ["app names are HTML", "pages.ts", "return text.replace(/[&<>\"']/g, (sign) => `&#${sign.charCodeAt(0)};`);", "return text;"],
  ["the page may be framed", "pages.ts", "frame-ancestors 'none'", "frame-ancestors *"],
  ["the example password works", "settings.ts", "!password || password === EXAMPLE_PASSWORD", "!password"],
  ["short passwords work", "settings.ts", "[...password].length < SHORTEST_PASSWORD", "false"],
];

function run([name, file, from, to]) {
  const copy = mkdtempSync(join(tmpdir(), "scribe-connector-mutant-"));
  for (const part of ["src", "test", "vitest.config.ts", "package.json", "tsconfig.json", ".dev.vars.example"]) {
    cpSync(join(here, part), join(copy, part), { recursive: true });
  }
  symlinkSync(join(here, "node_modules"), join(copy, "node_modules"));
  const path = join(copy, "src", file);
  const text = readFileSync(path, "utf8");
  if (text.split(from).length !== 2) throw new Error(`${name}: the code to change is not in ${file} exactly once`);
  writeFileSync(path, text.replace(from, () => to));
  return new Promise((done) => {
    const tests = spawn(join(copy, "node_modules/.bin/vitest"), ["run"], { cwd: copy, env: { ...process.env, PWD: copy } });
    let output = "";
    tests.stdout.on("data", (part) => (output += part));
    tests.stderr.on("data", (part) => (output += part));
    tests.on("close", (code) => {
      rmSync(copy, { recursive: true });
      // A run that fell over proves nothing: it has to be a test that failed.
      const failed = /Tests\s+(\d+) failed/.exec(stripVTControlCharacters(output))?.[1];
      done({ name, noticed: code !== 0 && Boolean(failed), failed, output });
    });
  });
}

const waiting = [...MUTANTS];
const missed = [];
await Promise.all(
  Array.from({ length: AT_ONCE }, async () => {
    for (let mutant = waiting.shift(); mutant; mutant = waiting.shift()) {
      const { name, noticed, failed, output } = await run(mutant);
      console.log(noticed ? `noticed (${failed} failed): ${name}` : `MISSED: ${name}`);
      if (!noticed) missed.push([name, output.slice(-1500)]);
    }
  }),
);
for (const [name, output] of missed) console.log(`\n--- ${name}\n${output}`);
console.log(`\n${MUTANTS.length - missed.length} of ${MUTANTS.length} noticed`);
process.exit(missed.length === 0 ? 0 : 1);
