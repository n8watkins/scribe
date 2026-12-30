import { env } from "cloudflare:workers";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { CLAUDE_REDIRECT } from "../src/settings";
import { GUESSES } from "../src/signin";
import { apply } from "../src/store";
import { ask, authorizePath, Browser, call, CLAUDE, db, emptyHub, note, ORIGIN, OTHER_PASSWORD, PASSWORD, pkce, playInternet, run, sendPassword, signedIn, token, type Tokens } from "./helpers";

const MINUTE = 60_000;
const swapCase = (text: string) => text.replace(/[a-z]/gi, (sign) => (sign < "a" ? sign.toLowerCase() : sign.toUpperCase()));
let internet: ReturnType<typeof playInternet>;

beforeEach(async () => {
  await emptyHub();
  await apply(db, [note("tx_1", "Buy oat milk.")], "page", Date.now());
  internet = playInternet();
  // A day later for each test, so that no test uses up another one's tries.
  vi.useFakeTimers({ toFake: ["Date"], now: Date.now() + 25 * 60 * MINUTE });
});
afterEach(() => {
  vi.restoreAllMocks();
});

describe("signing in", () => {
  it("goes from a refusal to the notes, as Claude does it", async () => {
    const app = run();

    const refused = await ask(app, null, "tools/list");
    expect(refused.status).toBe(401);
    const challenge = refused.headers.get("www-authenticate")!;
    expect(challenge).toContain("notes:read notes:add");
    const metadataUrl = /resource_metadata="([^"]+)"/.exec(challenge)![1]!;
    const metadata = (await (await app(metadataUrl)).json()) as { resource: string; authorization_servers: string[] };
    expect(metadata).toMatchObject({ resource: `${ORIGIN}/mcp`, authorization_servers: [ORIGIN] });

    const server = await (await app("/.well-known/oauth-authorization-server")).json();
    expect(server).toMatchObject({
      issuer: ORIGIN,
      authorization_endpoint: `${ORIGIN}/authorize`,
      token_endpoint: `${ORIGIN}/oauth/token`,
      client_id_metadata_document_supported: true,
      code_challenge_methods_supported: ["S256"],
    });
    expect((server as { token_endpoint_auth_methods_supported: string[] }).token_endpoint_auth_methods_supported).toContain("none");
    expect((server as { scopes_supported: string[] }).scopes_supported).toEqual(["notes:read", "notes:add", "offline_access"]);

    const { verifier, challenge: code_challenge } = await pkce();
    const path = authorizePath(code_challenge);
    const page = await app(path);
    expect(page.status).toBe(200);
    const text = await page.text();
    expect(text).toContain("Claude (claude.ai)");
    expect(text).toContain("<dd>All your notes and transcriptions</dd>");
    expect(page.headers.get("content-security-policy")).toContain("frame-ancestors 'none'");
    expect(page.headers.get("content-security-policy")).toContain("form-action 'self' https://claude.ai;");
    expect(page.headers.get("cache-control")).toBe("no-store");

    const back = await sendPassword(app, path, PASSWORD);
    expect(back.status).toBe(302);
    const location = new URL(back.headers.get("location")!);
    expect(location.origin + location.pathname).toBe(CLAUDE_REDIRECT);
    expect(location.searchParams.get("state")).toBe("state-1");

    const code = location.searchParams.get("code")!;
    const fields = { grant_type: "authorization_code", code, redirect_uri: CLAUDE_REDIRECT };
    const tokens = (await (await token(app, { ...fields, code_verifier: verifier })).json()) as Tokens;
    expect(tokens.expires_in).toBe(3600);
    expect(tokens.refresh_token).toBeTruthy();

    const found = await call(app, tokens.access_token, "search_notes", { words: "milk" });
    expect(found.value.entries).toHaveLength(1);
  });

  it("needs the right PKCE verifier, and takes a code only once", async () => {
    const app = run();
    const { verifier, challenge } = await pkce();
    const getCode = async () => new URL((await sendPassword(app, authorizePath(challenge), PASSWORD)).headers.get("location")!).searchParams.get("code")!;
    const swap = async (code: string, code_verifier: string) =>
      (await token(app, { grant_type: "authorization_code", code, code_verifier, redirect_uri: CLAUDE_REDIRECT })).status;
    expect(await swap(await getCode(), (await pkce()).verifier)).toBe(400);
    const code = await getCode();
    expect(await swap(code, verifier)).toBe(200);
    expect(await swap(code, verifier)).toBe(400);
  });

  it("refuses an app that asks without PKCE, or with the weak kind", async () => {
    const app = run();
    const { challenge } = await pkce();
    for (const more of [{ code_challenge: null, code_challenge_method: null }, { code_challenge_method: "plain" }]) {
      const response = await sendPassword(app, authorizePath(challenge, more), PASSWORD);
      expect(response.status).toBe(400);
      expect(response.headers.get("location")).toBeNull();
    }
  });

  it("refuses a wrong password, and keeps nothing about it", async () => {
    const app = run();
    const before = (await env.OAUTH_KV.list({ prefix: "grant:" })).keys.length;
    const { challenge } = await pkce();
    for (const password of ["", "wrong", swapCase(PASSWORD), `${PASSWORD}x`, PASSWORD.slice(0, -1)]) {
      const response = await sendPassword(app, authorizePath(challenge), password, { "cf-connecting-ip": `198.51.100.${password.length}` });
      expect(response.status).toBe(401);
      expect(response.headers.get("location")).toBeNull();
      const text = await response.text();
      expect(text).toContain("isn&#39;t the hub&#39;s password");
      if (password) expect(text).not.toContain(password);
    }
    expect((await env.OAUTH_KV.list({ prefix: "grant:" })).keys).toHaveLength(before);
  });

  it("takes a password that was copied with a line break", async () => {
    const { challenge } = await pkce();
    expect((await sendPassword(run(), authorizePath(challenge), ` ${PASSWORD}\n`)).status).toBe(302);
  });

  it("sends nobody to an address that isn't Claude's, and asks nobody about it", async () => {
    const app = run();
    const { challenge } = await pkce();
    for (const redirect_uri of ["https://evil.example/back", "http://localhost/callback", null]) {
      for (const send of [() => app(authorizePath(challenge, { redirect_uri })), () => sendPassword(app, authorizePath(challenge, { redirect_uri }), PASSWORD)]) {
        const response = await send();
        expect(response.status).toBe(400);
        expect(response.headers.get("location")).toBeNull();
      }
    }
    // Two of them, of which either could be the one that counts.
    const twice = `${authorizePath(challenge)}&redirect_uri=${encodeURIComponent("https://evil.example/back")}`;
    expect((await app(twice)).status).toBe(400);
    expect(internet).not.toHaveBeenCalled();
  });

  it("lets the owner allow another app", async () => {
    const app = run({ EXTRA_REDIRECT_URIS: "http://localhost/callback" });
    const { challenge } = await pkce();
    const page = await app(authorizePath(challenge, { redirect_uri: "http://localhost:4123/callback" }));
    expect(page.status).toBe(200);
    expect(await page.text()).toContain("an app on this device");
  });

  it("doesn't take the form from another website", async () => {
    const app = run();
    const { challenge } = await pkce();
    expect((await sendPassword(app, authorizePath(challenge), PASSWORD, { origin: "https://evil.example" })).status).toBe(403);
    expect((await sendPassword(app, authorizePath(challenge), PASSWORD, { origin: "null" })).status).toBe(403);
  });

  it("shows an app's name as text, whatever it holds", async () => {
    const id = "https://claude.ai/oauth/odd";
    vi.restoreAllMocks();
    playInternet({
      [id]: { client_id: id, client_name: `<script>alert(1)</script>\u202E"Claude`, redirect_uris: [CLAUDE_REDIRECT], token_endpoint_auth_method: "none" },
    });
    const { challenge } = await pkce();
    const text = await (await run()(authorizePath(challenge, { client_id: id }))).text();
    expect(text).not.toContain("<script");
    expect(text).not.toContain("\u202E");
    expect(text).toContain("&#60;script&#62;");
  });

  it("says so when the app can't be looked up", async () => {
    vi.restoreAllMocks();
    vi.spyOn(globalThis, "fetch").mockRejectedValue(new Error("no network"));
    const { challenge } = await pkce();
    const response = await run()(authorizePath(challenge, { client_id: "https://claude.ai/oauth/never-seen" }));
    expect(response.status).toBe(502);
  });
});

