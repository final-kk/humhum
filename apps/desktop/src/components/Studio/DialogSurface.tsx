import { tr, useLocale } from "../../i18n/index.ts";
import { AlertTriangle, CircleAlert, CircleHelp, X } from "lucide-react";
import { useId, useLayoutEffect, useRef, useSyncExternalStore, type ReactNode } from "react";
import { dialogs } from "../../services/dialogs";

type Variant = "form" | "confirm" | "danger" | "error";

export function DialogSurface({ title, description, children, footer, close, variant = "form" }: {
  title: string; description: string; children: ReactNode; footer: ReactNode; close(): void; variant?: Variant;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  const heading = useId();
  const descriptionId = useId();
  const Icon = variant === "danger" ? AlertTriangle : variant === "error" ? CircleAlert : CircleHelp;
  const form = variant === "form";
  useLayoutEffect(() => {
    const element = ref.current!;
    element.showModal();
    element.querySelector<HTMLElement>("[data-initial-focus]")?.focus({ preventScroll: true });
    return () => element.close();
  }, []);
  return (
    <dialog className="hh-dialog" ref={ref} data-variant={variant}
      role={variant === "danger" || variant === "error" ? "alertdialog" : "dialog"}
      aria-modal="true" aria-labelledby={heading} aria-describedby={descriptionId}
      onKeyDown={e => e.stopPropagation()}
      onCancel={e => { e.preventDefault(); close(); }}>
      <header>
        {!form && <span className="hh-dialog-icon"><Icon size={18}/></span>}
        <div className="hh-dialog-heading">
          <h3 id={heading}>{title}</h3>
          {form && <small id={descriptionId}>{description}</small>}
        </div>
        <button type="button" className="icon-btn" aria-label={tr("common.close")} onClick={close}><X size={15}/></button>
      </header>
      <div className="hh-dialog-body set-stack">
        {!form && <p id={descriptionId}>{description}</p>}
        {children}
      </div>
      <footer>{footer}</footer>
    </dialog>
  );
}

export function DialogHost() {
  useLocale();
  const current = useSyncExternalStore(dialogs.subscribe, dialogs.current);
  const notice = useSyncExternalStore(dialogs.subscribe, dialogs.notice);
  if (!current) return notice ? (
    <div className="toast-container hh-dialog-notice">
      <div className="toast glass-surface" data-error="true" role="alert">
        <CircleAlert size={15}/>
        <span>{notice}</span>
        <button type="button" className="icon-btn" aria-label={tr("common.dismissNotice")} onClick={dialogs.dismissNotice}><X size={13}/></button>
      </div>
    </div>
  ) : null;
  const { id, prompt } = current;
  const cancel = () => dialogs.answer(id, false);
  const variant = prompt.kind === "error" ? "error" : prompt.danger ? "danger" : "confirm";
  return (
    <DialogSurface key={id} title={prompt.title} description={prompt.message} variant={variant} close={cancel}
      footer={prompt.kind === "error" ? (
        <button type="button" className="pill-btn cta" data-initial-focus onClick={cancel}>{tr("common.gotIt")}</button>
      ) : (
        <>
          <button type="button" className="pill-btn" data-initial-focus onClick={cancel}>{prompt.cancelLabel ?? tr("common.cancel")}</button>
          <button type="button" className={prompt.danger ? "pill-btn danger" : "pill-btn cta"}
            onClick={() => dialogs.answer(id, true)}>{prompt.confirmLabel}</button>
        </>
      )}>
      {prompt.detail && <p className="hh-dialog-detail">{prompt.detail}</p>}
    </DialogSurface>
  );
}
