import { openMenu } from "./menuActions";
import { valueGroups } from "./valueMenus";
import {
  useEffect,
  useImperativeHandle,
  useRef,
  useState,
  type ComponentProps,
  type Ref,
  type RefObject,
} from "react";
import type { AutomationTarget } from "../../types/schema";
import { curveValue, matchesPass, sendAutomation, useAutomationStore } from "../../store/automationStore";
import { telemetryBus } from "../../store/telemetryBus";
import { automationLaneKey, useProjectStore } from "../../store/projectStore";
import { allocatePendingToken, usePendingStore } from "../../store/pendingStore";

interface Props
  extends Omit<ComponentProps<"input">, "value" | "min" | "max" | "step" | "type" | "onChange"> {
  min: number;
  max: number;
  step: number;
  value: number;
  defaultValue?: number;
  vertical?: boolean;
  horizontalKeys?: boolean;
  keyboardStep?: number;
  adjustmentRef?: Ref<(steps: number, preview: boolean) => void>;
  automation?: { trackId?: string; target: AutomationTarget };
  pendingKey?: string;
  commitDebounceMs?: number;
  readoutRef?: RefObject<HTMLElement | null>;
  formatReadout?: (value: number) => string;
  onLiveChange?(value: number): void;
  onLiveEnd?(): void;
  onPreview?(value: number | undefined): void;
  onValue(value: number): void | Promise<unknown>;
}

interface DragState {
  start: number;
  size: number;
  rectLeft: number;
  rectTop: number;
  rectWidth: number;
  rectHeight: number;
  value: number;
  next: number;
  moved: boolean;
}

