import { tr } from "../../i18n/index.ts";
import { PanelsTopLeft } from "lucide-react";
import { item, openMenu } from "./menuActions";
import { valueGroups } from "./valueMenus";
import { useState, type ReactNode } from "react";

export function MetricRow({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="metric-row">
      <span>{label}</span>
      <span>{children}</span>
    </div>
  );
}

export function DetailTabs({
  labels,
  value,
  onChange,
}: {
  labels: readonly string[];
  value: number;
  onChange: (i: number) => void;
}) {
  return (
    <div className="detail-tabs" role="group" aria-label={tr("inspector.detail")}
      onContextMenu={event => openMenu(event, [
        labels.map((name, i) => item(PanelsTopLeft, name, () => onChange(i), { checked: value === i })),
      ])}>
      {labels.map((name, i) => (
        <button key={i} type="button" aria-pressed={value === i} onClick={() => onChange(i)}>
          {name}
        </button>
      ))}
    </div>
  );
}

export function InspectorLayout({ navigation, children }: { navigation: ReactNode; children: ReactNode }) {
  const [width, setWidth] = useState(270);
  const resize = (n: number) => setWidth(Math.max(180, Math.min(520, n)));
  return (
    <div className="inspector-layout" style={{ "--tree-size": width + "px" } as React.CSSProperties}>
      {navigation}
      <div
        className="inspector-grip"
        role="separator"
        aria-label={tr("inspector.width")}
        aria-orientation="vertical"
        aria-valuemin={180}
        aria-valuemax={520}
        aria-valuenow={width}
        tabIndex={0}
        onKeyDown={(e) => {
          if (e.key === "ArrowLeft" || e.key === "ArrowRight") {
            e.preventDefault();
            resize(width + (e.key === "ArrowLeft" ? -16 : 16));
          }
        }}
        onContextMenu={event => openMenu(event, valueGroups({
          label: tr("inspector.width"), min: 180, max: 520, step: 1, value: width, defaultValue: 270, apply: resize,
        }))}
        onDoubleClick={() => setWidth(270)}
        onPointerDown={(e) => {
          if (e.button === 0) e.currentTarget.setPointerCapture(e.pointerId);
        }}
        onPointerMove={(e) => {
          if (e.currentTarget.hasPointerCapture(e.pointerId))
            resize(e.clientX - e.currentTarget.parentElement!.getBoundingClientRect().left);
        }}
      />
      {children}
    </div>
  );
}