describe("guessing", () => {
  const guess = async (app: ReturnType<typeof run>, ip: string, password: string) =>
    (await sendPassword(app, authorizePath((await pkce()).challenge), password, { "cf-connecting-ip": ip })).status;

  it("stops after a few from one place, also for the right password, until an hour has gone", async () => {
    const app = run();
    for (let i = 0; i < GUESSES.here; i += 1) expect(await guess(app, "2001:db8:1:2::1", `wrong ${i}`)).toBe(401);
    expect(await guess(app, "2001:db8:1:2:ffff::9", PASSWORD)).toBe(429);
    expect(await guess(app, "192.0.2.1", PASSWORD)).toBe(302);
    vi.setSystemTime(Date.now() + 61 * MINUTE);
    expect(await guess(app, "2001:db8:1:2::1", PASSWORD)).toBe(302);
  });

  it("stops guesses from many places too, and lets the signed-in app go on", async () => {
    const app = run();
    const { access_token } = await signedIn(app);
    for (let i = 0; i < GUESSES.everywhere; i += 1) expect(await guess(app, `192.0.2.${i}`, "wrong")).toBe(401);
    expect(await guess(app, "192.0.2.200", "wrong")).toBe(429);
    expect((await ask(app, access_token, "tools/list")).status).toBe(200);
    // The way out for an owner who is locked out: a new password.
    expect(await guess(run({ HUB_PASSWORD: OTHER_PASSWORD }), "192.0.2.201", OTHER_PASSWORD)).toBe(302);
  });

  it("can't be beaten by guessing all at once", async () => {
    const app = run();
    const answers = await Promise.all(Array.from({ length: 20 }, (_, i) => guess(app, "192.0.2.77", `wrong ${i}`)));
    expect(answers.filter((status) => status === 401)).toHaveLength(GUESSES.here);
    expect(answers.filter((status) => status === 429)).toHaveLength(20 - GUESSES.here);
  });

  it("counts the page and the assistants together", async () => {
    const app = run();
    const page = new Browser(app, "192.0.2.99");
    for (let i = 0; i < GUESSES.here; i += 1) expect((await page.ask("POST", "sign-in", { password: "wrong" })).status).toBe(401);
    const response = await page.ask("POST", "sign-in", { password: PASSWORD });
    expect(response.status).toBe(429);
    expect(Number(response.headers.get("retry-after"))).toBeGreaterThan(3000);
    expect(((await response.json()) as { words: string }).words).toBe("Too many wrong passwords. Try again in an hour.");
    expect(await guess(app, "192.0.2.99", PASSWORD)).toBe(429);
  });

  it("doesn't count the right password", async () => {
    const app = run();
    for (let i = 0; i < GUESSES.here + 2; i += 1) expect(await guess(app, "192.0.2.88", PASSWORD)).toBe(302);
  });
});

