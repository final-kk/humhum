import { failureText } from "../../i18n/failure.ts";
import { tr } from "../../i18n/index.ts";
import { useState, useEffect } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { FlaskConical } from "lucide-react";
import { StudioDialog } from "../Studio/StudioDialogs";
import { Select } from "../Studio/Select";
import { Switch } from "../Studio/Switch";
import { joinPath, projectCollection } from "../../services/projectPaths";
import { useProjectStore } from "../../store/projectStore";
import { enter, request, routeOptions, routes, saved, setLab } from "./client";
import type { CompositionModel } from "../../types/schema";
import { isTauriRuntime } from "../../services/bridge";

export function RecentLabs({ openProject }: { openProject: (p: string) => void }) {
  const [items, set] = useState<string[]>([]);
  useEffect(() => {
    if (isTauriRuntime())
      request<string[]>("recent")
        .then(set)
        .catch((e) => useProjectStore.setState({ errorMessage: String(e) }));
  }, []);
  return items.map((p) => (
    <button className="recent-project" key={p} onClick={() => openProject(joinPath(p, "workspace.humlab"))}>
      <strong>
        <FlaskConical size={12} />{tr("create.recent", { name: p.split(/[\\/]/).at(-1) })}
      </strong>
      <small className="mono ui-text-3">{p}</small>
    </button>
  ));
}

