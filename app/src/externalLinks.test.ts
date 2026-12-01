import { describe, expect, it } from "vitest";

/**
 * The Tauri opener plugin used to install a click handler in every page that
 * sent `target="_blank"`, `mailto:` and `tel:` links to the system. It is gone
 * (docs/NATIVE-PHASE2.md, step 5), so a raw external link in the window would
 * navigate the webview itself or do nothing. An external link must call
 * `openLink` (backend.ts), which opens `https` links through the backend.
 *
 * This keeps the next link from being added the old way: any source file
 * that has an anchor with an `href`, a `target`, `window.open` or a
 * `mailto:`/`tel:` link must also call `openLink`.
 */
const sources = import.meta.glob("./**/*.{ts,tsx}", {
  query: "?raw",
  import: "default",
  eager: true,
}) as Record<string, string>;

const RAW_EXTERNAL_LINK =
  /<a[\s>]|\shref=|\starget=|window\.open\(|["'`]mailto:|["'`]tel:/;

describe("external links", () => {
  it("are opened through openLink, never raw", () => {
    const offenders = Object.entries(sources)
      .filter(([path]) => !/\.test\.tsx?$/.test(path))
      .filter(([, source]) => RAW_EXTERNAL_LINK.test(source))
      .filter(([, source]) => !source.includes("openLink("))
      .map(([path]) => path);
    expect(offenders).toEqual([]);
  });

  it("finds the license link, so the scan is not blind", () => {
    const withLink = Object.entries(sources)
      .filter(([path]) => !/\.test\.tsx?$/.test(path))
      .filter(([, source]) => RAW_EXTERNAL_LINK.test(source))
      .map(([path]) => path);
    expect(withLink).toContain("./views/Models.tsx");
  });
});