export function ParameterSlider({
  min,
  max,
  step,
  value,
  defaultValue,
  vertical = false,
  horizontalKeys = !vertical,
  keyboardStep = step,
  adjustmentRef,
  automation,
  pendingKey,
  commitDebounceMs = 0,
  readoutRef,
  formatReadout,
  onLiveChange,
  onLiveEnd,
  onPreview,
  onValue,
  style,
  className = "",
  onBlur,
  ...attributes
}: Props) {
  const inputRef = useRef<HTMLInputElement>(null);
  const [localPending, setLocalPending] = useState<{ value: number }>();
  const pass = useAutomationStore((s) => s.pass);
  const playing = useProjectStore((s) => s.isPlaying);
  const writable =
    playing && automation && matchesPass(pass, automation.trackId, automation.target)
      ? pass.pass_id
      : undefined;
  const gesture = useRef<string | undefined>(undefined);

  const autoKey = automation ? automationLaneKey(automation.trackId, automation.target) : undefined;
  const points = useProjectStore((s) =>
    autoKey ? s.automationByKey[autoKey]?.points : undefined
  );
  const pendingValue = usePendingStore((s) =>
    pendingKey ? s.values[pendingKey]?.value : undefined
  );
  const readValueRef = useRef<number | undefined>(undefined);
  const staticShown =
    (writable && pass.writing ? pass.value : undefined) ??
    pendingValue ??
    localPending?.value ??
    value;

  const getCurrentValue = () =>
    (writable && pass.writing ? pass.value : undefined) ??
    pendingValue ??
    localPending?.value ??
    (points?.length ? readValueRef.current : undefined) ??
    value;

  const drag = useRef<DragState | null>(null);
  const rafId = useRef<number | null>(null);
  const queuedLive = useRef<number | undefined>(undefined);
  const lastSent = useRef(0);

  const debounceTimer = useRef<number | null>(null);
  const pendingNudge = useRef<{ value: number; token?: number } | null>(null);
  const callbacksRef = useRef({
    onValue,
    onLiveChange,
    onLiveEnd,
    onPreview,
    formatReadout,
    pendingKey,
  });
  callbacksRef.current = {
    onValue,
    onLiveChange,
    onLiveEnd,
    onPreview,
    formatReadout,
    pendingKey,
  };

  useEffect(() => {
    if (!points?.length) {
      readValueRef.current = undefined;
      return;
    }
    return telemetryBus.subscribe((frame) => {
      const next = curveValue(points, frame.playhead_beat);
      if (readValueRef.current === next) return;
      readValueRef.current = next;
      if (
        drag.current ||
        (writable && pass.writing) ||
        pendingValue !== undefined ||
        localPending !== undefined
      ) {
        return;
      }
      if (inputRef.current) {
        inputRef.current.value = String(next);
      }
      const fmt = callbacksRef.current.formatReadout;
      if (readoutRef?.current && fmt) {
        readoutRef.current.textContent = fmt(next);
      }
    });
  }, [points, writable, pass?.writing, pendingValue, localPending, readoutRef]);

  useEffect(() => {
    if (drag.current) return;
    const displayValue = getCurrentValue();
    if (inputRef.current) {
      inputRef.current.value = String(displayValue);
    }
    if (readoutRef?.current && formatReadout) {
      readoutRef.current.textContent = formatReadout(displayValue);
    }
  }, [staticShown, points, readoutRef, formatReadout]);

  const cancelScheduledRaf = () => {
    if (rafId.current !== null) {
      cancelAnimationFrame(rafId.current);
      rafId.current = null;
    }
    queuedLive.current = undefined;
  };

  const clearDebounce = () => {
    if (debounceTimer.current !== null) {
      window.clearTimeout(debounceTimer.current);
      debounceTimer.current = null;
    }
  };

  const commitImmediate = (nextValue: number, tokenOverride?: number) => {
    clearDebounce();
    pendingNudge.current = null;
    const {
      onValue: commitFn,
      onLiveEnd: endFn,
      pendingKey: pKey,
    } = callbacksRef.current;

    if (writable) {
      void sendAutomation({ action: "touch", pass_id: writable, value: nextValue });
      void sendAutomation({ action: "release", pass_id: writable });
      endFn?.();
      return;
    }

    const result = commitFn(nextValue);
    if (pKey) {
      const token = tokenOverride ?? allocatePendingToken();
      usePendingStore.getState().setPendingValue(pKey, nextValue, token);
      const finish = () => {
        usePendingStore.getState().clearPendingValue(pKey, token);
      };
      if (result && typeof (result as Promise<unknown>).then === "function") {
        void (result as Promise<unknown>).then(finish, () => {
          finish();
          endFn?.();
        });
      } else {
        finish();
      }
      return;
    }

    if (result && typeof (result as Promise<unknown>).then === "function") {
      const edit = { value: nextValue };
      setLocalPending(edit);
      const finish = () => setLocalPending((cur) => (cur === edit ? undefined : cur));
      void (result as Promise<unknown>).then(finish, finish);
    }
  };

  const flushDebounced = () => {
    if (pendingNudge.current === null) return;
    const { value: nextValue, token } = pendingNudge.current;
    commitImmediate(nextValue, token);
  };

  useEffect(() => {
    return () => {
      cancelScheduledRaf();
      if (debounceTimer.current !== null && pendingNudge.current !== null) {
        window.clearTimeout(debounceTimer.current);
        debounceTimer.current = null;
        const { value: val, token } = pendingNudge.current;
        pendingNudge.current = null;
        void callbacksRef.current.onValue(val);
        const pKey = callbacksRef.current.pendingKey;
        if (pKey && token !== undefined) {
          usePendingStore.getState().clearPendingValue(pKey, token);
        }
      }
    };
  }, []);

  const position = (event: { clientX: number; clientY: number }) =>
    vertical ? -event.clientY : event.clientX;
  const bound = (next: number) => Math.min(max, Math.max(min, Number(next.toFixed(8))));
  const snap = (raw: number) => bound(min + Math.round((raw - min) / step) * step);

  function scheduleNudge(nextValue: number) {
    if (inputRef.current) inputRef.current.value = String(nextValue);
    if (readoutRef?.current && formatReadout) {
      readoutRef.current.textContent = formatReadout(nextValue);
    }
    onLiveChange?.(nextValue);

    if (writable || commitDebounceMs <= 0) {
      commitImmediate(nextValue);
      return;
    }

    const token = pendingKey ? allocatePendingToken() : undefined;
    if (pendingKey && token !== undefined) {
      usePendingStore.getState().setPendingValue(pendingKey, nextValue, token);
    }
    pendingNudge.current = { value: nextValue, token };
    clearDebounce();
    debounceTimer.current = window.setTimeout(() => {
      debounceTimer.current = null;
      flushDebounced();
    }, commitDebounceMs);
  }

  function adjust(direction: number, repeat: boolean) {
    if (drag.current) return;
    if (repeat && localPending && commitDebounceMs <= 0) return;
    const base = pendingNudge.current?.value ?? getCurrentValue();
    const next = bound(base + direction * keyboardStep);
    if (next !== base) scheduleNudge(next);
  }

  // A held strip shortcut is a single gesture. Keep native slider keys independent.
  useImperativeHandle(adjustmentRef, () => {
    const base = pendingNudge.current?.value ?? getCurrentValue();
    return (steps: number, preview: boolean) => {
      if (drag.current || attributes.disabled) return;
      const next = bound(base + steps * keyboardStep);
      if (preview) {
        if (inputRef.current) inputRef.current.value = String(next);
        if (readoutRef?.current && formatReadout) readoutRef.current.textContent = formatReadout(next);
        if (!steps) onLiveEnd?.();
        else if (next !== base) onLiveChange?.(next);
      } else if (next !== base) {
        commitImmediate(next);
      }
    };
  });

  const cursorStyle = attributes.disabled ? "not-allowed" : vertical ? "ns-resize" : "ew-resize";
  const inputStep = keyboardStep < step ? "any" : step;

  const scheduleDragSideEffects = (nextValue: number) => {
    queuedLive.current = nextValue;
    if (rafId.current !== null) return;
    rafId.current = requestAnimationFrame(() => {
      rafId.current = null;
      const latest = queuedLive.current;
      queuedLive.current = undefined;
      if (latest === undefined || !drag.current) return;
      callbacksRef.current.onPreview?.(latest);
      callbacksRef.current.onLiveChange?.(latest);
      if (gesture.current && performance.now() - lastSent.current >= 25) {
        lastSent.current = performance.now();
        void sendAutomation({ action: "move", pass_id: gesture.current, value: latest });
      }
    });
  };

  return (
    <input
      {...attributes}
      ref={inputRef}
      type="range"
      min={min}
      max={max}
      step={inputStep}
      defaultValue={staticShown}
      className={`sleek-range ${vertical ? "sleek-range-vertical" : ""} ${className}`.trim()}
      data-parameter-slider={vertical ? "vertical" : "horizontal"}
      style={
        vertical
          ? { cursor: cursorStyle, ...style, writingMode: "vertical-lr", direction: "rtl" }
          : { cursor: cursorStyle, ...style }
      }
      onChange={(event) => {
        if (!drag.current) commitImmediate(+event.target.value);
      }}
      onBlur={(event) => {
        flushDebounced();
        onBlur?.(event);
      }}
      onContextMenu={event => {
        if (attributes.onContextMenu) return attributes.onContextMenu(event);
        if (attributes.disabled || drag.current) return;
        const element = event.currentTarget;
        openMenu(event, valueGroups({
          value: getCurrentValue(), min, max, defaultValue, label: attributes["aria-label"] ?? attributes.title,
          active: () => element.isConnected && !element.disabled,
          apply: n => {
            const next = bound(n);
            if (next !== getCurrentValue()) commitImmediate(next);
          },
        }));
      }}
      onDoubleClick={(event) => {
        if (attributes.disabled || defaultValue === undefined) return;
        event.preventDefault();
        event.stopPropagation();
        const reset = bound(defaultValue);
        drag.current = null;
        cancelScheduledRaf();
        onPreview?.(undefined);
        if (reset !== getCurrentValue()) commitImmediate(reset);
      }}
      onPointerDown={(event) => {
        if (event.button !== 0 || attributes.disabled) return;
        event.preventDefault();
        event.stopPropagation();
        flushDebounced();
        const currentValue = getCurrentValue();
        const rect = event.currentTarget.getBoundingClientRect();
        event.currentTarget.focus({ preventScroll: true });
        event.currentTarget.setPointerCapture(event.pointerId);
        drag.current = {
          start: position(event),
          size: vertical ? rect.height : rect.width,
          rectLeft: rect.left,
          rectTop: rect.top,
          rectWidth: rect.width,
          rectHeight: rect.height,
          value: currentValue,
          next: currentValue,
          moved: false,
        };
        gesture.current = writable;
        if (writable) {
          lastSent.current = 0;
          void sendAutomation({ action: "touch", pass_id: writable, value: currentValue });
        }
      }}
      onPointerMove={(event) => {
        const state = drag.current;
        if (!state) return;
        const delta = position(event) - state.start;
        if (!state.moved && Math.abs(delta) < 3) return;
        state.moved = true;
        const sensitivity = event.shiftKey ? 0.2 : 1;
        const raw =
          state.value + ((delta * sensitivity * (max - min)) / Math.max(state.size, 1));
        state.next = event.shiftKey ? bound(raw) : snap(raw);
        if (inputRef.current) inputRef.current.value = String(state.next);
        if (readoutRef?.current && formatReadout) {
          readoutRef.current.textContent = formatReadout(state.next);
        }
        scheduleDragSideEffects(state.next);
      }}
      onPointerUp={(event) => {
        const state = drag.current;
        drag.current = null;
        cancelScheduledRaf();
        onPreview?.(undefined);
        if (event.currentTarget.hasPointerCapture(event.pointerId)) {
          event.currentTarget.releasePointerCapture(event.pointerId);
        }
        if (!state) return;
        let targetValue = state.next;
        if (!state.moved) {
          const ratio = vertical
            ? 1 - (event.clientY - state.rectTop) / Math.max(state.rectHeight, 1)
            : (event.clientX - state.rectLeft) / Math.max(state.rectWidth, 1);
          targetValue = snap(min + Math.max(0, Math.min(1, ratio)) * (max - min));
        }
        if (inputRef.current) inputRef.current.value = String(targetValue);
        if (readoutRef?.current && formatReadout) {
          readoutRef.current.textContent = formatReadout(targetValue);
        }
        if (gesture.current) {
          if (targetValue !== state.value) {
            void sendAutomation({ action: "move", pass_id: gesture.current, value: targetValue });
          }
          void sendAutomation({ action: "release", pass_id: gesture.current });
          gesture.current = undefined;
          onLiveEnd?.();
        } else if (targetValue !== state.value) {
          commitImmediate(targetValue);
        } else {
          onLiveEnd?.();
        }
      }}
      onPointerCancel={() => {
        if (gesture.current) void sendAutomation({ action: "release", pass_id: gesture.current });
        gesture.current = undefined;
        drag.current = null;
        cancelScheduledRaf();
        onPreview?.(undefined);
        const currentValue = getCurrentValue();
        if (inputRef.current) inputRef.current.value = String(currentValue);
        if (readoutRef?.current && formatReadout) {
          readoutRef.current.textContent = formatReadout(currentValue);
        }
        onLiveEnd?.();
      }}
      onClick={(event) => event.stopPropagation()}
      onKeyDown={(event) => {
        if (event.key === "Home") {
          event.preventDefault();
          event.stopPropagation();
          onLiveChange?.(min);
          commitImmediate(min);
          return;
        }
        if (event.key === "End") {
          event.preventDefault();
          event.stopPropagation();
          onLiveChange?.(max);
          commitImmediate(max);
          return;
        }
        if (event.key === "PageUp" || event.key === "PageDown") {
          event.preventDefault();
          event.stopPropagation();
          adjust(event.key === "PageUp" ? 5 : -5, event.repeat);
          return;
        }
        if (!event.key.startsWith("Arrow")) return;
        const positive = horizontalKeys ? "ArrowRight" : "ArrowUp";
        const negative = horizontalKeys ? "ArrowLeft" : "ArrowDown";
        event.preventDefault();
        event.stopPropagation();
        if (event.key === positive) adjust(1, event.repeat);
        if (event.key === negative) adjust(-1, event.repeat);
      }}
    />
  );
}
