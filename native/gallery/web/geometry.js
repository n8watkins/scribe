// The position check of the comparison page (loaded into its headless
// browser): where a control's outer box, its inner face and its text lines
// are in a picture, found with run-length scans, and how two pictures'
// positions differ. Positions are in picture (device) pixels.
(() => {
  const at = (img, x, y) => {
    const i = (y * img.w + x) * 4;
    return [img.data[i], img.data[i + 1], img.data[i + 2]];
  };
  const far = (a, b, d) => Math.abs(a[0] - b[0]) > d || Math.abs(a[1] - b[1]) > d || Math.abs(a[2] - b[2]) > d;

  // The bounding box of the pixels `test` picks, inside `area`.
  function bbox(img, area, test) {
    let top = -1, bottom = -1, left = Infinity, right = -1;
    for (let y = area.top; y <= area.bottom; y++) {
      for (let x = area.left; x <= area.right; x++) {
        if (test(at(img, x, y))) {
          if (top < 0) top = y;
          bottom = y;
          left = Math.min(left, x);
          right = Math.max(right, x);
        }
      }
    }
    return top < 0 ? null : { top, bottom, left, right };
  }

  function measure(img) {
    const whole = { top: 0, bottom: img.h - 1, left: 0, right: img.w - 1 };
    // The backdrop: the picture's corner (both sides draw the control
    // alone over one flat color).
    const back = at(img, 1, 1);
    // Outer box: everything more than 12 of 255 off the backdrop (faint
    // borders, shadows and rings
    // included).
    const box = bbox(img, whole, (p) => far(p, back, 12));
    if (!box) return null;
    // Inner face: the commonest color inside the box, and where it is.
    const counts = new Map();
    for (let y = box.top; y <= box.bottom; y += 2) {
      for (let x = box.left; x <= box.right; x += 2) {
        const k = at(img, x, y).join(",");
        counts.set(k, (counts.get(k) ?? 0) + 1);
      }
    }
    const fill = [...counts.entries()].sort((a, b) => b[1] - a[1])[0][0].split(",").map(Number);
    const face = far(fill, back, 8) ? bbox(img, box, (p) => !far(p, fill, 6)) : null;
    // Text lines: runs of rows with pixels far from both the face and the
    // backdrop (letters, icons), each with where its ink starts and ends.
    const ink = (p) => far(p, fill, 72) && far(p, back, 72);
    const lines = [];
    let start = -1;
    for (let y = box.top; y <= box.bottom + 1; y++) {
      let hit = false;
      if (y <= box.bottom) {
        for (let x = box.left; x <= box.right && !hit; x++) hit = ink(at(img, x, y));
      }
      if (hit && start < 0) start = y;
      if (!hit && start >= 0) {
        // Rows of one line separated by a single empty row stay one line.
        const last = lines[lines.length - 1];
        if (last && start - last.bottom <= 2) last.bottom = y - 1;
        else lines.push({ top: start, bottom: y - 1 });
        start = -1;
      }
    }
    for (const line of lines) {
      const b = bbox(img, { top: line.top, bottom: line.bottom, left: box.left, right: box.right }, ink);
      line.left = b.left;
      line.right = b.right;
    }
    return { box, face, lines };
  }

  const sides = ["top", "bottom", "left", "right"];
  const signed = (d) => `${d > 0 ? "+" : ""}${d}`;

  // What differs by 1 picture pixel or more between today (a) and the kit (b).
  function compare(a, b) {
    if (!a || !b) return ["nothing drawn on one side"];
    const out = [];
    const boxDiff = (name, x, y) => {
      if (!x || !y) {
        if (x || y) out.push(`${name}: only ${x ? "today" : "the kit"} has one`);
        return;
      }
      const ds = sides.map((k) => [k, y[k] - x[k]]).filter(([, d]) => d !== 0);
      if (ds.length) out.push(`${name} ${ds.map(([k, d]) => `${k} ${signed(d)}`).join(", ")}`);
    };
    boxDiff("outer box", a.box, b.box);
    boxDiff("face", a.face, b.face);
    if (a.lines.length !== b.lines.length) {
      out.push(`text lines: ${a.lines.length} today, ${b.lines.length} in the kit`);
    } else {
      a.lines.forEach((l, i) => boxDiff(a.lines.length > 1 ? `text line ${i + 1}` : "text", l, b.lines[i]));
    }
    return out;
  }

  // The same differences as numbers (Kit minus Today, picture pixels), for a
  // results file: the outer box's and the face's four edges, and each text
  // line's. `shift` is set for a line whose top and bottom moved by the same
  // amount: the whole line sits that many pixels lower (+) or higher (-).
  function detail(a, b) {
    if (!a || !b) return null;
    const edges = (x, y) => (x && y ? Object.fromEntries(sides.map((k) => [k, y[k] - x[k]])) : null);
    const lines =
      a.lines.length === b.lines.length
        ? a.lines.map((l, i) => {
            const d = edges(l, b.lines[i]);
            return { ...d, shift: d.top === d.bottom ? d.top : null };
          })
        : null;
    return { box: edges(a.box, b.box), face: edges(a.face, b.face), linesToday: a.lines.length, linesKit: b.lines.length, lines };
  }

  window.kitGeometry = { measure, compare, detail };
})();
