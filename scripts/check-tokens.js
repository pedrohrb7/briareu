// Verifies the design tokens and exits 1 on any failure:
//   1. src/styles/tokens.css has one block of color tokens per theme and mode (Briareu and Quiet,
//      light and dark), each defining the same tokens, and none of them on :root.
//   2. DESIGN_SYSTEM.md mirrors tokens.css: every token, and the four values of each color token.
//   3. Every text, state, icon and border pair meets WCAG AA in all four combinations.
//   4. In Briareu, state colors that must be told apart differ in lightness (plan rule 12).
//      Quiet keeps its original values (rule 9), so its numbers are printed but not enforced.
// Run: npm run check:tokens            (prints a failure list)
//      npm run check:tokens -- --table (prints the contrast and separation tables as Markdown)
import { readFileSync } from "node:fs";

const css = readFileSync(new URL("../src/styles/tokens.css", import.meta.url), "utf8");
const doc = readFileSync(new URL("../DESIGN_SYSTEM.md", import.meta.url), "utf8");

const COMBOS = [
  { id: "briareu-light", label: "Briareu light", selector: '[data-theme="briareu"][data-mode="light"]', enforced: true },
  { id: "briareu-dark", label: "Briareu dark", selector: '[data-theme="briareu"][data-mode="dark"]', enforced: true },
  { id: "quiet-light", label: "Quiet light", selector: '[data-theme="quiet"][data-mode="light"]', enforced: false },
  { id: "quiet-dark", label: "Quiet dark", selector: '[data-theme="quiet"][data-mode="dark"]', enforced: false },
];

const norm = (v) => v.replace(/\s+/g, " ").trim().toLowerCase();

function declarations(block) {
  const out = new Map();
  for (const m of block.matchAll(/(--[\w-]+):\s*([^;]+);/g)) out.set(m[1], norm(m[2]));
  return out;
}

