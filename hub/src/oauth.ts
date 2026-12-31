/**
 * Which assistants may come in. Cloudflare's OAuth library does the protocol;
 * this file says what it may give out, and for how long.
 */
import { OAuthAuthorizationServer, OAuthError, OAuthResourceServer, type OAuthHelpers } from "@cloudflare/workers-oauth-provider";
import { theGate } from "./gate";
import { mark, same } from "./secrets";
import { redirectAllowed, type Env, type Settings } from "./settings";

export const READ = "notes:read";
export const ADD = "notes:add";
/** Claude asks for this one to stay signed in. */
export const STAY = "offline_access";
export const OWNER = "owner";

const HOUR = 3600;
const DAY = 24 * HOUR;
/** Without a question for this long, the app has to sign in again. */
const SIGNED_IN = 90 * DAY;
/** Claude needs none of these: it shows who it is by an address of its own. */
const NEW_APPS_A_DAY = 20;

/** Kept with each sign-in, encrypted by the library. */
export interface Props {
  /** Which password it was made with. With another one, it is no longer good. */
  password: string;
  /** The app's name, as the owner saw it when signing in. */
  app: string;
}

/** What the tools need to know about who asks. */
export interface Caller {
  app: string;
  mayAdd: boolean;
}

export const passwordMark = (settings: Settings) => mark(settings.password, "signed in with this password");

type Handler = { fetch(request: Request, env: Env, ctx: ExecutionContext): Promise<Response> };

export interface SignIn {
  authorization: Handler;
  resource: Handler;
  api: OAuthHelpers;
}

export function signIn(origin: string, settings: Settings, env: Env, answer: (request: Request, caller: Caller) => Promise<Response>): SignIn {
  const address = `${origin}/mcp`;
  const current = async (props: unknown) => same(String((props as Props | undefined)?.password), await passwordMark(settings));

  const authorization = new OAuthAuthorizationServer<Env>({
    issuer: origin,
    resources: [address],
    scopesSupported: [READ, ADD, STAY],
    clientIdMetadataDocumentEnabled: true,
    // Keeps Claude's own card, so that a sign-in still works while it can't be fetched.
    clientIdMetadataDocumentFallback: { eligible: (id) => id.startsWith("https://claude.ai/") },
    clientRegistrationEndpoint: `${origin}/oauth/register`,
    clientRegistrationTTL: SIGNED_IN,
    clientRegistrationCallback: async ({ clientMetadata }) => {
      const uris = clientMetadata.redirect_uris;
      if (!Array.isArray(uris) || uris.length === 0 || !uris.every((uri) => redirectAllowed(String(uri), settings.redirects))) {
        return { code: "invalid_redirect_uri", description: "This hub doesn't send anybody to that address." };
      }
      const taken = await theGate(env).take([{ key: "new apps", most: NEW_APPS_A_DAY, seconds: DAY }]);
      if (!taken.ok) return { code: "temporarily_unavailable", description: "Too many new apps today.", status: 429 };
    },
    accessTokenTTL: HOUR,
    refreshTokenTTL: SIGNED_IN,
    refreshTokenIdleTTL: SIGNED_IN,
    tokenExchangeCallback: async ({ props }) => {
      if (!(await current(props))) throw new OAuthError("invalid_grant", { description: "The password was changed. Sign in again." });
    },
    // The library would write each refusal to the log.
    onError: () => undefined,
  });

  const resource = new OAuthResourceServer<Env, Props>({
    resourceMetadata: { resource: address, authorization_servers: [origin], resource_name: "Scribe hub" },
    // What an app is told to ask for. What it gets, the owner decides when signing in.
    requiredScopes: [READ, ADD],
    validateToken: () => async (wanted, token) => {
      const valid = await authorization.validateToken<Props>(wanted, token, env);
      return valid && valid.scope?.includes(READ) && (await current(valid.props)) ? valid : null;
    },
    handler: { fetch: (request, _env, ctx) => answer(request, { app: ctx.props.app, mayAdd: ctx.auth.scope.includes(ADD) }) },
  });

  return { authorization, resource, api: authorization.getOAuthApi(env) };
}