describe("tokens", () => {
  it("refuses none, a made-up one and one in the address", async () => {
    const app = run();
    const { access_token } = await signedIn(app);
    expect((await ask(app, null, "tools/list")).status).toBe(401);
    expect((await ask(app, "owner:made:up", "tools/list")).status).toBe(401);
    expect((await ask(app, `${access_token}x`, "tools/list")).status).toBe(401);
    expect((await app(`/mcp?access_token=${encodeURIComponent(access_token)}`, { method: "POST", body: "{}" })).status).toBe(401);
  });

  it("ends an access token after an hour, and renews it", async () => {
    const app = run();
    const { access_token, refresh_token } = await signedIn(app);
    vi.setSystemTime(Date.now() + 61 * MINUTE);
    expect((await ask(app, access_token, "tools/list")).status).toBe(401);
    const renewed = (await (await token(app, { grant_type: "refresh_token", refresh_token })).json()) as Tokens;
    expect((await ask(app, renewed.access_token, "tools/list")).status).toBe(200);
  });

  it("signs an app out that hasn't asked for 90 days", async () => {
    const app = run();
    const { refresh_token } = await signedIn(app);
    vi.setSystemTime(Date.now() + 91 * 24 * 60 * MINUTE);
    const response = await token(app, { grant_type: "refresh_token", refresh_token });
    expect(response.status).toBe(400);
    expect(await response.json()).toMatchObject({ error: "invalid_grant" });
  });

  it("doesn't take a token made for another address", async () => {
    const { access_token } = await signedIn(run());
    const app = run();
    const elsewhere = await app("https://other.test/mcp", {
      method: "POST",
      body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "tools/list" }),
      headers: { "content-type": "application/json", accept: "application/json, text/event-stream", authorization: `Bearer ${access_token}` },
    });
    expect(elsewhere.status).toBe(401);
    const { challenge } = await pkce();
    const response = await sendPassword(app, authorizePath(challenge, { resource: "https://other.test/mcp" }), PASSWORD);
    expect(response.status).toBe(400);
  });

  it("signs everybody out when the password changes", async () => {
    const { access_token, refresh_token } = await signedIn(run());
    const changed = run({ HUB_PASSWORD: OTHER_PASSWORD });
    expect((await ask(changed, access_token, "tools/list")).status).toBe(401);
    const response = await token(changed, { grant_type: "refresh_token", refresh_token });
    expect(response.status).toBe(400);
    expect(await response.json()).toMatchObject({ error: "invalid_grant" });
    // For good: the old password doesn't bring the old sign-in back.
    expect((await token(run(), { grant_type: "refresh_token", refresh_token })).status).toBe(400);
  });

  it("may add notes only if the owner says so, whatever an app asks for", async () => {
    const app = run();
    expect((await signedIn(app)).scope).toBe("notes:read notes:add offline_access");
    const { access_token, scope } = await signedIn(app, PASSWORD, false);
    expect(scope).toBe("notes:read offline_access");
    expect((await call(app, access_token, "save_note", { text: "Hello" })).isError).toBe(true);
    expect((await call(app, access_token, "search_notes", { words: "milk" })).value.entries).toHaveLength(1);

    const { challenge, verifier } = await pkce();
    const back = await sendPassword(app, authorizePath(challenge, { scope: "notes:read" }), PASSWORD, {}, false);
    const code = new URL(back.headers.get("location")!).searchParams.get("code")!;
    const tokens = (await (await token(app, { grant_type: "authorization_code", code, code_verifier: verifier, redirect_uri: CLAUDE_REDIRECT })).json()) as Tokens;
    expect(tokens.scope).toBe("notes:read");
  });

  it("doesn't let a token read that was renewed without the right to", async () => {
    const app = run();
    const { refresh_token } = await signedIn(app);
    const narrowed = (await (await token(app, { grant_type: "refresh_token", refresh_token, scope: "offline_access" })).json()) as Tokens;
    expect(narrowed.scope).toBe("offline_access");
    expect((await ask(app, narrowed.access_token, "tools/list")).status).toBe(401);
  });
});

