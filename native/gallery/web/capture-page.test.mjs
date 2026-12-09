// node --test native/gallery/web/capture-page.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, mkdtempSync, readFileSync, readdirSync, writeFileSync, mkdirSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { capturePage, FAILED_FILE } from "./capture-page.mjs";

const quiet = { log: () => {}, error: () => {} };
const fresh = () => mkdtempSync(path.join(tmpdir(), "capture-page-"));

test("a page without its flag is not captured", async () => {
  const out = fresh();
  let ran = false;
  assert.equal(await capturePage(out, "words", false, async () => { ran = true; }, quiet), "skipped");
  assert.equal(ran, false);
  assert.equal(existsSync(path.join(out, "words")), false);
});

test("a clean capture leaves its pictures and no failure file", async () => {
  const out = fresh();
  const got = await capturePage(out, "history", true, async (dir) => writeFileSync(path.join(dir, "geometry.json"), "{}"), quiet);
  assert.equal(got, "captured");
  assert.deepEqual(readdirSync(path.join(out, "history")), ["geometry.json"]);
});

test("a stale failure file from an earlier capture is removed", async () => {
  const out = fresh();
  mkdirSync(path.join(out, "history"));
  writeFileSync(path.join(out, "history", FAILED_FILE), "old");
  await capturePage(out, "history", true, async (dir) => writeFileSync(path.join(dir, "geometry.json"), "{}"), quiet);
  assert.equal(existsSync(path.join(out, "history", FAILED_FILE)), false);
});

test("a page that fails once is tried again in an emptied folder and passes", async () => {
  const out = fresh();
  const said = [];
  let tries = 0;
  const got = await capturePage(out, "appearance", true, async (dir) => {
    tries++;
    writeFileSync(path.join(dir, `partial-${tries}.png`), "x");
    if (tries === 1) throw new Error("the page was 960 x 660 at 100%");
    writeFileSync(path.join(dir, "geometry.json"), "{}");
  }, { log: (m) => said.push(m), error: () => {} });
  assert.equal(got, "captured on the second try");
  assert.equal(tries, 2);
  assert.deepEqual(readdirSync(path.join(out, "appearance")).sort(), ["geometry.json", "partial-2.png"]);
  assert.ok(said.some((m) => m.startsWith("::warning::") && m.includes("second try") && m.includes("960 x 660")));
});

test("a page that fails twice writes both reasons and stops nothing else", async () => {
  const out = fresh();
  let tries = 0;
  const got = await capturePage(out, "appearance", true, async () => { tries++; throw new Error(`boom ${tries}`); }, quiet);
  assert.equal(got, "failed");
  assert.equal(tries, 2);
  const text = readFileSync(path.join(out, "appearance", FAILED_FILE), "utf8");
  assert.match(text, /try 1: Error: boom 1/);
  assert.match(text, /try 2: Error: boom 2/);
  // The next page's capture still runs.
  assert.equal(await capturePage(out, "history", true, async (dir) => writeFileSync(path.join(dir, "geometry.json"), "{}"), quiet), "captured");
});
