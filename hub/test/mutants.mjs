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
  // Signing in
  ["any redirect address signs in", "src/signin.ts", "redirects.length !== 1 || !redirectAllowed(redirects[0]!, settings.redirects)", "false"],
  ["two redirect addresses are fine", "src/signin.ts", "redirects.length !== 1 || ", ""],
  ["other websites may send the form", "src/signin.ts", 'request.headers.get("origin") !== url.origin', "false"],
  ["any password", "src/signin.ts", "!(await same(tidyPassword(typed), settings.password))", "false"],
  ["guesses are not limited", "src/signin.ts", "!taken.ok", "false as boolean"],
  ["no limit for one place", "src/signin.ts", "most: GUESSES.here", "most: 1000"],
  ["no limit for everywhere", "src/signin.ts", "most: GUESSES.everywhere", "most: 1000"],
  ["right passwords count too", "src/signin.ts", "await gate.giveBack(tries.map(({ key }) => key));", ""],
  ["a new password keeps the lockout", "src/signin.ts", 'await mark(settings.password, "guesses")', '"fixed-mark"'],
  ["saving is always allowed", "src/signin.ts", "...(mayAdd ? [ADD] : [])", "ADD"],
  ["one more guess than allowed", "src/gate.ts", "used >= most", "used > most"],
  ["a lockout never ends", "src/gate.ts", 'sql.exec("DELETE FROM tries WHERE ends <= ?", now);', ""],
  ["old password's access tokens stay good", "src/oauth.ts", "(await current(valid.props))", "true"],
  ["old password's refresh tokens stay good", "src/oauth.ts", "!(await current(props))", "false"],
  ["apps may register any address", "src/oauth.ts", "!uris.every((uri) => redirectAllowed(String(uri), settings.redirects))", "false"],
  ["any number of new apps", "src/oauth.ts", "!taken.ok", "false as boolean"],
  ["access tokens last a day", "src/oauth.ts", "accessTokenTTL: HOUR", "accessTokenTTL: DAY"],
  ["short passwords work", "src/settings.ts", "[...password].length < SHORTEST_PASSWORD", "false"],
  ["app names are HTML", "src/pages.ts", "return text.replace(/[&<>\"']/g, (sign) => `&#${sign.charCodeAt(0)};`);", "return text;"],
  ["the consent page may be framed", "src/pages.ts", "frame-ancestors 'none'", "frame-ancestors *"],
  // Browsers and devices
  ["old password's browsers stay signed in", "src/access.ts", "!(await same(row.password, await passwordOf(settings)))", "false"],
  ["a sign-in never gets old", "src/access.ts", "row.used < now - UNUSED || ", ""],
  ["a sign-in lasts forever when used", "src/access.ts", " || row.made < now - AT_MOST) return null", ") return null"],
  ["cookies can be read by scripts", "src/access.ts", "Max-Age=${AT_MOST / 1000}; Secure; HttpOnly;", "Max-Age=${AT_MOST / 1000}; Secure;"],
  ["sessions are stored as they are", "src/access.ts", ".bind(await hash(key), await passwordOf(settings), now, now)", ".bind(key, await passwordOf(settings), now, now)"],
  ["keys are stored as they are", "src/access.ts", ".bind(id, name, await hash(key), now, MOST_DEVICES)", ".bind(id, name, key, now, MOST_DEVICES)"],
  ["a removed device keeps its key", "src/access.ts", "UPDATE devices SET mark = NULL WHERE", "UPDATE devices SET name = name WHERE"],
  ["any number of devices", "src/access.ts", "WHERE mark IS NOT NULL) < ?", "WHERE mark IS NOT NULL) < 9 * ?"],
  // The page's questions
  ["other websites may act for the owner", "src/api.ts", 'changes && request.headers.get("origin") !== url.origin', "false"],
  ["no token is needed", "src/api.ts", 'changes && !(await same(request.headers.get("x-hub-token") ?? "", session.token))', "false"],
  ["transcriptions are erased without asking", "src/api.ts", "older > 0 && sure !== true", "false"],
  ["bodies that aren't JSON", "src/body.ts", '!/^application\\/json\\s*(;|$)/i.test(request.headers.get("content-type") ?? "")', "false"],
  ["bodies of any size", "src/body.ts", "size > most", "false"],
  ["answers may be kept in a cache", "src/body.ts", '"cache-control": "no-store",', ""],
  ["pages of other websites may ask", "src/app.ts", "!knownOrigin(request, origin, settings)", "false"],
  ["errors are logged whole", "src/app.ts", "error instanceof Error ? error.name", "error instanceof Error ? error.message"],
  // Entries
  ["sync without a key", "src/sync.ts", 'if (!device) return json({ error: "unknown_key" }, 401, { "www-authenticate": "Bearer" });', 'if (!device) return json({ results: [], changes: [], after: "", more: false, start_over: false });'],
  ["empty words delete", "src/entries.ts", 'if (!text) return { refused: "empty" };', "if (!text) return { id: data.id, removed: true };"],
  ["entries of any length", "src/entries.ts", "bytes(text) > LIMITS.text", "false"],
  ["deleted ids can come back", "src/store.ts", ": gone.has(change.id)", ": false"],
  ["a deletion isn't remembered", "src/store.ts", "`INSERT INTO removed (id, seq) VALUES (?, ${seq}) ON CONFLICT (id) DO NOTHING`", "`INSERT INTO removed (id, seq) SELECT ?, ${seq} WHERE 0`"],
  ["the last writer wins", "src/store.ts", "if (sent.base > has.rev || (sent.base === has.rev && !sent.again)) {", "if (sent.base >= 0) {"],
  ["old words come back as a copy", "src/store.ts", "has.mark === mark || older.includes(mark)", "has.mark === mark"],
  ["words sent again become a copy", "src/store.ts", "sent.again && sent.base < has.rev", "false"],
  ["two at the same moment overwrite each other", "src/store.ts", "if (plan.sure && first!.results.length === 0) again.push(change);", "if (false) again.push(change);"],
  ["a note becomes a transcription again", "src/store.ts", 'has.kind === "note" || sent.kind === "note" ? "note" : "dictation"', "has.kind"],
  ["a device gets its own changes back as if new", "src/store.ts", "const skip = own ?? { after: 0, upTo: 0 };", "const skip = { after: 0, upTo: after };"],
  ["the cursor runs ahead of what was sent", "src/store.ts", "after: `${state.hub}.${end}`, more: end < last", "after: `${state.hub}.${last}`, more: end < last"],
  ["another database's cursor is taken", "src/store.ts", "hub === state.hub && ", ""],
  ["the age limit doesn't hide", "src/store.ts", 'const cutoff = (keepDays: number, now: number) => (keepDays > 0', "const cutoff = (keepDays: number, now: number) => (keepDays > 9000"],
  ["the age limit takes notes", "src/store.ts", "SELECT n FROM entries WHERE kind = 'dictation' AND made < ? ORDER BY made LIMIT ?", "SELECT n FROM entries WHERE made < ? ORDER BY made LIMIT ?"],
  ["search syntax gets through", "src/store.ts", "`\"${words.replaceAll('\"', '\"\"')}\"`", "words"],
  // Filters
  ["a phrase in any order", "src/store.ts", "question.exact ? readPhrase(question.words) : readWords(question.words)", "readWords(question.words)"],
  ["the start of a word leaves an entry out", "src/store.ts", ".map(quoted);", ".map((word) => `${quoted(word)}*`);"],
  ["unwanted words must all be there", "src/store.ts", 'match.join(" OR ")', 'match.join(" AND ")'],
  ["unwanted words without spaces are forgotten", "src/store.ts", "if (unwanted.parts.length > 0) where(", "if (false) where("],
  ["what an assistant saved counts as the page's", "src/store.ts", "iif(e.saved_by IS NULL, e.writer, 'assistant')", "e.writer"],
  ["50 words are short", "src/store.ts", "e.word_count < ?", "e.word_count <= ?"],
  ["200 words aren't long", "src/store.ts", "e.word_count >= ?", "e.word_count > ?"],
  ["the oldest first goes back at a page's end", "src/store.ts", '[">", "ASC"]', '["<", "ASC"]'],
  ["same moments get lost at a page's end", "src/store.ts", "`(e.made, e.id) ${past} (?, ?)`, question.after.made, question.after.id", "`e.made ${past} ?`, question.after.made"],
  ["the last day isn't included", "src/store.ts", "Date.parse(`${question.to}T00:00:00Z`) + DAY", "Date.parse(`${question.to}T00:00:00Z`)"],
  ["days go by the clock in Greenwich", "src/store.ts", "e.made + coalesce(e.offset_minutes, 0) * 60000", "e.made"],
  ["a long phrase is cut short", "src/api.ts", " || (exact && words.length > MOST_WORDS)", ""],
  ["any source is asked for", "src/api.ts", " || (source && !SOURCE.test(source))", ""],
  ["a recording's times are taken unchecked", "src/api.ts", 'if (recorded === "bad") return problem(400, "not_valid");', ""],
  // Speech
  ["sound of any length", "src/hear.ts", "HEADER + 30 * RATE * 2", "HEADER + 300 * RATE * 2"],
  ["any kind of file is heard", "src/hear.ts", "if (!isWave(sound)) return", "if (false) return"],
  ["any type of body is heard", "src/hear.ts", '!/^audio\\/wav\\s*(;|$)/i.test(request.headers.get("content-type") ?? "")', "false"],
  ["silence is sent to the model", "src/hear.ts", "if (isSilent(", "if (false && isSilent("],
  ["quiet speech is taken for silence", "src/hear.ts", "10 ** (-55 / 20)", "10 ** (-40 / 20)"],
  ["words made up out of noise are kept", "src/hear.ts", "heard.transcription_info?.duration_after_vad === 0", "false"],
  ["used up looks like a failure", "src/hear.ts", "if (code === USED_UP)", "if (code === \"0\")"],
  ["no room looks like a failure", "src/hear.ts", "code === NO_ROOM || ", ""],
  ["what was heard is logged", "src/hear.ts", "return json({ text: heard.text.trim() });", "console.log(heard.text); return json({ text: heard.text.trim() });"],
  ["deleted words stay in the index", "migrations/0001_start.sql", "INSERT INTO words (words, rank) VALUES ('secure-delete', 1);", ""],
  // Assistants
  ["every app gets the tool for saving", "src/mcp.ts", "if (caller.mayAdd) {", "if (true) {"],
  ["tool errors are logged whole", "src/mcp.ts", "error instanceof Error ? error.name", "error instanceof Error ? error.message"],
  ["a cursor works for another question", "src/mcp.ts", " || parts.data[1] !== filter", ""],
  ["questions without end", "src/mcp.ts", "if (!taken.ok) return refuse(\"too_many\", `Too many questions", "if (false as boolean) return refuse(\"too_many\", `Too many questions"],
  ["notes without end", "src/mcp.ts", 'if (!taken.ok) return refuse("too_many", "That is enough', 'if (false as boolean) return refuse("too_many", "That is enough'],
  ["tool bodies of any size", "src/mcp.ts", "maxRequestBodySize: LIMITS.body,", ""],
];

