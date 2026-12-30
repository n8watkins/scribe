import type { Gate } from "./gate";

/** What Cloudflare gives the Worker. Every text is checked before use: any of them can be missing. */
export interface Env {
  OAUTH_KV: KVNamespace;
  GATE: DurableObjectNamespace<Gate>;
  CONNECTOR_PASSWORD?: string;
  SHARE_DICTATIONS?: string;
  EXTRA_REDIRECT_URIS?: string;
}

export interface Settings {
  password: string;
  shareDictations: boolean;
  /** Where an app may be sent back to after signing in. */
  redirects: string[];
}

export const SHORTEST_PASSWORD = 16;
const LONGEST_PASSWORD = 256;

/** The one address the Claude apps use: https://claude.com/docs/connectors/building/authentication */
export const CLAUDE_REDIRECT = "https://claude.ai/api/mcp/auth_callback";

/** The text in `.dev.vars.example`: public, so never good enough. A test compares the two. */
const EXAMPLE_PASSWORD = "choose-a-long-password-here";

/**
 * The settings, or what is wrong with them in words for the person who set
 * them. The words never repeat a value, because anybody can open the page
 * that shows them.
 */
export function readSettings(env: Env): { settings: Settings } | { problems: string[] } {
  const problems: string[] = [];

  const password = tidyPassword(env.CONNECTOR_PASSWORD ?? "");
  if (!password || password === EXAMPLE_PASSWORD) {
    problems.push("CONNECTOR_PASSWORD is missing.");
  } else if ([...password].length < SHORTEST_PASSWORD) {
    problems.push(`CONNECTOR_PASSWORD must have at least ${SHORTEST_PASSWORD} characters.`);
  } else if (password.length > LONGEST_PASSWORD) {
    problems.push(`CONNECTOR_PASSWORD must have at most ${LONGEST_PASSWORD} characters.`);
  } else if (new Set(password).size < 5) {
    problems.push("CONNECTOR_PASSWORD repeats the same few characters. Choose a real one.");
  }

  const share = (env.SHARE_DICTATIONS ?? "").trim().toLowerCase() || "no";
  if (share !== "yes" && share !== "no") problems.push("SHARE_DICTATIONS must be yes or no.");

  const extra = (env.EXTRA_REDIRECT_URIS ?? "").split(/[\s,]+/).filter(Boolean);
  if (!extra.every(possibleRedirect)) {
    problems.push("EXTRA_REDIRECT_URIS may only hold https addresses, or http ones on localhost.");
  }

  if (problems.length > 0) return { problems };
  return { settings: { password, shareDictations: share === "yes", redirects: [CLAUDE_REDIRECT, ...extra] } };
}

/** A password as it is compared: a copied one often brings a space or a line break along. */
export function tidyPassword(text: string): string {
  return text.trim().normalize("NFC");
}

const isLoopback = (url: URL) => ["localhost", "127.0.0.1", "[::1]"].includes(url.hostname);

function possibleRedirect(text: string): boolean {
  const url = URL.parse(text);
  if (!url || url.username || url.password || url.hash) return false;
  return url.protocol === "https:" || (url.protocol === "http:" && isLoopback(url));
}

/**
 * Whether an app may be sent back to this address. It must be one of the
 * allowed ones to the letter; only an app on the person's own computer may
 * use another port each time (RFC 8252, section 7.3).
 */
export function redirectAllowed(asked: string, allowed: string[]): boolean {
  if (allowed.includes(asked)) return true;
  const url = URL.parse(asked);
  if (!url || url.protocol !== "http:" || !isLoopback(url) || !possibleRedirect(asked)) return false;
  return allowed.some((text) => {
    const other = new URL(text);
    return (
      other.protocol === "http:" &&
      other.hostname === url.hostname &&
      other.pathname === url.pathname &&
      other.search === url.search
    );
  });
}
