import { createInstance } from "i18next";
import { initReactI18next, useTranslation } from "react-i18next";
import { resources } from "./resources.ts";

export type Locale = keyof typeof resources;
type Catalog = typeof resources.en.translation;
type PluralBase<K> = K extends `${infer Base}_${"one" | "other"}` ? Base : K;
export type MessageKey = {
  [Group in keyof Catalog]: `${Group}.${PluralBase<keyof Catalog[Group] & string>}`
}[keyof Catalog];

export const languages: { value: Locale; label: string }[] = [
  { value: "zh-CN", label: "简体中文" },
  { value: "en", label: "English" },
];

const i18n = createInstance();
// Resources ship with the app. Initialize synchronously before importing any workspaces.
void i18n.use(initReactI18next).init({
  resources,
  lng: "zh-CN",
  supportedLngs: Object.keys(resources),
  load: "currentOnly",
  fallbackLng: false,
  initAsync: false,
  interpolation: { escapeValue: false },
});

export function currentLocale(): Locale {
  return i18n.language as Locale;
}

export function applyLocale(locale: Locale) {
  if (currentLocale() !== locale) void i18n.changeLanguage(locale);
  if (typeof document !== "undefined") document.documentElement.lang = locale;
}

export function useLocale(): Locale {
  return useTranslation().i18n.language as Locale;
}

export function tr(key: MessageKey, values?: Record<string, unknown>, locale?: Locale): string {
  const count = typeof values?.count === "number" ? values.count : undefined;
  return i18n.t(key, { lng: locale, count, replace: values });
}
