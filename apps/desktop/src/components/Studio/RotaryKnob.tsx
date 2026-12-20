import { openMenu } from "./menuActions";
import { valueGroups } from "./valueMenus";
import { tr } from "../../i18n/index.ts";
import { useRef } from "react";

function polarToCartesian(cx: number, cy: number, r: number, angleDeg: number) {
  const rad = ((angleDeg - 90) * Math.PI) / 180;
  return {
    x: cx + r * Math.cos(rad),
    y: cy + r * Math.sin(rad),
  };
}

function describeArc(cx: number, cy: number, r: number, startAngle: number, endAngle: number) {
  if (Math.abs(endAngle - startAngle) < 0.5) return "";
  const sweep = endAngle >= startAngle ? 1 : 0;
  const a0 = Math.min(startAngle, endAngle);
  const a1 = Math.max(startAngle, endAngle);
  const start = polarToCartesian(cx, cy, r, a0);
  const end = polarToCartesian(cx, cy, r, a1);
  const largeArcFlag = a1 - a0 <= 180 ? "0" : "1";
  return `M ${start.x} ${start.y} A ${r} ${r} 0 ${largeArcFlag} ${sweep === 1 ? 1 : 1} ${end.x} ${end.y}`;
}

export function RotaryKnob({
  value,
  min,
  max,
  defaultValue,
  bipolar = false,
  size = 28,
  label,
  title,
  onChange,
  onCommit,
}: {
  value: number;
  min: number;
  max: number;
  defaultValue?: number;
  bipolar?: boolean;
  size?: number;
  label?: string;
  title?: string;
  onChange: (value: number) => void;
  onCommit?: (value: number) => void;
}) {
  const dragRef = useRef<{ startY: number; startVal: number } | null>(null);
  const norm = Math.max(0, Math.min(1, (value - min) / (max - min || 1)));
  const startAngle = -135;
  const endAngle = 135;
  const currentAngle = startAngle + norm * (endAngle - startAngle);
  const originAngle = bipolar ? 0 : startAngle;

  const cx = 16;
  const cy = 16;
  const r = 11.5;

  const trackPath = describeArc(cx, cy, r, startAngle, endAngle);
  const valuePath = describeArc(cx, cy, r, originAngle, currentAngle);
  const pointerEnd = polarToCartesian(cx, cy, r - 2.5, currentAngle);

  return (
    <div className="rotary-knob-wrap" title={title}
      onContextMenu={e => openMenu(e, valueGroups({
        value, min, max, defaultValue, label: label ?? title,
        apply: n => { onChange(n); onCommit?.(n); },
      }))}>
      <svg
        width={size}
        height={size}
        viewBox="0 0 32 32"
        className="rotary-knob-svg"
        role="slider"
        aria-label={label ?? title ?? tr("common.knob")}
        aria-valuemin={min}
        aria-valuemax={max}
        aria-valuenow={Number(value.toFixed(3))}
        tabIndex={0}
        onDoubleClick={(e) => {
          e.stopPropagation();
          if (defaultValue !== undefined) {
            onChange(defaultValue);
            onCommit?.(defaultValue);
          }
        }}
        onPointerDown={(e) => {
          if (e.button !== 0) return;
          e.stopPropagation();
          e.currentTarget.setPointerCapture(e.pointerId);
          dragRef.current = { startY: e.clientY, startVal: value };
        }}
        onPointerMove={(e) => {
          if (!dragRef.current) return;
          const dy = dragRef.current.startY - e.clientY;
          const sensitivity = e.shiftKey ? 320 : 120;
          const next = Math.max(min, Math.min(max, dragRef.current.startVal + (dy / sensitivity) * (max - min)));
          onChange(next);
        }}
        onPointerUp={(e) => {
          if (!dragRef.current) return;
          const dy = dragRef.current.startY - e.clientY;
          const sensitivity = e.shiftKey ? 320 : 120;
          const next = Math.max(min, Math.min(max, dragRef.current.startVal + (dy / sensitivity) * (max - min)));
          dragRef.current = null;
          onCommit?.(next);
        }}
        onKeyDown={(e) => {
          const step = (max - min) * (e.shiftKey ? 0.02 : 0.05);
          if (e.key === "ArrowUp" || e.key === "ArrowRight") {
            e.preventDefault();
            const next = Math.min(max, value + step);
            onChange(next);
            onCommit?.(next);
          } else if (e.key === "ArrowDown" || e.key === "ArrowLeft") {
            e.preventDefault();
            const next = Math.max(min, value - step);
            onChange(next);
            onCommit?.(next);
          }
        }}
      >
        <path d={trackPath} className="rotary-knob-track" strokeWidth="2.1" />
        {valuePath && <path d={valuePath} className="rotary-knob-arc" strokeWidth="2.1" />}
        <circle cx={cx} cy={cy} r={6.5} fill="var(--inner-card-bg)" stroke="var(--inner-card-border)" strokeWidth="1" />
        <line x1={cx} y1={cy} x2={pointerEnd.x} y2={pointerEnd.y} className="rotary-knob-pointer" strokeWidth="1.6" />
      </svg>
      {label !== undefined && <span className="rotary-knob-label">{label}</span>}
    </div>
  );
}
