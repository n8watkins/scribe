// The Your data page's boxes beside today's, edge by edge: today's from its
// CSS boxes (your_data-scenes.mjs `geometry`), the native ones from
// tests/your_data_pictures.rs (SCRIBE_YOUR_DATA_PICTURES), which writes
// them in the same shape. Both are logical pixels; `scale` turns them into
// device pixels. native/scripts/your_data.ps1 -Look does the same in
// PowerShell on the Windows runner.

// `{ cards: [[x, y, w, h], …], dialogParts: { preview: […] } }` becomes
// `{ "cards 0": […], "dialogParts.preview": […] }`.
export function flatten(g, prefix = "", out = {}) {
  if (!g) return out;
  const isBox = (v) => Array.isArray(v) && v.length === 4 && v.every((n) => typeof n === "number");
  for (const [k, v] of Object.entries(g)) {
    const name = prefix ? `${prefix}.${k}` : k;
    if (v == null) continue;
    if (isBox(v)) out[name] = v;
    else if (Array.isArray(v)) v.forEach((b, i) => isBox(b) && (out[`${name} ${i}`] = b));
    else if (typeof v === "object") flatten(v, name, out);
  }
  return out;
}

export function compareBoxes(native, today, scale) {
  const n = flatten(native);
  const t = flatten(today);
  const parts = {};
  const unmeasured = [];
  let worst = 0;
  let worstPart = null;
  for (const [k, tb] of Object.entries(t)) {
    const nb = n[k];
    if (!nb) {
      unmeasured.push(k);
      continue;
    }
    const edges = (b) => [b[0], b[1], b[0] + b[2], b[1] + b[3]].map((v) => v * scale);
    const [ne, te] = [edges(nb), edges(tb)];
    const apart = ne.map((v, i) => Math.round((v - te[i]) * 100) / 100);
    for (const a of apart) {
      if (Math.abs(a) > worst) {
        worst = Math.abs(a);
        worstPart = k;
      }
    }
    parts[k] = { native: ne.map((v) => Math.round(v * 100) / 100), today: te.map((v) => Math.round(v * 100) / 100), apart };
  }
  return { worst: Math.round(worst * 100) / 100, worstPart, unmeasured, parts };
}
