import { camel, type Row } from "../receipts/data.ts";

// Count source occurrences, not runtime executions inside loops. Keep counters
// per run so unrelated sessions and concurrent projects never affect each other.
export class ApiUsage {
  private inspected = new Set<string>();
  private queries = new Set<string>();
  private seen = new Set<string>();
  record(name: string, input: Row | undefined, error?: unknown) {
    const code = typeof input?.code === "string" ? input.code : "";
    const source = [...code.matchAll(/\b(studio|audio|project|time|music|midi)\.(\w+)\s*\(/g)].map(
      (m) => m[1] + "." + m[2],
    );
    const methods = [
      ...new Set(
        name === "execute_script"
          ? source
          : name === "inspect_api" || name === "list_agent_tools"
            ? []
            : [camel(name)],
      ),
    ];
    const first = methods.filter((k) => !this.seen.has(k));
    methods.forEach((k) => this.seen.add(k));
    let repeat = false;
    if (name === "inspect_api" || name === "list_agent_tools") {
      const query = String(input?.query ?? input?.name ?? "")
        .trim()
        .toLowerCase();
      repeat = this.queries.has(query);
      this.queries.add(query);
      for (const k of query.split(/[\s,]+/)) if (k) this.inspected.add(k.split("#")[0]);
    }
    const why = typeof error === "string" ? error : JSON.stringify(error ?? "");
    return {
      firstUses: first,
      repeatedInspection: repeat,
      castsToAny:code.match(/\bas\s+any\b/g)?.length??0,
      objectKeysInSource: code.match(/\bObject\s*\.\s*keys\s*\(/g)?.length ?? 0,
      inspectionsInSource: code.match(/\binspect\s*\(/g)?.length ?? 0,
      fieldError:
        /TS(2339|2353|2551|2561)|unknown (field|property)|additional properties|unrecognized key/i.test(why),
      unitError: /velocity|clip-local beat|expected.*(dB|Hz|1\.\.127|0\.\.127|1\.\.16)|pan.*-1\.\.1/i.test(
        why,
      ),
      failedAfterInspection:
        !!error &&
        methods.some((k) => {
          const key = k.toLowerCase();
          return this.inspected.has(key) || this.inspected.has(key.split(".").at(-1)!);
        }),
    };
  }
}
