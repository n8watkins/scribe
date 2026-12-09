// Where each kit control lives on today's pages, and how capture.mjs puts
// it in each state the gallery draws (src/lib.rs, `SPECIMENS`, same names).
//
// Each entry: the page, the element (a Playwright selector and an optional
// text it must contain), `top` room above it for a tooltip, the states,
// `set` for a state that input cannot reach (it changes the element with
// the app's own classes and attributes and returns its undo), `focus` and
// `poke` for the part that takes the focus or the pointer, `before` for
// what opens the control's place, `clip` for a part of the element only,
// and `scenario` for the mocked backend (mock-ipc.js). Where a page has no
// element in a state (a download in progress, an error), `set` puts the
// app's own markup for it in place, copied from the component that draws
// it, so the CSS is today's.

// `disabled` on the element, or on its parts matching `target`.
export const disable = (target) => async (page, root) => {
  const loc = target ? root.locator(target) : root;
  await loc.evaluateAll((els) => els.forEach((el) => (el.disabled = true)));
  return () => loc.evaluateAll((els) => els.forEach((el) => (el.disabled = false)));
};

// Several changes at once, undone in reverse.
const all = (...steps) => async (page, root) => {
  const undos = [];
  for (const step of steps) undos.push(await step(page, root));
  return async () => {
    for (const undo of undos.reverse()) await undo();
  };
};

// A class on the element.
const withClass = (name) => async (page, root) => {
  await root.evaluate((el, name) => el.classList.add(name), name);
  return () => root.evaluate((el, name) => el.classList.remove(name), name);
};

// A property on the element (checked, value, open).
const withProp = (prop, value, target) => async (page, root) => {
  const loc = target ? root.locator(target).first() : root;
  const before = await loc.evaluate((el, prop) => el[prop], prop);
  await loc.evaluate((el, [prop, value]) => (el[prop] = value), [prop, value]);
  return () => loc.evaluate((el, [prop, value]) => (el[prop] = value), [prop, before]);
};

// The element's class list and text replaced (a pill's variants).
const pill = (cls, text) => async (page, root) => {
  const before = await root.evaluate((el) => [el.className, el.innerHTML]);
  await root.evaluate((el, [cls, text]) => {
    el.className = cls;
    el.textContent = text;
  }, [cls, text]);
  return () => root.evaluate((el, [cls, html]) => {
    el.className = cls;
    el.innerHTML = html;
  }, before);
};

const BUTTON = ["rest", "hover", "pressed", "focused", "disabled"];

