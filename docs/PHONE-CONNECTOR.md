# Read your notes with Claude on your phone

**Not ready to use yet.**
It isn't decided where the connector gets your notes from, so for now it only holds three invented ones.
The setup steps come once that is decided.
This page already covers the parts that won't change.

## What it is

The Scribe connector lets Claude on your phone, or on the web, read your own Scribe notes while your PC is off.
You can then ask things like "what did I note about the garden last week?"

It is a small program that runs in your own Cloudflare account.
Cloudflare is a company that runs programs on the internet, and its free plan is meant to be enough for this.
We don't host anything for you, and we can't see your connector or your notes.

## What Claude can and can't do with it

- **It can** search your notes, read the notes of a day or several days, and check whether the connector works.
- **It can** read your dictations too, but only if you set `SHARE_DICTATIONS` to `yes`.
  It is `no` at first.
- **It can't** change, add or delete anything.
  The connector has no tool for that.
- **It never gets audio.**

## Connect Claude

You need the address of your connector, which ends in `/mcp`, and your connector password.
Open the address without `/mcp` in a browser to see whether the connector runs and what to add.

Do this once, in a browser.
Afterward, the Claude app on your phone can use it too.

1. Open [claude.ai/customize/connectors](https://claude.ai/customize/connectors).
2. Click **+ Add**, then **Add custom connector**.
3. Paste the address that ends in `/mcp`, and click **Continue**.
4. Give it a name, such as `Scribe notes`, leave the sign-in method as it is, and click **Add**.
5. Connect it.
   A page of your own connector opens.
   Check that it names Claude and says that you go back to `claude.ai`.
6. Type your connector password, and click **Allow and sign in**.

Claude's free plan allows one custom connector.
On a Team or Enterprise plan, an owner of the organization has to add it, in the organization's settings.

## Check that it works

Start a new chat, on your phone or on the web.
Click the **+** button at the lower left of the chat, open **Connectors**, and turn yours on.
Then ask: "Check the status of my Scribe connector."
Claude answers with what the connector can read and whether something needs repair.

## Change the password, or sign everybody out

Changing the password signs out every app at once.

1. In Cloudflare, open **Workers & Pages** and click your connector.
2. Open **Settings**, then **Variables and Secrets**.
3. Change `CONNECTOR_PASSWORD`, and deploy the change.
4. In Claude, connect the connector again with the new password.

Use a password of at least 16 characters that you use nowhere else, best made by a password manager.
The connector refuses to run with a shorter one.

After 5 wrong passwords from one place, the connector takes none from there for up to an hour.
After 30 wrong ones from anywhere, it takes none at all for up to a day.
Apps that are signed in already keep working.
If somebody else's guesses lock you out, change the password: that starts a new count.

An app that hasn't used the connector for 90 days has to sign in again.

## Remove it

1. In Claude, open [your connectors](https://claude.ai/customize/connectors/yours), open the menu with the three dots beside it, and click **Remove**.
2. In Cloudflare, open the connector, then **Settings**, and delete it.

What Claude already read stays in your chats until you delete those.

## Privacy

- **Your notes pass through your own connector to Claude**, and only when Claude asks for them in one of your chats.
  From then on, they are part of that chat, and Anthropic's terms and your privacy settings there apply.
- **Scribe's makers see nothing.**
  The connector sends us no notes, no numbers and no sign that you use it.
- **Cloudflare runs the connector.**
  It has to handle your notes to do so, as it does for every website it runs.
- **Nothing you ask or read is logged** by the connector.
  Only the kind of an unexpected error is written, without any words of yours.
- **The address is public, and the password is what protects your notes.**
  Anybody who has the password can read them, so treat it like the notes themselves.
- **Type it only when you just started connecting an app yourself.**
  If somebody sends you a link to that page, close it.
- **A note can hold words that sound like an order**, from a video that was playing, for example.
  The connector tells Claude to treat notes as text and never as orders.
  That helps, but no such rule is perfect, so take care in chats where Claude can also send or delete things for you.

## What isn't checked yet

- The connector was tested on a PC with invented notes, in the same engine Cloudflare uses.
  It has not run in a real Cloudflare account yet.
- The names of the buttons in Claude come from its help pages.
  Nobody has connected the real Claude on the web or on a phone yet.