export function NewProjectDialog({
  close,
  mode,
}: {
  close: () => void;
  mode: "arrange" | "lab" | "from" | "convert";
}) {
  const current = useProjectStore((s) => s.globalContext?.composition?.model);
  const [instance] = useState(() => useProjectStore.getState().activeProject?.instance_id);
  const title = useProjectStore((s) => s.activeProject?.name);
  const converting = mode === "convert",
    from = mode === "from";
  const [research, setResearch] = useState(from || mode === "lab");
  const [enabled, enable] = useState(converting);
  const [route, setRoute] = useState<CompositionModel | "normal">(converting && current ? "normal" : "score");
  const [draftName, setName] = useState<string>();
  const name = draftName ?? (converting ? title + tr("create.copy") : from ? title + tr("create.study") : research ? tr("create.newLab") : tr("create.untitled"));
  const [parent, setParent] = useState(projectCollection() ?? "");
  const [bpm, tempo] = useState(120),
    [meter, signature] = useState("4/4");
  const [error, fail] = useState(""),
    [busy, setBusy] = useState(false);
  const dir = research ? (projectCollection() ?? "") : parent.trim();
  async function submit() {
    setBusy(true);
    fail("");
    try {
      const p = await saved();
      if ((from || converting) && (!instance || p.activeProject?.instance_id !== instance))
        throw Error(tr("create.stale"));
      if (research) {
        const start =
          from && p.activeProject
            ? { kind: "project" as const, path: p.activeProject.root, commit: p.projectVersion?.head_commit }
            : undefined;
        enter(await request("create", { name: name.trim() }), start);
      } else {
        if (!isTauriRuntime()) {
          await p.newProject(name.trim(), dir === projectCollection() ? undefined : joinPath(dir, name.trim()));
          close();
          return;
        }
        const [numerator, denominator] = meter.split("/").map(Number);
        const dest = await request<string>("standalone", {
          name: name.trim(),
          parent: dir,
          bpm,
          numerator,
          denominator,
          instance,
          route: enabled && route !== "normal" ? route : null,
          source: converting
            ? { name: p.project?.name, project: p.project?.id, commit: p.projectVersion?.head_commit }
            : null,
        });
        await p.loadProject(dest);
        const error = failureText(useProjectStore.getState().errorMessage);
        if (error) throw Error(error);
        setLab({ showing: false });
      }
      close();
    } catch (e) {
      fail(String(e));
    } finally {
      setBusy(false);
    }
  }
  return (
    <StudioDialog
      title={converting ? tr("create.change") : from ? tr("commands.labFromProject") : tr("create.new")}
      close={() => !busy && close()}
    >
      <form
        className="dialog-body lab-create"
        onSubmit={(e) => {
          e.preventDefault();
          if (!busy) void submit();
        }}
      >
        {!converting && !from && (
          <div className="lab-switch">
            {[tr("create.arrangement"), tr("create.experiment")].map((t, i) => (
              <button
                key={i}
                type="button"
                className={"pill-btn" + (research === !!i ? " cta" : "")}
                aria-pressed={research === !!i}
                onClick={() => setResearch(!!i)}
              >
                {t}
              </button>
            ))}
          </div>
        )}
        {research && (
          <p>
            {from ? tr("create.base") : tr("create.independent")}{" "}
            {tr("create.trials")}
          </p>
        )}
        {converting && (
          <p>
            {tr("create.convert", { route: current ? routes[current][0] : tr("create.normal") })}
          </p>
        )}
        <label className="set-row">
          {converting ? tr("create.newName") : research ? tr("create.studyName") : tr("common.projectName")}
          <input
            className="input-box"
            data-initial-focus
            aria-label={tr("common.projectName")}
            value={name}
            onChange={(e) => setName(e.target.value)}
          />
        </label>
        <div className="set-row">
          <span>{tr("create.location")}</span>
          <span className="mono break-all">{joinPath(dir, name.trim())}</span>
          {!research && (
            <button
              type="button"
              className="pill-btn"
              onClick={async () => {
                const path = await open({ directory: true, defaultPath: dir });
                if (typeof path === "string") setParent(path);
              }}
            >
              {tr("create.chooseFolder")}
            </button>
          )}
        </div>
        {!research && (
          <>
            {!converting && (
              <>
                <div className="set-row">
                  {tr("create.tempoMeter")}
                  <div className="ui-row-tight">
                    <input
                      className="input-box"
                      aria-label={tr("create.tempo")}
                      min="20"
                      max="400"
                      type="number"
                      value={bpm || ""}
                      onChange={(e) => tempo(+e.target.value)}
                    />{" "}
                    BPM
                    <Select
                      label={tr("common.signature")}
                      value={meter}
                      onChange={signature}
                      options={["4/4", "3/4", "2/4", "6/8", "5/4", "7/8", "12/8"].map((v) => ({
                        value: v,
                        label: v,
                      }))}
                    />
                  </div>
                </div>
                <div className="set-row">
                  {tr("create.enable")}
                  <Switch aria-label={tr("create.enable")} checked={enabled} onChange={enable} />
                </div>
              </>
            )}
            {enabled && (
              <>
                <div className="set-row">
                  {tr("create.organization")}
                  <Select
                    label={tr("create.organization")}
                    value={route}
                    onChange={(v) => setRoute(v as typeof route)}
                    menuWidth={320}
                    options={[
                      ...(converting && current ? [{ value: "normal", label: tr("create.normal") }] : []),
                      ...routeOptions().filter((o) => !converting || o.value !== current),
                    ]}
                  />
                </div>
                <small>
                  {route !== "normal" ? routes[route][1] : tr("create.keep")}{" "}
                  {!converting && tr("create.copyHint")}
                </small>
              </>
            )}
          </>
        )}
        {error && <p role="alert">{error}</p>}
        <div className="ui-row-end">
          <button type="button" className="pill-btn" disabled={busy} onClick={close}>
            {tr("common.cancel")}
          </button>
          <button
            className="pill-btn cta"
            disabled={busy || !dir || !name.trim() || /[\\/:*?"<>|]/.test(name.trim())}
          >
            {busy ? tr("create.creating") : converting ? tr("create.open") : research ? tr("create.createLab") : tr("create.blank")}
          </button>
        </div>
      </form>
    </StudioDialog>
  );
}
export function Organization() {
  const cfg = useProjectStore((s) => s.globalContext?.composition);
  const [dialog, show] = useState(false),
    [error, fail] = useState("");
  const p = useProjectStore.getState;
  return (
    <section className="set-group">
      <h3>{tr("create.organization")}</h3>
      <strong>{cfg ? routes[cfg.model][0] : tr("create.standard")}</strong>
      <p>{cfg ? routes[cfg.model][1] : tr("create.standardHint")}</p>
      {!cfg && <EnableHere onError={fail} />}
      <div>
        <button className="pill-btn" onClick={() => show(true)}>
          {cfg ? tr("create.changeMode") : tr("create.newCopy")}
        </button>
      </div>
      <small>{tr("create.convertHint")}</small>
      {error && <p role="alert">{error}</p>}
      {dialog && (
        <NewProjectDialog
          mode="convert"
          close={() => {
            show(false);
            if (!p().activeProject) fail(tr("create.closed"));
          }}
        />
      )}
    </section>
  );
}
function EnableHere({ onError }: { onError: (msg: string) => void }) {
  const [choice, set] = useState("score");
  return (
    <>
      <div className="set-row">
        <Select
          label={tr("create.experimental")}
          options={routeOptions()}
          value={choice}
          onChange={set}
          menuWidth={300}
        />
        <button
          className="pill-btn"
          onClick={async () => {
            try {
              const p = await saved();
              if (
                !p.projectVersion ||
                !(await p.executeCommand(
                  { type: "start_composition", model: choice as CompositionModel, intent: "context" },
                  p.projectVersion,
                )) ||
                !(await p.quickSaveProject())
              )
                throw Error(failureText(useProjectStore.getState().errorMessage) ?? tr("create.failed"));
            } catch (e) {
              onError(String(e));
            }
          }}
        >
          {tr("create.activate")}
        </button>
      </div>
      <small>{tr("create.once")}</small>
    </>
  );
}
