import { digest, type Row } from "../../runtime/receipts/data.ts";
export const attributes = {
  sections: "sections",
  meter: "timeSignatures",
  tempo: "tempoMap",
  chords: "chords",
  key: "keySignature",
  end: "projectEndBeat",
} as const;
export type Dependency = keyof typeof attributes;
export type Form = Partial<Record<Dependency, string>>;
export function fingerprintForm(view: Row, keys: Dependency[]): Form {
  return Object.fromEntries(keys.map((k) => [k, digest(JSON.stringify([view[attributes[k]]]))]));
}
export function changed(form: Form, current: Form) {
  return (Object.keys(form) as Dependency[]).filter((k) => form[k] !== current[k]);
}
