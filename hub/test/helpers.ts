import { applyD1Migrations, createExecutionContext, reset, waitOnExecutionContext } from "cloudflare:test";
import { env } from "cloudflare:workers";
import { vi } from "vitest";
import { answer } from "../src/app";
import type { Version } from "../src/entries";
import { randomKey } from "../src/secrets";
import { CLAUDE_REDIRECT, type Env } from "../src/settings";
import type { Question } from "../src/store";

export const ORIGIN = "https://hub.test";
// Made anew for every run: nothing in the repository looks like a password.
export const PASSWORD = randomKey();
export const OTHER_PASSWORD = randomKey();
/** An app that shows who it is by an address of its own, as Claude does. */
export const CLAUDE = "https://claude.ai/oauth/test-client";

export const db = env.DB;
export const DAY = 24 * 3600 * 1000;
export const NOW = Date.UTC(2026, 11, 28, 18, 0, 0);

/** An empty hub. */
export async function emptyHub(): Promise<void> {
  await reset();
  await applyD1Migrations(db, env.MIGRATIONS);
}

export function note(id: string, text: string, more: Partial<Version> = {}): Version {
  return {
    id,
    base: 0,
    again: false,
    kind: "note",
    text,
    summary: "",
    made: NOW - 1000,
    offset: null,
    started: null,
    stopped: null,
    origin: null,
    savedBy: null,
    ...more,
  };
}

/** Asks for everything, except for what `more` says. */
export const question = (more: Partial<Question> = {}): Question => ({
  kinds: ["note", "dictation"],
  words: "",
  exact: false,
  without: "",
  sources: null,
  length: null,
  order: "newest",
  from: null,
  to: null,
  after: null,
  limit: 50,
  characters: 1000,
  ...more,
});

/** The hub as a function, with settings of the test's own. */
export function run(settings: Partial<Record<"HUB_PASSWORD" | "EXTRA_REDIRECT_URIS", string>> = {}, bindings: Partial<Env> = {}) {
  const own = { ...env, HUB_PASSWORD: PASSWORD, ...settings, ...bindings } as Env;
  return async (path: string, init: RequestInit = {}): Promise<Response> => {
    const ctx = createExecutionContext();
    const request = new Request(new URL(path, ORIGIN), { redirect: "manual", ...init });
    const response = await answer(request, own, ctx);
    await waitOnExecutionContext(ctx);
    return response;
  };
}
export type App = ReturnType<typeof run>;

/** A browser: it keeps the cookie, and sends what the page's own code would send. */
export class Browser {
  cookie = "";
  token = "";

  constructor(
    readonly app: App = run(),
    readonly ip = "203.0.113.7",
  ) {}

  async ask(method: string, path: string, body?: unknown, headers: Record<string, string> = {}): Promise<Response> {
    const response = await this.app(`/api/${path}`, {
      method,
      headers: {
        "cf-connecting-ip": this.ip,
        ...(this.cookie && { cookie: this.cookie }),
        ...(method !== "GET" && { origin: ORIGIN, "content-type": "application/json", "x-hub-token": this.token }),
        ...headers,
      },
      ...(method !== "GET" && { body: JSON.stringify(body ?? {}) }),
    });
    const cookie = response.headers.get("set-cookie");
    if (cookie) this.cookie = cookie.split(";")[0]!;
    return response;
  }

  async signIn(password = PASSWORD): Promise<this> {
    const response = await this.ask("POST", "sign-in", { password });
    if (response.status !== 200) throw new Error(`sign-in answered ${response.status}`);
    this.token = ((await (await this.ask("GET", "start")).json()) as { token: string }).token;
    return this;
  }

  // Different for each question.
  async json(method: string, path: string, body?: unknown): Promise<any> {
    return (await this.ask(method, path, body)).json();
  }
}

/** What a device keeps, and how it talks to the hub: section 8 of `docs/HUB.md`, as short as it can be. */
export class Device {
  after: string | null = null;
  entries = new Map<string, { text: string; summary: string; kind: "note" | "dictation"; made: string; base: number; changed: boolean; again?: boolean }>();
  removing = new Set<string>();
  refused = new Map<string, string>();

