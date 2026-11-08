// Verifies two things and exits 1 on any failure:
//   1. DESIGN_SYSTEM.md mirrors src/styles/tokens.css (every token value, light and dark).
//   2. Every text, state, icon and border pair meets WCAG AA in both themes.
// Run: npm run check:tokens            (prints a failure list)
//      npm run check:tokens -- --table (prints the measured ratios as Markdown)
import { readFileSync } from "node:fs";

const css = readFileSync(new URL("../src/styles/tokens.css", import.meta.url), "utf8");
const doc = readFileSync(new URL("../DESIGN_SYSTEM.md", import.meta.url), "utf8");

function declarations(block) {
  const out = new Map();
  for (const m of block.matchAll(/(--[\w-]+):\s*([^;]+);/g)) {
    out.set(m[1], m[2].replace(/\s+/g, " ").trim().toLowerCase());
  }
  return out;
}

const darkStart = css.indexOf("@media (prefers-color-scheme: dark)");
const motionStart = css.indexOf("@media (prefers-reduced-motion");
const light = declarations(css.slice(0, darkStart));
const darkOverrides = declarations(css.slice(darkStart, motionStart));
const dark = new Map([...light, ...darkOverrides]);

// ---- 1. Mirror check ----
const failures = [];
const documented = new Set();
for (const line of doc.split("\n")) {
  if (!line.startsWith("|")) continue;
  const cells = line.split("|").slice(1, -1).map((c) => c.trim());
  for (let i = 0; i < cells.length - 1; i++) {
    const name = /^`(--[\w-]+)`$/.exec(cells[i])?.[1];
    const value = /^`([^`]+)`$/.exec(cells[i + 1])?.[1];
    if (!name || value === undefined || value.startsWith("--")) continue;
    if (!light.has(name)) {
      failures.push(`${name} is in DESIGN_SYSTEM.md but not in tokens.css`);
      continue;
    }
    documented.add(name);
    const norm = (v) => v.replace(/\s+/g, " ").trim().toLowerCase();
    if (norm(value) !== light.get(name)) {
      failures.push(`${name} light: doc "${value}" vs css "${light.get(name)}"`);
    }
    if (darkOverrides.has(name)) {
      const darkValue = /^`([^`]+)`$/.exec(cells[i + 2] ?? "")?.[1];
      if (darkValue === undefined || norm(darkValue) !== darkOverrides.get(name)) {
        failures.push(`${name} dark: doc "${darkValue}" vs css "${darkOverrides.get(name)}"`);
      }
    }
  }
}
for (const name of light.keys()) {
  if (!documented.has(name)) failures.push(`${name} is in tokens.css but not in DESIGN_SYSTEM.md`);
}

// ---- 2. Contrast ----
function channel(v) {
  const c = v / 255;
  return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
}
function luminance(hex) {
  const n = Number.parseInt(hex.slice(1), 16);
  return 0.2126 * channel((n >> 16) & 255) + 0.7152 * channel((n >> 8) & 255) + 0.0722 * channel(n & 255);
}
function ratio(a, b) {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

const surfaces = ["background", "surface", "surface-raised", "surface-sunken"].map((s) => `--color-${s}`);
const states = ["queued", "starting", "running", "succeeded", "failed", "cancelled", "interrupted"];
const pairs = []; // [foreground, background, minimum, role]
for (const bg of surfaces) {
  for (const t of ["primary", "secondary", "tertiary"]) {
    pairs.push([`--color-text-${t}`, bg, 4.5, "text"]);
  }
  pairs.push(["--color-accent", bg, 4.5, "link text"]);
  pairs.push(["--color-focus-ring", bg, 3, "focus ring"]);
  pairs.push(["--color-border-strong", bg, 3, "control border"]);
  for (const s of ["success", "warning", "danger", "info"]) pairs.push([`--color-${s}`, bg, 4.5, "status text"]);
  for (const s of states) pairs.push([`--state-${s}-fg`, bg, 3, "state dot or icon"]);
}
for (const s of ["success", "warning", "danger", "info"]) {
  pairs.push([`--color-${s}`, `--color-${s}-subtle`, 4.5, "status text on subtle"]);
}
pairs.push(["--color-text-on-accent", "--color-accent", 4.5, "primary button"]);
pairs.push(["--color-text-on-accent", "--color-accent-hover", 4.5, "primary button hover"]);
pairs.push(["--color-text-on-accent", "--color-danger", 4.5, "danger button"]);
pairs.push(["--color-accent", "--color-accent-subtle", 4.5, "accent on subtle"]);
pairs.push(["--color-text-primary", "--color-accent-subtle", 4.5, "selected row"]);
pairs.push(["--color-text-primary", "--color-surface-hover", 4.5, "hovered row"]);
pairs.push(["--color-text-secondary", "--color-surface-hover", 4.5, "hovered row"]);
for (const s of states) {
  pairs.push([`--state-${s}-fg`, `--state-${s}-bg`, 4.5, "state badge"]);
}

const rows = [];
for (const [theme, map] of [["light", light], ["dark", dark]]) {
  for (const [fg, bg, min, role] of pairs) {
    const r = ratio(map.get(fg), map.get(bg));
    rows.push({ theme, fg, bg, min, role, r });
    if (r < min) failures.push(`${theme}: ${fg} on ${bg} is ${r.toFixed(2)}:1, needs ${min}:1 (${role})`);
  }
}

if (process.argv.includes("--table")) {
  console.log("| Foreground | Background | Role | Min | Light | Dark |\n|---|---|---|---|---|---|");
  for (const [fg, bg, min, role] of pairs) {
    const l = rows.find((x) => x.theme === "light" && x.fg === fg && x.bg === bg);
    const d = rows.find((x) => x.theme === "dark" && x.fg === fg && x.bg === bg);
    console.log(`| \`${fg}\` | \`${bg}\` | ${role} | ${min}:1 | ${l.r.toFixed(2)} | ${d.r.toFixed(2)} |`);
  }
}

if (failures.length > 0) {
  console.error(failures.join("\n"));
  process.exit(1);
}
console.log(`tokens ok: ${light.size} tokens mirrored, ${rows.length} contrast checks passed`);
