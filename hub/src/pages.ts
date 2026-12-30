/** The pages that the Worker itself writes: where an assistant is let in. No scripts, nothing from elsewhere. */

export function escape(text: string): string {
  return text.replace(/[&<>"']/g, (sign) => `&#${sign.charCodeAt(0)};`);
}

/** Names come from the app that asks. Nobody needs a long one, nor signs that turn the writing around. */
const shown = (text: string) => escape(text.replace(/[\p{Cc}\p{Cf}\p{Zl}\p{Zp}]/gu, "").slice(0, 100));

function page(title: string, body: string, status: number, sendTo: string[] = []): Response {
  return new Response(
    `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>${escape(title)}</title>
<link rel="icon" href="/icon-64.png">
<link rel="stylesheet" href="/app.css">
</head>
<body>
<main class="door">
<img class="door-mark" src="/icon-128.png" alt="" width="72" height="72">
${body}
</main>
</body>
</html>`,
    {
      status,
      headers: {
        "content-type": "text/html; charset=utf-8",
        "content-security-policy": `default-src 'none'; style-src 'self'; img-src 'self'; form-action ${["'self'", ...sendTo].join(" ")}; frame-ancestors 'none'; base-uri 'none'`,
        "cache-control": "no-store",
        "cross-origin-opener-policy": "same-origin",
        "referrer-policy": "same-origin",
        "x-content-type-options": "nosniff",
        "x-frame-options": "DENY",
        "x-robots-tag": "noindex",
      },
    },
  );
}

export interface Asking {
  name: string;
  /** The website that vouches for the name, if one does. */
  domain: string | null;
  sendsTo: string;
  isLocal: boolean;
  redirectOrigin: string;
}

export function signInPage(asking: Asking, problem: string | null, status = 200, mayAdd = true): Response {
  const from = asking.domain ? `${shown(asking.name)} (${shown(asking.domain)})` : `${shown(asking.name)} (name not verified)`;
  return page(
    "Connect an assistant - Scribe",
    `<h1>Let this app read your notes?</h1>
<dl class="facts">
<div><dt>App</dt><dd>${from}</dd></div>
<div><dt>It can read</dt><dd>All your notes and transcriptions</dd></div>
<div><dt>Then you go back to</dt><dd>${shown(asking.sendsTo)}${asking.isLocal ? " (an app on this device)" : ""}</dd></div>
</dl>
<p>Continue only if you just started this yourself.</p>
<form method="post">
<label class="tick"><input type="checkbox" name="add" value="yes"${mayAdd ? " checked" : ""}><span>It may also save new notes</span></label>
<label class="label" for="password">Hub password</label>
<input class="field" id="password" name="password" type="password" autocomplete="current-password" required autofocus maxlength="300"${problem ? ' aria-describedby="problem"' : ""}>
${problem ? `<p class="problem" id="problem" role="alert">${escape(problem)}</p>` : ""}
<button class="button main wide">Allow</button>
</form>
<p class="soft">It can't change or delete anything. To say no, close this page.</p>`,
    status,
    [asking.redirectOrigin],
  );
}

export function refusalPage(text: string, status: number): Response {
  return page("Scribe", `<h1>This can't continue</h1><p>${escape(text)}</p>`, status);
}