  constructor(
    readonly key: string,
    readonly app: App = run(),
  ) {}

  static async add(name: string, app: App = run()): Promise<Device> {
    const browser = await new Browser(app).signIn();
    return new Device((await browser.json("POST", "devices", { name })).key, app);
  }

  write(id: string, text: string, more: { kind?: "note" | "dictation"; summary?: string; made?: number } = {}): void {
    const has = this.entries.get(id);
    this.entries.set(id, {
      text,
      summary: more.summary ?? has?.summary ?? "",
      kind: more.kind ?? has?.kind ?? "note",
      made: more.made ? new Date(more.made).toISOString() : (has?.made ?? new Date(NOW).toISOString()),
      base: has?.base ?? 0,
      changed: true,
    });
  }

  remove(id: string): void {
    this.entries.delete(id);
    this.removing.add(id);
  }

  post(body: unknown, headers: Record<string, string> = {}): Promise<Response> {
    return this.app("/sync/v1", {
      method: "POST",
      headers: { authorization: `Bearer ${this.key}`, "content-type": "application/json", ...headers },
      body: typeof body === "string" ? body : JSON.stringify(body),
    });
  }

  /** The next request, as it would be sent now. */
  next() {
    const send = [
      ...[...this.removing].map((id) => ({ id, removed: true })),
      ...[...this.entries].filter(([, one]) => one.changed).map(([id, { changed: _, ...one }]) => ({ id, ...one })),
    ].slice(0, 50);
    return { after: this.after, send };
  }

  /** Takes an answer in. A crash before this leaves the device as it was. */
  take(answer: any): void {
    if (answer.start_over) {
      for (const one of this.entries.values()) if (!one.changed) Object.assign(one, { changed: true, again: true });
    }
    for (const one of answer.results) {
      const has = this.entries.get(one.id);
      if (one.result === "saved" && has) Object.assign(has, { base: one.rev, changed: false, again: false });
      if (one.result === "settled") {
        this.put(one.entry);
        if (one.copy) this.put(one.copy);
      }
      if (one.result === "removed") {
        this.entries.delete(one.id);
        this.removing.delete(one.id);
      }
      if ((one.result === "aged" || one.result === "refused") && has) has.changed = false;
      if (one.result === "refused") this.refused.set(one.id, one.why);
    }
    for (const change of answer.changes) {
      if (change.removed) this.entries.delete(change.id);
      else if (!this.entries.get(change.id)?.changed && !this.removing.has(change.id)) this.put(change);
    }
    this.after = answer.after;
  }

  private put(entry: any): void {
    this.entries.set(entry.id, { text: entry.text, summary: entry.summary ?? "", kind: entry.kind, made: entry.made, base: entry.rev, changed: false });
  }

  async sync(): Promise<void> {
    for (let round = 0; round < 500; round += 1) {
      const response = await this.post(this.next());
      if (response.status !== 200) throw new Error(`sync answered ${response.status}: ${await response.text()}`);
      const answer = (await response.json()) as { more: boolean };
      this.take(answer);
      if (!answer.more && this.next().send.length === 0) return;
    }
    throw new Error("sync doesn't end");
  }

  texts(): Record<string, string> {
    return Object.fromEntries([...this.entries].map(([id, { text }]) => [id, text]).sort());
  }
}

/** Plays claude.ai, and refuses every other request to the outside. */
export function playInternet(pages: Record<string, unknown> = {}) {
  const card = {
    client_id: CLAUDE,
    client_name: "Claude",
    redirect_uris: [CLAUDE_REDIRECT, "http://localhost/callback"],
    token_endpoint_auth_method: "none",
    grant_types: ["authorization_code", "refresh_token"],
    response_types: ["code"],
  };
  const all: Record<string, unknown> = { [CLAUDE]: card, ...pages };
  return vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
    const url = input instanceof Request ? input.url : String(input);
    if (!(url in all)) throw new Error(`the test asked the internet for ${url}`);
    return Response.json(all[url]);
  });
}

