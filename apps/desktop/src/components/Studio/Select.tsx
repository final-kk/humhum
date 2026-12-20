import { tr } from "../../i18n/index.ts";
import { Check, ChevronDown, Copy, List } from "lucide-react";
import { copyText, item, openMenu } from "./menuActions";
import { Fragment, useEffect, useId, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { createPortal } from "react-dom";

export interface SelectOption<T extends string> {
  value: T;
  label: string;
  group?: string;
  description?: string;
  icon?: ReactNode;
  dot?: string;
}

export function Select<T extends string>({
  value,
  options,
  onChange,
  label,
  disabled,
  menuWidth = 158,
  variant = "default",
  searchable,
  width,
  className,
}: {
  value: T;
  options: readonly SelectOption<T>[];
  onChange: (value: T) => void;
  label: string;
  disabled?: boolean;
  menuWidth?: number;
  variant?: "default" | "compact" | "ghost";
  searchable?: boolean;
  width?: string;
  className?: string;
}) {
  const id = useId();
  const button = useRef<HTMLButtonElement>(null);
  const menu = useRef<HTMLDivElement>(null);
  const search = useRef<HTMLInputElement>(null);
  const [open, setOpen] = useState(false);
  const [position, setPosition] = useState({ left: 0, top: 0, width: 0 });
  const [query, setQuery] = useState("");
  const [highlight, setHighlight] = useState(0);

  const showSearch = searchable ?? options.length >= 8;
  const term = query.trim().toLowerCase();
  const items = showSearch
    ? options.filter((option) =>
        [option.label, option.description, option.group].some((text) =>
          text?.toLowerCase().includes(term)
        )
      )
    : [...options];

  const currentOption = options.find((option) => option.value === value);

  useEffect(() => {
    if (!open) return;
    const place = () => {
      const bounds = button.current?.getBoundingClientRect();
      if (!bounds) return;
      const minW = variant === "ghost" ? 112 : showSearch ? Math.max(menuWidth, 210) : Math.max(menuWidth, 132);
      const resolvedW = Math.min(Math.max(minW, bounds.width + 16), window.innerWidth - 16);
      const height = Math.min(320, menu.current?.offsetHeight || 220);
      const spaceBelow = window.innerHeight - bounds.bottom - 10;
      const openUp = spaceBelow < height && bounds.top > spaceBelow;
      const top = openUp
        ? Math.max(8, bounds.top - height - 6)
        : Math.min(window.innerHeight - height - 8, bounds.bottom + 6);
      setPosition({
        left: Math.max(8, Math.min(bounds.left, window.innerWidth - resolvedW - 10)),
        top,
        width: resolvedW,
      });
    };
    const close = (event: PointerEvent) => {
      const element = event.target as Node;
      if (!menu.current?.contains(element) && !button.current?.contains(element)) setOpen(false);
    };
    place();
    requestAnimationFrame(place);
    (search.current ?? menu.current)?.focus({ preventScroll: true });
    window.addEventListener("resize", place);
    window.addEventListener("scroll", place, true);
    window.addEventListener("pointerdown", close);
    return () => {
      window.removeEventListener("resize", place);
      window.removeEventListener("scroll", place, true);
      window.removeEventListener("pointerdown", close);
    };
  }, [open, items.length, menuWidth, showSearch, variant]);

  useEffect(() => {
    if (open) {
      menu.current?.querySelector('[role="option"][aria-selected="true"]')?.scrollIntoView({ block: "nearest" });
    }
  }, [open]);

  function pick(option: SelectOption<T>) {
    onChange(option.value);
    setOpen(false);
    button.current?.focus();
  }

  function showOptions() {
    setQuery("");
    setHighlight(Math.max(0, options.findIndex(option => option.value === value)));
    setOpen(true);
  }

  return (
    <>
      <button
        ref={button}
        type="button"
        disabled={disabled}
        className={`hh-select-trigger ${variant === "compact" ? "compact" : ""} ${variant === "ghost" ? "ghost" : ""} ${open ? "open" : ""} ${className ?? ""}`}
        style={width ? { width } : undefined}
        title={currentOption?.label ?? value}
        aria-label={label}
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-controls={open ? id : undefined}
        onContextMenu={event => {
          setOpen(false);
          openMenu(event, [
            [item(List, tr("context.selectOption"), showOptions, { disabled: disabled || !options.length })],
            [currentOption && item(Copy, tr("context.copyValue"), () => copyText(currentOption.label))],
          ]);
        }}
        onClick={() => open ? setOpen(false) : showOptions()}
      >
        {currentOption?.icon}
        <span className="hh-select-label">{currentOption?.label ?? value}</span>
        <span className="hh-select-chev">
          <ChevronDown size={variant === "default" ? 13 : 11} />
        </span>
      </button>

      {open &&
        createPortal(
          <div
            ref={menu}
            className="hh-select-menu glass-surface"
            tabIndex={-1}
            style={{ left: position.left, top: position.top, minWidth: position.width }}
            onKeyDown={(event) => {
              if (event.nativeEvent.isComposing) return;
              if (event.key === "Escape" || event.key === "Tab") {
                setOpen(false);
                if (event.key === "Escape") {
                  event.preventDefault();
                  event.stopPropagation();
                  button.current?.focus();
                }
              }
              if (event.key === "ArrowDown" || event.key === "ArrowUp") {
                event.preventDefault();
                const next = Math.max(0, Math.min(items.length - 1, highlight + (event.key === "ArrowDown" ? 1 : -1)));
                setHighlight(next);
                menu.current?.querySelectorAll('[role="option"]')[next]?.scrollIntoView({ block: "nearest" });
              }
              if (event.key === "Enter" && items[highlight]) {
                event.preventDefault();
                pick(items[highlight]);
              }
            }}
          >
            {showSearch && (
              <div className="hh-select-search-wrap">
                <input
                  ref={search}
                  className="input-box hh-select-search-input"
                  aria-label={tr("common.searchLabel", { label })}
                  placeholder={tr("common.searchOptions")}
                  value={query}
                  onChange={(event) => {
                    setQuery(event.target.value);
                    setHighlight(0);
                  }}
                />
              </div>
            )}
            <div className="hh-select-list" id={id} role="listbox" aria-label={label}>
              {items.map((item, index) => (
                <Fragment key={`${item.value}:${index}`}>
                  {item.group && item.group !== items[index - 1]?.group && (
                    <div className="hh-select-group-label" role="presentation">
                      {item.group}
                    </div>
                  )}
                  <button
                    type="button"
                    role="option"
                    aria-selected={item.value === value}
                    className={`hh-select-item ${item.value === value ? "active" : ""} ${index === highlight ? "highlighted" : ""}`}
                    tabIndex={-1}
                    onPointerMove={() => setHighlight(index)}
                    onClick={() => pick(item)}
                  >
                    <span className="ui-row-tight ui-min-w-0">
                      {item.icon}
                      {item.dot && (
                        <span
                          className="hh-select-dot"
                          style={{ "--select-dot": item.dot } as CSSProperties}
                        />
                      )}
                      <span className="ui-truncate">
                        {item.label}
                      </span>
                    </span>
                    <span className="ui-row-tight ui-shrink-0">
                      {item.description && (
                        <span className="hh-select-desc">
                          {item.description}
                        </span>
                      )}
                      {item.value === value && <Check size={12} />}
                    </span>
                  </button>
                </Fragment>
              ))}
              {items.length === 0 && (
                <div className="studio-empty">
                  {tr("common.noOptions")}
                </div>
              )}
            </div>
          </div>,
          button.current?.closest("dialog") ?? document.body
        )}
    </>
  );
}