/** Without `file`, the copy stays as it is. */
function run([name, file, from, to]) {
  const copy = mkdtempSync(join(tmpdir(), "scribe-hub-mutant-"));
  for (const part of ["src", "migrations", "test", "preview", "vitest.config.ts", "package.json", "tsconfig.json"]) {
    cpSync(join(here, part), join(copy, part), { recursive: true });
  }
  symlinkSync(join(here, "node_modules"), join(copy, "node_modules"));
  if (file) {
    const path = join(copy, file);
    const text = readFileSync(path, "utf8");
    if (text.split(from).length !== 2) throw new Error(`${name}: the code to change is not in ${file} exactly once`);
    writeFileSync(path, text.replace(from, () => to));
  }
  return new Promise((done) => {
    const tests = spawn(join(copy, "node_modules/.bin/vitest"), ["run"], { cwd: copy, env: { ...process.env, PWD: copy } });
    let output = "";
    tests.stdout.on("data", (part) => (output += part));
    tests.stderr.on("data", (part) => (output += part));
    tests.on("close", (code) => {
      rmSync(copy, { recursive: true });
      // It has to be a test that failed. A run that fell over proves nothing.
      const failed = /Tests\s+(\d+) failed/.exec(stripVTControlCharacters(output))?.[1];
      const first = /FAIL\s+(.+)/.exec(stripVTControlCharacters(output))?.[1];
      done({ name, noticed: code !== 0 && Boolean(failed), passed: code === 0, fell: code !== 0 && !failed, first, output });
    });
  });
}

// If the copy failed by itself, every change would look as if it was noticed.
const unchanged = await run(["nothing changed"]);
if (!unchanged.passed) {
  console.log(unchanged.output);
  throw new Error("the tests fail in an unchanged copy");
}

const waiting = [...MUTANTS];
const missed = [];
await Promise.all(
  Array.from({ length: AT_ONCE }, async () => {
    for (let mutant = waiting.shift(); mutant; mutant = waiting.shift()) {
      let outcome = await run(mutant);
      // On a busy machine the simulator now and then doesn't start.
      for (let tries = 0; outcome.fell && tries < 2; tries += 1) outcome = await run(mutant);
      const { name, noticed, first, output } = outcome;
      console.log(noticed ? `noticed: ${name} (${first})` : `MISSED: ${name}`);
      if (!noticed) missed.push([name, output.slice(-1500)]);
    }
  }),
);
for (const [name, output] of missed) console.log(`\n--- ${name}\n${output}`);
console.log(`\n${MUTANTS.length - missed.length} of ${MUTANTS.length} noticed`);
process.exit(missed.length === 0 ? 0 : 1);
