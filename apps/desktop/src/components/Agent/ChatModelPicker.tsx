import { Check, ChevronDown, ChevronLeft, ChevronRight, Copy, Cpu, Infinity as InfinityIcon, RotateCcw, Sliders } from "lucide-react";
import { copyText, item, openMenu, submenu } from "../Studio/menuActions";
import { useId, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import type { AgentConfig, EnabledModel, ModelRef, Reasoning } from "../../../agent/modelCatalog.ts";
import { tr } from "../../i18n/index.ts";
import { modelOption } from "../ProviderLogo";
import { reasoningControl } from "./reasoningControl";

interface Props {
  config?: AgentConfig;
  models: EnabledModel[];
  current?: EnabledModel;
  reasoning?: Reasoning;
  persistent: boolean;
  onPersistent?(enabled: boolean): void;
  disabled: boolean;
  onModel(model: ModelRef): void;
  onReasoning(level?: Reasoning): void;
}

export function ChatModelPicker({ config, models, current, reasoning, persistent, onPersistent, disabled, onModel, onReasoning }: Props) {
  const id = useId();
  const trigger = useRef<HTMLButtonElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  const [view, setView] = useState<"effort" | "models" | null>(null);
  const [query, setQuery] = useState("");
  const selected = config && current ? modelOption(config, current) : undefined;
  const name = selected?.label ?? (config?.bindings.chat ? tr("common.reselect") : tr("agent.noModel"));
  const { levels, index, isDefault } = reasoningControl(current?.spec, reasoning);
  const fixed = isDefault ? tr("models.default") : index >= 0 ? tr(`models.${levels[index]}`) : tr("common.reselect");
  const effort = persistent ? tr("agent.persistent") : fixed;
  const showEffort = levels.length > 0 || persistent || (!!current && !isDefault);
  const showSearch = models.length >= 8;
  const term = query.trim().toLowerCase();
  const matches = view === "models" && config
    ? models.map(model => ({ model, ...modelOption(config, model) }))
      .filter(({ label, model }) => !term || [label, model.id.slug].some(text => text.toLowerCase().includes(term)))
    : [];

  useLayoutEffect(() => {
    if (disabled) setView(null);
    const anchor = trigger.current, popup = panel.current;
    if (!anchor || !popup || !view || disabled) return;
    const place = () => {
      const rect = anchor.getBoundingClientRect();
      const left = rect.right - popup.offsetWidth;
      const top = rect.top - popup.offsetHeight - 8;
      popup.style.left = Math.max(8, Math.min(left, innerWidth - popup.offsetWidth - 8)) + "px";
      popup.style.top = Math.max(8, top >= 8 ? top : Math.min(rect.bottom + 8, innerHeight - popup.offsetHeight - 8)) + "px";
    };
    const dismiss = (event: Event) => {
      const target = event.target as Node;
      if (target instanceof Element && target.closest(".hh-context-menu")) return;
      if (!popup.contains(target) && !anchor.contains(target)) setView(null);
    };
    place();
    const focus = popup.querySelector<HTMLElement>("input:enabled")
      ?? popup.querySelector<HTMLElement>('[aria-pressed="true"]:enabled')
      ?? popup.querySelector<HTMLElement>("[data-model], .chat-model-name");
    focus?.focus({ preventScroll: true });
    popup.querySelector('[aria-pressed="true"]')?.scrollIntoView({ block: "nearest" });
    const observer = new ResizeObserver(place);
    observer.observe(popup);
    observer.observe(anchor);
    window.addEventListener("resize", place);
    window.addEventListener("scroll", place, true);
    window.addEventListener("pointerdown", dismiss, true);
    window.addEventListener("focusin", dismiss);
    return () => {
      observer.disconnect();
      window.removeEventListener("resize", place);
      window.removeEventListener("scroll", place, true);
      window.removeEventListener("pointerdown", dismiss, true);
      window.removeEventListener("focusin", dismiss);
    };
  }, [view, disabled]);

  function back() {
    if (view === "models") setView("effort");
    else {
      setView(null);
      trigger.current?.focus({ preventScroll: true });
    }
  }

  function chooseModel(model: EnabledModel) {
    if (model !== current) onModel(model.id);
    back();
  }

  function modelMenu(e: React.MouseEvent) {
    openMenu(e, [
      [
        item(Cpu, tr("agent.model"), () => { setQuery(""); setView("models"); }, { disabled }),
        submenu(Sliders, tr("agent.effort"), [levels.map((entry, i) =>
          item(Sliders, tr(`models.${entry}`), () => onReasoning(entry), { checked: i === index && !persistent }))],
          { disabled: disabled || persistent }),
        onPersistent && item(InfinityIcon, tr("agent.persistent"), () => onPersistent(!persistent), { checked: persistent, disabled }),
        showEffort && item(RotateCcw, tr("agent.resetEffort"), () => {
          onPersistent?.(false);
          onReasoning("default");
        }, { disabled: disabled || (!persistent && isDefault) }),
      ],
      [!!current && item(Copy, tr("context.copyName"), () => copyText(name))],
    ]);
  }

  return <>
    <button ref={trigger} type="button" disabled={disabled}
      className={`hh-select-trigger ghost composer-model-select${view ? " open" : ""}`}
      title={showEffort ? `${name} · ${effort}` : name}
      aria-label={tr("agent.modelAndEffort")} aria-haspopup="dialog" aria-expanded={!!view}
      aria-describedby={showEffort ? `${id}-selection ${id}-effort` : `${id}-selection`}
      aria-controls={view ? id : undefined}
      onContextMenu={modelMenu}
      onClick={() => setView(view ? null : "effort")}>
      {selected?.icon}
      <span className="hh-select-label" id={`${id}-selection`}>{name}</span>
      {showEffort && <span className="chat-model-effort" id={`${id}-effort`}>{effort}</span>}
      <ChevronDown className="hh-select-chev" size={12} aria-hidden />
    </button>

    {view && !disabled && createPortal(
      <div ref={panel} onContextMenu={e => { if (view === "effort") modelMenu(e); else e.stopPropagation(); }} id={id} className="chat-model-picker glass-surface" data-domain="agent" data-view={view}
        role="dialog" aria-label={tr(view === "models" ? "agent.model" : "agent.modelAndEffort")}
        onKeyDown={event => {
          if (event.nativeEvent.isComposing) return;
          if (event.key === "Escape") {
            event.preventDefault();
            event.stopPropagation();
            back();
          } else if (view === "models") {
            const items = Array.from(event.currentTarget.querySelectorAll<HTMLButtonElement>("[data-model]"));
            if (event.key === "ArrowDown" || event.key === "ArrowUp") {
              event.preventDefault();
              const i = items.indexOf(event.target as HTMLButtonElement);
              if (event.key === "ArrowUp" && i === 0 && showSearch) {
                event.currentTarget.querySelector("input")?.focus();
                return;
              }
              const next = event.key === "ArrowDown" ? i + 1 : i < 0 ? items.length - 1 : i - 1;
              items[Math.min(items.length - 1, Math.max(0, next))]?.focus();
            } else if (event.key === "Enter" && event.target instanceof HTMLInputElement) {
              event.preventDefault();
              items[0]?.click();
            }
          }
        }}>
        {view === "effort" ? <>
          <div className="chat-effort-heading">
            {selected?.icon}
            <strong>{current ? effort : tr("agent.model")}</strong>
            {showEffort && <button type="button" className="icon-btn compact" disabled={!persistent && isDefault}
              title={tr("agent.resetEffort")} aria-label={tr("agent.resetEffort")} onClick={() => {
                panel.current?.querySelector<HTMLButtonElement>(".chat-model-name")?.focus({ preventScroll: true });
                onPersistent?.(false);
                onReasoning("default");
              }}>
              <RotateCcw size={14}/>
            </button>}
          </div>
          <button type="button" className="hh-select-item chat-model-name" title={name} aria-label={tr("agent.model")}
            aria-describedby={`${id}-selection`}
            onClick={() => { setQuery(""); setView("models"); }}>
            <span>{name}</span><ChevronRight size={13} aria-hidden />
          </button>
          {levels.length > 0 || onPersistent ? <div className="chat-effort-controls">
            {levels.length === 1 && <button type="button" className={`pill-btn compact${index === 0 ? " active" : ""}`}
              aria-pressed={index === 0} disabled={persistent} onClick={() => onReasoning(levels[0])}>
              {tr(`models.${levels[0]}`)}
            </button>}
            {levels.length > 1 && <EffortScale levels={levels} index={index} valueText={fixed}
              disabled={persistent} onReasoning={onReasoning} />}
            {onPersistent && <button type="button" className="chat-persistent"
              title={tr("agent.persistentHint")} aria-label={tr("agent.persistent")}
              aria-pressed={persistent} onClick={() => onPersistent(!persistent)}>
              <InfinityIcon size={17} aria-hidden />
            </button>}
          </div> : current && <small>{tr("agent.fixedEffort")}</small>}
          {persistent && <small>{tr("agent.persistentHint")}</small>}
        </> : <>
          <div className="chat-model-heading">
            <button type="button" className="icon-btn compact" aria-label={tr("agent.backToEffort")}
              title={tr("agent.backToEffort")} onClick={back}><ChevronLeft size={16}/></button>
            <strong>{tr("agent.model")}</strong>
          </div>
          {showSearch && <input className="input-box hh-select-search-input" type="text"
            aria-label={tr("common.searchLabel", { label: tr("agent.model") })} placeholder={tr("common.searchOptions")}
            value={query} onChange={event => setQuery(event.currentTarget.value)} />}
          <div className="hh-select-list">
            {matches.map(({ model, value, label, icon }) => <button type="button" key={value} data-model=""
              className={`hh-select-item${model === current ? " active" : ""}`} aria-pressed={model === current}
          title={label} onClick={() => chooseModel(model)}
          onContextMenu={event => openMenu(event, [
            [item(Cpu, tr("context.selectThis"), () => chooseModel(model), { checked: model === current, disabled })],
            [
              item(Copy, tr("context.copyName"), () => copyText(label)),
              item(Copy, tr("context.copyId"), () => copyText(model.id.slug)),
            ],
          ])}>
              {icon}<span className="chat-model-label">{label}</span>{model === current && <Check size={13} />}
            </button>)}
            {!matches.length && <div className="studio-empty">{tr("common.noOptions")}</div>}
          </div>
        </>}
      </div>,
      trigger.current?.closest("dialog") ?? document.body
    )}
  </>;
}

function EffortScale({ levels, index, valueText, disabled, onReasoning }: {
  levels: Reasoning[];
  index: number;
  valueText: string;
  disabled: boolean;
  onReasoning: Props["onReasoning"];
}) {
  const last = levels.length - 1;
  return <div className="chat-effort-scale">
    <div className="chat-effort-track" data-empty={index < 0}>
      <div className="chat-effort-ticks" aria-hidden>
        {index >= 0 && <div className="chat-effort-fill" style={{ width: `${100 * index / last}%` }} />}
        {levels.map((entry, i) => <i key={entry} data-filled={i <= index} />)}
      </div>
      <input type="range" aria-label={tr("agent.effort")} aria-valuetext={valueText} disabled={disabled}
        min={0} max={last} step={1} value={Math.max(0, index)}
        onChange={event => onReasoning(levels[event.currentTarget.valueAsNumber])}
        onClick={event => {
          // The range already holds zero when empty, so clicking its first stop emits no change.
          if (index < 0) onReasoning(levels[event.currentTarget.valueAsNumber]);
        }}
        onKeyDown={event => {
          if (index >= 0 || !["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown", "Home", "End", "PageUp", "PageDown"].includes(event.key)) return;
          event.preventDefault();
          onReasoning(levels[event.key === "End" || event.key === "PageUp" ? last : 0]);
        }} />
    </div>
    <div className="chat-effort-labels">
      {levels.map((entry, i) => {
        const label = tr(`models.${entry}`);
        return <button key={entry} type="button" tabIndex={-1} title={label} aria-label={label}
          aria-pressed={i === index} disabled={disabled} onClick={() => onReasoning(entry)}>
          {entry === "medium" ? tr("agent.mediumShort") : entry === "xhigh" ? tr("agent.xhighShort") : label}
        </button>;
      })}
    </div>
  </div>;
}
