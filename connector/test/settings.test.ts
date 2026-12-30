import { describe, expect, it } from "vitest";
import example from "../.dev.vars.example?raw";
import { CLAUDE_REDIRECT, readSettings, redirectAllowed, type Env } from "../src/settings";
import { network } from "../src/signin";
import { PASSWORD, run } from "./helpers";

const read = (more: Record<string, string>) => readSettings({ CONNECTOR_PASSWORD: PASSWORD, ...more } as unknown as Env);
const problems = (more: Record<string, string>) => {
  const result = read(more);
  return "problems" in result ? result.problems.join(" ") : "";
};

describe("settings", () => {
  it("needs only a password, and shares no dictations unless told", () => {
    expect(read({})).toEqual({ settings: { password: PASSWORD, shareDictations: false, redirects: [CLAUDE_REDIRECT] } });
    expect(read({ SHARE_DICTATIONS: " Yes " })).toMatchObject({ settings: { shareDictations: true } });
  });

  it("refuses a missing, short, simple or example password", () => {
    const published = /CONNECTOR_PASSWORD="(.+)"/.exec(example)![1]!;
    expect(published.length).toBeGreaterThanOrEqual(16);
    for (const password of ["", "   ", published, ` ${published}\n`]) expect(problems({ CONNECTOR_PASSWORD: password })).toContain("is missing");
    expect(problems({ CONNECTOR_PASSWORD: PASSWORD.slice(0, 15) })).toContain("at least 16");
    // Eight emoji are 16 of JavaScript's units, but eight characters.
    expect(problems({ CONNECTOR_PASSWORD: "😀".repeat(8) })).toContain("at least 16");
    expect(problems({ CONNECTOR_PASSWORD: "a".repeat(20) })).toContain("same few");
    expect(problems({ CONNECTOR_PASSWORD: PASSWORD.repeat(40) })).toContain("at most");
  });

  it("doesn't guess what an unclear setting means", () => {
    expect(problems({ SHARE_DICTATIONS: "true" })).toContain("yes or no");
    for (const uri of ["http://example.com/back", "javascript:alert(1)", "https://user:pw@example.com/", "nonsense"]) {
      expect(problems({ EXTRA_REDIRECT_URIS: uri })).toContain("EXTRA_REDIRECT_URIS");
    }
  });

  it("answers nothing but the start page until it is set up, and never says the value", async () => {
    const short = PASSWORD.slice(0, 8);
    const app = run({ settings: { CONNECTOR_PASSWORD: short } });
    for (const path of ["/mcp", "/authorize", "/oauth/token", "/oauth/register", "/.well-known/oauth-authorization-server"]) {
      const response = await app(path, { method: path === "/authorize" ? "GET" : "POST" });
      expect(response.status, path).toBe(503);
      expect(await response.text()).not.toContain(short);
    }
    const start = await app("/");
    expect(start.status).toBe(503);
    const text = await start.text();
    expect(text).toContain("at least 16 characters");
    expect(text).not.toContain(short);
  });

  it("shows the address to add once it is set up", async () => {
    const start = await run()("/");
    expect(start.status).toBe(200);
    expect(await start.text()).toContain("https://connector.test/mcp");
  });
});

describe("redirect addresses", () => {
  const allowed = [CLAUDE_REDIRECT, "http://localhost/callback"];
  it("takes Claude's own to the letter", () => {
    expect(redirectAllowed(CLAUDE_REDIRECT, allowed)).toBe(true);
    for (const uri of [
      `${CLAUDE_REDIRECT}/`,
      `${CLAUDE_REDIRECT}?a=1`,
      "https://claude.ai.evil.example/api/mcp/auth_callback",
      "https://claude.ai:444/api/mcp/auth_callback",
      "https://claude.ai@evil.example/api/mcp/auth_callback",
      "http://claude.ai/api/mcp/auth_callback",
      "",
    ]) {
      expect(redirectAllowed(uri, allowed), uri).toBe(false);
    }
  });
  it("lets only a local app choose its port", () => {
    expect(redirectAllowed("http://localhost:51234/callback", allowed)).toBe(true);
    for (const uri of ["http://localhost:51234/other", "http://127.0.0.1:51234/callback", "http://localhost.evil.example/callback", "https://localhost/callback"]) {
      expect(redirectAllowed(uri, allowed), uri).toBe(false);
    }
    expect(redirectAllowed("http://localhost:51234/callback", [CLAUDE_REDIRECT])).toBe(false);
  });
});

describe("the place a guess comes from", () => {
  it("is the same for every address of one home", () => {
    expect(network("203.0.113.7")).toBe("203.0.113.7");
    expect(network("2001:db8:1:2:aaaa::1")).toBe(network("2001:0DB8:0001:0002:ffff:1:2:3"));
    expect(network("2001:db8::1")).toBe("2001:db8:0:0");
    expect(network("2001:db8:1:3::1")).not.toBe(network("2001:db8:1:2::1"));
  });
});
