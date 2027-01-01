// Writes the Lucide icons today's window uses as SVG files for the kit
// (native/ui/kit/icons), from the lucide-react package app/ installs, so
// both draw the same paths. White strokes: the kit recolors them.
// Usage: node icons.mjs (after `npm ci` in app/).
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const icons = path.resolve(here, "../../../app/node_modules/lucide-react/dist/esm/icons");
const out = path.resolve(here, "../../ui/kit/icons");

// File names in lucide-react; the kit's names are the same.
const NAMES = [
  "mic", "square", "copy", "external-link", "clipboard-paste", "trash-2", "search", "check", "triangle-alert",
  "sparkles", "x", "minus", "play", "info", "chevron-down", "calendar", "plus", "refresh-cw", "folder-open",
  "gauge", "history", "file-audio", "book-open", "radio", "database", "keyboard", "cloud", "shield-check",
  "palette", "sliders-horizontal", "monitor-cog", "circle-alert", "circle-check", "repeat-2", "notebook-pen",
  "eraser", "download",
  // History (Stage 4).
  "archive", "layers", "list-checks", "square-check-big", "settings", "save",
  // About (Stage 4).
  "clock", "sticky-note", "replace", "scroll-text",
  // Words (Stage 4).
  "filter", "type", "scissors", "clipboard-copy", "file-up",
  // Dictation (Stage 4).
  "panel-top",
  // Home (Stage 4).
  "arrow-up-right",
  // Appearance (Stage 4).
  "maximize-2",
  // Your data (Stage 4).
  "hard-drive", "upload", "file-json",
  // GitHub backup (Stage 4).
  "git-branch", "cloud-off",
  // Hotkeys (Stage 4).
  "rotate-ccw",
  // Models and language (Stage 4).
  "languages", "cpu",
  // Local AI (Stage 4).
  "wand-2",
  // Assistants.
  "plug",
  // Stats.
  "chart-no-axes-column",
  // Timeline.
  "chart-no-axes-gantt", "pencil", "ellipsis", "chevron-left", "chevron-right",
  // Listening.
  "ear",
  // Recorded calls.
  "headphones",
];

mkdirSync(out, { recursive: true });
const attrs = (o) => Object.entries(o).filter(([k]) => k !== "key").map(([k, v]) => `${k}="${v}"`).join(" ");
// An alias (trash-2) re-exports another icon's file.
async function iconData(file) {
  const text = readFileSync(path.join(icons, file), "utf8");
  const alias = /export \{ default \} from '\.\/([^']+)'/.exec(text);
  if (alias) return iconData(alias[1]);
  return (await import(pathToFileURL(path.join(icons, file)).href)).__iconData;
}

for (const name of NAMES) {
  const __iconData = await iconData(`${name}.mjs`);
  const body = __iconData.node.map(([tag, a]) => `  <${tag} ${attrs(a)}/>`).join("\n");
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">\n${body}\n</svg>\n`;
  writeFileSync(path.join(out, `${name}.svg`), svg);
}
writeFileSync(
  path.join(out, "LICENSE"),
  "The SVG files in this folder are Lucide icons (https://lucide.dev), written by\nnative/gallery/web/icons.mjs from lucide-react, ISC License:\n\n" +
    (await import("node:fs")).readFileSync(path.resolve(here, "../../../app/node_modules/lucide-react/LICENSE"), "utf8"),
);
console.log(`Wrote ${NAMES.length} icons to ${out}`);
