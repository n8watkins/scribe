// One Today and Kit pair, measured: the share of pixels that differ by more
// than 24 of 255 in a channel (the slint trial's measure) and the position
// check (geometry.js), in a headless browser page. Shared by the comparison
// page of the Linux rounds (compare.mjs) and the Windows run (measure.mjs).
import { readFileSync, existsSync } from "node:fs";
import { fileURLToPath } from "node:url";

/**
 * Opens the page the pairs are measured in. `pair(webFile, kitFile)` gives
 * `{ web, slint, diff }`: both pictures as lossless WebP data URLs (null
 * for a missing file, and not encoded at all with `encode: false`), and,
 * when both exist, `diff` with `share`, the sizes, the position check as
 * sentences (`position`) and as numbers (`detail`).
 */
export async function openPairer(browser, { encode = true } = {}) {
  const page = await browser.newPage();
  await page.addScriptTag({ path: fileURLToPath(new URL("./geometry.js", import.meta.url)) });

  const load = (file) => (file && existsSync(file) ? `data:image/png;base64,${readFileSync(file).toString("base64")}` : null);

  async function pair(webFile, slintFile) {
    return page.evaluate(async ([a, b, encode]) => {
      const decode = async (src) => {
        if (!src) return null;
        const img = new Image();
        img.src = src;
        await img.decode();
        const c = document.createElement("canvas");
        c.width = img.width;
        c.height = img.height;
        const g = c.getContext("2d");
        g.drawImage(img, 0, 0);
        return { c, w: img.width, h: img.height, data: g.getImageData(0, 0, img.width, img.height).data };
      };
      const [wa, sb] = [await decode(a), await decode(b)];
      const webp = (x) => (x && encode ? x.c.toDataURL("image/webp", 1) : null);
      let diff = null;
      if (wa && sb) {
        const w = Math.min(wa.w, sb.w);
        const h = Math.min(wa.h, sb.h);
        let n = 0;
        for (let y = 0; y < h; y++) {
          for (let x = 0; x < w; x++) {
            const i = (y * wa.w + x) * 4;
            const j = (y * sb.w + x) * 4;
            if (Math.abs(wa.data[i] - sb.data[j]) > 24 || Math.abs(wa.data[i + 1] - sb.data[j + 1]) > 24 || Math.abs(wa.data[i + 2] - sb.data[j + 2]) > 24) n++;
          }
        }
        // Pixels outside the shared area count as different.
        const total = Math.max(wa.w, sb.w) * Math.max(wa.h, sb.h);
        const [ma, mb] = [window.kitGeometry.measure(wa), window.kitGeometry.measure(sb)];
        diff = { share: (n + total - w * h) / total, web: [wa.w, wa.h], slint: [sb.w, sb.h], position: window.kitGeometry.compare(ma, mb), detail: window.kitGeometry.detail(ma, mb) };
      }
      return { web: webp(wa), slint: webp(sb), diff };
    }, [load(webFile), load(slintFile), encode]);
  }

  return { pair, close: () => page.close() };
}
