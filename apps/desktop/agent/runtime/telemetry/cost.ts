import type { Rates } from "../../modelCatalog.ts";

export type Role = "chat" | "summary" | "listen" | "search" | "fetch" | "music" | "decision" | "speech";
export interface Service {
  id: string;
  role: Role;
  attempt: number;
  ok: boolean;
  ms: number;
  rates?: Rates;
  priceFrom?: string;
  input?: number;
  cached?: number;
  output?: number;
}
export function estimate(s: Service) {
  const { rates: r, input: i, cached: c, output: o } = s;
  if (!r) return { cost: 0, unpriced: true, partial: false };
  const validCache = c != null && c >= 0 && i != null && c <= i;
  const missing =
    (i == null && (r.input > 0 || r.cached > 0)) ||
    (i !== 0 && r.input !== r.cached && !validCache) ||
    (o == null && r.output > 0);
  const tokens = validCache ? (i! - c!) * r.input + c! * r.cached : (i ?? 0) * Math.min(r.input, r.cached);
  return { cost: r.call + (tokens + (o ?? 0) * r.output) / 1e6, unpriced: false, partial: missing };
}
export function costs(rows: Service[]) {
  const totals = new Map<string, number>();
  let unpriced = 0,
    partial = 0;
  for (const s of rows) {
    const p = estimate(s);
    if (p.unpriced) unpriced++;
    if (p.partial) partial++;
    if (s.rates) totals.set(s.rates.currency, (totals.get(s.rates.currency) ?? 0) + p.cost);
  }
  return { totals, unpriced, partial };
}
export function groupServices(rows: Service[]) {
  const groups = new Map<string, Service[]>();
  for (const row of rows) {
    const k = JSON.stringify([row.role, row.id, row.priceFrom]);
    if (!groups.has(k)) groups.set(k, []);
    groups.get(k)!.push(row);
  }
  return [...groups.values()].map((group) => {
    const sum = (key: "input" | "cached" | "output") =>
      group.every((s) => s[key] != null) ? group.reduce((n, s) => n + s[key]!, 0) : undefined;
    return {
      id: group[0].id,
      role: group[0].role,
      from: group[0].priceFrom,
      calls: group.length,
      failed: group.filter((s) => !s.ok).length,
      retries: group.filter((s) => s.attempt > 1).length,
      ms: group.reduce((n, s) => n + s.ms, 0),
      input: sum("input"),
      cached: sum("cached"),
      output: sum("output"),
      cost: costs(group),
    };
  });
}
