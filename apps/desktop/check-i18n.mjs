import { readdirSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import ts from "typescript";
import { resources } from "./src/i18n/resources.ts";

const root = fileURLToPath(new URL("./src", import.meta.url));
const han = /\p{Script=Han}/u;
const variable = /\{\{\s*([a-zA-Z_]\w*)\s*\}\}/g;
const names = (s) => [...new Set(Array.from(s.matchAll(variable), m => m[1]))].sort().join(",");
const base = (s) => s.replace(/_(one|other|zero|two|few|many)$/, "");

// With cardinal plurals English requires one/other and simplified Chinese requires other.
// Validate both directions, including an entry that exists only in the secondary locale.
export function validateCatalog(catalog) {
  const errors = [];
  const parameters = new Map();
  const groups = new Set(Object.values(catalog).flatMap(Object.keys));
  for (const group of groups) {
    const byLocale = Object.entries(catalog).map(([locale, data]) => [locale, data[group] ?? {}]);
    const keys = new Set(byLocale.flatMap(([, data]) => Object.keys(data).map(base)));
    if (!keys.size) errors.push(group + ": empty group");
    for (const k of keys) {
      const id = group + "." + k;
      const plural = byLocale.some(([, data]) => Object.hasOwn(data, k + "_other") || Object.hasOwn(data, k + "_one"));
      for (const [locale, data] of byLocale) {
        const expected = plural ? (locale === "en" ? [k + "_one", k + "_other"] : [k + "_other"]) : [k];
        for (const name of expected) {
          const value = data[name];
          const where = locale + "/" + group + "." + name;
          if (typeof value !== "string" || !value.trim()) {
            errors.push(where + ": missing or empty translation");
            continue;
          }
          if (locale === "en" && han.test(value)) errors.push(where + ": untranslated Chinese");
          if (/&(?:lt|gt|quot|amp|nbsp|#\d+);|\{\{undefined\}\}/.test(value) ||
              /\{\{|\}\}/.test(value.replace(variable, ""))) errors.push(where + ": malformed interpolation or HTML entity");
          const vars = names(value);
          if (plural && !vars.split(",").includes("count")) errors.push(where + ": missing count");
          if (parameters.has(id) && parameters.get(id) !== vars)
            errors.push(where + ": expected {" + parameters.get(id) + "}, got {" + vars + "}");
          else parameters.set(id, vars);
        }
        for (const variant of ["", "_other", "_one", "_zero", "_two", "_few", "_many"]) {
          if (Object.hasOwn(data, k + variant) && !expected.includes(k + variant))
            errors.push(locale + "/" + id + variant + ": invalid plural form");
        }
      }
    }
  }
  return { parameters, errors };
}

const attributes = new Set(["aria-label", "aria-description", "alt", "title", "label", "placeholder", "description", "hint", "heading", "message", "empty"]);
const units = new Set("humhum M S R I A B r A/B MIDI BPM PDC EQ AI HEAD CPU RAM DSP LUFS dBTP dBFS dB smp Hz kHz ms MiB s fps k FLAC".split(" "));
function standardLabel(s) {
  return units.has(s.replace(/^[\d\s·.−-]+|[ )(/·→]+$/g, "")) ||
    /^1\/\d+T$/.test(s) || s === "n@-40 i@0" || s === "https://example.com/v1";
}

export function validateSource(file, text, parameters) {
  const errors = [];
  const source = ts.createSourceFile(file, text, ts.ScriptTarget.Latest, true);
  const report = (n, message) => errors.push(file + ":" + (source.getLineAndCharacterOfPosition(n.getStart()).line + 1) + ": " + message);
  function visit(node, insideFunction = false) {
    if (ts.isCallExpression(node) && ts.isIdentifier(node.expression) && node.expression.text === "tr") {
      if (!insideFunction) report(node, "translated text captured at module load");
      const [key, args] = node.arguments;
      if (key && ts.isStringLiteralLike(key)) {
        const expected = parameters.get(key.text);
        if (expected === undefined) report(node, "unknown key " + key.text);
        else if (!args || args.getText() === "undefined" || ts.isObjectLiteralExpression(args)) {
          const actual = args?.properties?.map(p => p.name?.getText()).sort().join(",") ?? "";
          if (actual !== expected) report(node, key.text + " expects {" + expected + "}, got {" + actual + "}");
        }
      }
    }
    if (ts.isStringLiteralLike(node) || ts.isTemplateLiteralToken(node) || ts.isJsxText(node)) {
      const s = node.text.trim();
      const parent = ts.isJsxExpression(node.parent) ? node.parent.parent : node.parent;
      const visible = ts.isJsxText(node) || ts.isJsxElement(parent) ||
        ((ts.isJsxAttribute(parent) || ts.isPropertyAssignment(parent)) && attributes.has(parent.name.getText()));
      const nativeName = file === "i18n/index.ts" && (s === "简体中文" || s === "English");
      if (!nativeName && (han.test(s) || (visible && /[a-zA-Z]/.test(s) && !standardLabel(s))))
        report(node, "hard-coded UI text " + JSON.stringify(s.slice(0, 60)));
    }
    ts.forEachChild(node, child => visit(child, insideFunction || ts.isFunctionLike(node)));
  }
  visit(source);
  return errors;
}

export function checkDesktop() {
  const catalog = Object.fromEntries(Object.entries(resources).map(([lng, { translation }]) => [lng, translation]));
  const { parameters, errors } = validateCatalog(catalog);
  for (const [language, groups] of Object.entries(catalog)) {
    const dir = join(root, "i18n", "locales", language);
    for (const file of readdirSync(dir).filter(file => file.endsWith(".json"))) {
      const text = readFileSync(join(dir, file), "utf8");
      const group = file.slice(0, -5);
      const parsed = ts.parseJsonText(file, text).statements[0].expression;
      if (!ts.isObjectLiteralExpression(parsed) || parsed.properties.length !== Object.keys(JSON.parse(text)).length)
        errors.push(language + "/" + file + ": duplicate keys or invalid group");
      if (JSON.stringify(JSON.parse(text)) !== JSON.stringify(groups[group]))
        errors.push(language + "/" + file + ": not bundled correctly in resources.ts");
    }
  }
  for (const rel of readdirSync(root, { recursive: true, encoding: "utf8" })) {
    if (!/\.tsx?$/.test(rel) || /\.(test|d)\.tsx?$/.test(rel)) continue;
    errors.push(...validateSource(rel.replaceAll("\\", "/"), readFileSync(join(root, rel), "utf8"), parameters));
  }
  if (errors.length) {
    console.error(errors.join("\n"));
    throw new Error(errors.length + " i18n issues");
  }
  console.log("i18n verified · " + parameters.size + " keys · " + Object.keys(catalog.en).length + " groups · zh-CN / en");
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) checkDesktop();
