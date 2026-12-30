import { pageApi } from "./api";
import { json } from "./body";
import { answerAssistant } from "./mcp";
import { signIn } from "./oauth";
import { readSettings, type Env, type Settings } from "./settings";
import { authorize } from "./signin";
import { Busy } from "./store";
import { sync } from "./sync";

export async function answer(request: Request, env: Env, ctx: ExecutionContext): Promise<Response> {
  try {
    return await route(request, env, ctx);
  } catch (error) {
    if (error instanceof Busy) return json({ error: "busy" }, 503, { "retry-after": "5" });
    // Only what kind of error: its message could hold a note or a secret.
    console.error("request failed", error instanceof Error ? error.name : "unknown");
    return json({ error: "unavailable" }, 503, { "retry-after": "60" });
  }
}

async function route(request: Request, env: Env, ctx: ExecutionContext): Promise<Response> {
  const url = new URL(request.url);
  const { origin, pathname } = url;
  const read = readSettings(env);
  if ("problems" in read) return json({ error: "not_set_up", problems: read.problems }, 503);

  const { settings } = read;
  if (pathname === "/sync/v1") return sync(request, env.DB, Date.now());

  const { authorization, resource, api } = signIn(origin, settings, env, (asked, caller) => answerAssistant(asked, env, caller));
  if (pathname.startsWith("/api/")) return pageApi({ request, url, env, settings, oauth: api, now: Date.now() });
  if (pathname === "/authorize") return authorize(request, env, settings, api);
  if (pathname === "/mcp") {
    if (!knownOrigin(request, origin, settings)) return json({ error: "forbidden_origin" }, 403);
    return resource.fetch(request, env, ctx);
  }
  if (pathname.startsWith("/.well-known/oauth-protected-resource")) return resource.fetch(request, env, ctx);
  return authorization.fetch(request, env, ctx);
}

/** A browser says which website a request comes from. Apps say nothing, and need a token either way. */
function knownOrigin(request: Request, own: string, settings: Settings): boolean {
  const from = request.headers.get("origin");
  if (from === null) return true;
  return [own, "https://claude.com", ...settings.redirects.map((address) => new URL(address).origin)].includes(from);
}
