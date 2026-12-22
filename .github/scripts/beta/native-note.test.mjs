// The note a native beta's feed carries (.github/native-beta-note.md), which
// both apps show in the update screens (parseNotes, releaseNotes.ts).
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { test } from "node:test";

const read = (path) => readFileSync(new URL(path, import.meta.url), "utf8");
const note = read("../../native-beta-note.md");
const REPOSITORY = "https://github.com/n8watkins/scribe/";

test("every link is one the app opens, to a page and heading that exist", () => {
  const links = [...note.matchAll(/\]\(([^)]+)\)/g)].map((m) => m[1]);
  assert.ok(links.length >= 2);
  for (const link of links) {
    // scribe_desktop::open::release_link refuses any other address.
    assert.ok(link.startsWith(REPOSITORY), link);
    const [, file, anchor] = link.match(/\/blob\/main\/([^#]+)(?:#(.+))?$/) ?? [];
    if (!file) continue;
    assert.ok(existsSync(new URL(`../../../${file}`, import.meta.url)), file);
    const headings = [...read(`../../../${file}`).matchAll(/^#+ (.+)$/gm)].map((m) => m[1].toLowerCase().replace(/[^a-z0-9 -]/g, "").replaceAll(" ", "-"));
    if (anchor) assert.ok(headings.includes(anchor), link);
  }
});

test("it says to turn the beta off before going back", () => {
  assert.match(note, /turn off "Get beta versions"/);
});

test("beta.yml adds it to a native beta's feed only", () => {
  const beta = read("../../workflows/beta.yml");
  const feed = beta.slice(beta.indexOf("\n  feed:"), beta.indexOf("\n  publish:"));
  assert.ok(feed.includes("WINDOWS_SHELL: ${{ inputs.windows_shell }}"));
  assert.match(feed, /if \[ "\$WINDOWS_SHELL" = "native" \]; then\n\s+notes="\$notes"\$'\\n\\n'"\$\(cat \.github\/native-beta-note\.md\)"/);
});
