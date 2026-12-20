import type { ToolSpec } from "../../protocol.ts";

export const str = { type: "string" };
export function spec(
  name: string,
  description: string,
  properties: Record<string, unknown>,
  required: string[] = [],
): ToolSpec {
  return {
    name,
    description,
    inputSchema: { type: "object", properties, required, additionalProperties: false },
  };
}
export const memory = spec(
  "memory",
  "Durable working notes shared by both modes. Task keys: goal, constraints, phase, decisions, open_issues, next. No args recalls decisions, progress, verification (current master measurements and listening gaps), interrupted actions and failures. Use hearing with a listen receipt ID, status open/resolved/bypassed and value as evidence for a listening concern. key reads, key+value overwrites (empty deletes). Default scope branch. Section/candidate require target ID. Optional expires_at is Unix milliseconds. User preferences and pinned notes are read-only. Only generalize to project when explicitly requested.",
  {
    scope: { type: "string", enum: ["user", "project", "branch", "section", "candidate"] },
    target: str,
    expires_at: { type: "integer" },
    key: str,
    value: str,
    issue: str,
    hearing: str,
    status: {
      type: "string",
      enum: ["open", "investigating", "blocked", "bypassed", "resolved", "obsolete"],
    },
  },
);
