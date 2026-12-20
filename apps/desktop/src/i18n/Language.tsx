import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { ArrowRight, X } from "lucide-react";
import { useLayoutEffect, useRef, useState } from "react";
import { Select } from "../components/Studio/Select";
import { saveLocale } from "../services/uiSettings";
import { languages, tr, useLocale, type Locale, type MessageKey } from "./index.ts";

function CloseButton() {
  return isTauri() && (
    <button className="icon-btn language-close" aria-label={languages.map(({ value }) =>
      tr("common.close", undefined, value)).join(" / ")}
      onClick={() => void getCurrentWindow().close()}><X size={16} /></button>
  );
}

export function StartupError({ error, message }: { error: unknown; message: MessageKey }) {
  return (
    <main className="language-stage startup-error">
      <div className="language-drag" data-tauri-drag-region />
      <section className="language-card glass-surface">
        <h1>{languages.map(({ value }) => (
          <span key={value} lang={value}>{tr(message, undefined, value)}</span>
        ))}</h1>
        <div role="alert">{String(error)}</div>
        <button className="language-choice" onClick={() => location.reload()}>
          {languages.map(({ value }) => tr("common.retry", undefined, value)).join(" / ")}
        </button>
      </section>
      <CloseButton />
    </main>
  );
}

function useLanguageChoice() {
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");
  async function choose(locale: Locale) {
    setError("");
    setSaving(true);
    try {
      await saveLocale(locale);
    } catch (cause) {
      setError(tr("common.languageFailed", undefined, locale) + " " + String(cause));
    } finally {
      setSaving(false);
    }
  }
  return { saving, error, choose };
}

export function LanguageSetting() {
  const locale = useLocale();
  const { saving, error, choose } = useLanguageChoice();
  return (
    <div className="set-group">
      <div className="set-row">
        <strong className="ui-fs-md">{tr("common.displayLanguage")}</strong>
        <Select value={locale} label={tr("common.displayLanguage")} options={languages}
          disabled={saving} onChange={choose} width="158px" />
      </div>
      {error && <div role="alert">{error}</div>}
    </div>
  );
}

export function LanguageChooser() {
  const { saving, error, choose } = useLanguageChoice();
  const dialog = useRef<HTMLDialogElement>(null);
  useLayoutEffect(() => {
    const element = dialog.current!;
    element.showModal();
    return () => element.close();
  }, []);
  return (
    <dialog ref={dialog} className="language-stage" aria-labelledby="language-heading"
      onCancel={event => event.preventDefault()} onKeyDown={event => event.stopPropagation()}>
      <div className="language-drag" data-tauri-drag-region />
      <section className="language-card glass-surface">
        <div className="language-brand"><span className="brand-logo" aria-hidden="true" /> humhum</div>
        <h1 id="language-heading">
          <span lang="zh-CN">{tr("common.chooseLanguage", undefined, "zh-CN")}</span>
          <span lang="en">{tr("common.chooseLanguage", undefined, "en")}</span>
        </h1>
        {languages.map(({ value, label }) => (
          <button className="language-choice" key={value} lang={value} disabled={saving}
            onClick={() => void choose(value)}>
            {label}<ArrowRight size={16} aria-hidden />
          </button>
        ))}
        {error && <div role="alert">{error}</div>}
        <p>
          {languages.map(({ value }) => (
            <span key={value} lang={value}>{tr("common.changeLater", undefined, value)}</span>
          ))}
        </p>
      </section>
      <CloseButton />
    </dialog>
  );
}
