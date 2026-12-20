import type { ToolSpec } from "../../protocol.ts";
import { camel, type Row } from "../../runtime/receipts/data.ts";

// Compile once per session from the registered schemas. References stay local
// to their tool: two Rust enums can have the same short name.
export function argumentTypes(specs: ToolSpec[], surface: "desktop" | "mcp" = "desktop") {
  const definitions: string[] = [];
  const methods: Record<string, string> = {};
  for (const [index, spec] of specs.entries()) {
    const root = spec.inputSchema as Row;
    const defs = root.$defs ?? root.definitions ?? {};
    const names = new Map(Object.keys(defs).map((key, i) => [key, "Arg" + index + "_" + i]));
    function type(s: any): string {
      if (!s || typeof s !== "object") return "unknown";
      if (s.$ref) {
        const { $ref, ...local } = s;
        const ref = names.get($ref.split("/").at(-1)) ?? "unknown";
        const sibling = type(local);
        return sibling === "unknown" ? ref : "(" + ref + ") & (" + sibling + ")";
      }
      if (s.const !== undefined) return JSON.stringify(s.const);
      if (Array.isArray(s.enum)) return s.enum.map((v: any) => JSON.stringify(v)).join("|") || "never";
      if (Array.isArray(s.type)) return s.type.map((t: string) => type({ ...s, type: t })).join("|");
      const combined = ["oneOf", "anyOf", "allOf"]
        .filter((k) => s[k]?.length)
        .map((k) => "(" + s[k].map((x: Row) => "(" + type(x) + ")").join(k === "allOf" ? "&" : "|") + ")")
        .join("&");
      if (s.properties) {
        const fields = Object.entries(s.properties).map(
          ([k, prop]) => JSON.stringify(camel(k)) + (s.required?.includes(k) ? "" : "?") + ":" + type(prop),
        );
        const own = "{" + fields.join(";") + "}";
        return combined ? own + "&(" + combined + ")" : own;
      }
      if (combined) return combined;
      switch (s.type) {
        case "object":
          return "Record<string," + type(s.additionalProperties) + ">";
        case "array": {
          const tuple = s.prefixItems ?? (Array.isArray(s.items) ? s.items : null);
          return tuple ? "[" + tuple.map(type).join(",") + "]" : "Array<" + type(s.items) + ">";
        }
        case "integer":
        case "number":
          return "number";
        case "boolean":
        case "string":
        case "null":
          return s.type;
        default:
          return "unknown";
      }
    }
    for (const [k, def] of Object.entries(defs))
      definitions.push("type " + names.get(k) + "=" + type(def) + ";");
    methods[camel(spec.name)] = "args" + (root.required?.length ? "" : "?") + ":" + type(root);
  }
  return { surface, definitions: definitions.join("\n"), methods };
}
