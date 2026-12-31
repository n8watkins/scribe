// Writes the page with made-up notes into one HTML file that needs no server:
//   npm run preview -- <file.html>
import { readFile, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = import.meta.dirname;
const page = join(here, "..", "page");

export async function buildPreview() {
  const [html, css, look, app, madeUp, fakeHub] = await Promise.all(
    [join(page, "index.html"), join(page, "app.css"), join(page, "look.js"), join(page, "app.js"), join(here, "made-up.js"), join(here, "fake-hub.js")].map((path) => readFile(path, "utf8")),
  );
  const picture = async (name) => `data:image/png;base64,${(await readFile(join(page, name))).toString("base64")}`;
  const small = await picture("icon-64.png");
  const big = await picture("icon-128.png");
  const withPictures = (text) => text.replaceAll('"icon-64.png"', `"${small}"`).replaceAll('"icon-128.png"', `"${big}"`);
  const scripts = [madeUp, fakeHub.replace(/^import .*$/m, "")].join("\n").replaceAll(/^export /gm, "");

  const replace = (text, from, to) => {
    if (!text.includes(from)) throw new Error(`index.html has no ${from}`);
    return text.replace(from, () => to);
  };
  // Of a script, only its end could be mistaken for HTML.
  const script = (code, kind = "") => `<script${kind}>${code.replaceAll("</script", "<\\/script")}</script>`;
  let one = withPictures(html);
  one = replace(one, '<link rel="apple-touch-icon" href="icon-512.png">\n', "");
  one = replace(one, '<link rel="manifest" href="manifest.webmanifest">\n', "");
  one = replace(one, '<link rel="stylesheet" href="app.css">', `<style>\n${css}</style>`);
  one = replace(one, '<script src="look.js"></script>', script(look));
  one = replace(one, '<script src="app.js" defer></script>\n', "");
  // The preview has a made-up microphone and made-up sounds of its own.
  for (const name of ["microphone", "sounds", "boot"]) one = replace(one, `<script src="${name}.js" defer></script>\n`, "");
  one = replace(one, "</body>", `${script(withPictures(app))}\n${script(`${scripts}\nstartHub(fakeHub(), fakeMicrophone, fakeSounds());\n`, ' type="module"')}\n</body>`);
  const left = /(?:src|href)="(?!data:|#)[^"]*"/.exec(one.replaceAll(/<script[\s\S]*?<\/script>/g, ""));
  if (left) throw new Error(`the page still asks for ${left[0]}`);
  return one;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const file = process.argv[2];
  if (!file) {
    console.error("Say where: npm run preview -- <file.html>");
    process.exit(1);
  }
  await writeFile(resolve(file), await buildPreview());
  console.log(`Open ${resolve(file)} in a browser.`);
}
