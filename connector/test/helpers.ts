import { createExecutionContext, waitOnExecutionContext } from "cloudflare:test";
import { env } from "cloudflare:workers";
import { vi } from "vitest";
import { connector } from "../src/app";
import { MemoryStore } from "../src/memory-store";
import { CLAUDE_REDIRECT, type Env } from "../src/settings";
import type { Entry, NoteStore } from "../src/store";

export const ORIGIN = "https://connector.test";
/** Says of itself what it is, so that nobody, and no secret scan, takes it for a real one. */
export const invented = (name: string) => `Invented for a test: ${name}`;
export const PASSWORD = invented("first");
export const OTHER_PASSWORD = invented("second");
/** An app that shows who it is by an address of its own, as Claude does. */
export const CLAUDE = "https://claude.ai/oauth/test-client";

export function entry(id: string, day: string, time: string, text: string, more: Partial<Entry> = {}): Entry {
  return { id, rev: 1, kind: "note", madeMs: Date.parse(`${day}T${time}:00Z`), day, time, text, summary: null, device: "pc", savedBy: null, ...more };
}

type Options = { store?: NoteStore; openStore?: () => NoteStore; settings?: Partial<Record<"CONNECTOR_PASSWORD" | "SHARE_DICTATIONS" | "EXTRA_REDIRECT_URIS", string>> };

/** The connector as a function, with settings and notes of the test's own. */
export function run({ store = new MemoryStore([]), openStore = () => store, settings = {} }: Options = {}) {
  const worker = connector(openStore);
  const own = { ...env, CONNECTOR_PASSWORD: PASSWORD, ...settings } as Env;
  return async (path: string, init: RequestInit = {}): Promise<Response> => {
    const ctx = createExecutionContext();
    const request = new Request(new URL(path, ORIGIN), { redirect: "manual", ...init }) as Request<unknown, IncomingRequestCfProperties>;
    const response = await worker.fetch!(request, own, ctx);
    await waitOnExecutionContext(ctx);
    return response;
  };
}
export type App = ReturnType<typeof run>;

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
    scope: "notes:read offline_access",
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

export function sendPassword(app: App, path: string, password: string, headers: Record<string, string> = {}) {
  const body = new URLSearchParams({ password }).toString();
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
export async function signedIn(app: App, password = PASSWORD): Promise<Tokens> {
  const { verifier, challenge } = await pkce();
  const back = await sendPassword(app, authorizePath(challenge), password);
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
