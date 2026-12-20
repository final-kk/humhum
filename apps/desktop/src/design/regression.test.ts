import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

const DESIGN_DIR = path.dirname(fileURLToPath(import.meta.url));
const SRC_DIR = path.resolve(DESIGN_DIR, "..");
const DESKTOP_DIR = path.resolve(SRC_DIR, "..");
const STYLES_DIR = path.join(SRC_DIR, "styles");

function walkFiles(dir: string, exts: string[]): string[] {
  const out: string[] = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      if (entry.name === "node_modules" || entry.name === "dist") continue;
      out.push(...walkFiles(full, exts));
    } else if (exts.some((ext) => entry.name.endsWith(ext))) {
      out.push(full);
    }
  }
  return out;
}

/**
 * Extract brace-balanced `style={{ ... }}` object literal bodies from TSX source.
 */
function extractStyleObjects(source: string): { line: number; body: string }[] {
  const results: { line: number; body: string }[] = [];
  const marker = "style={{";
  let idx = 0;

  while ((idx = source.indexOf(marker, idx)) !== -1) {
    const line = source.slice(0, idx).split("\n").length;
    let pos = idx + marker.length;
    let depth = 1; // inside inner `{`
    let inStr: string | null = null;

    while (pos < source.length && depth > 0) {
      const ch = source[pos];
      if (inStr) {
        if (ch === "\\" && pos + 1 < source.length) {
          pos += 2;
          continue;
        }
        if (ch === inStr) inStr = null;
      } else {
        if (ch === '"' || ch === "'" || ch === "`") inStr = ch;
        else if (ch === "{") depth++;
        else if (ch === "}") depth--;
      }
      pos++;
    }

    const body = source.slice(idx + marker.length, Math.max(idx + marker.length, pos - 1));
    results.push({ line, body });
    idx = pos;
  }

  return results;
}

/**
 * Strip string literals & nested expressions to inspect top-level property keys of a JS style object.
 */
