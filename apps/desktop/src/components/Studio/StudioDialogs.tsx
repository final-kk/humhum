import { copyText, item, openMenu } from "./menuActions";
import { ShortcutList } from "./ShortcutList";
import { Copy, Keyboard, PanelRightOpen, RotateCcw } from "lucide-react";
import { tr } from "../../i18n/index.ts";
import { projectTabs, type ProjectTab, ProjectPreferences } from "./StoragePreferences";
import { BookOpen, Folder, Music, MessagesSquare, Download, AudioLines, Globe, HardDrive, Palette, Plug, Search, Sliders, Sparkles, Volume2, X } from "lucide-react";
import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { AgentPreferences, NetworkPreferences } from "./AgentPreferences";
import { useProjectStore } from "../../store/projectStore";
import { AppearanceSettings } from "./Appearance";
import { AudioPreferences } from "./AudioPreferences";
import { EditorPreferences } from "./EditorPreferences";
import { EngineStoragePreferences } from "./EngineStoragePreferences";
import { VocalPreferences } from "./VocalPreferences";
import { discardKnowledgeDraft, KnowledgePreferences } from "./KnowledgePreferences";
import { VstPreferences } from "./VstPreferences";
import { ToolbarHeading, WindowToolbar } from "./WindowToolbar";

export function StudioDialog({
  title,
  children,
  close,
  floating = false,
  size = "default",
  opaqueBackdrop = false,
  dismissibleBackdrop = true,
}: {
  title: string;
  children: ReactNode;
  close(): void;
  floating?: boolean;
  size?: "default" | "compact";
  opaqueBackdrop?: boolean;
  dismissibleBackdrop?: boolean;
}) {
  const id = useId();
  const dialog = useRef<HTMLElement>(null);
  const previousFocus = useRef(document.activeElement);
  const [position, setPosition] = useState({ x: 0, y: 0 });

  useEffect(() => {
    const previous = previousFocus.current;
    const root = dialog.current;
    if (root && !root.contains(document.activeElement)) {
      const initial = root.querySelector<HTMLElement>("[data-initial-focus]") ?? root;
      initial.focus({ preventScroll: true });
    }
    return () => {
      if (previous instanceof HTMLElement && previous.isConnected) previous.focus({ preventScroll: true });
    };
  }, []);

  useEffect(() => {
    if (floating) return;
    const closeWithoutFocus = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented || event.isComposing || event.keyCode === 229 || event.repeat) return;
      const modals = document.querySelectorAll('.float-win[aria-modal="true"]');
      if (modals[modals.length - 1] !== dialog.current) return;
      event.preventDefault();
      close();
    };
    window.addEventListener("keydown", closeWithoutFocus);
    return () => window.removeEventListener("keydown", closeWithoutFocus);
  }, [close, floating]);

  return createPortal(
    <div
      className="modal-backdrop"
      data-floating={floating}
      data-opaque={opaqueBackdrop ? "true" : undefined}
      onPointerDown={(event) => {
        if (event.button === 0 && !floating && dismissibleBackdrop && event.target === event.currentTarget) close();
      }}
    >
      <section
        ref={dialog}
        tabIndex={-1}
        className="float-win glass-surface"
        data-size={size}
        role="dialog"
        aria-modal={!floating}
        aria-labelledby={id}
        style={{ translate: `${position.x}px ${position.y}px` }}
        onKeyDown={(event) => {
          if (event.key === "Escape" && !event.defaultPrevented && !event.nativeEvent.isComposing && event.nativeEvent.keyCode !== 229 && !event.repeat) {
            event.preventDefault();
            event.stopPropagation();
            close();
          }
          if (event.key !== "Tab" || floating || !event.currentTarget.contains(event.target as Node)) return;
          const controls = [...event.currentTarget.querySelectorAll<HTMLElement>('button:not(:disabled), input:not(:disabled), select:not(:disabled), textarea:not(:disabled), a[href], [tabindex="0"]')].filter(
            (control) => control.tabIndex >= 0 && control.getClientRects().length > 0
          );
          const first = controls[0];
          const last = controls.at(-1);
          if (event.shiftKey && (event.target === first || event.target === event.currentTarget)) {
            event.preventDefault();
            last?.focus();
          } else if (!event.shiftKey && event.target === last) {
            event.preventDefault();
            first?.focus();
          }
        }}
      >
        <header
          className="float-win-head"
          onContextMenu={e => openMenu(e, [
            [item(Copy, tr("context.copyTitle"), () => copyText(title))],
            [item(RotateCcw, tr("context.resetLayout"), () => setPosition({ x: 0, y: 0 })),
              item(X, tr("common.close"), close)],
          ])}
          onPointerDown={(event) => {
            if (event.button !== 0) return;
            if ((event.target as HTMLElement).closest("button")) return;
            event.currentTarget.setPointerCapture(event.pointerId);
          }}
          onPointerMove={(event) => {
            if (event.currentTarget.hasPointerCapture(event.pointerId)) {
              setPosition((current) => ({
                x: Math.max(-window.innerWidth / 3, Math.min(window.innerWidth / 3, current.x + event.movementX)),
                y: Math.max(-window.innerHeight / 3, Math.min(window.innerHeight / 3, current.y + event.movementY)),
              }));
            }
          }}
        >
          <span className="float-win-title" id={id}>
            {title}
          </span>
          <button type="button" className="icon-btn compact" title={tr("common.close")} onClick={close}>
            <X size={14} />
          </button>
        </header>
        {children}
      </section>
    </div>,
    document.body
  );
}