/** Top-level rule blocks as [selector, body]; at-rules (@media) are skipped. */
function topLevelBlocks(text) {
  const source = text.replace(/\/\*[\s\S]*?\*\//g, "");
  const blocks = [];
  let depth = 0;
  let start = 0;
  let selector = "";
  for (let i = 0; i < source.length; i++) {
    const ch = source[i];
    if (ch === "{") {
      if (depth === 0) {
        selector = source.slice(start, i).trim();
        start = i + 1;
      }
      depth++;
    } else if (ch === "}") {
      depth--;
      if (depth === 0) {
        if (!selector.startsWith("@")) blocks.push([selector, source.slice(start, i)]);
        start = i + 1;
      }
    }
  }
  return blocks;
}

const failures = [];
const blocks = topLevelBlocks(css);
const base = new Map();
const combos = new Map(COMBOS.map((c) => [c.id, null]));
for (const [selector, body] of blocks) {
  const parts = selector.split(",").map((s) => s.trim());
  const combo = COMBOS.find((c) => parts.includes(c.selector));
  if (combo) {
    combos.set(combo.id, declarations(body));
  } else if (parts.length === 1 && parts[0] === ":root") {
    for (const [k, v] of declarations(body)) base.set(k, v);
  } else {
    failures.push(`tokens.css: unexpected block "${selector}"`);
  }
}

// ---- 1. Structure ----
for (const c of COMBOS) {
  if (!combos.get(c.id)) failures.push(`tokens.css has no block for ${c.label} (${c.selector})`);
}
const colorNames = new Set(combos.get("briareu-light")?.keys() ?? []);
for (const c of COMBOS) {
  const map = combos.get(c.id);
  if (!map) continue;
  for (const name of colorNames) if (!map.has(name)) failures.push(`${c.label} is missing ${name}`);
  for (const name of map.keys()) if (!colorNames.has(name)) failures.push(`${c.label} has ${name}, Briareu light does not`);
}
for (const name of base.keys()) {
  if (colorNames.has(name)) failures.push(`${name} is a color token but is also set on :root`);
}

// ---- 2. Mirror ----
const documented = new Set();
const cell = (c) => /^`([^`]+)`$/.exec(c ?? "")?.[1];
for (const line of doc.split("\n")) {
  if (!line.startsWith("|")) continue;
  const cells = line.split("|").slice(1, -1).map((c) => c.trim());
  for (let i = 0; i < cells.length - 1; i++) {
    const name = /^`(--[\w-]+)`$/.exec(cells[i])?.[1];
    const value = cell(cells[i + 1]);
    if (!name || value === undefined || value.startsWith("--")) continue;
    if (colorNames.has(name)) {
      documented.add(name);
      COMBOS.forEach((c, k) => {
        const docValue = cell(cells[i + 1 + k]);
        const cssValue = combos.get(c.id)?.get(name);
        if (docValue === undefined || norm(docValue) !== cssValue) {
          failures.push(`${name} ${c.label}: doc "${docValue}" vs css "${cssValue}"`);
        }
      });
    } else if (base.has(name)) {
      documented.add(name);
      if (norm(value) !== base.get(name)) failures.push(`${name}: doc "${value}" vs css "${base.get(name)}"`);
    } else {
      failures.push(`${name} is in DESIGN_SYSTEM.md but not in tokens.css`);
    }
  }
}
for (const name of [...base.keys(), ...colorNames]) {
  if (!documented.has(name)) failures.push(`${name} is in tokens.css but not in DESIGN_SYSTEM.md`);
}

// ---- Color math (WCAG 2.x luminance, CIELAB D65) ----
function rgb(hex) {
  const n = Number.parseInt(hex.slice(1), 16);
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255].map((v) => v / 255);
}
function linear(c) {
  return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
}
function luminance(hex) {
  const [r, g, b] = rgb(hex).map(linear);
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}
function ratio(a, b) {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}
function lab(hex) {
  const [r, g, b] = rgb(hex).map(linear);
  const f = (t) => (t > 0.008856 ? Math.cbrt(t) : 7.787 * t + 16 / 116);
  const x = f((0.4124 * r + 0.3576 * g + 0.1805 * b) / 0.95047);
  const y = f(0.2126 * r + 0.7152 * g + 0.0722 * b);
  const z = f((0.0193 * r + 0.1192 * g + 0.9505 * b) / 1.08883);
  const L = 116 * y - 16;
  const hue = ((Math.atan2(200 * (y - z), 500 * (x - y)) * 180) / Math.PI + 360) % 360;
  return { L, hue };
}

// A color of a combination as a hex string. `tint@base` is the translucent token `tint` drawn over
// the opaque token `base` (how a diff line sits on the page), composited the way a browser does.
function colorOf(map, spec) {
  const [tint, base] = spec.split("@");
  const value = map.get(tint);
  if (base === undefined) return value;
  const m = /^rgb\((\d+) (\d+) (\d+) \/ ([\d.]+)\)$/.exec(value);
  if (!m) throw new Error(`${tint} is not an rgb(r g b / a) color: ${value}`);
  const under = rgb(map.get(base)).map((v) => v * 255);
  const alpha = Number(m[4]);
  const mixed = [m[1], m[2], m[3]].map((v, i) => Math.round(Number(v) * alpha + under[i] * (1 - alpha)));
  return `#${mixed.map((v) => v.toString(16).padStart(2, "0")).join("")}`;
}

// ---- 3. Contrast ----
// Surfaces a piece of text can sit on: the page, the sidebar and inspector, cards, buttons and chips,
// pressed controls, and dialogs or toasts.
const bgs = ["background", "sidebar", "surface", "surface-raised", "surface-strong", "surface-overlay"].map(
  (s) => `--color-${s}`,
);
// Surfaces a control, a dot or a selected border sits on (never the pressed-control tone).
const controlBgs = bgs.filter((s) => s !== "--color-surface-strong");
const statusColors = ["running", "info", "success", "warning", "danger"];
const pairs = []; // [foreground, background, minimum, role]
for (const bg of bgs) {
  for (const t of ["primary", "secondary", "tertiary"]) {
    pairs.push([`--color-text-${t}`, bg, 4.5, "text"]);
  }
  for (const s of statusColors) pairs.push([`--color-${s}`, bg, 4.5, "state or status words"]);
}
for (const bg of controlBgs) {
  pairs.push(["--color-accent", bg, 4.5, "link text and selected border"]);
  pairs.push(["--color-focus-ring", bg, 3, "focus ring"]);
  pairs.push(["--color-border-strong", bg, 3, "control border"]);
  pairs.push(["--color-idle", bg, 3, "idle dot or ring"]);
}
pairs.push(["--color-idle", "--color-surface-strong", 3, "idle dot or ring"]);
// Selected text is always primary (global.css ::selection), so it is the only text on accent-subtle.
pairs.push(["--color-text-primary", "--color-accent-subtle", 4.5, "selected text"]);
pairs.push(["--color-text-on-accent", "--color-accent", 4.5, "primary button"]);
pairs.push(["--color-text-on-accent", "--color-accent-hover", 4.5, "primary button hover"]);
// The code viewer (DESIGN_SYSTEM.md, Code viewer): its rows sit on --color-background, so only
// these tint-on-background pairs are drawn. Line numbers (tertiary) are on every tinted row; the
// signs are text of the row's own state color; code is primary. Context gutters and folds sit on
// --color-sidebar, already covered above.
for (const tint of ["added", "removed", "marker"]) {
  const bg = `--color-${tint}-subtle@--color-background`;
  pairs.push(["--color-text-primary", bg, 4.5, "code on a diff line"]);
  pairs.push(["--color-text-tertiary", bg, 4.5, "line numbers on a diff line"]);
}
pairs.push(["--color-success", "--color-added-subtle@--color-background", 4.5, "+ sign"]);
pairs.push(["--color-success", "--color-marker-subtle@--color-background", 4.5, "+ sign of a marker line"]);
pairs.push(["--color-danger", "--color-removed-subtle@--color-background", 4.5, "- sign"]);

