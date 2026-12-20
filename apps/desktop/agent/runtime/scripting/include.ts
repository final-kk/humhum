import type { Row } from "../receipts/data.ts";
const identifier = (v: unknown) => typeof v === "string" && /^[A-Za-z_$][A-Za-z0-9_$]*$/.test(v);

export function includeSource(book: { scripts: Record<string, string> }, include: (string | Row)[]) {
  return include.map((ref) => {
    const key = typeof ref === "string" ? ref : ref?.key;
    if (typeof key !== "string" || !Object.hasOwn(book.scripts, key))
      throw Error("Missing library entry " + key);
    if (typeof ref === "string") return book.scripts[key];
    const { as, expose } = ref;
    if (!identifier(as) || !Array.isArray(expose) || !expose.length || !expose.every(identifier))
      throw Error("Use {key,as,expose:[functionName,...]} for an isolated library namespace");
    return "const " + as + "=(()=>{\n" + book.scripts[key] + "\nreturn {" + expose.join(",") + "};\n})();";
  });
}