export type PreferencesTab = "engine" | "general" | "shortcuts" | "vst" | "knowledge" | "vocal" | "model" | "proxy" | "appearance" | "storage" | ProjectTab;

export const PREFERENCE_TABS: readonly PreferencesTab[] = [
  "engine",
  "general",
  "shortcuts",
  "vst",
  "knowledge",
  "vocal",
  "model",
  "proxy",
  "appearance",
  "storage", ...projectTabs,
];

export function isPreferencesTab(value: string | null): value is PreferencesTab {
  return value !== null && (PREFERENCE_TABS as readonly string[]).includes(value);
}

const preferenceLabels: { id: PreferencesTab; label: string; icon: ReactNode }[] = [
  { id: "engine", get label() { return tr("settings.engine"); }, icon: <Volume2 size={14} /> },
  { id: "general", get label() { return tr("settings.general"); }, icon: <Sliders size={14} /> },
  { id: "shortcuts", get label() { return tr("shell.shortcuts"); }, icon: <Keyboard size={14} /> },
  { id: "vst", get label() { return tr("settings.vst"); }, icon: <Plug size={14} /> },
  { id: "knowledge", get label() { return tr("settings.knowledge"); }, icon: <BookOpen size={14} /> },
  { id: "vocal", get label() { return tr("settings.vocal"); }, icon: <AudioLines size={14} /> },
  { id: "model", get label() { return tr("settings.models"); }, icon: <Sparkles size={14} /> },
  { id: "proxy", get label() { return tr("settings.network"); }, icon: <Globe size={14} /> },
  { id: "appearance", get label() { return tr("common.appearance"); }, icon: <Palette size={14} /> },
  { id: "storage", get label() { return tr("settings.storage"); }, icon: <HardDrive size={14} /> },
  { id:"project", get label() { return tr("settings.properties"); }, icon:<Folder size={14}/> },
  { id:"organization", get label() { return tr("settings.organization"); }, icon:<Music size={14}/> },
  { id:"render", get label() { return tr("settings.render"); }, icon:<Music size={14}/> },
  { id:"transfer", get label() { return tr("settings.transfer"); }, icon:<Download size={14}/> },
  { id:"sessions", get label() { return tr("settings.sessions"); }, icon:<MessagesSquare size={14}/> },
  { id:"project-storage", get label() { return tr("settings.projectStorage"); },icon:<HardDrive size={14}/> },
];