const base64url = (bytes: ArrayBuffer | Uint8Array) =>
  btoa(String.fromCharCode(...new Uint8Array(bytes as ArrayBuffer))).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");

export async function pkce() {
  const verifier = base64url(crypto.getRandomValues(new Uint8Array(32)));
  const challenge = base64url(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(verifier)));
  return { verifier, challenge };
}

export function authorizePath(challenge: string, more: Record<string, string | null> = {}): string {
  const query = new URLSearchParams({
    response_type: "code",
    client_id: CLAUDE,
    redirect_uri: CLAUDE_REDIRECT,
    scope: "notes:read notes:add offline_access",
    state: "state-1",
    code_challenge: challenge,
    code_challenge_method: "S256",
    resource: `${ORIGIN}/mcp`,
  });
  for (const [name, value] of Object.entries(more)) {
    if (value === null) query.delete(name);
    else query.set(name, value);
  }
  return `/authorize?${query}`;
}

export function sendPassword(app: App, path: string, password: string, headers: Record<string, string> = {}, mayAdd = true) {
  const body = new URLSearchParams({ password, ...(mayAdd && { add: "yes" }) }).toString();
  return app(path, {
    method: "POST",
    body,
    headers: {
      origin: ORIGIN,
      "content-type": "application/x-www-form-urlencoded",
      "content-length": String(body.length),
      "cf-connecting-ip": "203.0.113.7",
      ...headers,
    },
  });
}

export function token(app: App, fields: Record<string, string>) {
  return app("/oauth/token", {
    method: "POST",
    body: new URLSearchParams({ client_id: CLAUDE, resource: `${ORIGIN}/mcp`, ...fields }).toString(),
    headers: { "content-type": "application/x-www-form-urlencoded" },
  });
}

export type Tokens = { access_token: string; refresh_token: string; expires_in: number; scope: string };

/** The whole way in, as Claude and the person go it. */
export async function signedIn(app: App, password = PASSWORD, mayAdd = true): Promise<Tokens> {
  const { verifier, challenge } = await pkce();
  const back = await sendPassword(app, authorizePath(challenge), password, {}, mayAdd);
  if (back.status !== 302) throw new Error(`sign-in answered ${back.status}`);
  const code = new URL(back.headers.get("location")!).searchParams.get("code")!;
  const response = await token(app, { grant_type: "authorization_code", code, code_verifier: verifier, redirect_uri: CLAUDE_REDIRECT });
  if (!response.ok) throw new Error(`token answered ${response.status}`);
  return response.json();
}

export function ask(app: App, accessToken: string | null, method: string, params: unknown = {}, headers: Record<string, string> = {}) {
  return app("/mcp", {
    method: "POST",
    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method, params }),
    headers: {
      "content-type": "application/json",
      accept: "application/json, text/event-stream",
      "mcp-protocol-version": "2025-06-18",
      ...(accessToken ? { authorization: `Bearer ${accessToken}` } : {}),
      ...headers,
    },
  });
}

/** The answer itself, which comes as JSON or as a single event. */
export async function message(response: Response): Promise<unknown> {
  const text = await response.text();
  return JSON.parse(/^data: (.+)$/m.exec(text)?.[1] ?? text);
}

export interface ToolAnswer {
  isError: boolean;
  // Different for each tool.
  value: any;
}

export async function call(app: App, accessToken: string, name: string, args: unknown = {}): Promise<ToolAnswer> {
  const response = await ask(app, accessToken, "tools/call", { name, arguments: args });
  const body = (await message(response)) as { result?: { isError?: boolean; content: { text: string }[] }; error?: { message: string } };
  if (!body.result) return { isError: true, value: body.error };
  const text = body.result.content[0]!.text;
  let value: unknown = text;
  try {
    value = JSON.parse(text);
  } catch {
    // The SDK's own words about a wrong field.
  }
  return { isError: body.result.isError === true, value };
}
