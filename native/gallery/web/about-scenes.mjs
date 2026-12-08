// Today's About page in the states the native proofs picture beside it
// (native/scripts/about.ps1 -Look, native/tests/about_pictures.rs), for the
// capture of today's real app (frame-capture.mjs --about) and the box
// comparison in headless Chromium (about-boxes.mjs).
//
// Each state is one of the page's four tabs, reached as a person reaches
// it: About from the sidebar, then a click on the tab.

// The scenes, in the order the native proofs draw them, and the tab each
// opens.
export const SCENES = ["details", "releases", "features", "setup"];
const TABS = {
  details: "App details",
  releases: "Release notes",
  features: "What Scribe does",
  setup: "Setup",
};

// Opens About on `page` (already loaded with the scenario) and brings it to
// `scene`; leaves nothing hovered and nothing focused.
export async function stage(page, scene, width, height) {
  await page.locator("nav.nav-list button.nav-item", { hasText: "About" }).first().click();
  await page.locator(".view-about .settings-tabs").first().waitFor({ timeout: 15000 });
  await page.locator(".view-about .settings-tab", { hasText: TABS[scene] }).first().click();
  if (scene === "releases") await page.locator(".release-history-item").first().waitFor({ timeout: 15000 });
  if (scene === "details") await page.locator(".about-version").first().waitFor({ timeout: 15000 });
  await page.evaluate(() => document.fonts.ready);
  await page.mouse.move(width - 2, height - 2);
  await page.evaluate(() => document.activeElement && document.activeElement.blur && document.activeElement.blur());
  await page.waitForTimeout(900);
}

// Where the page's parts are, in CSS pixels.
export async function geometry(page) {
  return page.evaluate(() => {
    const box = (el) => {
      if (!el) return null;
      const r = el.getBoundingClientRect();
      return [r.x, r.y, r.width, r.height].map((v) => Math.round(v * 100) / 100);
    };
    const q = (s) => document.querySelector(s);
    const all = (s) => [...document.querySelectorAll(s)].map(box);
    const pick = (el) => {
      if (!el) return null;
      const s = getComputedStyle(el);
      return { color: s.color, fontSize: s.fontSize, fontWeight: s.fontWeight, lineHeight: s.lineHeight, fontFamily: s.fontFamily };
    };
    return {
      tabs: box(q(".view-about .settings-tabs")),
      tab: box(q(".view-about .settings-tab.is-active")),
      tabList: all(".view-about .settings-tab"),
      card: box(q(".view-about .settings-tabpanel > .panel-card")),
      lead: box(q(".view-about .about-lead")),
      blocks: all(".view-about .about-block"),
      version: box(q(".view-about .about-version")),
      buttons: all(".view-about .settings-tabpanel button"),
      localFirst: box(q(".view-about .pill.preserve")),
      releaseList: box(q(".view-about .release-history-list")),
      releases: all(".view-about .release-history-item").slice(0, 3),
      releaseHeads: all(".view-about .release-history-head").slice(0, 3),
      installed: box(q(".view-about .release-history .pill.selected")),
      releasesAll: box(q(".view-about .release-notes-all")),
      features: all(".view-about .feature-card"),
      featureIcons: all(".view-about .feature-card-icon"),
      steps: all(".view-about .about-steps li"),
      styles: {
        lead: pick(q(".view-about .about-lead")),
        blockTitle: pick(q(".view-about .about-block-head strong")),
        blockText: pick(q(".view-about .about-block small")),
        version: pick(q(".view-about .about-version")),
        releaseVersion: pick(q(".view-about .release-history-head strong")),
        releaseDate: pick(q(".view-about .release-history-head time")),
        featureTitle: pick(q(".view-about .feature-card-title")),
        featureText: pick(q(".view-about .feature-card-text")),
        stepTitle: pick(q(".view-about .about-step-body strong")),
        stepText: pick(q(".view-about .about-step-body small")),
      },
    };
  });
}

// The regions whose differing pixels are counted, in CSS pixels, from
// today's geometry of the scene: the whole window, the page, and its parts.
export function regions(g, width, height) {
  const out = { whole: [0, 0, width, height] };
  // The frame's sidebar is 190 px; the page is what is right of it and
  // under the 32 px title bar.
  out.page = [190, 32, width - 190, height - 32];
  if (g.tabs) out.tabs = g.tabs;
  if (g.card) out.card = g.card;
  return out;
}