export function PreferencesContent({ initialTab }: { initialTab: PreferencesTab }) {
  const engine = useProjectStore((state) => state.settingsSnapshot);
  const active=useProjectStore(s=>s.activeProject);
  const [tab, setTab] = useState(initialTab);
  const [knowledgeTerm, setKnowledgeTerm] = useState("");
  const dirtyKnowledge = useRef(false);
  const selectTab = async (id: PreferencesTab) => {
    if (id === tab) return;
    if (dirtyKnowledge.current && !(await discardKnowledgeDraft())) return;
    dirtyKnowledge.current = false;
    setTab(id);
  };
  const [query, setQuery] = useState("");
  useEffect(() => { void selectTab(initialTab); }, [initialTab]);
  const navFiltered = preferenceLabels.filter(({ label }) => label.toLowerCase().includes(query.trim().toLowerCase()));
  return (
    <>
      <WindowToolbar>
        <ToolbarHeading><span className="ui-fs-sm ui-text-2">{tr("settings.heading")}</span></ToolbarHeading>
        <div className="pref-search-wrap">
          <Search size={13} className="cmd-search-icon" />
          <input
            className="input-box pref-search-input"
            placeholder={tr("settings.searchHint")}
            aria-label={tr("settings.search")}
            value={query}
            onChange={(event) => setQuery(event.target.value)}
          />
        </div>
      </WindowToolbar>

      <div className="settings-split">
        <aside className="settings-sidebar">
          {[false,true].map(scope=><div key={String(scope)} className="pref-section">
            <strong className="truncate" title={scope?active?.name:undefined}>{scope?tr("settings.project")+(active?.name||tr("common.noProject")):tr("common.appSettings")}</strong>
            {navFiltered.filter(item=>projectTabs.includes(item.id as ProjectTab)===scope).map(({id,label,icon})=>(
              <button key={id} type="button" className={"set-nav-btn"+(id===tab?" active":"")} disabled={scope&&!active} data-active={id===tab} onClick={()=>void selectTab(id)}
                onContextMenu={e => openMenu(e, [
                  [item(PanelRightOpen, label, () => selectTab(id), { checked: tab === id, disabled: scope && !active })],
                  [item(Copy, tr("context.copyName"), () => copyText(label)),
                    !!query && item(X, tr("context.clearSearch"), () => setQuery(""))],
                ])}>
                {icon}<span>{label}</span>
              </button>
            ))}
          </div>)}
        </aside>

        <div className="settings-main">
          {projectTabs.includes(tab as ProjectTab) && (active ? <ProjectPreferences key={active.instance_id} active={active} tab={tab as ProjectTab}/> : <div className="studio-empty">{tr("common.openFirst")}</div>)}
          {tab === "appearance" && <AppearanceSettings />}

          {tab === "model" && <AgentPreferences />}
          {tab === "proxy" && <NetworkPreferences />}
          {tab === "storage" && engine && <EngineStoragePreferences snapshot={engine} />}
          {tab === "engine" && <AudioPreferences />}
          {tab === "general" && <EditorPreferences />}
          {tab === "shortcuts" && <ShortcutList />}
          {tab === "knowledge" && <KnowledgePreferences key={engine?.active_config_dir} initialTerm={knowledgeTerm} dirtyRef={dirtyKnowledge} />}
          {tab === "vst" && (engine ? <VstPreferences key={engine.active_config_dir} snapshot={engine} openKnowledge={term => { setKnowledgeTerm(term); setTab("knowledge"); }} /> : <div className="studio-empty">{tr("settings.readingVst")}</div>)}
          {tab === "vocal" && (engine ? <VocalPreferences key={engine.active_config_dir} snapshot={engine} /> : <div className="studio-empty">{tr("settings.readingVocal")}</div>)}

        </div>
      </div>
    </>
  );
}

export function Preferences({ initialTab, close }: { initialTab: PreferencesTab; close(): void }) {
  return (
    <StudioDialog title={tr("common.preferences")} close={close}>
      <PreferencesContent initialTab={initialTab} />
    </StudioDialog>
  );
}
