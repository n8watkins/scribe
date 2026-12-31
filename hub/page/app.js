// @ts-check
"use strict";

/**
 * The page: notes, transcriptions and settings. Whatever comes from an entry
 * goes into the page as plain text, never as HTML: there is no innerHTML here,
 * and the page's rules (`_headers`) would stop one.
 *
 * @typedef {(method: string, path: string, body?: object) => Promise<{ status: number, data: any }>} Api
 * @typedef {"note" | "dictation"} Kind
 * @typedef {{ id: string, rev: number, kind: Kind, text: string, summary: string, made: number, offset: number | null, words: number, saved_by: string | null, device: string | null, copy_of: string | null }} Entry
 * @typedef {Omit<Entry, "summary"> & { summary: boolean, cut: boolean, excerpt: string | null }} Row
 * @typedef {{ view: "list", kind: Shown } | { view: "entry" | "edit", id: string } | { view: "new" } | { view: "record" } | { view: "settings" }} Route
 * @typedef {{ id: string, base: number, kind: Kind, text: string }} Draft
 * @typedef {Kind | "all"} Shown
 * @typedef {typeof openMicrophone} MicrophoneOpener
 * @typedef {{ when: "" | "today" | "7" | "30" | "pick", from: string, to: string, source: string, length: "" | "short" | "long", exact: boolean, without: string, order: "newest" | "oldest" }} Filters
 */

/** Said to the user as it is. */
class Trouble extends Error {}
/** The same, but it may well work a moment later. */
class Passing extends Trouble {}

/**
 * An element. Texts are added as text.
 * @template {keyof HTMLElementTagNameMap} T
 * @param {T} tag
 * @param {Record<string, any>} [more] attributes, or `onclick` and the like
 * @param {...(Node | string | null | false | undefined)} children
 * @returns {HTMLElementTagNameMap[T]}
 */
function h(tag, more = {}, ...children) {
  const element = document.createElement(tag);
  for (const [name, value] of Object.entries(more)) {
    if (name.startsWith("on")) element.addEventListener(name.slice(2), value);
    else if (value === true) element.setAttribute(name, "");
    else if (value !== false && value !== null && value !== undefined) element.setAttribute(name, String(value));
  }
  for (const child of children) if (child !== null && child !== undefined && child !== false) element.append(child);
  return element;
}

/** @param {string} name */
function icon(name) {
  const space = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(space, "svg");
  svg.setAttribute("class", "icon");
  svg.setAttribute("aria-hidden", "true");
  const use = document.createElementNS(space, "use");
  use.setAttribute("href", `#i-${name}`);
  svg.append(use);
  return svg;
}

/** @param {number} count @param {string} one @param {string} many */
const count = (count, one, many) => `${count.toLocaleString("en-US")} ${count === 1 ? one : many}`;

// ---- Days and times: by the clock of the place where an entry was made ----

/** @param {{ made: number, offset: number | null }} entry A date whose UTC parts are the local ones. */
const localDate = (entry) => new Date(entry.made + (entry.offset ?? -new Date(entry.made).getTimezoneOffset()) * 60_000);
/** @param {Date} date */
const dayOf = (date) => date.toISOString().slice(0, 10);
/** @param {Date} date @param {Intl.DateTimeFormatOptions} parts */
const inWords = (date, parts) => new Intl.DateTimeFormat("en-US", { timeZone: "UTC", ...parts }).format(date);

/** @param {Date} date A local one. @returns {"Today" | "Yesterday" | null} */
function nearDay(date) {
  const now = Date.now();
  if (dayOf(date) === dayOf(localDate({ made: now, offset: null }))) return "Today";
  if (dayOf(date) === dayOf(localDate({ made: now - 24 * 3600 * 1000, offset: null }))) return "Yesterday";
  return null;
}
/** Always with the date: "Today, December 30". @param {{ made: number, offset: number | null }} entry */
function dayName(entry) {
  const date = localDate(entry);
  const near = nearDay(date);
  const thisYear = date.getUTCFullYear() === new Date().getFullYear();
  const words = inWords(date, { ...(!near && { weekday: "long" }), month: "long", day: "numeric", ...(!thisYear && { year: "numeric" }) });
  return near ? `${near}, ${words}` : words;
}
/** @param {{ made: number, offset: number | null }} entry */
const timeOf = (entry) => inWords(localDate(entry), { hour: "numeric", minute: "2-digit" });
/** Inside of a sentence. @param {number} made */
function shortDay(made) {
  const date = localDate({ made, offset: null });
  const near = nearDay(date);
  if (near) return near.toLowerCase();
  return inWords(date, { month: "short", day: "numeric", ...(date.getUTCFullYear() !== new Date().getFullYear() && { year: "numeric" }) });
}

const NAMES = { all: "Timeline", note: "Notes", dictation: "Transcriptions" };
const PATHS = { all: "timeline", note: "notes", dictation: "transcriptions" };
const ICONS = { all: "timeline", note: "note", dictation: "mic" };

/** @param {Route} route */
function pathOf(route) {
  if (route.view === "list") return `#/${PATHS[route.kind]}`;
  if (route.view === "entry" || route.view === "edit") return `#/${route.view}/${encodeURIComponent(route.id)}`;
  return `#/${route.view}`;
}

/** @param {string} path @returns {Route} */
function readPath(path) {
  const [, view, id] = path.split("/");
  if ((view === "entry" || view === "edit") && id) {
    try {
      return { view, id: decodeURIComponent(id) };
    } catch {
      return { view: "list", kind: "all" };
    }
  }
  // Not "record": loading the page again must not open the microphone.
  if (view === "new" || view === "settings") return { view };
  return { view: "list", kind: view === "transcriptions" ? "dictation" : view === "notes" ? "note" : "all" };
}

/** @returns {Filters} */
const noFilters = () => ({ when: "", from: "", to: "", source: "", length: "", exact: false, without: "", order: "newest" });

