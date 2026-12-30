import { AuthorizationError, CimdFetchError, type AuthRequest, type OAuthHelpers } from "@cloudflare/workers-oauth-provider";
import { oneLine } from "./entries";
import { theGate, type Allowance } from "./gate";
import { ADD, OWNER, passwordMark, READ, STAY, type Props } from "./oauth";
import { refusalPage, signInPage, type Asking } from "./pages";
import { mark, same } from "./secrets";
import { redirectAllowed, tidyPassword, type Env, type Settings } from "./settings";

/** Wrong passwords from one place in an hour, and from everywhere in a day. */
export const GUESSES = { here: 5, everywhere: 30 };

export type Checked = { ok: true } | { ok: false; waitSeconds: number | null };

/**
 * Checks a password that somebody typed, on the page or for an assistant: all
 * count together. The try is taken before the password is looked at.
 */
export async function checkPassword(request: Request, env: Env, settings: Settings, typed: string): Promise<Checked> {
  const tries = await allowances(request, settings);
  const gate = theGate(env);
  const taken = await gate.take(tries);
  if (!taken.ok) return { ok: false, waitSeconds: taken.waitSeconds };
  if (!(await same(tidyPassword(typed), settings.password))) return { ok: false, waitSeconds: null };
  await gate.giveBack(tries.map(({ key }) => key));
  return { ok: true };
}

/** Why a password wasn't taken, for the person. */
export function whyNot(waitSeconds: number | null): string {
  if (waitSeconds !== null) return `Too many wrong passwords. Try again in ${inWords(waitSeconds)}.`;
  return "That isn't the hub's password.";
}

/**
 * The page where an assistant is let in. The form posts to the same address,
 * and everything in it is checked again then, so nothing has to be remembered
 * about somebody who hasn't given the password yet.
 */
export async function authorize(request: Request, env: Env, settings: Settings, api: OAuthHelpers): Promise<Response> {
  if (request.method !== "GET" && request.method !== "POST") return new Response(null, { status: 405, headers: { allow: "GET, POST" } });
  const url = new URL(request.url);

  // First of all, before anything is looked up or fetched for a stranger.
  const redirects = url.searchParams.getAll("redirect_uri");
  if (redirects.length !== 1 || !redirectAllowed(redirects[0]!, settings.redirects)) {
    return refusalPage("The app wants to send you to an address that this hub doesn't allow.", 400);
  }

  let asked: AuthRequest;
  let asking: Asking;
  try {
    // Also refuses an app that asks without PKCE.
    asked = await api.parseAuthRequest(new Request(url, { headers: request.headers }));
    const about = await api.describeConsent(asked);
    asking = {
      name: about.clientName,
      domain: about.clientDomain ?? null,
      sendsTo: about.redirectHost,
      isLocal: about.redirectIsLoopback,
      redirectOrigin: new URL(asked.redirectUri).origin,
    };
  } catch (error) {
    if (error instanceof CimdFetchError) return refusalPage("The app's own page about itself can't be read right now. Try again in a minute.", 502);
    if (error instanceof AuthorizationError) return refusalPage("The app asked in a way this hub doesn't understand. Start again from the app.", 400);
    throw error;
  }
  if (request.method === "GET") return signInPage(asking, null);

  // Another website must not be able to send this form.
  if (request.headers.get("origin") !== url.origin) return refusalPage("Open the sign-in from the app again.", 403);

  const { password, mayAdd } = await readForm(request);
  const checked = await checkPassword(request, env, settings, password);
  if (!checked.ok) {
    const response = signInPage(asking, whyNot(checked.waitSeconds), checked.waitSeconds === null ? 401 : 429, mayAdd);
    if (checked.waitSeconds !== null) response.headers.set("retry-after", String(checked.waitSeconds));
    return response;
  }

  const app = oneLine(asking.name, 60) || "Assistant";
  const props: Props = { password: await passwordMark(settings), app };
  const { redirectTo } = await api.completeAuthorization({
    request: asked,
    userId: OWNER,
    metadata: { app, mayAdd },
    scope: [READ, ...(mayAdd ? [ADD] : []), ...asked.scope.filter((scope) => scope === STAY)],
    props,
  });
  return new Response(null, { status: 302, headers: { location: redirectTo, "cache-control": "no-store", "referrer-policy": "no-referrer" } });
}

/** Counted under a mark of the password, so that a new password starts a new count. */
async function allowances(request: Request, settings: Settings): Promise<Allowance[]> {
  const version = (await mark(settings.password, "guesses")).slice(0, 8);
  const place = await mark(settings.password, `place ${network(request.headers.get("cf-connecting-ip") ?? "unknown")}`);
  return [
    { key: `${version} ${place.slice(0, 32)}`, most: GUESSES.here, seconds: 3600 },
    { key: `${version} everywhere`, most: GUESSES.everywhere, seconds: 24 * 3600 },
  ];
}

/** One home has a whole block of IPv6 addresses: its first four groups. */
export function network(ip: string): string {
  if (!ip.includes(":")) return ip;
  const [start = "", end] = ip.toLowerCase().split("::");
  const groups = start.split(":").filter(Boolean);
  if (end !== undefined) {
    const rest = end.split(":").filter(Boolean);
    while (groups.length + rest.length < 8) groups.push("0");
    groups.push(...rest);
  }
  return groups
    .slice(0, 4)
    .map((group) => group.replace(/^0+(?=.)/, ""))
    .join(":");
}

async function readForm(request: Request): Promise<{ password: string; mayAdd: boolean }> {
  // Far more than the form can send.
  if (Number(request.headers.get("content-length") ?? Infinity) > 4096) return { password: "", mayAdd: false };
  try {
    const form = await request.formData();
    const password = form.get("password");
    return { password: typeof password === "string" ? password : "", mayAdd: form.get("add") === "yes" };
  } catch {
    return { password: "", mayAdd: false };
  }
}

function inWords(seconds: number): string {
  const minutes = Math.max(1, Math.ceil(seconds / 60));
  if (minutes < 60) return minutes === 1 ? "a minute" : `${minutes} minutes`;
  const hours = Math.ceil(minutes / 60);
  return hours === 1 ? "an hour" : `${hours} hours`;
}