function extractTopLevelStyleKeys(body: string): string[] {
  const keys: string[] = [];
  let depth = 0;
  let inStr: string | null = null;
  let segStart = 0;

  const pushSegment = (segment: string) => {
    const trimmed = segment.trim();
    if (!trimmed || trimmed.startsWith("...")) return;
    const colonIdx = trimmed.indexOf(":");
    if (colonIdx === -1) return;
    const rawKey = trimmed.slice(0, colonIdx).trim().replace(/^["'`]|["'`]$/g, "");
    if (rawKey) keys.push(rawKey);
  };

  for (let i = 0; i < body.length; i++) {
    const ch = body[i];
    if (inStr) {
      if (ch === "\\" && i + 1 < body.length) {
        i++;
        continue;
      }
      if (ch === inStr) inStr = null;
      continue;
    }
    if (ch === '"' || ch === "'" || ch === "`") {
      inStr = ch;
    } else if (ch === "{" || ch === "(" || ch === "[") {
      depth++;
    } else if (ch === "}" || ch === ")" || ch === "]") {
      depth = Math.max(0, depth - 1);
    } else if (ch === "," && depth === 0) {
      pushSegment(body.slice(segStart, i));
      segStart = i + 1;
    }
  }
  pushSegment(body.slice(segStart));
  return keys;
}

const ALLOWED_DYNAMIC_STYLE_KEYS = new Set([
  "left",
  "right",
  "top",
  "bottom",
  "insetInlineStart",
  "insetInlineEnd",
  "width",
  "minWidth",
  "maxWidth",
  "height",
  "minHeight",
  "maxHeight",
  "flexBasis",
  "transform",
  "translate",
  "cursor",
  "opacity",
  "zIndex",
  "gridTemplateColumns",
  "gridColumn",
  "gridRow",
  "aspectRatio",
  "strokeDasharray",
  "strokeDashoffset",
]);

test("transport readings reserve space independently of the current digit count", () => {
  const styles = (file: string, selector: string) => {
    const css = fs.readFileSync(path.join(STYLES_DIR, file), "utf8");
    const start = css.indexOf(selector + " {");
    assert.notEqual(start, -1, selector);
    return css.slice(start, css.indexOf("}", start));
  };
  const meter = styles("workbench.css", ".global-transport-bar .ux-meter");
  assert.match(meter, /grid-template-columns:\s*repeat\(2,\s*[\d.]+(?:em|ch)\)/);
  assert.match(styles("workbench.css", ".ux-meter"), /font-variant-numeric:\s*tabular-nums/);
  for (const [file, selector] of [
    ["daw.css", ".transport-bpm-input"],
    ["controls.css", ".tb-lufs-readout"],
    ["controls.css", ".tb-perf-pct"],
  ]) {
    assert.match(styles(file, selector), /^\s*(?:width|inline-size):\s*[\d.]+(?:px|em|ch);/m, selector);
  }
});

test("legacy stylesheets are completely deleted", () => {
  assert.equal(fs.existsSync(path.join(SRC_DIR, "theme.css")), false, "legacy theme.css must not exist");
  assert.equal(fs.existsSync(path.join(SRC_DIR, "studio.css")), false, "legacy studio.css must not exist");
  assert.equal(
    fs.existsSync(path.join(SRC_DIR, "components", "Studio", "projectHistory.css")),
    false,
    "legacy projectHistory.css must not exist"
  );
});

test("index.html uses local bundled fonts (zero Google Fonts links) and defaults to night + static glow", () => {
  const html = fs.readFileSync(path.join(DESKTOP_DIR, "index.html"), "utf8");
  assert.equal(/fonts\.googleapis\.com|fonts\.gstatic\.com/i.test(html), false, "Google Fonts CDN links forbidden");
  assert.match(html, /data-theme="night"/);
  assert.match(html, /data-glow="static"/);
});

test("App.tsx topbar has no standalone theme-cycle button and wraps panes in PaneErrorBoundary", () => {
  const app = fs.readFileSync(path.join(SRC_DIR, "App.tsx"), "utf8");
  assert.equal(/aria-label="切换主题/.test(app), false, "standalone topbar theme toggle must remain removed");
  assert.equal(app.includes("PaneErrorBoundary"), true, "App.tsx must isolate panes with PaneErrorBoundary");
});

test("component CSS contains zero raw colors, zero raw px radii/font-sizes, zero transition:all, and zero legacy tokens", () => {
  const componentCssFiles = ["shell.css", "controls.css", "daw.css", "agent.css", "history.css"];
  const rawColorPat = /#[0-9a-fA-F]{3,8}\b|\b(?:rgba?|hsla?|oklch)\s*\(/;
  const rawRadiusPat = /border-(?:(?:top|bottom)-(?:left|right)-)?radius\s*:\s*[^;]*\b[1-9]\d*(?:\.\d+)?px\b/;
  const rawFontSizePat = /font-size\s*:\s*\d+(?:\.\d+)?px\b/;
  const transitionAllPat = /transition\s*:\s*all\b/;
  const legacyPat = /\.mat-raised|\.mat-recessed|--bevel-seam|playPulse/;

  for (const file of componentCssFiles) {
    const full = path.join(STYLES_DIR, file);
    assert.ok(fs.existsSync(full), `missing ${file}`);
    const content = fs.readFileSync(full, "utf8");
    const lines = content.split(/\r?\n/);

    lines.forEach((line, idx) => {
      const trimmed = line.trim();
      if (trimmed.startsWith("/*") || trimmed.startsWith("*")) return;
      const loc = `${file}:${idx + 1}`;
      assert.equal(rawColorPat.test(line), false, `Raw color literal forbidden at ${loc}: ${trimmed}`);
      assert.equal(rawRadiusPat.test(line), false, `Raw border-radius px forbidden at ${loc}: ${trimmed}`);
      assert.equal(rawFontSizePat.test(line), false, `Raw font-size px forbidden at ${loc}: ${trimmed}`);
      assert.equal(transitionAllPat.test(line), false, `transition: all forbidden at ${loc}: ${trimmed}`);
      assert.equal(legacyPat.test(line), false, `Legacy visual rule forbidden at ${loc}: ${trimmed}`);
    });
  }
});

test("TSX files contain zero static presentational inline style={{...}} properties", () => {
  const tsxFiles = walkFiles(SRC_DIR, [".tsx"]);
  const violations: string[] = [];

  for (const file of tsxFiles) {
    const rel = path.relative(SRC_DIR, file).replace(/\\/g, "/");
    const content = fs.readFileSync(file, "utf8");
    for (const block of extractStyleObjects(content)) {
      const keys = extractTopLevelStyleKeys(block.body);
      const bad = keys.filter((k) => !k.startsWith("--") && !ALLOWED_DYNAMIC_STYLE_KEYS.has(k));
      if (bad.length > 0) {
        violations.push(`${rel}:${block.line} forbidden inline style keys: [${bad.join(", ")}]`);
      }
    }
  }

  assert.deepEqual(violations, [], `Found static presentational inline styles:\n${violations.join("\n")}`);
});

test("no removed legacy CSS custom properties remain referenced in src/", () => {
  const files = walkFiles(SRC_DIR, [".tsx", ".ts", ".css"]);
  const legacyVarPat =
    /var\(--(?:hairline(?:-strong)?|surface-card|surface-subtle|text-primary|text-secondary|text-muted|danger(?:-border|-bg)?|warning|accent-tint(?![-0-9])|radius-(?:sm|md|lg)|fs-(?:2xs|xs|sm|md|lg|xl)|dur-(?:fast|med)|ease-spring|bevel-seam)\b/;
  const violations: string[] = [];

  for (const file of files) {
    if (file.endsWith(".test.ts")) continue;
    const rel = path.relative(SRC_DIR, file).replace(/\\/g, "/");
    const lines = fs.readFileSync(file, "utf8").split(/\r?\n/);
    lines.forEach((line, i) => {
      const m = line.match(legacyVarPat);
      if (m) violations.push(`${rel}:${i + 1} uses legacy ${m[0]}`);
    });
  }

  assert.deepEqual(violations, [], `Legacy CSS vars still referenced:\n${violations.join("\n")}`);
});

function extractStoreCalls(source: string): { line: number; arg: string }[] {
  const out: { line: number; arg: string }[] = [];
  const pat = /\buse(?:Project|Agent|Appearance|Pending|Automation)Store\s*\(/g;
  let m: RegExpExecArray | null;
  while ((m = pat.exec(source)) !== null) {
    const line = source.slice(0, m.index).split("\n").length;
    let pos = m.index + m[0].length;
    let depth = 1;
    let inStr: string | null = null;
    while (pos < source.length && depth > 0) {
      const ch = source[pos];
      if (inStr) {
        if (ch === "\\" && pos + 1 < source.length) {
          pos += 2;
          continue;
        }
        if (ch === inStr) inStr = null;
      } else {
        if (ch === '"' || ch === "'" || ch === "`") inStr = ch;
        else if (ch === "(") depth++;
        else if (ch === ")") depth--;
      }
      pos++;
    }
    out.push({ line, arg: source.slice(m.index + m[0].length, pos - 1) });
  }
  return out;
}

test("Zustand selectors never allocate fresh [] or {} fallbacks inline (React #185 guard)", () => {
  const files = walkFiles(SRC_DIR, [".tsx", ".ts"]).filter((f) => !f.endsWith(".test.ts"));
  const inlineAllocPat = /(?:\?\?|\|\|)\s*(?:\[\s*\]|\{\s*\})/;
  const violations: string[] = [];

  for (const file of files) {
    const rel = path.relative(SRC_DIR, file).replace(/\\/g, "/");
    const content = fs.readFileSync(file, "utf8");
    for (const call of extractStoreCalls(content)) {
      if (inlineAllocPat.test(call.arg)) {
        violations.push(`${rel}:${call.line} inline fallback allocation inside Zustand selector: ${call.arg.slice(0, 80)}`);
      }
    }
  }

  assert.deepEqual(violations, [], `Zustand selector stability violations:\n${violations.join("\n")}`);
});

test("React hooks precede early returns in ArrangementView.tsx and PianoRollEditor.tsx (React #310 guard)", () => {
  const arr = fs.readFileSync(path.join(SRC_DIR, "components", "Timeline", "ArrangementView.tsx"), "utf8");
  const arrEarly = arr.indexOf("if (!projectId || !globalContext)");
  assert.ok(arrEarly > 0, "ArrangementView early return missing");
  const arrAfter = arr.slice(arrEarly);
  assert.equal(/\b(?:useMemo|useAppearance|useEffect|useState|useCallback|useRef|useStudio|useCommandScope)\s*\(/.test(arrAfter), false, "Hook called after early return in ArrangementView.tsx");

  const pr = fs.readFileSync(path.join(SRC_DIR, "components", "PianoRoll", "PianoRollEditor.tsx"), "utf8");
  const prEarly = pr.indexOf("if (!clip || !track || !symbolic)");
  assert.ok(prEarly > 0, "PianoRollEditor early return missing");
  const prAfter = pr.slice(prEarly);
  assert.equal(/\b(?:useMemo|useAppearance|useEffect|useState|useCallback|useRef|useStudio|useCommandScope)\s*\(/.test(prAfter), false, "Hook called after early return in PianoRollEditor.tsx");
});

test("agent status sits between references and the composer and raw data stays in the inspector", () => {
  const panel = fs.readFileSync(path.join(SRC_DIR,"components/Agent/AgentPanel.tsx"),"utf8");
  const tray = panel.indexOf('className="ctx-tray"');
  const status = panel.indexOf("<StatusStrip");
  assert.ok(tray >= 0 && tray < status && status < panel.indexOf('className="composer-shell"'));
  assert.doesNotMatch(panel,/本轮修改|TurnMetricsPopover/);
  assert.equal(panel.split("<StatusStrip").length,2);
  const inspector=fs.readFileSync(path.join(SRC_DIR,"components/Agent/ExecutionInspector.tsx"),"utf8");
  assert.doesNotMatch(inspector,/<select[ >]|type="checkbox"/);
  assert.match(inspector,/<InspectorLayout/);
});

test("PianoRollEditor VocalControls and VocalLane siblings use distinct prefixed keys", () => {
  const pr = fs.readFileSync(path.join(SRC_DIR, "components", "PianoRoll", "PianoRollEditor.tsx"), "utf8");
  const controlsKey = pr.match(/<VocalControls\s+key=\{(`[^`]*`|[^}]+)\}/)?.[1]?.trim();
  const laneKey = pr.match(/<VocalLane\s+key=\{(`[^`]*`|[^}]+)\}/)?.[1]?.trim();
  assert.ok(controlsKey, "VocalControls key prop missing");
  assert.ok(laneKey, "VocalLane key prop missing");
  assert.notEqual(controlsKey, laneKey, "VocalControls and VocalLane must not share the same key");
  assert.match(controlsKey, /^`vocal-controls:/, "VocalControls key must be prefixed with vocal-controls:");
  assert.match(laneKey, /^`vocal-lane:/, "VocalLane key must be prefixed with vocal-lane:");
});