/** @param {Api} api @param {MicrophoneOpener} [openMicrophone] @param {Sounds} [sounds] */
function startHub(api, openMicrophone, sounds) {
  const app = /** @type {HTMLElement} */ (document.getElementById("app"));
  const wide = matchMedia("(min-width: 900px)");

  // ---- Asking the hub ----

  /** @param {string} method @param {string} path @param {object} [body] */
  async function ask(method, path, body) {
    let answer;
    try {
      answer = await api(method, path, body);
    } catch {
      throw new Passing("No connection to your hub. Check your internet and try again.");
    }
    const { status, data } = answer;
    if (status === 401 && data.error === "sign_in") {
      showDoor();
      throw new Trouble("Sign in again to go on.");
    }
    if (data.error === "not_set_up") {
      showNotReady(data.problems);
      throw new Trouble("Your hub isn't set up yet.");
    }
    if (status >= 500) throw new Passing("Your hub can't answer right now. Try again in a few minutes.");
    return answer;
  }

  /** @param {unknown} error */
  const wordsOf = (error) => {
    if (error instanceof Trouble) return error.message;
    throw error;
  };

  // ---- Small things that are on every view ----

  const toast = h("div", { class: "toast", role: "status" });
  let toastTimer = 0;
  /** @param {string} words */
  function say(words) {
    toast.textContent = words;
    toast.classList.add("shown");
    clearTimeout(toastTimer);
    toastTimer = window.setTimeout(sayNothing, 4000);
  }
  const sayNothing = () => toast.classList.remove("shown");

  /**
   * A question with two answers. Escape and a press outside mean no.
   * @param {{ title: string, text: string, yes: string, no?: string, danger?: boolean }} question
   * @returns {Promise<boolean>}
   */
  function question({ title, text, yes, no = "Cancel", danger = true }) {
    return new Promise((resolve) => {
      const dialog = h(
        "dialog",
        { class: "dialog", "aria-labelledby": "question", "aria-describedby": "question-text" },
        h("h2", { id: "question" }, title),
        h("p", { id: "question-text" }, text),
        h(
          "div",
          { class: "dialog-buttons" },
          h("button", { class: "button", type: "button", autofocus: true, onclick: () => dialog.close("no") }, no),
          h("button", { class: `button ${danger ? "danger" : "main"}`, type: "button", onclick: () => dialog.close("yes") }, yes),
        ),
      );
      dialog.addEventListener("click", (event) => {
        if (event.target === dialog) dialog.close("no");
      });
      dialog.addEventListener("close", () => {
        dialog.remove();
        resolve(dialog.returnValue === "yes");
      });
      document.body.append(dialog);
      dialog.showModal();
    });
  }

  /** @param {string} text @param {string} said */
  async function copy(text, said) {
    try {
      await navigator.clipboard.writeText(text);
      say(said);
      return;
    } catch {
      // Not allowed here: the old way still may work.
    }
    const field = h("textarea", { class: "offscreen", "aria-hidden": "true", tabindex: -1 });
    field.value = text;
    const had = document.activeElement;
    document.body.append(field);
    field.select();
    const done = document.execCommand("copy");
    field.remove();
    if (had instanceof HTMLElement) had.focus();
    say(done ? said : "Couldn't copy. Select the text and copy it by hand.");
  }

  /**
   * A button that can't be pressed twice while it works.
   * @param {Record<string, any>} more @param {() => Promise<void>} work @param {...(Node | string | null)} children
   */
  function button(more, work, ...children) {
    const element = h("button", { type: "button", ...more, class: more["class"] ?? "button" }, ...children);
    element.addEventListener("click", async () => {
      if (element.getAttribute("aria-disabled") === "true") return;
      element.setAttribute("aria-disabled", "true");
      try {
        await work();
      } catch (error) {
        say(wordsOf(error));
      } finally {
        element.removeAttribute("aria-disabled");
      }
    });
    return element;
  }

  // ---- Where we are. The browser's own back button works, and so does a page that has none. ----

  /** @type {Route[]} */
  let trail = [readPath(location.hash)];
  const here = () => /** @type {Route} */ (trail.at(-1));

  /** @param {Route} route @param {{ replace?: boolean }} [how] */
  function go(route, { replace = false } = {}) {
    keepPlace();
    if (replace) trail[trail.length - 1] = route;
    else trail.push(route);
    try {
      history[replace ? "replaceState" : "pushState"]({ depth: trail.length }, "", pathOf(route));
    } catch {
      // A frame without a history of its own.
    }
    show();
  }

  function back() {
    if (trail.length > 1) {
      if (history.state?.depth === trail.length) {
        history.back();
        return;
      }
      keepPlace();
      trail.pop();
      show();
      return;
    }
    go({ view: "list", kind: list.kind }, { replace: true });
  }

  addEventListener("popstate", (event) => {
    keepPlace();
    const depth = event.state?.depth ?? 1;
    trail = trail.slice(0, depth);
    while (trail.length < depth) trail.push(here() ?? { view: "list", kind: list.kind });
    trail[trail.length - 1] = readPath(location.hash);
    if (ready) show();
  });

  // ---- The list ----

  const list = {
    /** @type {Shown} */ kind: "all",
    words: "",
    /** @type {Row[]} */ rows: [],
    /** @type {string | null} */ next: null,
    counts: { notes: 0, dictations: 0 },
    filters: noFilters(),
    /** Where entries can come from. @type {{ id: string, name: string | null }[]} */ sources: [],
    turn: 0,
    fresh: false,
    readAt: 0,
    opened: "",
    scroll: 0,
  };

  const rows = h("div", { class: "rows" });
  const more = button({ class: "button wide more", hidden: true }, () => load(true), "Show more");
  const search = h("input", {
    class: "field",
    id: "search",
    type: "search",
    enterkeyhint: "search",
    autocomplete: "off",
    spellcheck: "false",
    maxlength: 200,
  });
  const filterCount = h("span", { class: "badge", hidden: true });
  const filterButton = h("button", { class: "button square filter", type: "button", "aria-label": "Filters", title: "Filters", onclick: () => askFilters() }, icon("filters"), filterCount);
  const searchBox = h("div", { class: "search" }, icon("search"), h("label", { class: "hidden", for: "search" }, "Search"), search);
  const searchRow = h("div", { class: "search-row", role: "search" }, searchBox, filterButton);
  const chips = h("ul", { class: "chips", "aria-label": "Filters in use", hidden: true });
  const tabs = { all: tab("all"), note: tab("note"), dictation: tab("dictation") };
  const recordButton = h("button", { class: "button main record", type: "button", hidden: true, onclick: () => here().view !== "record" && go({ view: "record" }) }, icon("mic"), "Record");
  const unfinished = h("ul", { class: "panel items unfinished", "aria-label": "Recordings that aren't text yet", hidden: true });
  const listPane = h(
    "section",
    { class: "list-pane", "aria-label": "Your entries" },
    h(
      "header",
      { class: "brand" },
      h("img", { src: "icon-64.png", alt: "", width: 30, height: 30 }),
      h("h1", { class: "brand-name" }, "Scribe"),
      recordButton,
      h("a", { class: "button plain square", href: "#/new", "aria-label": "Write a note", title: "Write a note", onclick: follow({ view: "new" }) }, icon("pencil")),
      h("a", { class: "button plain square", href: "#/settings", "aria-label": "Settings", title: "Settings", onclick: follow({ view: "settings" }) }, icon("settings")),
    ),
    h(
      "div",
      { class: "tools" },
      h("nav", { class: "switch", "aria-label": "What to show" }, tabs.all, tabs.note, tabs.dictation),
      searchRow,
      chips,
    ),
    unfinished,
    rows,
    more,
  );
  const detail = h("section", { class: "detail-pane", "aria-label": "Open entry" });
  const main = h("main", { class: "panes" }, listPane, detail);

  /** @param {Shown} kind */
  function tab(kind) {
    return h("a", { href: pathOf({ view: "list", kind }), onclick: follow({ view: "list", kind }) }, icon(ICONS[kind]), NAMES[kind]);
  }

  /** A link that works without loading the page again. @param {Route} route */
  function follow(route) {
    return (/** @type {MouseEvent} */ event) => {
      if (event.ctrlKey || event.metaKey || event.shiftKey || event.button !== 0) return;
      event.preventDefault();
      go(route);
    };
  }

  function drawTabs() {
    drawFilters();
    for (const [kind, link] of Object.entries(tabs)) {
      if (kind === list.kind) link.setAttribute("aria-current", "page");
      else link.removeAttribute("aria-current");
    }
    const { notes, dictations } = list.counts;
    const amount = { all: notes + dictations, note: notes, dictation: dictations }[list.kind];
    search.placeholder = `Search ${amount === 0 ? "" : `${amount.toLocaleString("en-US")} `}${list.kind === "all" ? "entries" : NAMES[list.kind].toLowerCase()}`;
  }

  /** @param {Row} row */
  function drawRow(row) {
    const words = h("span", { class: "row-text" });
    if (row.excerpt) {
      // Every other part is a found word.
      row.excerpt.split(/[\u0002\u0003]/).forEach((part, at) => words.append(at % 2 ? h("mark", {}, part) : part));
    } else {
      words.append(row.text);
    }
    const from = row.saved_by ? `Saved by ${row.saved_by}` : row.device;
    return h(
      "li",
      {},
      h(
        "a",
        { class: "row", href: pathOf({ view: "entry", id: row.id }), "data-id": row.id, onclick: follow({ view: "entry", id: row.id }) },
        words,
        h(
          "span",
          { class: "row-facts" },
          list.kind === "all" && h("span", { class: "row-kind" }, icon(row.kind === "note" ? "note" : "mic"), row.kind === "note" ? "Note" : "Transcription"),
          h("span", {}, timeOf(row)),
          from && h("span", { class: "row-from" }, from),
          row.copy_of && h("span", { class: "tag" }, "Other version"),
          row.summary && h("span", { class: "row-summary" }, icon("sparkles"), h("span", {}, "Summary")),
        ),
      ),
    );
  }

  function drawRows() {
    drawTabs();
    const parts = [];
    let day = "";
    /** @type {HTMLElement | null} */
    let items = null;
    for (const row of list.rows) {
      const name = dayName(row);
      if (name !== day || !items) {
        day = name;
        items = h("ul", { class: "panel" });
        parts.push(h("h2", { class: "day" }, name), items);
      }
      items.append(drawRow(row));
    }
    if (list.fresh && parts.length === 0) parts.push(drawNothing());
    rows.replaceChildren(...parts);
    more.hidden = !list.next;
    markOpened();
  }

  function drawNothing() {
    if (filtersInUse().length > 0) {
      return h(
        "div",
        { class: "nothing" },
        h("p", {}, list.words ? `Nothing found for "${list.words}" with these filters.` : "Nothing fits these filters."),
        h("button", { class: "button", type: "button", onclick: () => setFilters(noFilters()) }, "Clear filters"),
      );
    }
    if (list.words) {
      return h(
        "div",
        { class: "nothing" },
        h("p", {}, `Nothing found for "${list.words}".`),
        list.kind !== "all" && h("button", { class: "button", type: "button", onclick: () => go({ view: "list", kind: "all" }) }, "Search everything"),
      );
    }
    return h(
      "div",
      { class: "nothing" },
      h("p", {}, { all: "Nothing here yet.", note: "No notes yet.", dictation: "No transcriptions yet." }[list.kind]),
      h("p", { class: "soft" }, `${canHear ? "Record something here" : "Write a note here"}, or connect Scribe on your PC in Settings.`),
    );
  }

  function markOpened() {
    const route = here();
    const id = route.view === "entry" || route.view === "edit" ? route.id : "";
    for (const link of rows.querySelectorAll("a.row")) {
      if (link.getAttribute("data-id") === id) link.setAttribute("aria-current", "true");
      else link.removeAttribute("aria-current");
    }
  }

  /** @param {boolean} [onward] the next page, instead of the list anew */
  async function load(onward = false) {
    const turn = ++list.turn;
    const query = askedFor();
    if (onward && list.next) query.set("after", list.next);
    listPane.setAttribute("aria-busy", "true");
    try {
      const { status, data } = await ask("GET", `entries?${query}`);
      // Something else was asked for meanwhile.
      if (turn !== list.turn) return;
      if (status !== 200) throw new Trouble("That didn't work. Load the page again.");
      const had = new Set(onward ? list.rows.map(({ id }) => id) : []);
      const added = data.entries.filter((/** @type {Row} */ row) => !had.has(row.id));
      list.rows = onward ? [...list.rows, ...added] : added;
      list.next = data.next;
      list.fresh = true;
      list.readAt = Date.now();
      const focused = document.activeElement === more;
      drawRows();
      if (focused && added[0]) rowLink(added[0].id)?.focus();
    } catch (error) {
      if (turn !== list.turn || !ready) return;
      const words = wordsOf(error);
      if (list.rows.length > 0) say(words);
      else rows.replaceChildren(h("div", { class: "nothing", role: "alert" }, h("p", {}, words), button({}, () => load(), "Try again")));
    } finally {
      if (turn === list.turn) listPane.removeAttribute("aria-busy");
    }
  }

  async function readCounts() {
    const { data } = await ask("GET", "start");
    readStart(data);
    drawTabs();
  }

  /** @param {any} data */
  function readStart(data) {
    list.counts = data.counts;
    list.sources = data.sources ?? [];
    canHear = openMicrophone !== undefined && data.can_hear === true;
    searchMic.hidden = !canHear;
    recordButton.hidden = !canHear;
    void drawUnfinished();
  }

  /** After a change that this page made itself. */
  function refresh() {
    void load();
    readCounts().catch(() => undefined);
  }

  /** @param {string} id */
  const rowLink = (id) => /** @type {HTMLElement | null} */ (rows.querySelector(`a[data-id="${CSS.escape(id)}"]`));

  let typing = 0;
  search.addEventListener("input", () => {
    clearTimeout(typing);
    typing = window.setTimeout(() => {
      if (search.value.trim() === list.words) return;
      list.words = search.value.trim();
      void load();
    }, 250);
  });
  search.addEventListener("keydown", (event) => {
    // Puts the phone's keyboard away, so that the results can be seen.
    if (event.key === "Enter" && !wide.matches) search.blur();
  });

  // ---- Filters ----

  /** @param {{ id: string, name: string | null }} source */
  const sourceName = ({ id, name }) => name ?? (id === "page" ? "This page" : "Saved by an assistant");
  const LENGTHS = { short: "Under 50 words", long: "200 words or more" };

  /** The question for the hub: what to look for, and in what. */
  function askedFor() {
    const { when, from, to, source, length, exact, without, order } = list.filters;
    const query = new URLSearchParams({ kind: list.kind });
    if (list.words) query.set("words", list.words);
    if (list.words && exact) query.set("exact", "1");
    if (without) query.set("without", without);
    const today = dayOf(localDate({ made: Date.now(), offset: null }));
    if (when === "today") query.set("from", today);
    // Today is one of the days.
    else if (when === "7" || when === "30") query.set("from", dayOf(new Date(Date.parse(today) - (Number(when) - 1) * 24 * 3600 * 1000)));
    else if (when === "pick") {
      if (from) query.set("from", from);
      if (to) query.set("to", to);
    }
    if (source) query.set("source", source);
    if (length) query.set("length", length);
    if (order !== "newest") query.set("order", order);
    return query;
  }

  /** In words, each with the change that takes it away. @returns {[string, Partial<Filters>][]} */
  function filtersInUse() {
    const { when, from, to, source, length, exact, without, order } = list.filters;
    /** @param {string} day */
    const said = (day) => inWords(new Date(`${day}T00:00:00Z`), { month: "short", day: "numeric", ...(day.slice(0, 4) !== String(new Date().getFullYear()) && { year: "numeric" }) });
    const days = when === "pick" ? (from && to ? (from === to ? said(from) : `${said(from)} to ${said(to)}`) : from ? `Since ${said(from)}` : `Until ${said(to)}`) : { "": "", today: "Today", 7: "Last 7 days", 30: "Last 30 days" }[when];
    const place = list.sources.find(({ id }) => id === source);
    /** @type {[string | false | "", Partial<Filters>][]} */
    const all = [
      [days, { when: "", from: "", to: "" }],
      [source && (place ? sourceName(place) : "One place"), { source: "" }],
      [length && LENGTHS[length], { length: "" }],
      [exact && "Exact words", { exact: false }],
      [without && `Without "${without}"`, { without: "" }],
      [order === "oldest" && "Oldest first", { order: "newest" }],
    ];
    return /** @type {[string, Partial<Filters>][]} */ (all.filter(([words]) => words));
  }

  function drawFilters() {
    const used = filtersInUse();
    filterCount.textContent = String(used.length);
    filterCount.hidden = used.length === 0;
    filterButton.setAttribute("aria-label", used.length === 0 ? "Filters" : `Filters, ${used.length} in use`);
    chips.hidden = used.length === 0;
    chips.replaceChildren(
      ...used.map(([words, without]) =>
        h("li", {}, h("button", { class: "chip", type: "button", "aria-label": `Remove the filter ${words}`, onclick: () => setFilters({ ...list.filters, ...without }) }, h("span", {}, words), icon("x"))),
      ),
    );
  }

  /** @param {Filters} filters */
  function setFilters(filters) {
    const had = chips.contains(document.activeElement) || rows.contains(document.activeElement);
    list.filters = filters;
    drawFilters();
    if (had) filterButton.focus({ preventScroll: true });
    if (wide.matches) listPane.scrollTop = 0;
    else scrollTo(0, 0);
    void load();
  }

  /**
   * One of a few, to press.
   * @param {string} name @param {string} legend @param {[string, string][]} choices @param {string} chosen
   */
  function pills(name, legend, choices, chosen) {
    return h(
      "fieldset",
      { class: "pills" },
      h("legend", { class: "label" }, legend),
      ...choices.map(([value, label]) => h("label", { class: "pill" }, h("input", { type: "radio", name, value, checked: value === chosen }), h("span", {}, label))),
    );
  }

  /** @param {string} name @param {string} words @param {boolean} on */
  const tick = (name, words, on) => h("label", { class: "tick" }, h("input", { type: "checkbox", name, checked: on }), h("span", {}, words));

  function askFilters() {
    const now = list.filters;
    const from = h("input", { class: "field", type: "date", name: "from", id: "filter-from", value: now.from });
    const to = h("input", { class: "field", type: "date", name: "to", id: "filter-to", value: now.to });
    const days = h("div", { class: "days", hidden: now.when !== "pick" }, h("label", { class: "label", for: "filter-from" }, "From"), h("label", { class: "label", for: "filter-to" }, "To"), from, to);
    const form = h(
      "form",
      { class: "filters", method: "dialog" },
      h("div", { class: "sheet-head" }, h("h2", { id: "filters-title" }, "Filters"), h("button", { class: "button plain square", type: "button", "aria-label": "Close", title: "Close", onclick: () => dialog.close() }, icon("x"))),
      h(
        "div",
        { class: "sheet-body" },
        pills("when", "When", [["", "Any time"], ["today", "Today"], ["7", "Last 7 days"], ["30", "Last 30 days"], ["pick", "Choose days"]], now.when),
        days,
        list.sources.length > 1 && pills("source", "Where from", [["", "Anywhere"], ...list.sources.map((source) => /** @type {[string, string]} */ ([source.id, sourceName(source)]))], now.source),
        pills("length", "Length", [["", "Any"], ["short", LENGTHS.short], ["long", LENGTHS.long]], now.length),
        pills("order", "Order", [["newest", "Newest first"], ["oldest", "Oldest first"]], now.order),
        h(
          "div",
          { class: "words" },
          h("label", { class: "label", for: "filter-without" }, "Without these words"),
          h("input", { class: "field", id: "filter-without", name: "without", maxlength: 200, autocomplete: "off", spellcheck: "false", value: now.without }),
          tick("exact", "Search for the exact words, in that order", now.exact),
        ),
      ),
      h("div", { class: "sheet-buttons" }, h("button", { class: "button", type: "button", onclick: () => apply(noFilters()) }, "Clear all"), h("button", { class: "button main", type: "button", onclick: () => use() }, "Show entries")),
    );
    /** @param {Filters} filters */
    const apply = (filters) => {
      dialog.close();
      setFilters(filters);
    };
    form.addEventListener("change", () => {
      days.hidden = new FormData(form).get("when") !== "pick";
    });
    form.addEventListener("keydown", (event) => {
      if (event.key !== "Enter" || !(event.target instanceof HTMLInputElement)) return;
      event.preventDefault();
      use();
    });
    const use = () => {
      const said = new FormData(form);
      /** @param {string} name */
      const word = (name) => String(said.get(name) ?? "").trim();
      const picked = word("when") === "pick" ? [word("from"), word("to")] : ["", ""];
      // The other way round is meant the same.
      if (picked[0] && picked[1]) picked.sort();
      const when = /** @type {Filters["when"]} */ (word("when") === "pick" && !picked[0] && !picked[1] ? "" : word("when"));
      apply({
        when,
        from: picked[0] ?? "",
        to: picked[1] ?? "",
        source: word("source"),
        length: /** @type {Filters["length"]} */ (word("length")),
        exact: said.has("exact"),
        without: word("without"),
        order: word("order") === "oldest" ? "oldest" : "newest",
      });
    };
    const dialog = h("dialog", { class: "dialog sheet", "aria-labelledby": "filters-title" }, form);
    dialog.addEventListener("click", (event) => {
      if (event.target === dialog) dialog.close();
    });
    dialog.addEventListener("close", () => dialog.remove());
    document.body.append(dialog);
    dialog.showModal();
  }

  // ---- Talking: the sound goes to the hub, which sends back the words and keeps no sound ----

  let canHear = false;
  /** What is being recorded or saved: only one at a time. @type {{ leave(): void } | null} */
  let listening = null;

  /** @param {unknown} error */
  function whyNoSound(error) {
    const name = error instanceof DOMException ? error.name : "";
    if (name === "NotAllowedError") return "This page may not use your microphone. Allow it in the browser's settings for this page, and try again.";
    if (name === "NotFoundError") return "No microphone found.";
    if (name === "NotReadableError") return "Another app is using your microphone. Close it and try again.";
    return "The microphone didn't start. Try again.";
  }

  /** @param {Blob} sound @returns {Promise<string>} */
  async function hear(sound) {
    const { status, data } = await ask("POST", "hear", sound);
    if (status === 429) {
      const next = new Date();
      next.setUTCHours(24, 0, 0, 0);
      throw new Trouble(`Today's free talking time is used up. It starts again ${next.getDate() === new Date().getDate() ? "" : "tomorrow "}at ${new Intl.DateTimeFormat("en-US", { hour: "numeric", minute: "2-digit" }).format(next)}.`);
    }
    if (status !== 200) throw new Trouble("Couldn't turn that into text. Try again.");
    return data.text.trim();
  }

  /** @param {number} time */
  const wait = (time) => new Promise((/** @type {(nothing?: unknown) => void} */ resolve) => setTimeout(resolve, time));
  /** It tries again by itself for half a minute, before it asks somebody to. */
  const TRIES = 4;

  /**
   * One failure must not stop a long recording: waits a little longer each time.
   * @param {Blob} sound
   * @param {{ failures?: { count: number }, goOn?: () => boolean, pause?: (time: number) => Promise<unknown> }} [how]
   *   `goOn` says whether to try for as long as it takes
   */
  async function hearPatiently(sound, { failures = { count: 0 }, goOn = () => false, pause = wait } = {}) {
    failures.count = 0;
    for (;;) {
      try {
        return await hear(sound);
      } catch (error) {
        if (!(error instanceof Passing) || (++failures.count > TRIES && !goOn())) throw error;
        await pause(Math.min(30, 2 ** failures.count) * 1000);
      }
    }
  }

  /** @param {string} text @param {string} more */
  const join = (text, more) => (text && more ? `${text} ${more}` : text || more);

  /**
   * From opening the microphone until the last word is there. What was said
   * and isn't text yet is kept, so that a failure loses nothing.
   * @param {{ onState: (state: "listening" | "behind" | "working" | "failed", why: string) => void, onLevel: (level: number) => void, onSeconds: (seconds: number) => void, onPiece?: (sound: Blob) => void, onText: (text: string) => void, onEnd: (heard: boolean) => void }} to
   */
  function listen({ onState, onLevel, onSeconds, onPiece, onText, onEnd }) {
    /** @type {Blob[]} */
    const waiting = [];
    /** @type {OpenMicrophone | null} */
    let recording = null;
    let over = false;
    let stopped = false;
    /** The microphone has delivered its last piece. */
    let complete = false;
    let working = false;
    const failures = { count: 0 };
    /** Ends a pause between two tries. @type {(nothing?: unknown) => void} */
    let wake = () => undefined;
    let timer = 0;

    /** @param {boolean} heard */
    const end = (heard) => {
      if (over) return;
      over = true;
      clearInterval(timer);
      onEnd(heard);
    };
    const work = async () => {
      if (working) return;
      working = true;
      try {
        while (waiting[0] && !over) {
          if (stopped) onState("working", "");
          const text = await hearPatiently(waiting[0], {
            failures,
            // While somebody talks there is time. After that, somebody waits.
            goOn: () => !stopped,
            pause: async (time) => {
              await Promise.race([wait(time), new Promise((resolve) => (wake = resolve))]);
              if (over) throw new Trouble("Not needed anymore.");
            },
          });
          if (over) return;
          waiting.shift();
          onText(text);
        }
        if (complete) end(true);
      } catch (error) {
        const why = wordsOf(error);
        // While somebody still talks, the next piece tries again.
        if (!over) onState(stopped ? "failed" : "behind", why);
      } finally {
        working = false;
      }
    };

    /** @type {MicrophoneOpener} */ (openMicrophone)({
      onLevel,
      onPiece: (sound) => {
        waiting.push(sound);
        onPiece?.(sound);
        void work();
      },
      // Unplugged, or no longer allowed: what was said until then is saved.
      onEnd: () => void stop(),
    }).then(
      (opened) => {
        if (over) return opened.cancel();
        recording = opened;
        if (stopped) return void finish(opened);
        const since = Date.now();
        onState("listening", "");
        timer = window.setInterval(() => onSeconds(Math.floor((Date.now() - since) / 1000)), 250);
      },
      (error) => {
        if (over) return;
        end(false);
        say(whyNoSound(error));
      },
    );
    const stop = async () => {
      if (stopped || over) return;
      stopped = true;
      clearInterval(timer);
      onState("working", "");
      failures.count = 0;
      wake();
      if (recording) await finish(recording);
    };
    /** @param {OpenMicrophone} opened */
    const finish = async (opened) => {
      await opened.stop();
      complete = true;
      await work();
    };
    return {
      stop,
      cancel: () => {
        recording?.cancel();
        end(false);
      },
      again: work,
    };
  }

  /** @param {number} seconds */
  const clock = (seconds) => {
    const rest = `${String(Math.floor(seconds / 60) % 60).padStart(seconds < 3600 ? 1 : 2, "0")}:${String(seconds % 60).padStart(2, "0")}`;
    return seconds < 3600 ? rest : `${Math.floor(seconds / 3600)}:${rest}`;
  };

  /** Bars that move with the voice. @param {number} many */
  function drawMeter(many) {
    const bars = Array.from({ length: many }, () => h("i", {}));
    const levels = bars.map(() => 0);
    const element = h("span", { class: "meter", "aria-hidden": "true" }, ...bars);
    /** @param {number} level */
    const onLevel = (level) => {
      levels.shift();
      levels.push(level);
      bars.forEach((bar, at) => (bar.style.transform = `scaleY(${Math.max(0.06, Math.min(1, levels[at] ?? 0))})`));
    };
    return { element, onLevel };
  }

  /** A new recording: it saves itself when it is stopped, also by leaving. */
  function drawRecorder() {
    document.title = "Recording - Scribe";
    listening?.leave();
    sayNothing();
    const id = newId();
    let text = "";
    let seconds = 0;
    let asNote = false;
    let discarded = false;
    /** Something went wrong, and somebody has to press "Try again". */
    let stuck = false;
    /** How many pieces are text. */
    let done = 0;
    let soundFails = false;

    const meter = drawMeter(40);
    const time = h("p", { class: "record-time", role: "timer" }, "0:00");
    const state = h("p", { class: "record-state", role: "status" }, "Starting the microphone");
    const words = h("p", { class: "text" });
    const hint = h("p", { class: "soft" }, "Your words show up here while you talk.");
    const live = h("div", { class: "record-words", tabindex: 0, role: "region", "aria-label": "What you said" }, hint, words);
    const noteTick = h("input", { type: "checkbox", onchange: () => {
      asNote = noteTick.checked;
      sounds?.mark(id, asNote).catch(() => undefined);
      sayWhere();
    } });
    const where = h("p", { class: "soft record-note", role: "status" });
    const sayWhere = () => (where.textContent = `Goes to your ${asNote ? "notes" : "transcriptions"}.${sounds ? " The sound stays on this device." : ""}`);
    sayWhere();
    const noteButton = h("label", { class: "pill note-pill" }, noteTick, h("span", {}, icon("note"), "Note"));
    const stopButton = h("button", { class: "button stop", type: "button", "data-focus": true, onclick: () => heard.stop() }, icon("stop"), "Stop");
    const againButton = h("button", { class: "button main", type: "button", hidden: true, onclick: () => again() }, "Try again");
    const discard = async () => {
      if (seconds >= 3 || text) {
        if (!(await question({ title: "Discard this recording?", text: "The words and the sound go away. You can't undo this.", yes: "Discard", no: "Keep it" }))) return;
      }
      discarded = true;
      heard.cancel();
      forget();
      say("Discarded");
    };
    /** Nothing of it stays. */
    const forget = () => {
      if (listening === self) listening = null;
      sounds?.drop(id).catch(() => undefined);
      if (box.isConnected) leaveEntry();
    };

    /** @param {string} why */
    const failed = (why) => {
      state.textContent = why;
      state.classList.add("problem");
      againButton.hidden = false;
      stopButton.hidden = true;
      stuck = true;
      if (sounds) hint.textContent = "What you said is kept on this device.";
      if (live.isConnected) return;
      say(sounds ? `${why} Your recording waits in the Timeline.` : why);
      giveUp();
    };
    /** Nobody looks at it anymore: what is there can be finished from the Timeline. */
    const giveUp = () => {
      if (listening === self) listening = null;
      heard.cancel();
      void sounds?.leave(id).then(drawUnfinished, () => undefined);
    };
    let unsaved = false;
    const again = async () => {
      stuck = false;
      againButton.hidden = true;
      state.classList.remove("problem");
      if (unsaved) await save();
      else await heard.again();
    };

    const began = Date.now();
    const save = async () => {
      unsaved = true;
      if (!text) {
        forget();
        return say("Nobody spoke, so nothing was saved.");
      }
      state.textContent = "Saving";
      try {
        const { status, data } = await ask("PUT", `entries/${encodeURIComponent(id)}`, { base: 0, kind: asNote ? "note" : "dictation", text, started: began, stopped: began + seconds * 1000, offset: -new Date().getTimezoneOffset() });
        if (discarded) return void ask("DELETE", `entries/${encodeURIComponent(id)}`).then(refresh, () => undefined);
        if (status !== 200) throw new Trouble("Couldn't save. Your recording is still here. Try again.");
        if (listening === self) listening = null;
        sounds?.saved(id).catch(() => undefined);
        refresh();
        if (live.isConnected) go({ view: "entry", id: data.entry.id }, { replace: true });
        say(asNote ? "Saved to your notes" : "Saved to your transcriptions");
      } catch (error) {
        if (!discarded) failed(wordsOf(error));
      }
    };

    const heard = listen({
      onState: (now, why) => {
        if (now === "failed") return failed(why);
        if (now === "behind") return void (where.textContent = sounds ? `${why} Go on talking: the sound is kept on this device.` : why);
        state.textContent = now === "listening" ? "Listening" : "Turning the last words into text";
        box.dataset.state = now;
        if (now !== "listening") stopButton.setAttribute("aria-disabled", "true");
      },
      onLevel: meter.onLevel,
      onSeconds: (now) => {
        seconds = now;
        time.textContent = clock(now);
      },
      onPiece: (sound) => {
        sounds?.add(id, sound).catch((error) => {
          if (soundFails) return;
          soundFails = true;
          where.textContent = error?.name === "QuotaExceededError" ? "This device is full, so it can't keep more of the sound. Your words go on." : "This browser can't keep the sound. Your words go on.";
        });
      },
      onText: (more) => {
        text = join(text, more);
        done += 1;
        sounds?.heard(id, done, text).catch(() => undefined);
        if (!text) return;
        hint.hidden = true;
        words.textContent = text;
        live.scrollTop = live.scrollHeight;
      },
      onEnd: (all) => {
        if (all) void save();
        // Not when it is given up: then its sound waits in the Timeline.
        else if (!stuck && !discarded) forget();
      },
    });
    const self = { leave: () => (stuck ? giveUp() : void heard.stop()) };
    listening = self;

    const box = h(
      "div",
      { class: "recorder", "data-state": "starting" },
      h("h1", { class: "hidden" }, "Recording"),
      h("div", { class: "record-top" }, time, meter.element, state),
      live,
      h("div", { class: "record-buttons" }, h("button", { class: "button", type: "button", onclick: discard }, "Discard"), stopButton, againButton, noteButton),
      where,
    );
    draw(box);
  }

  addEventListener("beforeunload", (event) => {
    if (listening) event.preventDefault();
  });

  // ---- Recordings that were cut off: by a crash, an empty battery or no connection ----

  /** What this page is turning into text now, each with its line. @type {Map<string, HTMLElement>} */
  const finishing = new Map();
  let unfinishedTurn = 0;
  /** What another tab works on, or a crashed one: the browser takes a moment to notice that. @type {Set<string>} */
  const elsewhere = new Set();

  async function drawUnfinished() {
    const turn = ++unfinishedTurn;
    const all = await sounds?.list().catch(() => []);
    if (turn !== unfinishedTurn) return;
    for (const { id, saved, busy } of all ?? []) {
      if (saved || !busy || finishing.has(id) || elsewhere.has(id)) continue;
      elsewhere.add(id);
      void sounds?.free(id).then(
        () => {
          elsewhere.delete(id);
          return drawUnfinished();
        },
        () => undefined,
      );
    }
    const left = (all ?? []).filter(({ id, saved, busy }) => finishing.has(id) || (!saved && !busy));
    unfinished.replaceChildren(...left.map((one) => finishing.get(one.id) ?? drawCutOff(one)));
    unfinished.hidden = left.length === 0 || list.kind !== "all";
  }

  /** @param {Recording} recording */
  function drawCutOff(recording) {
    const { id, made, seconds } = recording;
    const state = h("span", { class: "soft", role: "status" }, `${clock(Math.round(seconds))} long, not turned into text yet`);
    const finishButton = button(
      { class: "button main", hidden: !canHear },
      async () => {
        finishing.set(id, item);
        deleteButton.hidden = true;
        try {
          await finishRecording(recording, (words) => (state.textContent = words));
        } catch (error) {
          state.textContent = wordsOf(error);
          deleteButton.hidden = false;
          await sounds?.leave(id);
        } finally {
          finishing.delete(id);
        }
      },
      "Turn into text",
    );
    const deleteButton = button(
      {},
      async () => {
        if (!(await question({ title: "Delete this recording?", text: "It isn't text yet, and its sound is only on this device. You can't undo this.", yes: "Delete" }))) return;
        await sounds?.drop(id);
        say("Deleted");
        await drawUnfinished();
      },
      "Delete",
    );
    const item = h(
      "li",
      { class: "item" },
      h("div", { class: "item-words" }, h("b", {}, `Recording from ${shortDay(made)}, ${timeOf({ made, offset: null })}`), state),
      h("div", { class: "item-buttons" }, finishButton, deleteButton),
    );
    return item;
  }

  /** Goes on after the last piece that is text. @param {Recording} recording @param {(words: string) => void} tell */
  async function finishRecording({ id, made, seconds, pieces, note }, tell) {
    if (!sounds) return;
    // Another tab may have it, or it came further since the line was drawn.
    const now = (await sounds.list()).find((one) => one.id === id);
    if (!now || now.saved || now.busy) throw new Trouble("Another tab has it already.");
    let { heard: at, text } = now;
    await sounds.heard(id, at, text);
    for (; at < pieces; at += 1) {
      tell(`Turning it into text, ${at + 1} of ${pieces}`);
      const piece = await sounds.piece(id, at);
      text = join(text, piece ? await hearPatiently(piece) : "");
      await sounds.heard(id, at + 1, text);
    }
    if (!text) {
      await sounds.drop(id);
      say("Nobody spoke, so nothing was saved.");
    } else {
      tell("Saving");
      const { status } = await ask("PUT", `entries/${encodeURIComponent(id)}`, { base: 0, kind: note ? "note" : "dictation", text, started: Math.round(made), stopped: Math.round(made + seconds * 1000), offset: -new Date(made).getTimezoneOffset() });
      if (status === 410) throw new Trouble("Your hub doesn't take it: it was deleted, or it is older than what you keep there.");
      if (status !== 200) throw new Trouble("Couldn't save it. Try again.");
      await sounds.saved(id);
      say(note ? "Saved to your notes" : "Saved to your transcriptions");
      refresh();
    }
    finishing.delete(id);
    await drawUnfinished();
  }

  const searchMic = h("button", { class: "button plain square search-mic", type: "button", "aria-label": "Say what to search for", title: "Say what to search for", hidden: true }, icon("mic"));
  searchBox.append(searchMic);
  searchMic.addEventListener("click", () => {
    listening?.leave();
    const meter = drawMeter(20);
    const words = h("span", { class: "talk-words", role: "status" }, "Starting the microphone");
    const time = h("span", { class: "talk-time", hidden: true }, "0:00");
    const stopper = h("button", { class: "button main", type: "button", hidden: true, onclick: () => heard.stop() }, icon("stop"), "Stop");
    const retry = h("button", { class: "button main", type: "button", hidden: true, onclick: () => heard.again() }, "Try again");
    const place = h("div", { class: "search-talk" }, h("button", { class: "button plain square", type: "button", "aria-label": "Don't search", title: "Don't search", onclick: () => heard.cancel() }, icon("x")), meter.element, time, words, stopper, retry);
    meter.element.hidden = true;
    let said = "";
    const heard = listen({
      onState: (now, why) => {
        if (now === "behind") return;
        const open = now === "listening";
        meter.element.hidden = !open;
        time.hidden = !open;
        stopper.hidden = !open;
        words.hidden = open;
        words.textContent = why || "Turning it into text";
        retry.hidden = now !== "failed";
        if (open) stopper.focus({ preventScroll: true });
      },
      onLevel: meter.onLevel,
      onSeconds: (seconds) => (time.textContent = clock(seconds)),
      onText: (text) => {
        // A search has no full stop.
        said = join(said, text).replace(/[.!?\u2026]+$/u, "").trim();
      },
      onEnd: (all) => {
        if (listening === self) listening = null;
        place.remove();
        searchRow.classList.remove("busy");
        searchMic.focus({ preventScroll: true });
        if (!all || !said) return;
        search.value = said.slice(0, 200);
        list.words = search.value;
        void load();
      },
    });
    const self = { leave: heard.cancel };
    listening = self;
    searchRow.classList.add("busy");
    searchRow.append(place);
  });

  new IntersectionObserver(
    (seen) => {
      if (seen.some(({ isIntersecting }) => isIntersecting) && !more.hidden && !listPane.hasAttribute("aria-busy")) void load(true);
    },
    { rootMargin: "500px" },
  ).observe(more);

  document.addEventListener("visibilitychange", () => {
    const atTop = (wide.matches ? listPane.scrollTop : scrollY) < 200;
    if (document.visibilityState === "visible" && ready && atTop && list.next !== undefined && Date.now() - list.readAt > 20_000) refresh();
  });

  // ---- Showing a view ----

  let ready = false;
  /** Only the newest view may draw. */
  let viewTurn = 0;

  function keepPlace() {
    if (here().view === "list") list.scroll = scrollY;
  }

  function show() {
    const turn = ++viewTurn;
    const route = here();
    silence();
    if (route.view !== "record") listening?.leave();
    if (!main.isConnected) app.replaceChildren(main);
    main.dataset.view = route.view;
    if (route.view === "list") {
      document.title = `${NAMES[route.kind]} - Scribe`;
      const changed = list.kind !== route.kind || !list.fresh;
      list.kind = route.kind;
      drawNoDetail();
      void drawUnfinished();
      if (changed) {
        list.rows = [];
        list.next = null;
        list.fresh = false;
        drawRows();
        void load();
        if (!wide.matches) scrollTo(0, 0);
      } else {
        markOpened();
        if (!wide.matches) scrollTo(0, list.scroll);
      }
      if (list.opened) rowLink(list.opened)?.focus({ preventScroll: true });
      list.opened = "";
      return;
    }
    drawTabs();
    if (!list.fresh && wide.matches) void load();
    markOpened();
    if (route.view === "settings") {
      document.title = "Settings - Scribe";
      void showSettings(turn);
    } else if (route.view === "new") {
      document.title = "New note - Scribe";
      drawEditor(readDraft("new") ?? { id: newId(), base: 0, kind: "note", text: "" }, "new");
    } else if (route.view === "record") {
      drawRecorder();
    } else {
      list.opened = route.id;
      void showEntry(route, turn);
    }
    if (!wide.matches) scrollTo(0, 0);
  }

  /** @param {...(Node | null)} parts */
  function draw(...parts) {
    detail.replaceChildren(...parts.filter((part) => part !== null));
    detail.scrollTop = 0;
    /** @type {HTMLElement | null} */ (detail.querySelector("[data-focus]"))?.focus({ preventScroll: true });
  }

  function drawNoDetail() {
    detail.replaceChildren(h("div", { class: "empty" }, icon("note"), h("p", {}, "Choose an entry to read it here.")));
  }

  /** @param {string} title */
  const backButton = (title) => h("button", { class: "button plain square back", type: "button", "aria-label": title, title, onclick: back }, icon("back"));

  // ---- One entry ----

  /** @param {{ view: "entry" | "edit", id: string }} route @param {number} turn */
  async function showEntry(route, turn) {
    document.title = "Scribe";
    if (!wide.matches) detail.replaceChildren(h("p", { class: "waiting" }, "Opening"));
    try {
      const { status, data } = await ask("GET", `entries/${encodeURIComponent(route.id)}`);
      if (turn !== viewTurn) return;
      if (status !== 200) {
        draw(h("div", { class: "bar" }, backButton("Back to the list")), h("div", { class: "nothing" }, h("p", { tabindex: -1, "data-focus": true }, "This entry isn't in your hub anymore.")));
        return;
      }
      if (route.view === "edit") drawEditor(readDraft(data.id) ?? { id: data.id, base: data.rev, kind: data.kind, text: data.text }, data.id, data);
      else drawEntry(data);
    } catch (error) {
      if (turn !== viewTurn || !ready) return;
      const words = wordsOf(error);
      draw(
        h("div", { class: "bar" }, backButton("Back to the list")),
        h("div", { class: "nothing", role: "alert" }, h("p", {}, words), button({}, async () => showEntry(route, viewTurn), "Try again")),
      );
    }
  }

  /** @param {Entry} entry */
  function drawEntry(entry) {
    const isNote = entry.kind === "note";
    const day = dayName(entry);
    document.title = `${isNote ? "Note" : "Transcription"}, ${day} - Scribe`;
    const soundPlace = h("div", { class: "sound", hidden: true });
    void drawSound(entry.id, soundPlace);
    const from = [timeOf(entry), isNote ? "Note" : "Transcription", entry.device && `From ${entry.device}`, entry.saved_by && `Saved by ${entry.saved_by}`, count(entry.words, "word", "words")].filter((part) => part !== null && part !== "");
    draw(
      h(
        "div",
        { class: "bar" },
        backButton("Back to the list"),
        h("span", { class: "bar-space" }),
        button({ class: "button main" }, () => copy(entry.text, "Copied"), icon("copy"), "Copy"),
        "share" in navigator ? button({ "aria-label": "Share", title: "Share" }, () => share(entry), icon("share"), h("span", { class: "wide-only" }, "Share")) : null,
        h(
          "a",
          { class: "button", href: pathOf({ view: "edit", id: entry.id }), "aria-label": "Edit", title: "Edit", onclick: follow({ view: "edit", id: entry.id }) },
          icon("pencil"),
          h("span", { class: "wide-only" }, "Edit"),
        ),
        button({ "aria-label": "Delete", title: "Delete" }, () => remove(entry), icon("trash"), h("span", { class: "wide-only" }, "Delete")),
      ),
      h(
        "article",
        { class: "entry" },
        h("h1", { tabindex: -1, "data-focus": true }, day),
        h("ul", { class: "facts-line" }, ...from.map((part) => h("li", {}, part))),
        entry.copy_of !== null &&
          h(
            "p",
            { class: "hint" },
            "This entry was changed in two places at once, so both versions were kept. ",
            h("a", { href: pathOf({ view: "entry", id: entry.copy_of }), onclick: follow({ view: "entry", id: entry.copy_of }) }, "Open the other one"),
          ),
        entry.summary !== "" && h("section", { class: "summary" }, h("h2", {}, icon("sparkles"), "Summary"), h("p", { class: "text" }, entry.summary)),
        soundPlace,
        h("p", { class: "text" }, entry.text),
        !isNote &&
          h(
            "div",
            { class: "keep" },
            button({}, () => keepAsNote(entry), icon("note"), "Keep as note"),
          ),
      ),
    );
  }

  /** Stops what is playing. */
  let silence = () => undefined;

  /** The sound, if this is the device it was recorded on. @param {string} id @param {HTMLElement} place */
  async function drawSound(id, place) {
    const sound = await sounds?.find(id).catch(() => null);
    if (!sound) return;
    const player = h("audio", {});
    const now = h("span", { class: "talk-time" }, clock(Math.round(sound.seconds)));
    const line = h("progress", { max: 1, value: 0, "aria-label": "How much was played" });
    const label = h("span", { class: "hidden" }, "Play the recording");
    const play = button({ class: "button square round" }, async () => {
      if (!player.paused) return player.pause();
      if (!player.src) {
        const blob = await sound.open();
        if (!blob) throw new Trouble("There is no sound to play here.");
        const address = URL.createObjectURL(blob);
        player.src = address;
        silence = () => {
          player.pause();
          URL.revokeObjectURL(address);
          silence = () => undefined;
        };
      }
      await player.play();
    }, icon("play"), label);
    const change = () => {
      play.replaceChildren(icon(player.paused ? "play" : "pause"), label);
      label.textContent = player.paused ? "Play the recording" : "Pause";
    };
    player.addEventListener("play", change);
    player.addEventListener("pause", change);
    player.addEventListener("timeupdate", () => {
      line.value = player.currentTime / sound.seconds;
      now.textContent = clock(Math.floor(player.currentTime));
    });
    place.replaceChildren(play, h("div", { class: "sound-words" }, line, h("span", { class: "soft" }, "Sound on this device")), now);
    place.hidden = false;
  }

  /** @param {Entry} entry */
  async function share(entry) {
    try {
      await navigator.share({ text: entry.text });
    } catch (error) {
      // Closing the phone's own share window is no error.
      if (!(error instanceof DOMException && error.name === "AbortError")) say("Couldn't share. Copy the text instead.");
    }
  }

  /** @param {Entry} entry */
  async function remove(entry) {
    const what = entry.kind === "note" ? "note" : "transcription";
    const sure = await question({ title: `Delete this ${what}?`, text: "It goes away on all your devices. You can't undo this.", yes: "Delete" });
    if (!sure) return;
    const { status } = await ask("DELETE", `entries/${encodeURIComponent(entry.id)}`);
    if (status !== 200) throw new Trouble("Couldn't delete it. Try again.");
    dropDraft(entry.id);
    sounds?.drop(entry.id).catch(() => undefined);
    say("Deleted");
    list.opened = "";
    list.rows = list.rows.filter(({ id }) => id !== entry.id);
    drawRows();
    leaveEntry();
    refresh();
  }

  /** Back to the list, wherever this entry was opened from. */
  function leaveEntry() {
    if (trail.length > 1 && trail.at(-2)?.view === "list") back();
    else go({ view: "list", kind: list.kind }, { replace: true });
  }

  /** @param {Entry} entry */
  async function keepAsNote(entry) {
    const { status, data } = await ask("PUT", `entries/${encodeURIComponent(entry.id)}`, { base: entry.rev, kind: "note", text: entry.text, offset: entry.offset });
    if (status !== 200) throw new Trouble(status === 410 ? "This entry was deleted on another device." : "Couldn't keep it. Try again.");
    drawEntry(data.entry);
    say("Now in your notes");
    refresh();
  }

  // ---- Writing ----

  const newId = () => `tx_web_${[...crypto.getRandomValues(new Uint8Array(16))].map((byte) => byte.toString(16).padStart(2, "0")).join("")}`;

  // What was typed and not saved yet stays in this tab, also when it is loaded again.
  /** @param {string} name @returns {Draft | null} */
  function readDraft(name) {
    try {
      return JSON.parse(sessionStorage.getItem(`draft ${name}`) ?? "null");
    } catch {
      return null;
    }
  }
  /** @param {string} name @param {Draft} draft */
  function keepDraft(name, draft) {
    try {
      sessionStorage.setItem(`draft ${name}`, JSON.stringify(draft));
    } catch {
      // No storage, or full: the words are still in the field.
    }
  }
  /** @param {string} name */
  function dropDraft(name) {
    try {
      sessionStorage.removeItem(`draft ${name}`);
    } catch {
      // Then there is none.
    }
  }

  /** @param {Draft} draft @param {string} name @param {Entry} [entry] */
  function drawEditor(draft, name, entry) {
    const isNew = !entry;
    const before = entry?.text ?? "";
    const title = isNew ? "New note" : entry.kind === "note" ? "Edit note" : "Edit transcription";
    document.title = `${title} - Scribe`;
    const problem = h("p", { class: "problem", id: "save-problem", role: "alert" });
    const field = h("textarea", { class: "field write", "aria-label": "Text", "aria-describedby": "save-problem", "data-focus": true, placeholder: isNew ? "Write your note" : "" });
    field.value = draft.text;
    field.addEventListener("input", () => {
      if (field.value === before) dropDraft(name);
      else keepDraft(name, { ...draft, text: field.value });
    });

    const cancel = async () => {
      if (field.value !== before && field.value.trim()) {
        const sure = await question({
          title: isNew ? "Discard this note?" : "Discard your changes?",
          text: isNew ? "It isn't saved yet." : "The entry stays as it was.",
          yes: "Discard",
          no: "Keep writing",
        });
        if (!sure) {
          field.focus();
          return;
        }
      }
      dropDraft(name);
      back();
    };

    const save = async () => {
      problem.textContent = "";
      const text = field.value;
      if (!text.trim()) {
        problem.textContent = isNew ? "Write something first." : "An entry can't be empty. To get rid of it, delete it.";
        field.focus();
        return;
      }
      if (!isNew && text === before) {
        dropDraft(name);
        back();
        return;
      }
      try {
        const { status, data } = await ask("PUT", `entries/${encodeURIComponent(draft.id)}`, { base: draft.base, kind: draft.kind, text, offset: -new Date().getTimezoneOffset() });
        if (status === 413) throw new Trouble("This is too long for one entry. Split it in two.");
        if (status === 410) throw new Trouble("This entry was deleted on another device. Copy your words into a new note to keep them.");
        if (status !== 200) throw new Trouble("Couldn't save. Your words are still here. Try again.");
        dropDraft(name);
        const saved = data.copy ?? data.entry;
        if (isNew) {
          list.words = "";
          search.value = "";
          list.filters = noFilters();
          list.kind = "note";
        }
        refresh();
        if (isNew || data.copy) go({ view: "entry", id: saved.id }, { replace: true });
        else back();
        say(data.copy ? "This was also changed elsewhere. Both versions are kept." : "Saved");
      } catch (error) {
        const words = wordsOf(error);
        // Signed out: the draft waits until the password was given.
        if (ready) problem.textContent = words;
      }
    };

    draw(
      h(
        "div",
        { class: "bar" },
        h("h1", { class: "bar-title" }, title),
        h("span", { class: "bar-space" }),
        button({}, cancel, "Cancel"),
        button({ class: "button main" }, save, "Save"),
      ),
      h("div", { class: "editor" }, problem, field),
    );
    field.setSelectionRange(field.value.length, field.value.length);
  }

  // ---- Settings ----

  /** @param {number} turn */
  async function showSettings(turn) {
    if (!detail.querySelector(".settings")) detail.replaceChildren(h("p", { class: "waiting" }, "Opening settings"));
    try {
      const { data } = await ask("GET", "settings");
      if (turn === viewTurn) drawSettings(data);
    } catch (error) {
      if (turn !== viewTurn || !ready) return;
      const words = wordsOf(error);
      draw(
        h("div", { class: "bar" }, backButton("Back to the list"), h("h1", { class: "bar-title" }, "Settings")),
        h("div", { class: "nothing", role: "alert" }, h("p", {}, words), button({}, async () => showSettings(viewTurn), "Try again")),
      );
    }
  }

  /** @param {any} data */
  function drawSettings(data) {
    draw(
      h("div", { class: "bar" }, backButton("Back to the list"), h("h1", { class: "bar-title", tabindex: -1, "data-focus": true }, "Settings")),
      h("div", { class: "settings" }, deviceSettings(data), assistantSettings(data), keepSettings(data), lookSettings(), signOutSettings()),
    );
  }

  const again = () => showSettings(viewTurn);

  /** @param {string} label @param {string} value */
  function copyLine(label, value) {
    return h(
      "div",
      { class: "copy-line" },
      h("span", { class: "label" }, label),
      h("code", {}, value),
      button({ "aria-label": `Copy the ${label.toLowerCase()}` }, () => copy(value, "Copied"), icon("copy"), "Copy"),
    );
  }

  /** @param {any} data */
  function deviceSettings(data) {
    const problem = h("p", { class: "problem", role: "alert" });
    const name = h("input", { class: "field", id: "device-name", maxlength: 40, autocomplete: "off", placeholder: "Office PC", required: true });
    const result = h("div", {});
    const add = async () => {
      problem.textContent = "";
      const { status, data: answer } = await ask("POST", "devices", { name: name.value });
      if (status === 409) problem.textContent = `You have ${answer.most} devices already. Remove one first.`;
      else if (status !== 201) problem.textContent = "Give the device a name first.";
      if (status !== 201) return;
      name.value = "";
      const box = h(
        "div",
        { class: "new-key", tabindex: -1 },
        h("h3", {}, `Connect ${answer.device.name}`),
        h("p", {}, "Paste these two into Scribe on that device. The key is shown only now, so do it before you leave this page."),
        copyLine("Address", data.address),
        copyLine("Key", answer.key),
      );
      result.replaceChildren(box);
      items.append(deviceItem(answer.device));
      none.hidden = true;
      box.focus();
    };
    const items = h("ul", { class: "panel items" }, ...data.devices.map(deviceItem));
    const none = h("p", { class: "soft" }, "No device is connected yet.");
    none.hidden = data.devices.length > 0;
    const form = h(
      "form",
      { class: "one-line" },
      h("label", { class: "label", for: "device-name" }, "Name of the new device"),
      name,
      h("button", { class: "button", type: "submit" }, icon("plus"), "Add device"),
    );
    let busy = false;
    form.addEventListener("submit", async (event) => {
      event.preventDefault();
      if (busy) return;
      busy = true;
      try {
        await add();
      } catch (error) {
        say(wordsOf(error));
      } finally {
        busy = false;
      }
    });
    return h("section", {}, h("h2", {}, "Devices"), h("p", { class: "soft" }, "Each device has its own key. If you lose one, remove it here."), none, items, result, form, problem);
  }

  /** @param {{ id: string, name: string, made: number, used: number | null }} device */
  function deviceItem(device) {
    const used = device.used === null ? "Not used yet" : `Last used ${shortDay(device.used)}`;
    const item = h("li", { class: "item" });
    const read = () => {
      item.replaceChildren(
        h("div", { class: "item-words" }, h("b", {}, device.name), h("span", { class: "soft" }, used)),
        h("button", { class: "button plain", type: "button", "aria-label": `Rename ${device.name}`, onclick: write }, "Rename"),
        button({ class: "button plain", "aria-label": `Remove ${device.name}` }, removeIt, "Remove"),
      );
    };
    const write = () => {
      const field = h("input", { class: "field", "aria-label": "Device name", maxlength: 40, autocomplete: "off" });
      field.value = device.name;
      const save = async () => {
        const { status, data } = await ask("PUT", `devices/${encodeURIComponent(device.id)}`, { name: field.value });
        if (status !== 200) throw new Trouble("Give the device a name.");
        device.name = data.name;
        read();
        item.querySelector("button")?.focus();
      };
      const saver = button({ class: "button main" }, save, "Save");
      field.addEventListener("keydown", (event) => {
        if (event.key === "Enter") saver.click();
        if (event.key === "Escape") {
          read();
          item.querySelector("button")?.focus();
        }
      });
      item.replaceChildren(field, saver);
      field.select();
    };
    const removeIt = async () => {
      const sure = await question({
        title: `Remove ${device.name}?`,
        text: "It can't read or send anything from then on. What it already sent stays here, and what it holds stays there.",
        yes: "Remove",
      });
      if (!sure) return;
      await ask("DELETE", `devices/${encodeURIComponent(device.id)}`);
      say(`${device.name} removed`);
      await again();
    };
    read();
    return item;
  }

  /** @param {any} data */
  function assistantSettings(data) {
    return h(
      "section",
      {},
      h("h2", {}, "Claude"),
      h("p", { class: "soft" }, "Add this address in Claude as a custom connector. Claude can then look up your notes and transcriptions, also on your phone."),
      copyLine("Connector address", data.connector),
      data.assistants.length > 0 &&
        h(
          "ul",
          { class: "panel items" },
          ...data.assistants.map((/** @type {{ id: string, name: string, may_add: boolean, made: number }} */ one) =>
            h(
              "li",
              { class: "item" },
              h("div", { class: "item-words" }, h("b", {}, one.name), h("span", { class: "soft" }, `${one.may_add ? "Reads, and saves new notes" : "Only reads"}. Since ${shortDay(one.made)}`)),
              button(
                { class: "button plain", "aria-label": `Disconnect ${one.name}` },
                async () => {
                  if (!(await question({ title: `Disconnect ${one.name}?`, text: "It can't read your entries from then on. You can connect it again.", yes: "Disconnect" }))) return;
                  await ask("DELETE", `assistants/${encodeURIComponent(one.id)}`);
                  say(`${one.name} disconnected`);
                  await again();
                },
                "Disconnect",
              ),
            ),
          ),
        ),
    );
  }

  /**
   * @param {string} name @param {string} legend @param {[string, string][]} choices @param {string} chosen
   * @param {(value: string) => Promise<boolean> | boolean} choose says whether it was done
   */
  function choice(name, legend, choices, chosen, choose) {
    let current = chosen;
    const inputs = choices.map(([value]) => {
      const input = h("input", { type: "radio", name, value });
      input.checked = value === chosen;
      input.addEventListener("change", async () => {
        try {
          if (await choose(value)) {
            current = value;
            return;
          }
        } catch (error) {
          say(wordsOf(error));
        }
        for (const one of inputs) one.checked = one.value === current;
      });
      return input;
    });
    return h(
      "fieldset",
      { class: "choice" },
      h("legend", { class: "hidden" }, legend),
      ...choices.map(([, label], at) => h("label", {}, /** @type {HTMLInputElement} */ (inputs[at]), h("span", {}, label))),
    );
  }

  /** @param {any} data */
  function keepSettings(data) {
    /** @param {string} value */
    const choose = async (value) => {
      const days = Number(value);
      let { status, data: answer } = await ask("PUT", "keep", { days });
      if (status === 200 && answer.keep_days === null) {
        const sure = await question({
          title: `Erase ${count(answer.would_erase, "transcription", "transcriptions")}?`,
          text: `Everything older than ${days} days goes away here, now and from then on. Notes stay, and your devices keep their own copies.`,
          yes: "Erase",
        });
        if (!sure) return false;
        ({ status, data: answer } = await ask("PUT", "keep", { days, sure: true }));
      }
      if (status !== 200) throw new Trouble("Couldn't change it. Try again.");
      say(days === 0 ? "Transcriptions are kept" : `Transcriptions are kept for ${days} days`);
      refresh();
      return true;
    };
    return h(
      "section",
      {},
      h("h2", {}, "Keep transcriptions"),
      h("p", { class: "soft" }, "How long they stay in this hub. Notes always stay until you delete them."),
      choice("keep", "Keep transcriptions", [["0", "Everything"], ["30", "30 days"], ["7", "7 days"]], String(data.keep_days), choose),
    );
  }

  function lookSettings() {
    const now = document.documentElement.dataset.theme ?? "";
    /** @param {string} value */
    const choose = (value) => {
      setLook(value);
      return true;
    };
    return h("section", {}, h("h2", {}, "Look"), choice("look", "Look", [["", "Like this device"], ["dark", "Dark"], ["light", "Light"]], now, choose));
  }

  function signOutSettings() {
    /** @param {boolean} everywhere */
    const leave = async (everywhere) => {
      await ask("POST", "sign-out", { everywhere });
      trail = [{ view: "list", kind: "all" }];
      showDoor();
    };
    return h(
      "section",
      {},
      h("h2", {}, "Sign out"),
      h("p", { class: "soft" }, "Devices and assistants stay connected."),
      h("div", { class: "buttons" }, button({}, () => leave(false), "Sign out"), button({}, () => leave(true), "Sign out in every browser")),
    );
  }

  // ---- The door ----

  /** @param {...(Node | string | null | false)} parts */
  function door(...parts) {
    ready = false;
    viewTurn += 1;
    list.turn += 1;
    listening?.leave();
    unfinishedTurn += 1;
    unfinished.hidden = true;
    Object.assign(list, { rows: [], next: null, fresh: false, words: "", filters: noFilters() });
    drawFilters();
    search.value = "";
    rows.replaceChildren();
    detail.replaceChildren();
    document.title = "Scribe";
    app.replaceChildren(h("main", { class: "door" }, h("img", { class: "door-mark", src: "icon-128.png", alt: "", width: 72, height: 72 }), ...parts));
  }

  function showDoor() {
    const problem = h("p", { class: "problem", id: "problem", role: "alert" });
    const field = h("input", { class: "field", id: "password", type: "password", autocomplete: "current-password", required: true, maxlength: 300, "aria-describedby": "problem" });
    const submit = h("button", { class: "button main wide", type: "submit" }, "Sign in");
    const form = h("form", {}, h("label", { class: "label", for: "password" }, "Hub password"), field, problem, submit);
    form.addEventListener("submit", async (event) => {
      event.preventDefault();
      if (submit.getAttribute("aria-disabled") === "true") return;
      submit.setAttribute("aria-disabled", "true");
      problem.textContent = "";
      try {
        const { status, data } = await ask("POST", "sign-in", { password: field.value });
        if (status === 200) await open();
        else {
          problem.textContent = data.words ?? "That didn't work. Try again.";
          field.select();
        }
      } catch (error) {
        problem.textContent = wordsOf(error);
      } finally {
        submit.removeAttribute("aria-disabled");
      }
    });
    door(h("h1", {}, "Your Scribe notes"), form, h("p", { class: "soft" }, "This is the password you chose when you set up your hub."));
    field.focus();
  }

  /** @param {string[]} problems */
  function showNotReady(problems) {
    door(
      h("h1", {}, "Your hub isn't ready yet"),
      h("ul", { class: "problems" }, ...problems.map((problem) => h("li", {}, problem))),
      h("p", { class: "soft" }, "Change this in the hub's settings on Cloudflare, or with wrangler, and load this page again."),
    );
  }

  // ---- Start ----

  async function open() {
    const { status, data } = await ask("GET", "start");
    if (status !== 200) throw new Trouble("That didn't work. Load the page again.");
    readStart(data);
    ready = true;
    app.replaceChildren(main);
    document.body.append(toast);
    show();
  }

  try {
    history.replaceState({ depth: 1 }, "", pathOf(here()));
  } catch {
    // A frame without a history of its own.
  }
  const start = () =>
    open().catch((error) => {
      const words = wordsOf(error);
      if (!app.querySelector(".door")) door(h("h1", {}, "Can't reach your hub"), h("p", { role: "alert" }, words), h("button", { class: "button main wide", type: "button", onclick: start }, "Try again"));
    });
  void start();
}
