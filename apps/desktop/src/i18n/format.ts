import type { costs } from "../../agent/runtime/telemetry/cost.ts";
import { currentLocale, tr } from "./index.ts";

export function formatMoney(amount: number, currency: string): string {
  return new Intl.NumberFormat(currentLocale(), {
    style: "currency",
    currency,
    currencyDisplay: "code",
    minimumFractionDigits: 0,
    maximumFractionDigits: 6,
  }).format(amount);
}

export function formatCosts({ totals, unpriced, partial }: ReturnType<typeof costs>): string {
  const money = Array.from(totals, ([code, value]) => formatMoney(value, code)).join(" + ") || "0";
  return [
    money,
    unpriced ? tr("usage.unpriced", { count: unpriced }) : "",
    partial ? tr("usage.incomplete", { count: partial }) : "",
  ].filter(Boolean).join(" · ");
}