export const CONTROLS = {
  "button-primary": { page: "Home", sel: ".topbar .primary-button", states: BUTTON, set: { disabled: disable() } },
  "button-secondary": { page: "Local AI", sel: "main .secondary-button", text: "Test connection", states: BUTTON, set: { disabled: disable() } },
  "button-ghost": { page: "General", sel: "main .ghost-button", text: "View releases", states: BUTTON, set: { disabled: disable() } },
  "button-danger": { page: "History", sel: "main .secondary-button.danger", text: "Clear all", states: BUTTON, set: { disabled: disable() } },
  "button-stop": { page: "Home", sel: ".topbar .stop-button", scenario: { status: "Recording" }, states: ["rest", "hover", "focused", "disabled"], set: { disabled: disable() } },
  "button-dense": { page: "Hotkeys", sel: "main .hotkeys-toolbar .secondary-button", text: "Reset to defaults", states: BUTTON, set: { disabled: disable() } },
  // The second row's buttons: the first row's tooltip opens above the top
  // of History's scrolling list, which cuts it off.
  "icon-button": { page: "History", sel: 'main .history-row:nth-child(2) .icon-button[aria-label="Copy to clipboard"]', top: 30, states: ["rest", "hover", "focused", "disabled"], set: { disabled: disable() } },
  "icon-button-danger": { page: "History", sel: 'main .history-row:nth-child(2) .icon-button.danger[aria-label="Delete transcript"]', top: 30, states: ["rest", "hover"] },
  link: { page: "Words", sel: "main .setting-more", states: ["rest", "focused"] },
  toggle: {
    page: "General",
    sel: "main .toggle:not(.is-on)",
    states: ["off", "on", "focused", "disabled-off", "disabled-on"],
    set: { on: withClass("is-on"), "disabled-off": disable(), "disabled-on": all(withClass("is-on"), disable()) },
  },
  "text-field": {
    page: "Local AI",
    sel: 'main input[type="text"]',
    states: ["rest", "placeholder", "focused", "disabled"],
    set: { placeholder: withProp("value", ""), disabled: disable() },
  },
  editor: { page: "Local AI", sel: "main textarea", states: ["rest", "focused", "disabled"], set: { disabled: disable() } },
  "drop-down": { page: "Your data", sel: "main select", states: ["rest", "hover", "focused", "disabled"], set: { disabled: disable() } },
  checkbox: {
    page: "History",
    sel: "main .history-row-select",
    states: ["rest", "checked", "hover", "focused", "disabled"],
    set: { checked: withProp("checked", true), disabled: disable() },
  },
  radio: {
    page: "Models & language",
    before: async (page) => page.locator("main .accordion-toggle").first().click(),
    sel: "main .model-row:not(.is-selected) .model-select input",
    states: ["rest", "checked", "focused", "disabled"],
    set: { checked: withProp("checked", true), disabled: disable() },
  },
  segmented: {
    page: "Dictation",
    sel: "main .setting-control .segmented-control",
    focus: "button.active-segment",
    states: ["rest", "focused", "disabled"],
    set: { disabled: disable("button") },
  },
  "segmented-dense": {
    page: "Hotkeys",
    sel: "main .hotkeys-row:nth-child(2) .trigger-segments",
    focus: "button.active-segment",
    states: ["rest", "focused", "disabled"],
    set: { disabled: disable("button") },
  },
  "setting-row": { page: "Your data", sel: "main .settings-row", states: ["rest"] },
  card: { page: "Developer", sel: "main .panel-card", states: ["rest"] },
  "sidebar-item": {
    page: "Home",
    sel: "nav.nav-list .nav-item",
    text: "Words",
    states: ["rest", "hover", "active", "focused"],
    set: { active: withClass("active") },
  },
  "sidebar-group": { page: "Home", sel: "nav.nav-list .nav-group", text: "Dictation setup", states: ["rest"] },
  tabs: {
    page: "History",
    sel: "main .settings-tabs.page-tabs",
    poke: ".settings-tab:not(.is-active)",
    // The kit's tabs are one Tab stop, the open tab (the arrow keys move
    // between them); today every tab is one. The open tab is compared.
    focus: ".settings-tab.is-active",
    states: ["rest", "hover", "focused"],
  },
  dialog: {
    page: "History",
    before: async (page) => {
      await page.locator("main .secondary-button.danger", { hasText: "Clear all" }).first().click();
      await page.mouse.move(1, 679);
    },
    sel: ".modal-panel",
    states: ["rest"],
  },
  scrollbar: {
    page: "History",
    // The list 160 px tall, so it scrolls at every window size; its
    // content is 4.22 times that (the gallery's ScrollArea copies it).
    before: async (page) => {
      const ratio = await page.locator("main .history-scroll").first().evaluate((el) => {
        el.style.flex = "none";
        el.style.height = "160px";
        el.style.minHeight = "0";
        return el.scrollHeight / el.clientHeight;
      });
      if (Math.abs(ratio - 4.22) > 0.05) console.warn(`The history list's content is ${ratio.toFixed(2)} times its height, not 4.22`);
    },
    sel: "main .history-scroll",
    // The bar only: the list's 10 px gutter, its top 160 px, with the rows
    // in the list hidden.
    clip: (box) => ({ x: box.x + box.width - 10, y: box.y, width: 10, height: 160 }),
    hideInside: "> *",
    poke: null,
    states: ["rest", "hover"],
    hoverAt: (box) => ({ x: box.x + box.width - 5, y: box.y + 20 }),
  },
  "search-field": { page: "History", sel: "main .search-field", focus: "input", states: ["rest", "focused"] },
  "settings-search": { page: "Home", sel: ".settings-search-field", focus: "input", states: ["rest", "focused"] },
  "color-field": {
    page: "Appearance",
    sel: 'main input[type="color"]',
    states: ["rest", "focused", "disabled"],
    set: { disabled: disable() },
  },
  "date-filter": {
    page: "History",
    sel: "main .filter-field",
    focus: 'input[type="date"]',
    states: ["rest", "filled", "focused", "disabled"],
    set: { filled: withProp("value", "2026-12-01", 'input[type="date"]'), disabled: disable('input[type="date"]') },
  },
  progress: {
    page: "Microphone",
    sel: "main .meter",
    states: ["meter", "download"],
    // A model download's bar (Models.tsx) in the meter's place, at 45%.
    set: {
      download: async (page, root) => {
        await root.evaluate((el) => {
          el.dataset.was = el.outerHTML;
          el.className = "progress-track";
          el.innerHTML = '<div style="width: 45%"></div>';
        });
        return () => root.evaluate((el) => {
          el.className = "meter";
        });
      },
    },
    before: async (page) => page.locator("main .meter > div").evaluate((el) => (el.style.width = "62%")),
  },
  badge: {
    page: "Microphone",
    sel: "main .pill",
    states: ["ready", "idle", "recording", "selected", "preserve", "pending", "error"],
    set: {
      ready: pill("pill ready", "Ready"),
      idle: pill("pill idle", "Idle"),
      recording: pill("pill recording", "Recording"),
      selected: pill("pill selected", "Active"),
      preserve: pill("pill preserve", "Clipboard restored"),
      pending: pill("pill pending", "Downloading"),
      error: pill("pill error", "Failed"),
    },
  },
  "status-dot": {
    page: "GitHub backup",
    sel: "main .status-dot",
    states: ["neutral", "success", "warning"],
    set: { neutral: pill("status-dot", ""), success: pill("status-dot success", ""), warning: pill("status-dot warning", "") },
  },
  kbd: { page: "Home", sel: "main kbd", states: ["rest"] },
  // A hotkey that did not register (`.hotkey-row-failed kbd`), on the
  // Toggle dictation row ("~ (tilde)").
  "kbd-failed": {
    page: "Home",
    sel: "main .hotkey-row:nth-child(2) kbd",
    states: ["rest"],
    set: {
      rest: async (page, root) => {
        await root.evaluate((el) => el.closest(".hotkey-row").classList.add("hotkey-row-failed"));
        return () => root.evaluate((el) => el.closest(".hotkey-row").classList.remove("hotkey-row-failed"));
      },
    },
  },
  "inline-error": {
    page: "Transcribe a file",
    sel: "main .inline-error",
    // InlineError (feedback.tsx) in the toolbar's place.
    before: async (page) =>
      page.locator("main .panel-card .toolbar-row").first().evaluate((el) => {
        const icon = '<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="10"></circle><line x1="12" x2="12" y1="8" y2="12"></line><line x1="12" x2="12.01" y1="16" y2="16"></line></svg>';
        el.outerHTML = `<div class="toolbar-row"><div class="inline-error" style="flex: 1; margin: 0">${icon}<span>The microphone list could not be read.</span><button class="compact-action" type="button">Refresh</button></div></div>`;
      }),
    states: ["rest"],
  },
  disclosure: {
    page: "Words",
    sel: "main details.advanced-disclosure",
    focus: "summary",
    // The line and the summary only: the open content is the page's.
    clip: (box) => ({ ...box, height: 31 }),
    states: ["closed", "open", "focused"],
    set: { open: withProp("open", true) },
  },
  // The first card that is not the chosen theme: Ocean, or Midnight when the
  // theme is Ocean (the gallery draws the same).
  "theme-card": { page: "Appearance", sel: "main .theme-card:not(.is-active)", states: ["rest", "hover", "focused"] },
  "theme-card-active": { page: "Appearance", sel: "main .theme-card.is-active", states: ["rest"] },
};