const contrast = new Map(); // `${fg}|${bg}` -> { comboId: ratio }
let contrastChecks = 0;
for (const c of COMBOS) {
  const map = combos.get(c.id);
  if (!map) continue;
  for (const [fg, bg, min, role] of pairs) {
    const r = ratio(colorOf(map, fg), colorOf(map, bg));
    contrastChecks++;
    const key = `${fg}|${bg}`;
    contrast.set(key, { ...contrast.get(key), [c.id]: r });
    if (r < min) failures.push(`${c.label}: ${fg} on ${bg} is ${r.toFixed(2)}:1, needs ${min}:1 (${role})`);
  }
}

// ---- 4. Separation (rule 12) ----
const MIN_LIGHTNESS = 6; // CIELAB L* apart
const MIN_HUE = 20; // degrees apart
const separation = [
  ["--color-running", "--color-info", "running and waiting", true],
  ["--color-warning", "--color-danger", "warning and danger", false],
  ["--color-warning", "--color-accent", "warning and the accent", false],
  ["--color-danger", "--color-accent", "danger and the accent", false],
];
const separationRows = [];
let separationChecks = 0;
for (const [a, b, what, needsHue] of separation) {
  const row = { what, values: {} };
  for (const c of COMBOS) {
    const map = combos.get(c.id);
    if (!map) continue;
    const la = lab(map.get(a));
    const lb = lab(map.get(b));
    const dL = Math.abs(la.L - lb.L);
    const dHue = Math.abs(((la.hue - lb.hue + 540) % 360) - 180);
    row.values[c.id] = { dL, dHue };
    if (!c.enforced) continue;
    separationChecks++;
    if (dL < MIN_LIGHTNESS) failures.push(`${c.label}: ${what} are ${dL.toFixed(1)} L* apart, need ${MIN_LIGHTNESS}`);
    if (needsHue && dHue < MIN_HUE) failures.push(`${c.label}: ${what} are ${dHue.toFixed(0)} degrees of hue apart, need ${MIN_HUE}`);
  }
  separationRows.push(row);
}

if (process.argv.includes("--table")) {
  const head = COMBOS.map((c) => c.label).join(" | ");
  console.log(`| Foreground | Background | Role | Min | ${head} |\n|---|---|---|---|---|---|---|---|`);
  for (const [fg, bg, min, role] of pairs) {
    const r = contrast.get(`${fg}|${bg}`);
    const values = COMBOS.map((c) => r[c.id].toFixed(2)).join(" | ");
    console.log(`| \`${fg}\` | \`${bg}\` | ${role} | ${min}:1 | ${values} |`);
  }
  console.log(`\n| Pair | ${head} |\n|---|---|---|---|---|`);
  for (const row of separationRows) {
    const values = COMBOS.map((c) => {
      const v = row.values[c.id];
      return `${v.dL.toFixed(1)} L\\*, ${v.dHue.toFixed(0)}°`;
    }).join(" | ");
    console.log(`| ${row.what} | ${values} |`);
  }
}

if (failures.length > 0) {
  console.error(failures.join("\n"));
  process.exit(1);
}
console.log(
  `tokens ok: ${base.size + colorNames.size} tokens mirrored, ${contrastChecks} contrast checks and ${separationChecks} separation checks passed`,
);
