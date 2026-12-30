import { answerClaude } from "./mcp";
import { signIn } from "./oauth";
import { startPage } from "./pages";
import { readSettings, type Env, type Settings } from "./settings";
import { authorize } from "./signin";
import type { NoteStore } from "./store";

/** The whole connector, for any place the notes can come from. */
export function connector(openStore: (env: Env, settings: Settings) => NoteStore): ExportedHandler<Env> {
  return {
    async fetch(request, env, ctx) {
      try {
        return await route(request, env, ctx, openStore);
      } catch (error) {
        // Only what kind of error: its message could hold a note or a secret.
        console.error("request failed", error instanceof Error ? error.name : "unknown");
        return Response.json({ error: "server_error" }, { status: 500 });
      }
    },
  };
}

async function route(
  request: Request,
  env: Env,
  ctx: ExecutionContext,
  openStore: (env: Env, settings: Settings) => NoteStore,
): Promise<Response> {
  const { origin, pathname } = new URL(request.url);
  const read = readSettings(env);
  if (pathname === "/") return startPage(origin, "problems" in read ? read.problems : []);
  if ("problems" in read) {
    return Response.json({ error: "not_set_up", problems: read.problems }, { status: 503, headers: { "cache-control": "no-store" } });
  }

  const { settings } = read;
  const { authorization, resource, api } = signIn(origin, settings, env, (request) => answerClaude(request, settings, openStore(env, settings)));
  if (pathname === "/authorize") return authorize(request, env, settings, api);
  if (pathname === "/mcp") {
    if (!knownOrigin(request, origin, settings)) return Response.json({ error: "forbidden_origin" }, { status: 403 });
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
