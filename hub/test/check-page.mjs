// Uses the page in a real browser, against the Worker on this PC, with 2,000
// made-up entries. Nothing of it touches Cloudflare.
//
//   npm run check-page -- [folder for the pictures]
//
// The browser is the installed Chrome, or the one in CHROME_PATH.
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { randomBytes } from "node:crypto";
import { mkdir, mkdtemp, readFile, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { chromium } from "playwright-core";
import { buildPreview } from "../preview/build.mjs";
import { DEVICES, madeUp } from "../preview/made-up.js";

const hub = join(import.meta.dirname, "..");
const port = Number(process.env.PORT ?? 47700);
const origin = `http://localhost:${port}`;
const pictures = process.argv[2] ? resolve(process.argv[2]) : null;
const state = await mkdtemp(join(tmpdir(), "scribe-hub-check-"));
const password = randomBytes(18).toString("base64url");
const wrangler = join(hub, "node_modules", ".bin", "wrangler");
const quiet = { ...process.env, WRANGLER_SEND_METRICS: "false", CI: "1" };

if (pictures) await mkdir(pictures, { recursive: true });

const problems = [];
const check = (what, ok, more = "") => {
  if (!ok) problems.push(`${what} ${more}`.trim());
};
const step = (words) => console.log(`- ${words}`);

// ---- The Worker, with entries sent as devices send them ----

const migrated = spawnSync(wrangler, ["d1", "migrations", "apply", "DB", "--local", "--persist-to", state], { cwd: hub, env: quiet, encoding: "utf8" });
assert.equal(migrated.status, 0, migrated.stderr + migrated.stdout);
const server = spawn(wrangler, ["dev", "--port", String(port), "--inspector-port", String(port + 1), "--persist-to", state, "--var", `HUB_PASSWORD:${password}`], {
  cwd: hub,
  env: quiet,
  detached: true,
  stdio: ["ignore", "pipe", "pipe"],
});
let output = "";
for (const stream of [server.stdout, server.stderr]) stream.on("data", (part) => (output += part));
/** Wrangler has children of its own. Only this group is stopped. */
const stop = () => {
  try {
    process.kill(-server.pid, "SIGTERM");
  } catch {
    // Gone already.
  }
};
process.on("exit", stop);

async function untilReady() {
  const end = Date.now() + 60_000;
  while (Date.now() < end) {
    if (server.exitCode !== null) break;
    try {
      if ((await fetch(`${origin}/api/start`)).status === 401) return;
    } catch {
      // Not listening yet.
    }
    await new Promise((done) => setTimeout(done, 250));
  }
  throw new Error(`the Worker didn't start:\n${output}`);
}

const NASTY = `<img src=x onerror="window.pwned=1"><script>window.pwned=1</script> </textarea> & "quotes" zebracorn`;

async function fill() {
  const sent = await fetch(`${origin}/api/sign-in`, { method: "POST", headers: { origin, "content-type": "application/json" }, body: JSON.stringify({ password }) });
  assert.equal(sent.status, 200, await sent.text());
  const cookie = sent.headers.get("set-cookie").split(";")[0];
  const { token } = await (await fetch(`${origin}/api/start`, { headers: { cookie } })).json();
  const keys = [];
  for (const name of DEVICES) {
    const made = await fetch(`${origin}/api/devices`, { method: "POST", headers: { origin, cookie, "x-hub-token": token, "content-type": "application/json" }, body: JSON.stringify({ name }) });
    keys.push((await made.json()).key);
  }
  const sync = async (device, body) => {
    const response = await fetch(`${origin}/sync/v1`, { method: "POST", headers: { authorization: `Bearer ${keys[device]}`, "content-type": "application/json" }, body: JSON.stringify(body) });
    assert.equal(response.status, 200);
    return response.json();
  };
  const offset = -new Date().getTimezoneOffset();
  const wire = ({ id, kind, text, summary, made }) => ({ id, base: 0, kind, text, ...(summary && { summary }), made: new Date(made).toISOString(), offset });
  const all = madeUp(Date.now());
  for (const device of [0, 1]) {
    const own = all.filter((one) => one.device === device);
    for (let at = 0; at < own.length; at += 50) {
      const { results } = await sync(device, { after: null, send: own.slice(at, at + 50).map(wire) });
      assert.ok(results.every(({ result }) => result === "saved"));
    }
  }
  await sync(0, { send: [wire({ id: "tx_nasty", kind: "note", text: NASTY, summary: NASTY, made: Date.now() - 9 * 60_000 })] });
  // Changed on two devices at once.
  const garden = all.find(({ text }) => text.startsWith("Garden"));
  await sync(0, { send: [{ ...wire({ ...garden, text: `${garden.text} Water it on Sunday.` }), base: 1 }] });
  await sync(1, { send: [{ ...wire({ ...garden, text: `${garden.text} Ask about seeds.` }), base: 1 }] });
  return all.length + 2;
}

// ---- The browser ----

const axe = await readFile(createRequire(import.meta.url).resolve("axe-core/axe.min.js"), "utf8");

/** Whatever the browser complains about is a problem. */
function listen(page, expected = []) {
  page.on("pageerror", (error) => problems.push(`script error: ${error.message}`));
  page.on("console", (message) => {
    const text = message.text();
    if (["error", "warning"].includes(message.type()) && !expected.some((one) => text.includes(one))) problems.push(`the browser said: ${text}`);
  });
}

/** What must hold for every view. */
async function look(page, name) {
  await page.evaluate(() => Promise.allSettled([document.fonts.ready, ...document.getAnimations().map(({ finished }) => finished)]));
  const found = await page.evaluate(() => {
    const width = document.documentElement.clientWidth;
    const shown = (element) => element.checkVisibility({ visibilityProperty: true, opacityProperty: true });
    const inside = [...document.querySelectorAll("body *")].filter((element) => shown(element) && !element.closest(".hidden, .sprite, .offscreen, svg"));
    const phone = innerWidth < 900;
    const rowsOf = (node) => {
      const range = document.createRange();
      range.selectNodeContents(node);
      return new Set([...range.getClientRects()].map(({ top }) => Math.round(top))).size;
    };
    return {
      scrolls: document.documentElement.scrollWidth - width,
      over: inside
        .filter((element) => {
          const box = element.getBoundingClientRect();
          return box.width > 0 && (box.right > width + 0.5 || box.left < -0.5);
        })
        .map((element) => `${element.tagName}.${element.className}`)
        .slice(0, 5),
      // Words that are cut off without a sign of it.
      cut: inside
        .filter((element) => element.matches("button, .button, h1, h2, .tag, .label, .switch a, .count") && element.scrollWidth > element.clientWidth + 1 && getComputedStyle(element).display !== "inline")
        .map((element) => element.textContent)
        .slice(0, 5),
      broken: inside
        .filter((element) => element.matches(".button, .switch a, .tag, .count, .day") && element.getBoundingClientRect().height > 60)
        .concat(inside.filter((element) => element.matches(".switch a, .button, .count, .tag") && [...element.childNodes].some((node) => node.nodeType === 3 && rowsOf(node) > 1)))
        .map((element) => element.textContent)
        .slice(0, 5),
      small: inside
        .filter((element) => element.matches("button, .button, input:not([type=radio], [type=checkbox]), .switch a, .choice label, .tick"))
        .filter((element) => element.getBoundingClientRect().height < (phone ? 40 : 30) || element.getBoundingClientRect().width < (phone ? 40 : 30))
        .map((element) => element.textContent || element.id)
        .slice(0, 5),
    };
  });
  check(`${name}: scrolls sideways`, found.scrolls <= 0, `by ${found.scrolls}px`);
  check(`${name}: sticks out`, found.over.length === 0, found.over.join(", "));
  check(`${name}: cut off`, found.cut.length === 0, found.cut.join(", "));
  check(`${name}: goes over two lines`, found.broken.length === 0, found.broken.join(", "));
  check(`${name}: too small to press`, found.small.length === 0, found.small.join(", "));
  if (pictures) await page.screenshot({ path: join(pictures, `${name}.png`) });
}

async function readable(page, name) {
  await page.evaluate(axe);
  const { violations } = await page.evaluate(() => window.axe.run(document, { runOnly: ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa", "best-practice"] }));
  for (const { id, nodes } of violations) problems.push(`${name}: ${id}: ${nodes.map(({ target, failureSummary }) => `${target} ${failureSummary.split("\n").slice(1, 2)}`).slice(0, 3).join(" | ")}`);
}

// It can reach this PC only: a redirect to the internet must not get there.
const alone = "--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE localhost";
const browser = await chromium
  .launch({ headless: true, args: ["--mute-audio", alone], ...(process.env.CHROME_PATH ? { executablePath: process.env.CHROME_PATH } : { channel: "chrome" }) })
  .catch((error) => {
    stop();
    throw error;
  });

const row = (page, text) => page.locator("a.row", { hasText: text }).first();
const settled = (page) => page.waitForFunction(() => !document.querySelector('[aria-busy="true"]') && !document.querySelector(".waiting"));

/** Every view, at one size and in one look. */
async function walk(width, height, colorScheme) {
  const context = await browser.newContext({ viewport: { width, height }, colorScheme, hasTouch: width < 900, isMobile: width < 900, deviceScaleFactor: width < 900 ? 2 : 1, bypassCSP: true });
  // Phones have it, this browser doesn't: the button needs its room too.
  await context.addInitScript(() => (navigator.share ??= async () => undefined));
  const page = await context.newPage();
  // The first question without a cookie, and the last ones after signing out.
  listen(page, ["401"]);
  const at = `${width}-${colorScheme}`;

  await page.goto(origin);
  await page.getByRole("button", { name: "Sign in" }).waitFor();
  await look(page, `${at}-1-sign-in`);
  await readable(page, `${at} sign-in`);
  await page.getByLabel("Hub password").fill(password);
  await page.keyboard.press("Enter");
  await row(page, "framing shop").waitFor();
  await settled(page);
  await look(page, `${at}-2-notes`);
  await readable(page, `${at} notes`);

  await page.getByRole("link", { name: /^Transcriptions/ }).click();
  await row(page, "Maya").waitFor();
  await settled(page);
  await look(page, `${at}-3-transcriptions`);
  await row(page, "example.com").scrollIntoViewIfNeeded();
  await look(page, `${at}-4-long-address`);

  await page.getByRole("link", { name: /^Notes/ }).click();
  await row(page, "framing shop").waitFor();
  await page.getByRole("searchbox").fill("gar bean");
  await page.locator("mark").first().waitFor();
  await settled(page);
  await look(page, `${at}-5-search`);
  await readable(page, `${at} search`);
  await page.getByRole("searchbox").fill("nothinglikethis");
  await page.getByText("Nothing found").waitFor();
  await look(page, `${at}-6-nothing-found`);
  await page.getByRole("searchbox").fill("");
  await row(page, "Ideas for the workshop").click();
  await page.getByRole("heading", { name: "Summary" }).waitFor();
  await look(page, `${at}-7-note`);
  await readable(page, `${at} note`);

  await page.getByRole("button", { name: "Delete" }).click();
  await page.getByRole("dialog").waitFor();
  await look(page, `${at}-8-question`);
  await readable(page, `${at} question`);
  await page.getByRole("button", { name: "Cancel" }).click();
  await page.getByRole("link", { name: "Edit" }).click();
  await page.getByRole("textbox", { name: "Text" }).waitFor();
  await look(page, `${at}-9-edit`);
  await readable(page, `${at} edit`);
  await page.getByRole("button", { name: "Cancel" }).click();
  await page.getByRole("heading", { name: "Summary" }).waitFor();

  await page.goto(`${origin}/#/entry/tx_first_7`);
  await page.reload();
  await page.getByText("Water it on Sunday").last().waitFor();
  await page.goto(`${origin}/#/settings`);
  await page.getByRole("heading", { name: "Devices" }).waitFor();
  await look(page, `${at}-10-settings`);
  await readable(page, `${at} settings`);
  await page.getByRole("heading", { name: "Sign out" }).scrollIntoViewIfNeeded();
  await look(page, `${at}-11-settings-end`);
  await context.close();
}

/** A phone, with the page's own rules on: what a person does in a day. */
async function use() {
  const context = await browser.newContext({ viewport: { width: 390, height: 844 }, colorScheme: "dark", hasTouch: true, isMobile: true, deviceScaleFactor: 2, permissions: ["clipboard-read", "clipboard-write"] });
  const page = await context.newPage();
  listen(page, ["401", "404"]);
  await page.goto(origin);
  await page.getByLabel("Hub password").fill("not this one");
  await page.getByRole("button", { name: "Sign in" }).click();
  await page.getByText("That isn't the hub's password.").waitFor();
  await page.getByLabel("Hub password").fill(password);
  await page.getByRole("button", { name: "Sign in" }).click();
  await row(page, "framing shop").waitFor();

  step("escaping");
  await row(page, "zebracorn").click();
  await page.getByRole("heading", { level: 1 }).waitFor();
  check("a nasty note isn't shown to the letter", (await page.locator("article > .text").textContent()) === NASTY);
  check("a nasty note became HTML", (await page.locator("article img, article script").count()) === 0);
  await page.getByRole("link", { name: "Edit" }).click();
  check("a nasty note isn't edited to the letter", (await page.getByRole("textbox", { name: "Text" }).inputValue()) === NASTY);
  await page.getByRole("button", { name: "Cancel" }).click();
  await page.getByRole("button", { name: "Back to the list" }).click();
  await page.getByRole("searchbox").fill("zebracorn");
  await page.locator("mark").first().waitFor();
  check("a found nasty note became HTML", (await page.locator(".rows img, .rows script").count()) === 0);
  await page.getByRole("searchbox").fill("");
  await row(page, "framing shop").waitFor();
  check("a nasty note ran", (await page.evaluate(() => window.pwned)) === undefined);

  step("more than one page of entries, and back to the same place");
  await page.getByRole("link", { name: /^Transcriptions/ }).click();
  await row(page, "Maya").waitFor();
  for (let i = 0; i < 4; i += 1) {
    const before = await page.locator("a.row").count();
    await page.evaluate(() => scrollTo(0, document.body.scrollHeight));
    await page.waitForFunction((had) => document.querySelectorAll("a.row").length > had, before);
    await settled(page);
  }
  const target = page.locator("a.row").nth(70);
  await target.scrollIntoViewIfNeeded();
  const place = await page.evaluate(() => scrollY);
  const id = await target.getAttribute("data-id");
  await target.click();
  await page.getByRole("button", { name: "Copy" }).waitFor();
  await page.goBack();
  await page.waitForFunction((one) => document.activeElement?.getAttribute("data-id") === one, id);
  check("the list jumped", Math.abs((await page.evaluate(() => scrollY)) - place) < 3);

  step("copy, keep as note");
  await page.evaluate(() => scrollTo(0, 0));
  await row(page, "Rename the export button").click();
  await page.getByRole("button", { name: "Copy" }).click();
  await page.getByText("Copied").waitFor();
  check("copied something else", (await page.evaluate(() => navigator.clipboard.readText())).startsWith("Rename the export button"));
  await page.getByRole("button", { name: "Keep as note" }).click();
  await page.getByText("Now in your notes").waitFor();
  check("still offers to keep it", (await page.getByRole("button", { name: "Keep as note" }).count()) === 0);

  step("write, lose the page, go on, save, change, delete");
  await page.goto(`${origin}/#/notes`);
  await page.getByRole("link", { name: "New note" }).click();
  const field = page.getByRole("textbox", { name: "Text" });
  await field.fill("Written on the phone.");
  await page.reload();
  check("the draft is gone after loading again", (await field.inputValue()) === "Written on the phone.");
  await page.route("**/api/entries/**", (route) => route.abort());
  await page.getByRole("button", { name: "Save" }).click();
  await page.getByText("No connection to your hub").waitFor();
  check("the words are gone after a failure", (await field.inputValue()) === "Written on the phone.");
  problems.splice(0, problems.length, ...problems.filter((one) => !one.includes("ERR_FAILED")));
  await page.unroute("**/api/entries/**");
  await page.getByRole("button", { name: "Save" }).click();
  await page.getByText("Saved", { exact: true }).waitFor();
  await page.getByRole("link", { name: "Edit" }).click();
  await field.fill("Written and changed on the phone.");
  await page.getByRole("button", { name: "Save" }).click();
  await page.locator("article > .text", { hasText: "Written and changed" }).waitFor();
  await page.getByRole("button", { name: "Delete" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Delete" }).click();
  await page.getByText("Deleted", { exact: true }).waitFor();
  await row(page, "framing shop").waitFor();
  check("a deleted note is still listed", (await row(page, "Written and changed").count()) === 0);

  step("a note changed elsewhere meanwhile");
  await row(page, "The song from the cafe").click();
  await page.getByRole("link", { name: "Edit" }).click();
  await field.fill("The song from the cafe, my version.");
  await page.evaluate(async () => {
    const { token } = await (await fetch("/api/start")).json();
    await fetch("/api/entries/tx_first_5", { method: "PUT", headers: { "content-type": "application/json", "x-hub-token": token }, body: JSON.stringify({ base: 1, kind: "note", text: "The song, changed elsewhere.", offset: 0 }) });
  });
  await page.getByRole("button", { name: "Save" }).click();
  await page.getByText("Both versions are kept").first().waitFor();
  await page.getByRole("link", { name: "Open the other one" }).click();
  await page.locator("article > .text", { hasText: "changed elsewhere" }).waitFor();

  step("devices and the age limit");
  await page.goto(`${origin}/#/settings`);
  await page.getByLabel("Name of the new device").fill("Laptop");
  await page.getByRole("button", { name: "Add device" }).click();
  await page.getByRole("heading", { name: "Connect Laptop" }).waitFor();
  await look(page, "390-dark-12-new-key");
  const key = await page.locator(".new-key code").last().textContent();
  assert.match(key, /^scribe_hub_[\w-]{43}$/);
  const works = async () => (await fetch(`${origin}/sync/v1`, { method: "POST", headers: { authorization: `Bearer ${key}`, "content-type": "application/json" }, body: "{}" })).status;
  assert.equal(await works(), 200);
  await page.getByRole("button", { name: "Rename Laptop" }).click();
  await page.getByLabel("Device name").fill("Old laptop");
  await page.keyboard.press("Enter");
  await page.getByRole("button", { name: "Remove Old laptop" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Remove" }).click();
  await page.getByText("Old laptop removed").waitFor();
  assert.equal(await works(), 401);
  await page.getByRole("radio", { name: "30 days" }).click();
  await page.getByRole("dialog").waitFor();
  await look(page, "390-dark-13-erase-question");
  await page.keyboard.press("Escape");
  await page.waitForFunction(() => document.querySelector('input[name="keep"][value="0"]').checked);
  await page.getByRole("radio", { name: "Light" }).click();
  await look(page, "390-dark-14-turned-light");
  await page.reload();
  check("the chosen look is forgotten", (await page.evaluate(() => document.documentElement.dataset.theme)) === "light");

  step("signing out");
  await page.getByRole("button", { name: "Sign out", exact: true }).click();
  await page.getByLabel("Hub password").waitFor();
  check("entries are left after signing out", !(await page.content()).includes("framing shop"));
  await page.goBack().catch(() => undefined);
  await page.getByLabel("Hub password").waitFor();
  await context.close();
}

/** Without a mouse. */
async function keyboard() {
  step("keyboard only");
  const context = await browser.newContext({ viewport: { width: 1280, height: 800 }, colorScheme: "light" });
  const page = await context.newPage();
  listen(page, ["401"]);
  const press = (key) => page.keyboard.press(key);
  const focused = () =>
    page.evaluate(() => {
      const element = document.activeElement;
      return element && element !== document.body ? (element.getAttribute("aria-label") ?? element.textContent ?? "") : "";
    });
  await page.goto(origin);
  await page.getByLabel("Hub password").waitFor();
  await page.keyboard.type(password);
  await press("Enter");
  await row(page, "framing shop").waitFor();
  const tabTo = async (words) => {
    for (let i = 0; i < 40; i += 1) {
      await press("Tab");
      if ((await focused()).includes(words)) {
        const ring = await page.evaluate(() => getComputedStyle(document.activeElement).outlineStyle);
        check(`no focus ring on ${words}`, ring !== "none");
        return;
      }
    }
    throw new Error(`the Tab key never gets to ${words}`);
  };
  await tabTo("framing shop");
  await press("Enter");
  await page.locator("article h1").waitFor();
  check("focus isn't on the opened entry", (await page.evaluate(() => document.activeElement?.tagName)) === "H1", await focused());
  // The buttons are above the words that have the focus now.
  while (!(await focused()).includes("Delete")) await press("Shift+Tab");
  await press("Enter");
  await page.getByRole("dialog").waitFor();
  check("a question doesn't start on Cancel", (await focused()) === "Cancel", await focused());
  await press("Escape");
  await page.getByRole("dialog").waitFor({ state: "detached" });
  check("focus is lost after a question", (await focused()) === "Delete", await focused());
  await look(page, "1280-light-15-keyboard");
  await context.close();
}

/** Where an assistant is let in: written by the Worker, not by the page. */
async function consent() {
  step("letting an assistant in");
  const back = "https://claude.ai/api/mcp/auth_callback";
  const registered = await fetch(`${origin}/oauth/register`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ client_name: "Test assistant", redirect_uris: [back], token_endpoint_auth_method: "none" }) });
  assert.equal(registered.status, 201, await registered.clone().text());
  const { client_id } = await registered.json();
  const query = new URLSearchParams({ response_type: "code", client_id, redirect_uri: back, scope: "notes:read notes:add", state: "s", code_challenge: randomBytes(32).toString("base64url"), code_challenge_method: "S256", resource: `${origin}/mcp` });
  for (const [width, colorScheme] of [[360, "dark"], [390, "light"], [1280, "dark"]]) {
    const context = await browser.newContext({ viewport: { width, height: width < 900 ? 740 : 800 }, colorScheme, isMobile: width < 900, hasTouch: width < 900 });
    const page = await context.newPage();
    listen(page, ["401"]);
    await page.goto(`${origin}/authorize?${query}`);
    await page.getByRole("heading", { name: "Let this app read your notes?" }).waitFor();
    await look(page, `${width}-${colorScheme}-16-let-in`);
    await page.getByLabel("Hub password").fill("not this one");
    await page.getByRole("button", { name: "Allow" }).click();
    await page.getByRole("alert").waitFor();
    if (width === 390) await look(page, `${width}-${colorScheme}-17-let-in-wrong`);
    if (width === 1280) {
      await page.getByLabel("Hub password").fill(password);
      // That the browser asks at all shows that the page's rules let it.
      const [asked] = await Promise.all([page.waitForRequest((request) => request.url().startsWith(back)), page.getByRole("button", { name: "Allow" }).click()]);
      check("no code for the assistant", new URL(asked.url()).searchParams.has("code"));
    }
    await context.close();
  }
}

/** The rules that the browser is given, and that they hold. */
async function rules() {
  step("the browser's rules");
  const response = await fetch(origin);
  const policy = response.headers.get("content-security-policy") ?? "";
  for (const rule of ["default-src 'none'", "script-src 'self'", "frame-ancestors 'none'", "require-trusted-types-for 'script'"]) check("the page's rules miss", policy.includes(rule), rule);
  check("the page can be framed", response.headers.get("x-frame-options") === "DENY");
  check("the headers are readable as a file", (await fetch(`${origin}/_headers`)).status !== 200);
  const context = await browser.newContext();
  const page = await context.newPage();
  await page.goto(origin);
  const allowed = await page.evaluate(async () => {
    const tries = {
      html: () => (document.body.innerHTML = "<b>x</b>"),
      code: () => new Function("return 1")(),
    };
    // Later, because the rules don't hold inside of `evaluate` itself.
    await new Promise((done) => setTimeout(done, 0));
    return Object.entries(tries)
      .filter(([, attempt]) => {
        try {
          attempt();
          return true;
        } catch {
          return false;
        }
      })
      .map(([name]) => name);
  });
  check("the browser lets a script write", allowed.length === 0, allowed.join(", "));
  await context.close();
}

/** The one file that needs no server. */
async function preview() {
  step("the preview file");
  const { writeFile } = await import("node:fs/promises");
  const file = join(state, "preview.html");
  await writeFile(file, await buildPreview());
  const context = await browser.newContext({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true, colorScheme: "dark" });
  const page = await context.newPage();
  listen(page);
  page.on("request", (request) => {
    if (/^https?:/.test(request.url())) problems.push(`the preview asked for ${request.url()}`);
  });
  await page.goto(pathToFileURL(file).href);
  await row(page, "framing shop").waitFor();
  await look(page, "390-dark-18-preview");
  await row(page, "Packing list").click();
  await page.getByText("Saved by Claude").last().waitFor();
  await page.getByRole("button", { name: "Back to the list" }).click();
  await row(page, "framing shop").waitFor();
  await context.close();
}

try {
  await untilReady();
  step(`${await fill()} entries sent`);
  for (const [width, height] of [[360, 740], [390, 844], [768, 1024], [1280, 800]]) {
    for (const look of ["dark", "light"]) {
      step(`${width}px, ${look}`);
      await walk(width, height, look);
    }
  }
  await use();
  await keyboard();
  await consent();
  await rules();
  await preview();
  check("the Worker logged an error", !/\[ERROR\]|request failed|tool failed/.test(output), output.slice(-2000));
} catch (error) {
  problems.push(String(error?.stack ?? error));
} finally {
  await browser.close();
  stop();
  await rm(state, { recursive: true, force: true, maxRetries: 5 });
}
if (problems.length > 0) {
  console.error(`\n${problems.length} problems:\n${[...new Set(problems)].map((one) => `  ${one}`).join("\n")}`);
  process.exitCode = 1;
} else {
  console.log("The page works.");
}
