import type { Snapshot, ToolSpec } from "../protocol.ts";
import { guidance as score } from "./score/guidance.ts";
import { guidance as linked } from "./linked/guidance.ts";
import { guidance as procedural } from "./procedural/guidance.ts";
import { guidance as layered } from "./layered/guidance.ts";
import { guidance as merge } from "./merge/guidance.ts";

export { generate } from "./procedural/generate.ts";
const guidance = { score, linked, procedural, layered, merge };
export function instruction(composition: Snapshot["composition"]) {
  if (!composition) return "";
  return [
    composition.intent === "active"
      ? "Use review only to choose which local alternative to preview. Compare disagreements, recheck after edits. Never treat a preference as authorization."
      : composition.intent === "off"
        ? "Historical creative preferences are off. Follow the current request and explicit protections."
        : "Treat scoped creative notes as context for this request only.",
    "Composition model " + composition.model + ". " + guidance[composition.model],
    "inspect_composition and edit_composition (Script: studio.inspectComposition and studio.editComposition) refer to the active model. Read get_clip fully before whole-clip operations. Commit related edits together in apply_project_edits (Script: studio.transaction). Separate studio writes advance the version, refresh affected clips first. Occurrences refer to clips. Set clip_id to inspect source or performance. Use explicit field locks, compare resolved performance and listen to the resulting mix.",
  ].join(" ");
}

const operations = {
  score: ["transform", "capture", "bake"],
  linked: ["bind", "refresh", "bake"],
  procedural: ["bake"],
  layered: ["capture", "record_layer", "set_layer", "remove_layer", "rebase", "bake"],
  merge: ["capture", "rebase", "bake"],
};
// Derive provider schemas, script type checks and inspect_api from the same filtered registry.
export function specialize(spec: ToolSpec, composition: Snapshot["composition"]): ToolSpec {
  if (spec.name !== "edit_composition" || !composition) return spec;
  const allowed = operations[composition.model];
  const root = structuredClone(spec.inputSchema) as Record<string, any>;
  const defs = root.$defs ?? root.definitions;
  const actions = defs?.Operation ?? root.properties.operation;
  const alternatives = actions.oneOf ?? actions.anyOf;
  const keep = alternatives.filter((a: any) =>
    allowed.includes(a.properties?.action?.const ?? a.properties?.action?.enum?.[0]),
  );
  if (keep.length !== allowed.length)
    throw Error("Composition contract is incomplete: " + composition.model);
  if (actions.oneOf) actions.oneOf = keep;
  else actions.anyOf = keep;
  if (defs) {
    const reachable = new Set<string>();
    const visit = (item: any) => {
      if (!item || typeof item !== "object") return;
      if (item.$ref) {
        const id = item.$ref.split("/").pop();
        if (!reachable.has(id)) {
          reachable.add(id);
          visit(defs[id]);
        }
      }
      for (const v of Object.values(item)) visit(v);
    };
    visit(root.properties);
    for (const id of Object.keys(defs)) if (!reachable.has(id)) delete defs[id];
  }
  return {
    ...spec,
    inputSchema: root,
    description:
      composition.model +
      " only: " +
      allowed.join(", ") +
      ". " +
      guidance[composition.model] +
      " Use apply_project_edits (script studio.transaction) for atomic edits or preview. Bake removes organization metadata and preserves the played score.",
  };
}
