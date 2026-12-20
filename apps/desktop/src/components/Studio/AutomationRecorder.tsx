import { AudioLines, Check, X } from "lucide-react";
import { item, openMenu } from "./menuActions";
import { tr } from "../../i18n/index.ts";
import { useEffect, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { sendAutomation, useAutomationStore, matchesPass } from "../../store/automationStore";
import { useProjectStore } from "../../store/projectStore";
import type { AutomationMode, AutomationTarget } from "../../types/schema";
import { ParameterSlider } from "./ParameterSlider";
import { Select } from "./Select";

const MODE_OPTIONS: { value: AutomationMode; label: string }[] = [
  { value: "read", get label() { return tr("automation.read"); } },
  { value: "touch", get label() { return tr("automation.touch"); } },
  { value: "latch", get label() { return tr("automation.latch"); } },
  { value: "write", get label() { return tr("automation.write"); } },
];

export function AutomationRecorder({
  trackId,
  target,
  initial,
  min,
  max,
  step,
}: {
  trackId?: string;
  target: AutomationTarget;
  initial: number;
  min: number;
  max: number;
  step: number;
}) {
  const { pass, error } = useAutomationStore(
    useShallow((s) => ({
      pass: s.pass,
      error: s.error,
    }))
  );
  const playing = useProjectStore((s) => s.isPlaying);
  const version = useProjectStore((s) => s.projectVersion);
  const [value, setValue] = useState(initial);
  const [preview, setPreview] = useState<number>();
  const selected = matchesPass(pass, trackId, target);

  useEffect(() => {
    void sendAutomation({ action: "status" });
  }, [version?.session_id, version?.revision, playing]);

  async function mode(next: AutomationMode) {
    if (pass.pass_id) await sendAutomation({ action: "finish", pass_id: pass.pass_id });
    if (next !== "read") {
      setValue(initial);
      void sendAutomation({ action: "arm", track_id: trackId, target, mode: next, initial_value: initial });
    }
  }

  const shown = preview ?? (selected && pass.writing && pass.value !== undefined ? pass.value : value);

  return (
    <div className="automation-recorder" onContextMenu={event => openMenu(event, [
      MODE_OPTIONS.map(option => item(AudioLines, option.label, () => mode(option.value), {
        checked: (selected ? pass.mode : "read") === option.value,
        disabled: (selected ? pass.mode : "read") === option.value,
      })),
      selected && pass.pass_id ? [
        item(Check, tr("automation.finish"), () => sendAutomation({ action: "finish", pass_id: pass.pass_id! })),
        item(X, tr("common.discard"), () => sendAutomation({ action: "cancel", pass_id: pass.pass_id! }), { danger: true }),
      ] : [],
    ])}>
      <Select
        label={tr("automation.mode")}
        variant="compact"
        searchable={false}
        width="124px"
        value={selected ? pass.mode : "read"}
        options={MODE_OPTIONS}
        onChange={(next) => void mode(next)}
      />
      {selected && pass.pass_id && (
        <>
          <ParameterSlider
            aria-label={tr("automation.parameter")}
            min={min}
            max={max}
            step={step}
            value={value}
            disabled={!playing}
            title={playing ? tr("automation.drag") : tr("automation.hint")}
            className="automation-recorder-slider"
            automation={{ trackId, target }}
            onPreview={setPreview}
            onValue={setValue}
          />
          <span className="mono automation-recorder-val">
            {Math.abs(max - min) >= 100 ? Math.round(shown) : shown.toFixed(2)}
          </span>
          <span className={`badge ${pass.writing ? "badge-danger" : playing ? "badge-warn" : ""}`}>
            {pass.writing ? tr("automation.writing") : playing ? tr("automation.waiting") : tr("automation.stopped")}
          </span>
          <button
            type="button"
            className="pill-btn compact cta"
            onClick={() => void sendAutomation({ action: "finish", pass_id: pass.pass_id! })}
          >
            {tr("automation.finish")}
          </button>
          <button
            type="button"
            className="pill-btn compact"
            onClick={() => void sendAutomation({ action: "cancel", pass_id: pass.pass_id! })}
          >
            {tr("common.discard")}
          </button>
        </>
      )}
      {error && (
        <span className="badge badge-danger automation-recorder-err" title={error} role="alert">
          {error}
        </span>
      )}
    </div>
  );
}
