/**
 * Asks GitHub for the names and the words of the files, and for nothing
 * else. Every request is a read, and nothing is kept once a question is
 * answered.
 */
import type { Settings } from "./settings";

const API = "https://api.github.com";
const PATIENCE_MS = 10_000;

/** Why GitHub didn't give an answer, in words for the person who owns the notes. */
export const TROUBLE = {
  token: "GitHub no longer accepts the token: it has expired or was deleted. Make a new one and save it as GITHUB_TOKEN in Cloudflare.",
  rights:
    "GitHub doesn't let this token read the files. On GitHub, open the token and give it the repository permission Contents, Read-only.",
  repository:
    "GitHub can't find the notes repository with this token. Check NOTES_REPO in Cloudflare, and on GitHub that the token was made for this repository.",
  busy: "GitHub asks to wait, because too much was asked. Try again in a few minutes.",
  down: "GitHub isn't answering right now. Try again in a few minutes.",
} as const;

export class GitHubTrouble extends Error {
  constructor(readonly code: keyof typeof TROUBLE) {
    super(TROUBLE[code]);
    this.name = "GitHubTrouble";
  }
}

export interface File {
  oid: string;
  size: number;
}

/** A folder's entries. Folders inside it have their own, as deep as was asked. */
interface TreeEntry {
  name: string;
  type: string;
  oid?: string;
  size?: number;
  object?: { entries?: TreeEntry[] } | null;
}

export interface Listing {
  isPrivate: boolean;
  top: TreeEntry[];
  notes: TreeEntry[];
  transcripts: TreeEntry[];
}

export interface AboutRepository {
  isPrivate: boolean;
  /** Until when the token works, as GitHub writes it. Not told for a token without an end. */
  tokenEnds: string | null;
}

export class GitHub {
  /** How many requests this question has cost. Cloudflare's free plan allows 50. */
  requests = 0;

  constructor(private readonly settings: Settings) {}

  /** The names and sizes of all files, in one request. */
  async list(): Promise<Listing> {
    const { shareDictations } = this.settings;
    const data = await this.query<{
      isPrivate: boolean;
      top: { entries?: TreeEntry[] } | null;
      notes: { entries?: TreeEntry[] } | null;
      transcripts?: { entries?: TreeEntry[] } | null;
    }>(
      `isPrivate
       top:object(expression:"HEAD:"){...on Tree{entries{name type object{...Files}}}}
       notes:object(expression:"HEAD:notes"){...on Tree{entries{name type object{...on Tree{entries{name type object{...Files}}}}}}}
       ${shareDictations ? 'transcripts:object(expression:"HEAD:transcripts"){...on Tree{entries{name type object{...Files}}}}' : ""}`,
      "fragment Files on Tree{entries{name type oid size}}",
    );
    return {
      isPrivate: data.isPrivate,
      top: data.top?.entries ?? [],
      notes: data.notes?.entries ?? [],
      transcripts: data.transcripts?.entries ?? [],
    };
  }

  /** The words of many files, in one request. `null` for one that is not text or that GitHub cut off. */
  async read(oids: string[]): Promise<Map<string, string | null>> {
    const good = oids.filter((oid) => /^[0-9a-f]{40,64}$/.test(oid));
    if (good.length === 0) return new Map();
    const data = await this.query<Record<string, { text?: string | null; isTruncated?: boolean } | null>>(
      good.map((oid, at) => `f${at}:object(oid:"${oid}"){...Words}`).join("\n"),
      "fragment Words on Blob{text isTruncated}",
    );
    return new Map(
      good.map((oid, at) => {
        const file = data[`f${at}`];
        return [oid, typeof file?.text === "string" && !file.isTruncated ? file.text : null];
      }),
    );
  }

  async about(): Promise<AboutRepository> {
    const response = await this.send(`${API}/repos/${this.settings.owner}/${this.settings.repo}`, { method: "GET" });
    const body = await json<{ private?: boolean }>(response);
    return {
      isPrivate: body.private === true,
      tokenEnds: response.headers.get("github-authentication-token-expiration"),
    };
  }

  private async query<T>(fields: string, fragment: string): Promise<T> {
    const response = await this.send(`${API}/graphql`, {
      method: "POST",
      body: JSON.stringify({
        query: `query($owner:String!,$name:String!){repository(owner:$owner,name:$name){${fields}}}${fragment}`,
        variables: { owner: this.settings.owner, name: this.settings.repo },
      }),
    });
    const body = await json<{
      data?: { repository?: T | null } | null;
      errors?: { type?: string }[];
    }>(response);
    const types = (body.errors ?? []).map((error) => error.type);
    if (types.includes("RATE_LIMITED")) throw new GitHubTrouble("busy");
    if (types.includes("FORBIDDEN")) throw new GitHubTrouble("rights");
    if (types.includes("NOT_FOUND")) throw new GitHubTrouble("repository");
    // Half an answer is none: what is missing could be the line that removes a note.
    if (types.length > 0 || !body.data) throw new GitHubTrouble("down");
    if (!body.data.repository) throw new GitHubTrouble("repository");
    return body.data.repository;
  }

  private async send(url: string, init: { method: "GET" | "POST"; body?: string }): Promise<Response> {
    this.requests += 1;
    let response: Response;
    try {
      response = await fetch(url, {
        ...init,
        headers: {
          authorization: `Bearer ${this.settings.token}`,
          accept: "application/vnd.github+json",
          "content-type": "application/json",
          "user-agent": "scribe-connector",
          "x-github-api-version": "2022-11-28",
        },
        // The token goes to this address and nowhere else.
        redirect: "manual",
        signal: AbortSignal.timeout(PATIENCE_MS),
      });
    } catch {
      throw new GitHubTrouble("down");
    }
    if (response.ok) return response;
    await response.body?.cancel();
    const { status, headers } = response;
    if (status === 401) throw new GitHubTrouble("token");
    if (status === 429 || headers.has("retry-after") || headers.get("x-ratelimit-remaining") === "0") {
      throw new GitHubTrouble("busy");
    }
    if (status === 403) throw new GitHubTrouble("rights");
    if (status === 404 || (status >= 300 && status < 400)) throw new GitHubTrouble("repository");
    throw new GitHubTrouble("down");
  }
}

async function json<T>(response: Response): Promise<T> {
  try {
    return (await response.json()) as T;
  } catch {
    throw new GitHubTrouble("down");
  }
}
