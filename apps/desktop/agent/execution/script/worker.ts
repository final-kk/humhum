import { createContext, runInContext, type Context } from "node:vm";
import { createInterface } from "node:readline";
import { readFileSync } from "node:fs";
import { join, basename } from "node:path";
import ts from "typescript";
import { environment, declarations } from "./types.ts";
const dir = __dirname;
const source = readFileSync(join(dir, "environment.js"), "utf8");
const virtual = new Map<string, string>();
let version = 0,
  realm: Context | undefined;
const options: ts.CompilerOptions = {
  target: ts.ScriptTarget.ES2022,
  lib: ["lib.es2023.d.ts"],
  types: [],
  noResolve: false,
  skipLibCheck: true,
  noEmit: true,
  noImplicitAny: false,
  strictNullChecks: false,
};
function read(file: string) {
  if (virtual.has(file)) return virtual.get(file);
  if (!/^lib[\w.]+\.d\.ts$/.test(basename(file))) return;
  try {
    return readFileSync(join(dir, basename(file)), "utf8");
  } catch {
    return;
  }
}
const language = ts.createLanguageService({
  getCompilationSettings: () => options,
  getCurrentDirectory: () => dir,
  getDefaultLibFileName: () => join(dir, "lib.d.ts"),
  getScriptFileNames: () => [...virtual.keys()],
  getScriptVersion: (path) => (virtual.has(path) ? String(version) : "0"),
  getScriptSnapshot(path) {
    const code = read(path);
    return code === undefined ? undefined : ts.ScriptSnapshot.fromString(code);
  },
  fileExists: (path) => read(path) !== undefined,
  readFile: read,
  readDirectory: () => [],
});
function compile(code: string, methods: string[], signatures:Parameters<typeof environment>[1], generator=false) {
  if (/^\s*(?:\/\/\/|import\s|export\s)|@ts-(ignore|nocheck|expect-error)/m.test(code))
    throw Error("Use standalone TypeScript and library helpers, without imports or diagnostic directives.");
  const body = generator ? "function generate(): GeneratedEvent[]{\n" + code + "\n}" : "async function main(){\n" + code + "\n}";
  virtual.set("globals.d.ts", generator ? generatorTypes : environment(methods, signatures));
  virtual.set("main.ts", body);
  version++;
  const diagnostics: ts.Diagnostic[] = language.getSyntacticDiagnostics("main.ts");
  if (!diagnostics.length) diagnostics.push(...language.getSemanticDiagnostics("main.ts"));
  if (diagnostics.length) {
    const related = new Set<string>();
    const issues = diagnostics.slice(0, 5).map((d) => {
      const pos = d.file!.getLineAndCharacterOfPosition(d.start!);
      const msg = ts.flattenDiagnosticMessageText(d.messageText, " ");
      for (const [k, v] of Object.entries(declarations))
        if (msg.includes("'" + k + "'")) related.add(k + " { " + v + " }");
      return "Line " + pos.line + ":" + (pos.character + 1) + " TS" + d.code + " " + msg;
    });
    throw Error([...issues, ...related].join("\n"));
  }
  return ts.transpileModule(body + (generator ? "\nJSON.stringify(generate())" : "\n__start(main);void 0"), {
    compilerOptions: { target: ts.ScriptTarget.ES2022 },
  }).outputText;
}
function run(code: string) {
  return runInContext(code, realm!, {
    timeout: 8000,
    displayErrors: false,
    filename: "composition.js",
    breakOnSigint: false,
  });
}
function send(x: string) {
  process.stdout.write(x + "\n");
}
createInterface({ input: process.stdin, crlfDelay: Infinity }).on("line", (line) => {
  try {
    const msg = JSON.parse(line);
    if (msg.kind === "start") {
      const started = performance.now();
      const js = compile(msg.code, msg.methods,msg.signatures,msg.generator);
      send(JSON.stringify({ compileMs: Math.round(performance.now() - started) }));
      if (msg.check) {
        send('{"checked":true}');
        return;
      }
      // Only primitives are introduced. Foreign callbacks, TypedArrays and host promises never enter the realm.
      realm = createContext(Object.create(null), {
        codeGeneration: { strings: false, wasm: false },
        microtaskMode: "afterEvaluate",
      });
      if (msg.generator) {
        const render = () => {
          const ctx=createContext(Object.create(null), {codeGeneration:{strings:false,wasm:false},microtaskMode:"afterEvaluate"});
          ctx.__input=JSON.stringify({...msg.view,seed:msg.seed});
          const output = runInContext(generatorPrelude + js,ctx,{timeout:3000,displayErrors:false});
          if(typeof output!=="string" || output.length>8_000_000) throw Error("Invalid generator output");
          return output;
        };
        const first=render();
        if(first!==render())throw Error("Generator is not reproducible with these inputs");
        send(JSON.stringify({events:JSON.parse(first)}));
        realm=undefined;
        return;
      }
      realm.__initial = JSON.stringify({ view: msg.view, methods: msg.methods, seed: msg.seed });
      run(source);
      run(js);
    } else if (realm && msg.kind === "reply") {
      realm.__answers = JSON.stringify(msg.answers);
      run("__respond(__answers);delete globalThis.__answers");
    } else throw Error("Unexpected script message");
    const result = run("__next()");
    if (typeof result !== "string" || !result.startsWith("{") || result.includes("\n"))
      throw Error("Invalid script result");
    send(result);
    if (!result.startsWith('{"calls":')) realm = undefined;
  } catch (e) {
    realm = undefined;
    send(JSON.stringify({ error: e instanceof Error ? e.message : "Script stopped" }));
  }
});

const generatorTypes = `interface GeneratedEvent {
  key:string; pitch:number; start:number; duration:number; velocity:number; channel?:number
}
declare const inputs:ReadonlyArray<{duration:number;start:number;notes:ReadonlyArray<Omit<GeneratedEvent,"key">>}>;
declare const parameters:Readonly<Record<string,number>>;
declare const seed:number, duration:number, start:number;
declare const chords:ReadonlyArray<{start:number;duration:number;rootPitchClass:number;quality:string;bassPitchClass?:number}>;
declare function random():number;`;

// The worker receives only projected musical inputs. No asynchronous host bridge is
// installed, including when an earlier request used the normal studio environment.
const generatorPrelude = `"use strict";
const {inputs,parameters,duration,start,chords,seed}=JSON.parse(globalThis.__input);
delete globalThis.__input;
for(const name of ["Date","Intl","Temporal","SharedArrayBuffer","Atomics","WeakRef","FinalizationRegistry","performance","WebAssembly"]) {
  Object.defineProperty(globalThis,name,{value:undefined,writable:false,configurable:false});
}
const random=(()=>{let x=seed>>>0;return ()=>((x=(Math.imul(1664525,x)+1013904223)>>>0)/4294967296)})();
Math.random=random;
`;
