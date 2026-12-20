import { tr } from "../i18n/index.ts";
// Keep in sync with humhum_schema::numeric. Only use for edited controls and
// comparisons: a display string is never the source of an untouched value.
const bits = new DataView(new ArrayBuffer(8));
function encoding(x: number) {
  bits.setFloat64(0, x);
  return bits.getBigUint64(0);
}

export function neighboring(a: number, b: number) {
  if (!Number.isFinite(a) || !Number.isFinite(b)) return false;
  if (a === b) return true;
  const diff = encoding(a) - encoding(b);
  return diff >= -2n && diff <= 2n;
}

export function decimal(x: number, places: 0 | 3 | 4 | 5 | 6 | 9) {
  if (!Number.isFinite(x)) throw Error(tr("errors.finite"));
  const scale = 10 ** places;
  const scaled = x * scale;
  if (Math.abs(scaled) >= 2 ** 52) return x;
  const tick = Math.round(scaled);
  if (Math.abs(scaled - tick) < 0.125 && neighboring(x, tick / scale)) return tick / scale || 0;
  return Math.trunc(scaled) / scale || 0;
}

export function repairInteger(x: number) {
  const n = Math.round(x);
  return Number.isSafeInteger(n) && neighboring(x, n) ? n || 0 : x;
}

// JSON.stringify would silently replace NaN and Infinity with null, which
// means "clear" for several fields. Check before either Tauri or HTTP encoding.
export function checkEditNumbers<T>(value: T): T {
  if (typeof value === "number" && (!Number.isFinite(value) || (Number.isInteger(value) && !Number.isSafeInteger(value)))) {
    throw Error(tr("errors.invalidNumber"));
  }
  if (value && typeof value === "object") {
    for (const item of Object.values(value)) checkEditNumbers(item);
  }
  return value;
}
