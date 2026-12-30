/** The two pages a person sees: the start page and the sign-in. No scripts, no pictures, nothing from elsewhere. */

const STYLE = `
:root{color-scheme:light dark;--back:#f6f6f4;--card:#fff;--text:#1c1c1a;--soft:#5f5f5a;--line:#d9d9d3;--main:#1f5fbf;--on:#fff;--bad:#a4271b}
@media(prefers-color-scheme:dark){:root{--back:#161615;--card:#20201e;--text:#ecece6;--soft:#a9a9a1;--line:#3b3b37;--main:#8ab4f8;--on:#10203a;--bad:#ff9d90}}
*{box-sizing:border-box}
body{margin:0;min-height:100vh;display:grid;place-items:center;padding:24px 16px;background:var(--back);color:var(--text);font:16px/1.5 system-ui,sans-serif}
main{width:100%;max-width:400px;padding:28px 24px;background:var(--card);border:1px solid var(--line);border-radius:14px}
h1{margin:0 0 12px;font-size:22px;line-height:1.25}
p,ul{margin:0 0 14px}ul{padding-left:20px}
.soft{color:var(--soft);font-size:14px}
.bad{color:var(--bad);font-weight:600}
dl{margin:0 0 18px;padding:12px 14px;border:1px solid var(--line);border-radius:10px;font-size:14px}
dt{color:var(--soft)}dd{margin:0 0 8px;font-weight:600;overflow-wrap:anywhere}dd:last-child{margin:0}
label{display:block;margin-bottom:6px;font-weight:600}
input{width:100%;height:48px;padding:0 12px;font:inherit;color:inherit;background:transparent;border:1px solid var(--soft);border-radius:10px}
button{width:100%;height:48px;margin:14px 0;font:inherit;font-weight:600;color:var(--on);background:var(--main);border:0;border-radius:10px;cursor:pointer}
input:focus-visible,button:focus-visible{outline:3px solid var(--main);outline-offset:2px}
code{padding:2px 6px;background:var(--back);border-radius:6px;overflow-wrap:anywhere}
main>:last-child{margin-bottom:0}
`;

export function escape(text: string): string {
  return text.replace(/[&<>"']/g, (sign) => `&#${sign.charCodeAt(0)};`);
}

/** Names come from the app that asks. Nobody needs a long one, nor signs that turn the writing around. */
const shown = (text: string) => escape(text.replace(/[\p{Cc}\p{Cf}\p{Zl}\p{Zp}]/gu, "").slice(0, 100));

function page(title: string, body: string, status: number, sendTo: string[] = []): Response {
  const nonce = crypto.randomUUID();
  return new Response(
    `<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>${escape(title)}</title><style nonce="${nonce}">${STYLE}</style></head><body><main>${body}</main></body></html>`,
    {
      status,
      headers: {
        "content-type": "text/html; charset=utf-8",
        "content-security-policy": `default-src 'none'; style-src 'nonce-${nonce}'; form-action ${["'self'", ...sendTo].join(" ")}; frame-ancestors 'none'; base-uri 'none'`,
        "cache-control": "no-store",
        "referrer-policy": "same-origin",
        "x-content-type-options": "nosniff",
        "x-frame-options": "DENY",
        "x-robots-tag": "noindex",
      },
    },
  );
}

export function startPage(origin: string, problems: string[]): Response {
  if (problems.length > 0) {
    return page(
      "Scribe connector",
      `<h1>Almost there</h1><p>This connector can't run yet:</p><ul>${problems.map((text) => `<li>${escape(text)}</li>`).join("")}</ul><p class="soft">Change it in Cloudflare, on this Worker's page, under Settings, Variables and Secrets.</p>`,
      503,
    );
  }
  return page(
    "Scribe connector",
    `<h1>Your connector is running</h1><p>Add this address to Claude as a custom connector:</p><p><code>${escape(origin)}/mcp</code></p><p class="soft">Nobody can read anything here without your connector password.</p>`,
    200,
  );
}

export interface Asking {
  name: string;
  /** The website that vouches for the name, if one does. */
  domain: string | null;
  sendsTo: string;
  isLocal: boolean;
  redirectOrigin: string;
  dictations: boolean;
}

export function signInPage(asking: Asking, problem: string | null, status = 200): Response {
  const from = asking.domain ? `${shown(asking.name)} (${shown(asking.domain)})` : `${shown(asking.name)} (name not verified)`;
  return page(
    "Sign in - Scribe connector",
    `<h1>Let this app read your Scribe notes?</h1>
<dl><dt>App</dt><dd>${from}</dd><dt>It can read</dt><dd>${asking.dictations ? "Your notes and your dictations" : "Your notes"}</dd><dt>Then you go back to</dt><dd>${shown(asking.sendsTo)}${asking.isLocal ? " (an app on this device)" : ""}</dd></dl>
<p>Continue only if you just started this yourself.</p>
${problem ? `<p class="bad" role="alert">${escape(problem)}</p>` : ""}
<form method="post"><label for="password">Connector password</label><input id="password" name="password" type="password" autocomplete="current-password" required autofocus maxlength="300"><button>Allow and sign in</button></form>
<p class="soft">It can't change or delete anything. To stop it, close this page.</p>`,
    status,
    [asking.redirectOrigin],
  );
}

export function refusalPage(text: string, status: number): Response {
  return page("Scribe connector", `<h1>This sign-in can't continue</h1><p>${escape(text)}</p>`, status);
}
