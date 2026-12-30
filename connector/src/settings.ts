import type { Gate } from "./gate";

/** What Cloudflare gives the Worker. Every text is checked before use: any of them can be missing. */
export interface Env {
  OAUTH_KV: KVNamespace;
  GATE: DurableObjectNamespace<Gate>;
  NOTES_REPO?: string;
  GITHUB_TOKEN?: string;
  CONNECTOR_PASSWORD?: string;
  SHARE_DICTATIONS?: string;
  EXTRA_REDIRECT_URIS?: string;
}

export interface Settings {
  owner: string;
  repo: string;
  token: string;
  password: string;
  shareDictations: boolean;
  /** Where an app may be sent back to after signing in. */
  redirects: string[];
}

export const SHORTEST_PASSWORD = 16;
const LONGEST_PASSWORD = 256;

/** The one address the Claude apps use: https://claude.com/docs/connectors/building/authentication#callback-urls */
export const CLAUDE_REDIRECT = "https://claude.ai/api/mcp/auth_callback";

/** The texts in `.dev.vars.example` and `wrangler.jsonc`: public, so never good enough. */
const EXAMPLES = ["paste-your-github-token-here", "choose-a-long-password-here", "your-name/your-notes-repo"];

/**
 * The settings, or what is wrong with them in words for the person who set
 * them. The words never repeat a value, because anybody can open the page
 * that shows them.
 */
export function readSettings(env: Env): { settings: Settings } | { problems: string[] } {
  const problems: string[] = [];

  const notesRepo = (env.NOTES_REPO ?? "").trim();
  // GitHub's own rules for the two names, so that nothing else gets into an address or a query.
  const names = /^([A-Za-z0-9](?:[A-Za-z0-9-]{0,38}))\/([A-Za-z0-9._-]{1,100})$/.exec(notesRepo);
  if (!names || EXAMPLES.includes(notesRepo) || names[2] === "." || names[2] === "..") {
    problems.push("NOTES_REPO must be your notes repository, written as owner/name.");
  }

  const token = (env.GITHUB_TOKEN ?? "").trim();
  if (!token || EXAMPLES.includes(token)) {
    problems.push("GITHUB_TOKEN is missing.");
  } else if (!/^github_pat_[A-Za-z0-9_]{20,}$/.test(token)) {
    // The older kinds reach every repository, and can write to them.
    problems.push("GITHUB_TOKEN must be a fine-grained token, which starts with github_pat_.");
  }

  const password = tidyPassword(env.CONNECTOR_PASSWORD ?? "");
  if (!password || EXAMPLES.includes(password)) {
    problems.push("CONNECTOR_PASSWORD is missing.");
  } else if ([...password].length < SHORTEST_PASSWORD) {
    problems.push(`CONNECTOR_PASSWORD must have at least ${SHORTEST_PASSWORD} characters.`);
  } else if (password.length > LONGEST_PASSWORD) {
    problems.push(`CONNECTOR_PASSWORD must have at most ${LONGEST_PASSWORD} characters.`);
  }

  const share = (env.SHARE_DICTATIONS ?? "no").trim().toLowerCase();
  if (share !== "yes" && share !== "no" && share !== "") {
    problems.push("SHARE_DICTATIONS must be yes or no.");
  }

  const extra = (env.EXTRA_REDIRECT_URIS ?? "").split(/[\s,]+/).filter(Boolean);
  if (!extra.every(possibleRedirect)) {
    problems.push("EXTRA_REDIRECT_URIS may only hold https addresses, or http ones on localhost.");
  }

  if (problems.length > 0 || !names) return { problems };
  return {
    settings: {
      owner: names[1]!,
      repo: names[2]!,
      token,
      password,
      shareDictations: share === "yes",
      redirects: [CLAUDE_REDIRECT, ...extra],
    },
  };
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