describe("apps that register themselves", () => {
  const register = (app: ReturnType<typeof run>, redirect_uris: string[]) =>
    app("/oauth/register", {
      method: "POST",
      body: JSON.stringify({ client_name: "Claude", redirect_uris, token_endpoint_auth_method: "none" }),
      headers: { "content-type": "application/json" },
    });

  it("may do so only with Claude's address, and only so often", async () => {
    const app = run();
    expect((await register(app, ["https://evil.example/back"])).status).toBe(400);
    expect((await register(app, [CLAUDE_REDIRECT, "https://evil.example/back"])).status).toBe(400);
    const statuses: number[] = [];
    for (let i = 0; i < 21; i += 1) statuses.push((await register(app, [CLAUDE_REDIRECT])).status);
    expect(statuses.slice(0, 20)).toEqual(Array(20).fill(201));
    expect(statuses[20]).toBe(429);
  });

  it("are shown as not verified", async () => {
    const app = run();
    const { client_id } = (await (await register(app, [CLAUDE_REDIRECT])).json()) as { client_id: string };
    const { challenge } = await pkce();
    expect(await (await app(authorizePath(challenge, { client_id }))).text()).toContain("name not verified");
  });
});

it("refuses a browser page from another website", async () => {
  const app = run();
  const { access_token } = await signedIn(app);
  expect((await ask(app, access_token, "tools/list", {}, { origin: "https://evil.example" })).status).toBe(403);
  expect((await ask(app, access_token, "tools/list", {}, { origin: "https://claude.ai" })).status).toBe(200);
});

it("keeps tokens and passwords out of its storage", async () => {
  const app = run();
  const { access_token, refresh_token } = await signedIn(app);
  const { keys } = await env.OAUTH_KV.list();
  expect(keys.length).toBeGreaterThan(0);
  const values = await Promise.all(keys.map(({ name }) => env.OAUTH_KV.get(name)));
  const all = JSON.stringify([keys, values]);
  for (const secret of [access_token, refresh_token, PASSWORD, "oat milk"]) expect(all).not.toContain(secret);
  expect(all).toContain(CLAUDE);
});
