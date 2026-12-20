import { commandItem, copyText, item, openMenu, submenu, type MenuGroup } from "./components/Studio/menuActions";
import { chooseMedia, fileActions, importActions, recentMenu } from "./components/Studio/fileMenus";
import { failure } from "./i18n/failure.ts";
import { ProjectNotice } from "./components/Studio/ProjectNotice";
import { tr } from "./i18n/index.ts";
import {useMonitorSync} from "./store/studioLink";
import { confirmAction, confirmUnsavedChanges } from "./services/dialogs";
import {invoke} from "@tauri-apps/api/core";
import {listen} from "@tauri-apps/api/event";
import {NewProjectDialog,RecentLabs} from "./components/Lab/Create";
import {Laboratory} from "./components/Lab/Laboratory";
import {request as labRequest,useLab,setLab,enter} from "./components/Lab/client";
import { joinPath, projectCollection } from "./services/projectPaths";
import { setUiField, uiSettings } from "./services/uiSettings";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { open as openFile, save as saveFile } from "@tauri-apps/plugin-dialog";
import {
  Activity,
  ArrowDownToLine,
  AlertTriangle,
  AudioLines,
  AudioWaveform,
  Copy,
  ChevronDown,
  ChevronRight,
  Cpu,
  Download,
  ExternalLink,
  FolderOpen,
  GitBranch,
  HardDrive,
  Keyboard,
  Layers,
  Maximize2,
  Minus,
  Music,
  Palette,
  PanelLeft,
  Plug,
  Plus,
  RefreshCw,
  Save,
  Search,
  Settings,
  Sliders,
  Sparkles,
  Square,
  SquarePen,
  X,
} from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useShallow } from "zustand/react/shallow";
import { AgentPanel, SessionList } from "./components/Agent/AgentPanel";
import { useAgentStore } from "./components/Agent/agentStore";
import { ProjectLoadingDialog } from "./components/Studio/ProjectLoadingDialog";
import { TransportBar } from "./components/TransportBar";
import { useAppearance } from "./components/Studio/Appearance";
import { PaneErrorBoundary } from "./components/Studio/ErrorBoundary";
import { DockTabs } from "./components/Studio/DockTabs";
import { BranchPanel, BranchRevisionBadge, dockIcons, dockLabels, dockMeta, DockPanel } from "./components/Studio/DockRegistry";
import { ShortcutHost, showCommands, showJump } from "./shortcuts/ShortcutHost";
import { action, creationCommands, dockCommands, panelActions, useKeymap, withActionHints, withHint, versionKey, type Actions } from "./shortcuts/commands";
import { MusicGeneration } from "./components/Studio/MusicGeneration";
import { Preferences, StudioDialog, type PreferencesTab } from "./components/Studio/StudioDialogs";
import { DawProjectDialog } from "./components/Studio/DawProjectDialog";
import { ArrangementView } from "./components/Timeline/ArrangementView";
import { bridge, isTauriRuntime } from "./services/bridge";
import {
  closeDockWindow,
  focusDockWindow,
  listDockWindows,
  onDetachedWindowError,
  onDetachedWindowReady,
  onDockWindowClosed,
  onDockWindowDockBack,
  onPreferencesWindowClosed,
  openDockWindow,
  openPreferencesWindow,
  type RgbTuple,
} from "./services/windows";
import { useProjectStore, flushProjectSaves, type BottomTab } from "./store/projectStore";
import { usePerformanceMonitor } from "./components/Studio/PerformancePanel";
import { useInspectorPublisher } from "./components/Agent/ExecutionInspector";
import { useAudioExporting, useStudio, useStudioFocus, studio } from "./store/studioLink";
import "./styles/workbench.css";
import { telemetryBus } from "./store/telemetryBus";

type WorkspaceMode = "daw" | "split" | "agent";
type Tab = BottomTab;
type Dialog = "preferences" | "vst-preferences" | "vocal-preferences" | "storage-preferences" | "branches" | "new-project" | "new-lab" | "from-lab" | "dawproject-import" | "dawproject-export" | "dawproject-plugins" | null;

const modes: { id: WorkspaceMode; name: string }[] = [
  { id: "daw", get name() { return tr("shell.arrangement"); } },
  { id: "split", get name() { return tr("shell.split"); } },
  { id: "agent", get name() { return tr("shell.assistant"); } },
];

const dockDefaults: Tab[] = ["piano-roll", "creation", "mixer", "telemetry"];

function savedTabs(): Tab[] {
  const tabs = uiSettings().tabs;
  return tabs ? [...new Set(tabs.filter((id) => Object.hasOwn(dockMeta, id)))] : dockDefaults;
}

const limitChatWidth = (value: number) => Math.max(24, Math.min(74, value));

function getShellBgRgb(): RgbTuple {
  const { r, g, b } = useAppearance.getState().derived.optics.shellRgb;
  const clampByte = (v: number) => Math.max(0, Math.min(255, Math.round(v)));
  return [clampByte(r), clampByte(g), clampByte(b)];
}

export function App() {
  const project = useProjectStore(
    useShallow((s) => ({
      projectId: s.project?.id ?? null,
      projectName: s.project?.name ?? null,
      workspaceReady: s.workspaceReady,
      sessionId: s.projectVersion?.session_id,
      activeBranch: s.activeBranch,
      branches: s.branches,
      daemonStatus: s.daemonStatus,
      errorMessage: s.errorMessage,
      saveNotice: s.saveNotice,
      fileModalMode: s.fileModalMode,
      currentProjectPath: s.currentProjectPath,
      projectLoading: s.projectLoading,
      settingsSnapshot: s.settingsSnapshot,
      dockRequest: s.dockRequest,
      isDirty: s.isDirty,
      pdcSamples: s.pdcSamples,
      pluginHydration: s.pluginHydration,
      dormantPluginCount: s.dormantPluginCount,
      armedCount: s.recording.armed_track_ids.length,
      isRecording: s.recording.recording,
      isMonitoring: Boolean(
        s.recording.monitoring?.active || (s.recording.monitored_track_ids?.length ?? 0) > 0
      ),
      initialize: s.initialize,
      controlRecording: s.controlRecording,
      quickSaveProject: s.quickSaveProject,
      clearError: s.clearError,
      clearSaveNotice: s.clearSaveNotice,
      setFileModalMode: s.setFileModalMode,
      openCreationTool: s.openCreationTool,
      loadProject: s.loadProject,
      scanVst3Plugins: s.scanVst3Plugins,
      refreshVocalVoices: s.refreshVocalVoices,
      syncFromDaemon: s.syncFromDaemon,
    }))
  );
  const { initialize: initProject } = project;
  const initAgent = useAgentStore((state) => state.initialize);
  const activateAgentProject = useAgentStore((state) => state.activateProject);
  const agentSettingsOpen = useAgentStore((state) => state.settingsOpen);
  const closeAgentSettings = useAgentStore((state) => state.closeSettings);
  const agentTab = useAgentStore((state) => state.activeSettingsTab);
  const [mode, setMode] = useState<WorkspaceMode>("split");
  const [dialog, setDialog] = useState<Dialog>(null);
  const [musicOpen, setMusicOpen] = useState(false);
  const [musicSource,setMusicSource]=useState<import("./components/Studio/musicSource").MusicSource>();
  useEffect(()=>{
    function open(event:Event){
      setMusicSource((event as CustomEvent).detail);
      setMusicOpen(true);
    }
    window.addEventListener("humhum-music-source",open);
    return ()=>window.removeEventListener("humhum-music-source",open);
  },[]);
  const [pendingProjectPath, setPendingProjectPath] = useState<string>();
  const [tabs, setTabs] = useState(savedTabs);
  const [activeTab, setActiveTab] = useState<Tab | undefined>(() => tabs[0]);
  const [dockHeight, setDockHeight] = useState(() => uiSettings().dockHeight ?? 322);
  const [chatWidth, setChatWidth] = useState(() => {
    const width = uiSettings().chatWidth;
    return width ? limitChatWidth(width) : 38;
  });
  const [collapsed, setCollapsed] = useState(() => uiSettings().collapsed ?? false);
  const [splitting, setSplitting] = useState(false);
  const [splittingAgent, setSplittingAgent] = useState(false);
  const [addMenuRect, setAddMenuRect] = useState<DOMRect | null>(null);
  const [daemonOpen, setDaemonOpen] = useState(false);
  const addBtnRef = useRef<HTMLButtonElement>(null);
  const addPortalRef = useRef<HTMLDivElement>(null);
  const daemonRef = useRef<HTMLDivElement>(null);
  const engineMeter = useRef<HTMLSpanElement>(null);
  const [detachedTabs, setDetachedTabs] = useState<Tab[]>([]);
  const exporting = useAudioExporting(detachedTabs.includes("export-master"));
  const detachedTabsRef = useRef<Tab[]>(detachedTabs);
  detachedTabsRef.current = detachedTabs;
  const [detachedNotice, setDetachedNotice] = useState<{ message: string; tab?: Tab } | null>(null);
  const [inlinePreferencesTab, setInlinePreferencesTab] = useState<PreferencesTab | null>(null);
  const windowWatchdogsRef = useRef<Map<string, number>>(new Map());
  const dockReadyRef = useRef<Set<Tab>>(new Set());
  const prefsOpenRef = useRef(false);
  const prefsReadyRef = useRef(false);
  const dawSplitRef = useRef<{
    startY: number;
    startHeight: number;
    rafId: number | null;
    latestHeight: number;
  } | null>(null);
  const agentSplitRef = useRef<{
    right: number;
    width: number;
    rafId: number | null;
    latestWidth: number;
  } | null>(null);

  const clearWindowWatchdog = useCallback((key: string) => {
    const timer = windowWatchdogsRef.current.get(key);
    if (timer !== undefined) {
      window.clearTimeout(timer);
      windowWatchdogsRef.current.delete(key);
    }
  }, []);

  const { controlRecording } = project;
  const keymap = useKeymap();
  const startupLoading = project.daemonStatus.starting || (isTauriRuntime() && !project.workspaceReady && !project.errorMessage && !project.daemonStatus.error);
  const loadingProject = Boolean(startupLoading || project.projectLoading);
  const openPreferences = useCallback((tab: PreferencesTab = "appearance") => {
    if (!isTauriRuntime()) {
      if (tab === "vst") setDialog("vst-preferences");
      else if (tab === "vocal") setDialog("vocal-preferences");
      else if (tab === "storage") setDialog("storage-preferences");
      else setDialog("preferences");
      return;
    }

    const wasOpen = prefsOpenRef.current;
    if (!wasOpen) {
      prefsReadyRef.current = false;
    }
    clearWindowWatchdog("preferences");

    void openPreferencesWindow(tab, getShellBgRgb())
      .then(() => {
        prefsOpenRef.current = true;
        if (!wasOpen && !prefsReadyRef.current) {
          const timer = window.setTimeout(() => {
            windowWatchdogsRef.current.delete("preferences");
            if (prefsReadyRef.current) return;
            prefsOpenRef.current = false;
            setInlinePreferencesTab(tab);
            setDetachedNotice({
              message: tr("shell.preferencesTimeout"),
            });
          }, 8000);
          windowWatchdogsRef.current.set("preferences", timer);
        }
      })
      .catch(() => {
        clearWindowWatchdog("preferences");
        prefsOpenRef.current = false;
        setInlinePreferencesTab(tab);
        setDetachedNotice({
          message: tr("shell.preferencesFailed"),
        });
      });
  }, [clearWindowWatchdog]);
  const showingLab=useLab(s=>s.showing);
  const workspaceName=useLab(s=>s.snapshot?.book.name);
  const modalOpen = showingLab ||
    dialog !== null ||
    inlinePreferencesTab !== null ||
    (!isTauriRuntime() && agentSettingsOpen) ||
    Boolean(project.fileModalMode || pendingProjectPath || loadingProject);
  const openMusic = useCallback(() => {setMusicSource(undefined);setMusicOpen(true);}, []);
  const openInstrumentPreferences = useCallback((tab: "vst" | "vocal") => {
    openPreferences(tab === "vocal" ? "vocal" : "vst");
  }, [openPreferences]);

  useEffect(() => {
    if (!agentSettingsOpen || !isTauriRuntime()) return;
    openPreferences(agentTab === "proxy" ? "proxy" : "model");
    closeAgentSettings();
  }, [agentSettingsOpen, agentTab, closeAgentSettings, openPreferences]);

  useEffect(() => {
    let done = false;
    const callbacks: (() => void)[] = [];
    for (const init of [initProject, initAgent]) {
      void init().then((cleanup) => {
        if (done) cleanup();
        else callbacks.push(cleanup);
      });
    }
    return () => {
      done = true;
      callbacks.forEach((cleanup) => cleanup());
    };
  }, [initProject, initAgent]);

  useEffect(() => {
    activateAgentProject(project.projectId ?? null, project.sessionId);
  }, [project.projectId, project.sessionId, activateAgentProject]);

  useEffect(() => {
    const notice = project.saveNotice;
    if (!notice || project.errorMessage) return;
    const timer = window.setTimeout(() => {
      const current = useProjectStore.getState();
      if (current.saveNotice === notice) current.clearSaveNotice();
    }, 4000);
    return () => window.clearTimeout(timer);
  }, [project.saveNotice, project.errorMessage]);

  useEffect(() => {
    if (!project.daemonStatus.connected) return;
    void controlRecording({ type: "status" });
  }, [project.daemonStatus.connected, controlRecording]);

  const pollRecording =
    project.daemonStatus.connected &&
    (project.isRecording || project.isMonitoring || project.armedCount > 0);
  useEffect(() => {
    if (!pollRecording) return;
    const pollMs = project.isRecording ? 700 : 1500;
    const poll = () => {
      if (document.visibilityState === "visible") {
        void controlRecording({ type: "status" });
      }
    };
    const timer = window.setInterval(poll, pollMs);
    const onVisibility = () => {
      if (document.visibilityState === "visible") {
        void controlRecording({ type: "status" });
      }
    };
    document.addEventListener("visibilitychange", onVisibility);
    return () => {
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", onVisibility);
    };
  }, [pollRecording, project.isRecording, controlRecording]);

  useEffect(() => {
    return telemetryBus.subscribe((frame) => {
      if (daemonOpen && engineMeter.current) {
        engineMeter.current.textContent = tr("shell.dspStatus", { load: (100 * frame.cpu_load).toFixed(1), xruns: frame.xrun_count });
      }
    });
  }, [daemonOpen]);

  const showTab = useCallback((tab: Tab) => {
    setTabs((current) => (current.includes(tab) ? current : [...current, tab]));
    setActiveTab(tab);
    setCollapsed(false);
    setAddMenuRect(null);
    setMode((current) => (current === "agent" ? "split" : current));
    if (isTauriRuntime() && detachedTabsRef.current.includes(tab)) {
      void focusDockWindow(tab).catch(() => {});
    }
  }, []);

  const popoutTab = useCallback((tab: Tab) => {
    if (!isTauriRuntime()) {
      setDetachedTabs((current) => (current.includes(tab) ? current : [...current, tab]));
      return;
    }
    const alreadyDetached = detachedTabsRef.current.includes(tab);
    if (!alreadyDetached) {
      dockReadyRef.current.delete(tab);
    }
    clearWindowWatchdog(`dock:${tab}`);

    void openDockWindow(tab, dockMeta[tab].label, getShellBgRgb())
      .then(() => {
        setDetachedTabs((current) => (current.includes(tab) ? current : [...current, tab]));
        if (!alreadyDetached && !dockReadyRef.current.has(tab)) {
          const timer = window.setTimeout(() => {
            windowWatchdogsRef.current.delete(`dock:${tab}`);
            if (dockReadyRef.current.has(tab)) return;
            void closeDockWindow(tab).catch(() => {});
            setDetachedTabs((current) => current.filter((item) => item !== tab));
            setDetachedNotice({
              message: tr("shell.dockTimeout", { panel: dockMeta[tab].label }),
            });
          }, 8000);
          windowWatchdogsRef.current.set(`dock:${tab}`, timer);
        }
      })
      .catch(() => {
        clearWindowWatchdog(`dock:${tab}`);
        setDetachedTabs((current) => current.filter((item) => item !== tab));
        setDetachedNotice({
          message: tr("shell.dockFailed", { panel: dockMeta[tab].label }),
        });
      });
  }, [clearWindowWatchdog]);

  const dockBackTab = useCallback((tab: Tab) => {
    clearWindowWatchdog(`dock:${tab}`);
    dockReadyRef.current.delete(tab);
    setDetachedTabs((current) => current.filter((item) => item !== tab));
    setTabs((current) => (current.includes(tab) ? current : [...current, tab]));
    setActiveTab(tab);
    setCollapsed(false);
    setDetachedNotice((current) => (current?.tab === tab ? null : current));
    if (isTauriRuntime()) {
      void closeDockWindow(tab).catch(() => {});
      void getCurrentWindow().setFocus().catch(() => {});
    }
  }, [clearWindowWatchdog]);

  useEffect(() => {
    if (!detachedNotice) return;
    const timer = window.setTimeout(() => {
      setDetachedNotice((current) => (current === detachedNotice ? null : current));
    }, 6000);
    return () => window.clearTimeout(timer);
  }, [detachedNotice]);

  useEffect(() => {
    if (!isTauriRuntime()) return;
    let disposed = false;
    const watchdogs = windowWatchdogsRef.current;
    void listDockWindows().then((openTabs) => {
      if (!disposed && openTabs.length) {
        openTabs.forEach((t) => dockReadyRef.current.add(t));
        setDetachedTabs(openTabs);
      }
    }).catch(() => {});
    const unlistenClosedPromise = onDockWindowClosed((tab) => {
      if (!disposed) {
        clearWindowWatchdog(`dock:${tab}`);
        dockReadyRef.current.delete(tab);
        setDetachedTabs((current) => current.filter((item) => item !== tab));
        setDetachedNotice((current) => (current?.tab === tab ? null : current));
      }
    });
    const unlistenDockBackPromise = onDockWindowDockBack((tab) => {
      if (!disposed) {
        clearWindowWatchdog(`dock:${tab}`);
        dockReadyRef.current.delete(tab);
        setDetachedTabs((current) => current.filter((item) => item !== tab));
        setTabs((current) => (current.includes(tab) ? current : [...current, tab]));
        setActiveTab(tab);
        setCollapsed(false);
        setDetachedNotice((current) => (current?.tab === tab ? null : current));
        void getCurrentWindow().setFocus().catch(() => {});
      }
    });
    const unlistenPrefsClosedPromise = onPreferencesWindowClosed(() => {
      if (!disposed) {
        clearWindowWatchdog("preferences");
        prefsOpenRef.current = false;
        prefsReadyRef.current = false;
      }
    });
    const unlistenReadyPromise = onDetachedWindowReady((payload) => {
      if (disposed) return;
      if (payload.kind === "dock" && payload.tab && Object.hasOwn(dockMeta, payload.tab)) {
        const tab = payload.tab as Tab;
        dockReadyRef.current.add(tab);
        clearWindowWatchdog(`dock:${tab}`);
      } else if (payload.kind === "preferences") {
        prefsReadyRef.current = true;
        prefsOpenRef.current = true;
        clearWindowWatchdog("preferences");
      }
    });
    const unlistenErrorPromise = onDetachedWindowError((payload) => {
      if (disposed || !payload.fatal) return;
      if (payload.kind === "dock" && payload.tab && Object.hasOwn(dockMeta, payload.tab)) {
        const tab = payload.tab as Tab;
        clearWindowWatchdog(`dock:${tab}`);
        setDetachedNotice({
          message: tr("shell.dockCrashed", { panel: dockMeta[tab].label }),
          tab,
        });
      } else if (payload.kind === "preferences") {
        clearWindowWatchdog("preferences");
        setDetachedNotice({
          message: tr("shell.preferencesCrashed"),
        });
      }
    });
    return () => {
      disposed = true;
      for (const timer of watchdogs.values()) {
        window.clearTimeout(timer);
      }
      watchdogs.clear();
      void unlistenClosedPromise.then((fn) => fn()).catch(() => {});
      void unlistenDockBackPromise.then((fn) => fn()).catch(() => {});
      void unlistenPrefsClosedPromise.then((fn) => fn()).catch(() => {});
      void unlistenReadyPromise.then((fn) => fn()).catch(() => {});
      void unlistenErrorPromise.then((fn) => fn()).catch(() => {});
    };
  }, [clearWindowWatchdog]);

  usePerformanceMonitor();
  useInspectorPublisher();
  useMonitorSync(true);
  useStudio("show",({tab,detach,focus})=>{
    if(detach&&isTauriRuntime())popoutTab(tab);
    else {
      showTab(tab);
      if (focus && isTauriRuntime() && !detachedTabsRef.current.includes(tab) && !document.hasFocus())
        void getCurrentWindow().setFocus().catch(() => {});
    }
  });
  useStudio("locate",target=>{
    const s=useProjectStore.getState();
    setMode(current=>current==="agent"?"split":current);
    const track=target.clip?s.trackIds.find(id=>s.clipsByTrackId[id]?.includes(target.clip!))??target.track:target.track;
    if(track&&s.trackMetaById[track]){
      if(target.clip&&s.clipById[target.clip])s.selectClip(track,target.clip);
      else s.selectTrack(track);
    }
    if(target.start!=null)s.focusTimelineBeat(target.start,"arrangement");
    if(target.tab)showTab(target.tab);
    if (target.focusArrangement && s.projectVersion) {
      if (isTauriRuntime() && !document.hasFocus()) void getCurrentWindow().setFocus().catch(() => {});
      const version = versionKey(s);
      const sequence = s.projectVersion.sequence;
      requestAnimationFrame(() => {
        if (version !== versionKey()) return;
        if (target.track || target.clip || target.start != null) studio("jumpRange", {
          version: sequence, track: target.track, clip: target.clip,
          range: target.start != null && target.end != null ? { start_beat: target.start, end_beat: target.end } : undefined,
        });
        else document.querySelector<HTMLElement>('[data-command-scope="arrangement"]')?.focus({ preventScroll: true });
      });
    }
  });
  useStudio("draftFocus", ({ version, references }) => {
    const state = useProjectStore.getState();
    if (state.projectVersion?.sequence !== version || modalOpen) return;
    const origin = versionKey(state);
    const agent = useAgentStore.getState();
    for (const reference of references) agent.pinReference(reference);
    setMode(current => current === "daw" ? "split" : current);
    if (isTauriRuntime()) void getCurrentWindow().setFocus().catch(() => {});
    requestAnimationFrame(() => {
      if (origin === versionKey() && agent.activeId === useAgentStore.getState().activeId)
        window.dispatchEvent(new Event("humhum:composer-focus"));
    });
  });
  useStudio("activity",a=>{
    if(useStudioFocus.getState().follow==="follow"&&a.targets.length)studio("locate",a.targets[0]);
  });
  const scopeId=useProjectStore(s=>s.activeProject?.instance_id);
  useEffect(()=>{useStudioFocus.setState({target:undefined,inspect:undefined,activity:undefined})},[scopeId]);
  useEffect(() => {
    if (project.dockRequest) showTab(project.dockRequest.tab);
  }, [project.dockRequest, showTab]);

  useEffect(() => setUiField("tabs", tabs), [tabs]);
  useEffect(() => setUiField("dockHeight", dockHeight), [dockHeight]);
  useEffect(() => setUiField("collapsed", collapsed), [collapsed]);
  useEffect(() => {
    if (modalOpen) setAddMenuRect(null);
  }, [modalOpen]);

  useEffect(() => {
    if (!addMenuRect && !daemonOpen) return;
    const onPointerDown = (event: PointerEvent) => {
      const target = event.target as Node;
      if (addMenuRect && !addBtnRef.current?.contains(target) && !addPortalRef.current?.contains(target)) {
        setAddMenuRect(null);
      }
      if (daemonOpen && !daemonRef.current?.contains(target)) {
        setDaemonOpen(false);
      }
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        setAddMenuRect(null);
        setDaemonOpen(false);
      }
    };
    window.addEventListener("pointerdown", onPointerDown);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("pointerdown", onPointerDown);
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [addMenuRect, daemonOpen]);

  useEffect(() => {
    const reveal = () => setMode((current) => (current === "daw" ? "split" : current));
    window.addEventListener("humhum:agent-focus", reveal);
    return () => window.removeEventListener("humhum:agent-focus", reveal);
  }, []);

  function closeTabs(closing: Tab[]) {
    const remaining = tabs.filter(t => !closing.includes(t));
    setTabs(remaining);
    for (const tab of closing) {
      if (!detachedTabs.includes(tab)) continue;
      clearWindowWatchdog(`dock:${tab}`);
      dockReadyRef.current.delete(tab);
      if (isTauriRuntime()) void closeDockWindow(tab).catch(() => {});
    }
    setDetachedTabs(current => current.filter(t => !closing.includes(t)));
    if (activeTab && closing.includes(activeTab)) {
      const index = tabs.slice(0, tabs.indexOf(activeTab)).filter(t => remaining.includes(t)).length;
      setActiveTab(remaining[Math.min(index, remaining.length - 1)]);
    }
  }
  function closeTab(tab: Tab) { closeTabs([tab]); }

  async function requestProjectLoad(path: string) {
    try{
      if(isTauriRuntime() && await labRequest<boolean>("identify",{path})){
        if(useProjectStore.getState().recording.recording)throw Error(tr("shell.stopRecording"));
        enter(await labRequest("open",{path}));return;
      }
      setLab({showing:false});
    }catch(e){useProjectStore.setState({errorMessage: failure("errors.loadProject", e)});return;}
    const before = useProjectStore.getState();
    if (before.isDirty) {
      try { await flushProjectSaves(); }
      catch (error) { useProjectStore.setState({ errorMessage: failure("errors.writeProject", error) }); return; }
      if (before.activeProject?.instance_id !== useProjectStore.getState().activeProject?.instance_id) return;
    }
    const current = useProjectStore.getState();
    if (current.projectLoading) return;
    if (current.recording.recording) {
      useProjectStore.setState({errorMessage:tr("shell.stopBeforeOpen")});
      return;
    }
    if (current.isDirty || useAgentStore.getState().run) setPendingProjectPath(path);
    else void current.loadProject(path);
  }

  const [openSignal,setOpenSignal]=useState(0);
  const fetchingRequest=useRef(false);
  useEffect(()=>{
    if(!isTauriRuntime())return;
    let active=true;
    const stop=listen("humhum://open-request",()=>setOpenSignal(n=>n+1));
    void stop.then(()=>{if(active)setOpenSignal(n=>n+1);});
    return ()=>{active=false;void stop.then(unlisten=>unlisten());};
  },[]);
  useEffect(()=>{
    if (!isTauriRuntime()||!project.workspaceReady||!openSignal||project.projectLoading||pendingProjectPath||fetchingRequest.current)return;
    fetchingRequest.current=true;
    void invoke<string|null>("next_open_request").then(path=>{
      if(!path)return;
      const current=useProjectStore.getState().currentProjectPath;
      const normalized=(v:string)=>v.replace(/\\/g,"/").replace(/\/project\.humhum$/i,"").replace(/\/$/,"");
      if(current&&normalized(current)===normalized(path)){setOpenSignal(n=>n+1);return;}
      requestProjectLoad(path);
    }).catch(e=>useProjectStore.setState({errorMessage: failure("errors.loadProject", e)})).finally(()=>{fetchingRequest.current=false;});
  },[project.workspaceReady,project.projectLoading,pendingProjectPath,openSignal]);

  const isDockCollapsed = collapsed || tabs.length === 0 || !activeTab;
  const firstTabActive = !isDockCollapsed && tabs[0] === activeTab;
  const unopenedTabs = (Object.keys(dockMeta) as Tab[]).filter((tab) => !tabs.includes(tab));
  const windowActions = (tab: Tab): MenuGroup => [
    detachedTabs.includes(tab)
      ? item(ArrowDownToLine, tr("shell.dockBack"), () => dockBackTab(tab))
      : item(Maximize2, tr("shell.detach"), () => popoutTab(tab)),
    detachedTabs.includes(tab) && isTauriRuntime() && item(ExternalLink, tr("shell.focusWindow"), () => focusDockWindow(tab)),
  ];
  const dockStripMenu = (e: React.MouseEvent) => openMenu(e, [
    [
      submenu(Plus, tr("shell.addPanel"), [unopenedTabs.map(tab => item(Plus, dockMeta[tab].label, () => showTab(tab), { command: dockCommands[tab] }))]),
      submenu(Layers, tr("context.panels"), [tabs.map(tab =>
        item(PanelLeft, dockMeta[tab].label, () => showTab(tab), { command: dockCommands[tab], checked: activeTab === tab && !isDockCollapsed }))]),
    ],
    [
      !!tabs.length && item(ChevronDown, tr(collapsed ? "shell.expandDock" : "shell.collapseDock"), () => setCollapsed(!collapsed)),
      !!activeTab && !isDockCollapsed && !detachedTabs.includes(activeTab) && item(Maximize2, tr("shell.detach"), () => popoutTab(activeTab)),
    ],
    [!!tabs.length && item(X, tr("context.closeAll"), () => closeTabs(tabs))],
  ]);

  function mainCommands(): Actions {
    const state = useProjectStore.getState();
    const { run } = useAgentStore.getState();
    const locked = !state.workspaceReady || !state.daemonStatus.connected || state.recording.recording;
    const desktop = !isTauriRuntime() && tr("shortcuts.desktopOnly");
    return {
      "file.new": action(() => setDialog("new-project"), locked),
      "file.open": action(() => pickProject(requestProjectLoad, false), locked),
      "file.folder": action(() => pickProject(requestProjectLoad, true), locked),
      "file.close": action(closeCurrent, state.recording.recording),
      "file.saveAs": action(() => state.setFileModalMode("save")),
      "file.exportMidi": action(exportMidi, desktop),
      "file.importMidi": action(() => chooseMedia(true), desktop),
      "file.importAudio": action(() => chooseMedia(false), desktop),
      "file.importDaw": action(() => setDialog("dawproject-import"), desktop),
      "file.exportDaw": action(() => setDialog("dawproject-export"), desktop),
      "file.relink": action(() => setDialog("dawproject-plugins"), desktop),
      "file.handoff": action(() => exportHandoff(false), desktop),
      "file.handoffDry": action(() => exportHandoff(true), desktop),
      "file.newLab": action(() => setDialog("new-lab"), locked),
      "file.labFromProject": action(() => setDialog("from-lab"), locked),
      "history.branches": action(() => setDialog("branches")),
      ...panelActions(creationCommands, state.openCreationTool),
      "agent.generate": action(openMusic, desktop),
      "agent.stop": action(async () => {
        const origin = versionKey();
        if (!run || !await confirmAction(() => ({
          title: tr("shortcuts.stopTask"), message: tr("shortcuts.confirmStop"), confirmLabel: tr("shortcuts.stopTask"),
        }))) return;
        const current = useAgentStore.getState();
        if (origin === versionKey() && current.run?.id === run.id) await current.cancel();
      }, !run || run.cancelRequested),
    };
  }

  const prefsMenu = (e: React.MouseEvent) => openMenu(e, [
    [
      item(Palette, tr("common.appearance"), () => openPreferences("appearance"), { command: "workspace.preferences" }),
      item(Sliders, tr("settings.general"), () => openPreferences("general")),
      item(Keyboard, tr("shell.shortcuts"), () => openPreferences("shortcuts"), { command: "workspace.shortcuts" }),
      item(AudioLines, tr("settings.engine"), () => openPreferences("engine")),
      item(Plug, tr("settings.vst"), () => openPreferences("vst"), { command: "workspace.pluginPaths" }),
      item(Sparkles, tr("settings.models"), () => openPreferences("model")),
      item(HardDrive, tr("settings.storage"), () => openPreferences("storage"), { command: "workspace.storage" }),
    ],
    [
      item(Palette, tr("commands.cycleThemes"), () => useAppearance.getState().cycle(), { command: "workspace.cycleThemes" }),
      !!project.projectId && item(Settings, tr("settings.properties"), () => openPreferences("project")),
    ],
  ]);
  const exportActions = (): MenuGroup => [
    item(Download, tr("commands.exportMix"), () => showTab("export-master"), { command: "file.exportMix" }),
    isTauriRuntime() && item(Music, tr("commands.exportMidi"), exportMidi, { command: "file.exportMidi" }),
    isTauriRuntime() && item(Download, tr("commands.exportDaw"), () => setDialog("dawproject-export"), { command: "file.exportDaw" }),
    isTauriRuntime() && item(Download, tr("commands.handoffDry"), () => exportHandoff(true), { command: "file.handoffDry" }),
    isTauriRuntime() && item(Download, tr("commands.handoff"), () => exportHandoff(false), { command: "file.handoff" }),
  ];
  const projectMenu = (e: React.MouseEvent) => {
    const commands = mainCommands();
    const path = project.currentProjectPath ?? useProjectStore.getState().activeProject?.root;
    const disabled = !project.workspaceReady || !project.daemonStatus.connected || project.isRecording;
    openMenu(e, [
      [
        item(SquarePen, tr("welcome.newProject"), () => setDialog("new-project"), { command: "file.new", disabled }),
        item(FolderOpen, tr("welcome.open"), () => pickProject(requestProjectLoad, false), { command: "file.open", disabled }),
        item(FolderOpen, tr("shell.projectFolder"), () => pickProject(requestProjectLoad, true), { command: "file.folder", disabled }),
        submenu(FolderOpen, tr("welcome.recent"), [(project.settingsSnapshot?.settings.preferences.recent_project_paths ?? []).map(
          path => item(FolderOpen, path.split(/[/\\]/).at(-1) || path, () => requestProjectLoad(path), { disabled }))]),
      ],
      project.projectId ? [
        item(Save, tr("commands.save"), project.quickSaveProject, { command: "file.save" }),
        item(FolderOpen, tr("commands.saveAs"), () => project.setFileModalMode("save"), { command: "file.saveAs" }),
        submenu(AudioWaveform, tr("commands.importPlugins"), [importActions(), [
          isTauriRuntime() && commandItem(FolderOpen, tr("commands.importDaw"), commands, "file.importDaw"),
          isTauriRuntime() && commandItem(Plug, tr("commands.relink"), commands, "file.relink"),
        ]]),
        submenu(Download, tr("shell.export"), [exportActions()]),
        commandItem(Activity, tr("commands.labFromProject"), commands, "file.labFromProject"),
        item(Settings, tr("settings.properties"), () => openPreferences("project")),
      ] : [],
      path ? fileActions(path) : [],
      [item(Search, tr("shell.openMenu"), () => requestAnimationFrame(showCommands), { command: "workspace.commands" }),
        !!project.projectId && item(Search, tr("shortcuts.jump"), () => requestAnimationFrame(showJump), { command: "navigation.jump" }),
        !!project.projectId && item(X, tr("commands.close"), closeCurrent, { command: "file.close", disabled: project.isRecording })],
    ]);
  };

  return (
    <div
      className="studio-shell"
      data-welcome={!project.projectId&&!showingLab} data-lab={showingLab}
      data-mode={mode}
      data-resizing={splitting || splittingAgent ? "true" : undefined}
    >
      <ShortcutHost preferences={openPreferences} main={mainCommands} loadProject={requestProjectLoad}
        blocked={modalOpen || !!addMenuRect || daemonOpen || musicOpen} />
      <div className="ambient-corner-layer" aria-hidden="true" />
      {/* ==================== 1. FRAMELESS TITLEBAR (44px) ==================== */}
      <header className="studio-titlebar" data-tauri-drag-region="deep">
        <div className="tb-left" inert={loadingProject}>
          {showingLab&&<button className="pill-btn" onClick={()=>setLab({showing:false})}>{tr("shell.returnArrange")}</button>}
          {!showingLab&&workspaceName&&<button className="pill-btn" onClick={()=>setLab({showing:true})}>{tr("shell.returnLab")}</button>}
          <button
            className="icon-btn"
            title={mode === "agent" ? tr("shell.returnSplit") : tr("shell.expandAssistant")}
            onClick={() => setMode(mode === "agent" ? "split" : "agent")}
          >
            <PanelLeft size={15} />
          </button>

          <button
            className="brand-trigger"
            onContextMenu={projectMenu}
            onPointerDown={e => e.preventDefault()} onClick={showCommands}
            title={withHint(keymap, "workspace.commands", project.projectName ?? tr("shell.openMenu"))}
          >
            <span className="brand-logo" aria-hidden="true" />
            <span className="project-crumb">
              {showingLab ? workspaceName : (project.projectName ?? "humhum")}
              {project.isDirty ? " •" : ""}
            </span>
            <ChevronDown size={12} className="ui-text-3 ui-shrink-0" />
          </button>

          <div className="popover-anchor" ref={daemonRef}>
            <button
              type="button"
              className={`badge ${project.daemonStatus.connected ? "badge-accent" : "badge-danger"}`}
              onContextMenu={e => openMenu(e, [
                [
                  item(Cpu, tr("shell.daemonStatus"), () => setDaemonOpen(true)),
                  item(Activity, tr("dock.performance"), () => showTab("performance"), { command: dockCommands.performance }),
                  item(Settings, tr("settings.engine"), () => openPreferences("engine")),
                ],
                [item(RefreshCw, tr("shell.reconnect"), project.syncFromDaemon, { command: "workspace.reconnect" })],
              ])}
              aria-expanded={daemonOpen}
              onClick={() => setDaemonOpen((open) => !open)}
              title={tr("shell.daemonStatus")}
            >
              <span className={`engine-dot ${project.daemonStatus.connected ? "ready" : ""}`} />
              <span>{startupLoading ? tr("shell.starting") : project.daemonStatus.connected ? tr("shell.ready") : tr("shell.offline")}</span>
            </button>

            {daemonOpen && (
              <div className="popover-menu left glass-surface popover-menu-daemon" data-tauri-drag-region="false">
                <div className="ui-fw-bold ui-fs-sm ui-mb-2">{tr("shell.daemon")}</div>
                <div className="ui-col-tight ui-fs-xs">
                  <div className="set-row">
                    <span className="ui-text-2">{tr("shell.outputDevice")}</span>
                    <span className="mono ui-truncate ui-flex-1">
                      {project.daemonStatus.audio_device || project.daemonStatus.error || tr("shell.noDevice")}
                    </span>
                  </div>
                  <div className="set-row">
                    <span className="ui-text-2">{tr("shell.rateAndBuffer")}</span>
                    <span className="mono">
                      {(project.daemonStatus.sample_rate / 1000).toFixed(1)}kHz
                      {project.daemonStatus.buffer_frames
                        ? ` · ${project.daemonStatus.buffer_frames} smp · ${((2000 * project.daemonStatus.buffer_frames) / project.daemonStatus.sample_rate).toFixed(1)}ms`
                        : ""}
                    </span>
                  </div>
                  <div className="set-row">
                    <span className="ui-text-2">{tr("shell.pdc")}</span>
                    <span className="mono">{tr("common.samples", { count: project.pdcSamples })}</span>
                  </div>
                  <div className="set-row">
                    <span className="ui-text-2">{tr("shell.branchVersion")}</span>
                    <BranchRevisionBadge />
                  </div>
                  {project.daemonStatus.restart_available && (
                    <button
                      type="button"
                      className="pill-btn compact active"
                      onClick={() => void bridge.restartDaemon().then(() => project.syncFromDaemon()).catch((error) => useProjectStore.setState({ errorMessage: failure("errors.connection", error) }))}
                    >
                      {tr("shell.restart")}
                    </button>
                  )}
                  {project.daemonStatus.connected && (
                    <div className="set-row">
                      <span className="ui-text-2">{tr("shell.dspLoad")}</span>
                      <span className="mono" ref={engineMeter}>
                        —
                      </span>
                    </div>
                  )}
                  <div className="ui-row-end ui-mt-1">
                    <button className="pill-btn compact active" title={withHint(keymap, "workspace.reconnect", tr("shell.reconnect"))} onClick={() => void project.syncFromDaemon()}>
                      <RefreshCw size={12} />
                      <span>{tr("shell.reconnect")}</span>
                    </button>
                  </div>
                </div>
              </div>
            )}
          </div>

          {project.pluginHydration && (
            <button
              type="button"
              className="badge badge-accent"
              onClick={() => openPreferences("vst")}
              title={withHint(keymap, "workspace.pluginPaths", tr("shell.hydration", { current: project.pluginHydration.active_plugin ? tr("shell.currentPlugin", { plugin: project.pluginHydration.active_plugin }) : "" }))}
              aria-live="polite"
            >
              <RefreshCw size={11} className="hh-spin" aria-hidden="true" />
              <span className="mono">
                {tr("shell.loadProgress", { completed: project.pluginHydration.completed, total: project.pluginHydration.total })}
              </span>
            </button>
          )}
          {!project.pluginHydration && project.dormantPluginCount > 0 && (
            <button
              type="button"
              className="badge"
              onClick={() => openPreferences("vst")}
              title={withHint(keymap, "workspace.pluginPaths", tr("shell.dormancy", { count: project.dormantPluginCount }))}
            >
              <Plug size={11} aria-hidden="true" />
              <span className="mono">{tr("shell.asleep", { total: project.dormantPluginCount })}</span>
            </button>
          )}
        </div>

        <div className="tb-center" inert={loadingProject}>
          <div className="center-pill-group">
            <button
              className="center-pill-btn"
              title={withHint(keymap, "history.branches", tr("shell.switchBranch"))}
              onContextMenu={e => openMenu(e, [
                [item(GitBranch, tr("shell.switchBranch"), () => setDialog("branches"), { command: "history.branches" }),
                  item(Activity, tr("dock.history"), () => showTab("history"), { command: dockCommands.history })],
                [item(Copy, tr("context.copyName"), () => copyText(project.activeBranch))],
              ])}
              onClick={() => setDialog("branches")}
            >
              <GitBranch size={13} />
              <span className="mono">{project.activeBranch}</span>
              <ChevronDown size={12} />
            </button>
            <button
              className="center-pill-cta"
              onContextMenu={e => openMenu(e, [exportActions(), [
                item(Activity, tr("dock.analysis"), () => showTab("telemetry"), { command: dockCommands.telemetry }),
                item(Settings, tr("settings.render"), () => openPreferences("render")),
              ]])}
              onClick={() => showTab("export-master")}
              title={withHint(keymap, "file.exportMix", tr("shell.exportHint"))}
              aria-live="polite"
            >
              <Download size={13} aria-hidden="true" />
              <span>{exporting ? tr("exportMix.exporting") : tr("shell.export")}</span>
            </button>
          </div>
        </div>

        <div className="tb-right">
          <div className="mode-switcher" data-mode={mode} aria-label={tr("shell.workspaceMode")} inert={loadingProject}
            onContextMenu={e => openMenu(e, [
              modes.map(entry => item(PanelLeft, entry.name, () => setMode(entry.id), { checked: mode === entry.id })),
              [!!project.projectId && item(Layers, tr("shortcuts.arrangement"), () => studio("locate", { focusArrangement: true }),
                { command: "workspace.arrangement" })],
            ])}>
            <div className="mode-indicator" />
            {modes.map((entry) => (
              <button
                key={entry.id}
                type="button"
                className={`mode-btn ${mode === entry.id ? "active" : ""}`}
                title={entry.id === "daw" && project.projectId ? withActionHints(keymap, entry.name, "workspace.arrangement") : undefined}
                aria-pressed={mode === entry.id}
                data-active={mode === entry.id}
                onClick={() => setMode(entry.id)}
              >
                {entry.name}
              </button>
            ))}
          </div>

          <button className="icon-btn" title={withHint(keymap, "workspace.preferences", tr("commands.preferences"))} onContextMenu={prefsMenu} onClick={() => openPreferences("appearance")} inert={loadingProject}>
            <Settings size={15} />
          </button>
          <button className="icon-btn" data-command="workspace.commands" title={withHint(keymap, "workspace.commands", tr("shell.openMenu"))} onPointerDown={e => e.preventDefault()} onClick={showCommands} inert={loadingProject}>
            <Search size={15} />
          </button>

          {isTauriRuntime() && (
            <div className="win-controls" aria-label={tr("shell.windowControls")}>
              <button className="win-ctrl-btn" title={tr("shell.minimize")} onClick={() => void getCurrentWindow().minimize()}>
                <Minus size={14} />
              </button>
              <button className="win-ctrl-btn" title={tr("shell.maximize")} onClick={() => void getCurrentWindow().toggleMaximize()}>
                <Square size={12} />
              </button>
              <button className="win-ctrl-btn close" title={tr("shell.closeWindow")} onClick={() => void getCurrentWindow().close()}>
                <X size={14} />
              </button>
            </div>
          )}
        </div>
      </header>

      {/* Floating Toast Notification */}
      {(project.errorMessage || project.saveNotice || detachedNotice) && (
        <div className="toast-container" inert={loadingProject}>
          {(project.errorMessage || project.saveNotice) && (
            <ProjectNotice error={project.errorMessage} notice={project.saveNotice}
              dismiss={project.errorMessage ? project.clearError : project.clearSaveNotice} />
          )}
          {detachedNotice && (
            <div className="toast glass-surface" data-error="true" role="status">
              <AlertTriangle size={13} className="ui-text-danger" />
              <span>{detachedNotice.message}</span>
              {detachedNotice.tab && (
                <button
                  type="button"
                  className="pill-btn compact"
                  onClick={() => dockBackTab(detachedNotice.tab!)}
                >
                  <ArrowDownToLine size={11} />
                  <span>{tr("shell.dockBack")}</span>
                </button>
              )}
              <button
                type="button"
                className="icon-btn xs"
                title={tr("shell.dismiss")}
                onClick={() => setDetachedNotice(null)}
              >
                <X size={12} />
              </button>
            </div>
          )}
        </div>
      )}

      {!showingLab && project.projectId && (
        <div className="global-transport-strip" data-domain="daw" inert={loadingProject}>
          <PaneErrorBoundary name={tr("shell.globalTransport")} domain="daw">
            <TransportBar />
          </PaneErrorBoundary>
        </div>
      )}

      {/* ==================== 2. SPATIAL STAGE ==================== */}
      {showingLab ? <Laboratory/> : !project.projectId ? (
        <Welcome ready={project.workspaceReady && project.daemonStatus.connected} open={requestProjectLoad}
          create={() => setDialog("new-project")} createLab={()=>setDialog("new-lab")} settings={() => openPreferences("storage")} />
      ) : <main className="spatial-stage" inert={loadingProject}>
        {mode === "agent" && (
          <PaneErrorBoundary name={tr("shell.sessions")} domain="agent">
            <SessionList />
          </PaneErrorBoundary>
        )}

        {mode !== "agent" && (
          <div className="daw-column" data-domain="daw">
            <section className="floating-card card-arrangement">
              <PaneErrorBoundary name={tr("shell.arrangementCanvas")} domain="daw">
                <ArrangementView
                  onGenerateMusic={isTauriRuntime() ? openMusic : undefined}
                  onOpenPreferences={openInstrumentPreferences}
                />
              </PaneErrorBoundary>
            </section>

            <div
              className={`daw-splitter ${splitting ? "dragging" : ""}`}
              title={tr("shell.resizeDock")}
              onPointerDown={(event) => {
                if (event.button !== 0) return;
                event.currentTarget.setPointerCapture(event.pointerId);
                dawSplitRef.current = {
                  startY: event.clientY,
                  startHeight: dockHeight,
                  rafId: null,
                  latestHeight: dockHeight,
                };
                setSplitting(true);
              }}
              onPointerMove={(event) => {
                const drag = dawSplitRef.current;
                if (!drag || !event.currentTarget.hasPointerCapture(event.pointerId)) return;
                const maxHeight = window.innerHeight - 250;
                const next = Math.max(190, Math.min(maxHeight, drag.startHeight - (event.clientY - drag.startY)));
                drag.latestHeight = next;
                if (drag.rafId === null) {
                  drag.rafId = requestAnimationFrame(() => {
                    drag.rafId = null;
                    setDockHeight(drag.latestHeight);
                  });
                }
              }}
              onPointerUp={() => {
                const drag = dawSplitRef.current;
                if (drag) {
                  if (drag.rafId !== null) cancelAnimationFrame(drag.rafId);
                  setDockHeight(drag.latestHeight);
                  dawSplitRef.current = null;
                }
                setSplitting(false);
              }}
              onPointerCancel={() => {
                const drag = dawSplitRef.current;
                if (drag?.rafId !== null && drag?.rafId !== undefined) cancelAnimationFrame(drag.rafId);
                dawSplitRef.current = null;
                setSplitting(false);
              }}
              onLostPointerCapture={() => {
                const drag = dawSplitRef.current;
                if (drag?.rafId !== null && drag?.rafId !== undefined) cancelAnimationFrame(drag.rafId);
                dawSplitRef.current = null;
                setSplitting(false);
              }}
            >
              <span className="daw-splitter-pill" />
            </div>

            <section
              className={`chrome-dock-wrap ${isDockCollapsed ? "collapsed" : ""} ${firstTabActive ? "first-tab-active" : ""}`}
              style={{ height: isDockCollapsed ? "auto" : dockHeight }}
            >
              {!isDockCollapsed && activeTab && (
                <div className="chrome-dock-card">
                  {detachedTabs.includes(activeTab) ? (
                    <div className="dock-detached-placeholder" onContextMenu={e => openMenu(e, [windowActions(activeTab)])}>
                      <div>{tr("shell.detached", { panel: dockMeta[activeTab].label })}</div>
                      <div className="ui-row">
                        {isTauriRuntime() && (
                          <button
                            type="button"
                            className="pill-btn compact active"
                            onClick={() => void focusDockWindow(activeTab).catch(() => {})}
                          >
                            <ExternalLink size={12} />
                            <span>{tr("shell.focusWindow")}</span>
                          </button>
                        )}
                        <button
                          type="button"
                          className="pill-btn compact"
                          onClick={() => dockBackTab(activeTab)}
                        >
                          <ArrowDownToLine size={12} />
                          <span>{tr("shell.dockBack")}</span>
                        </button>
                      </div>
                    </div>
                  ) : (
                    <PaneErrorBoundary name={tr("shell.bottomPanel")} domain="daw">
                      <DockPanel tab={activeTab} />
                    </PaneErrorBoundary>
                  )}
                </div>
              )}

                <div className="chrome-tab-strip" onContextMenu={dockStripMenu}>
                <div className="chrome-tabs-row">
                  <DockTabs
                    tabs={tabs}
                    labels={dockLabels()}
                    icons={dockIcons}
                    active={isDockCollapsed ? undefined : activeTab}
                    showTab={showTab}
                    closeTab={closeTab}
                      closeTabs={closeTabs}
                      windowActions={windowActions}
                    reorder={setTabs}
                  />
                  <button
                    ref={addBtnRef}
                    type="button"
                    className="chrome-tab-add"
                    title={tr("shell.addPanel")}
                    onClick={() => {
                      if (addMenuRect) setAddMenuRect(null);
                      else if (addBtnRef.current) setAddMenuRect(addBtnRef.current.getBoundingClientRect());
                    }}
                  >
                    <Plus size={14} />
                  </button>
                </div>

                {tabs.length > 0 && (
                  <div className="ui-row-tight ui-shrink-0">
                    {!isDockCollapsed && activeTab && (
                      <button
                        className="icon-btn compact"
                        title={detachedTabs.includes(activeTab) ? tr("shell.focusWindow") : tr("shell.detach")}
                        onClick={() =>
                          detachedTabs.includes(activeTab) && isTauriRuntime()
                            ? void focusDockWindow(activeTab).catch(() => {})
                            : popoutTab(activeTab)
                        }
                      >
                        <Maximize2 size={13} />
                      </button>
                    )}
                    <button
                      className="icon-btn compact"
                      title={collapsed ? tr("shell.expandDock") : tr("shell.collapseDock")}
                      onClick={() => setCollapsed(!collapsed)}
                    >
                      {collapsed ? <ChevronRight size={13} /> : <ChevronDown size={13} />}
                    </button>
                  </div>
                )}
              </div>
            </section>
          </div>
        )}

        {mode === "split" && <div className={`agent-splitter ${splittingAgent ? "dragging" : ""}`} role="separator" tabIndex={0}
          aria-label={tr("shell.resizeChat")} aria-orientation="vertical" aria-valuemin={24} aria-valuemax={74} aria-valuenow={Math.round(chatWidth)}
          onPointerDown={(event) => {
            if (event.button !== 0) return;
            const bounds = event.currentTarget.parentElement?.getBoundingClientRect();
            if (!bounds?.width) return;
            event.currentTarget.setPointerCapture(event.pointerId);
            agentSplitRef.current = {
              right: bounds.right,
              width: bounds.width,
              rafId: null,
              latestWidth: chatWidth,
            };
            setSplittingAgent(true);
          }}
          onPointerMove={(event) => {
            const drag = agentSplitRef.current;
            if (!drag || !event.currentTarget.hasPointerCapture(event.pointerId)) return;
            const next = limitChatWidth(((drag.right - event.clientX) * 100) / drag.width);
            drag.latestWidth = next;
            if (drag.rafId === null) {
              drag.rafId = requestAnimationFrame(() => {
                drag.rafId = null;
                setChatWidth(drag.latestWidth);
              });
            }
          }}
          onPointerUp={() => {
            const drag = agentSplitRef.current;
            if (drag) {
              if (drag.rafId !== null) cancelAnimationFrame(drag.rafId);
              setChatWidth(drag.latestWidth);
              try {
                setUiField("chatWidth", drag.latestWidth);
              } catch {
                // ignore storage errors
              }
              agentSplitRef.current = null;
            }
            setSplittingAgent(false);
          }}
          onPointerCancel={() => {
            const drag = agentSplitRef.current;
            if (drag?.rafId !== null && drag?.rafId !== undefined) cancelAnimationFrame(drag.rafId);
            agentSplitRef.current = null;
            setSplittingAgent(false);
          }}
          onLostPointerCapture={() => {
            const drag = agentSplitRef.current;
            if (drag) {
              if (drag.rafId !== null) cancelAnimationFrame(drag.rafId);
              try {
                setUiField("chatWidth", drag.latestWidth);
              } catch {
                // ignore storage errors
              }
              agentSplitRef.current = null;
            }
            setSplittingAgent(false);
          }}
          onKeyDown={(event) => {
            if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
            event.preventDefault();
            const next = limitChatWidth(chatWidth + (event.key === "ArrowLeft" ? 3 : -3));
            setChatWidth(next);
            try {
              setUiField("chatWidth", next);
            } catch {
              // ignore storage errors
            }
          }}><span /></div>}
        {mode !== "daw" && (
          <PaneErrorBoundary name={tr("shell.assistantPanel")} domain="agent">
            <AgentPanel width={mode === "split" ? chatWidth : undefined} />
          </PaneErrorBoundary>
        )}
      </main>}

      {/* Chrome Add-Tab Portal */}
      {addMenuRect &&
        createPortal(
          <div
            ref={addPortalRef}
            id="chrome-add-portal-box"
            className="hh-select-menu glass-surface add-tab-portal"
            style={{
              left: Math.max(10, Math.min(window.innerWidth - 286, addMenuRect.left)),
              bottom: Math.max(44, window.innerHeight - addMenuRect.top + 8),
            }}
          >
            <div className="ui-row-between ui-p-2">
              <span className="ui-fs-xs ui-fw-bold ui-text-3">{tr("shell.addTab")}</span>
              <span className="mono ui-fs-2xs ui-text-3">
                {tr("shell.available", { count: unopenedTabs.length })}
              </span>
            </div>
            {unopenedTabs.length > 0 ? (
              unopenedTabs.map((tab) => (
                <button key={tab} type="button" className="cmd-item" title={withHint(keymap, dockCommands[tab], dockMeta[tab].label)} onClick={() => showTab(tab)}>
                  <span className="ui-row ui-flex-1">
                    <span className="ui-text-accent ui-row-tight">{dockMeta[tab].icon}</span>
                    <span className="ui-min-w-0 ui-flex-1">
                      <div className="ui-fw-semi ui-fs-sm">{dockMeta[tab].label}</div>
                      <div className="ui-fs-2xs ui-text-3 ui-truncate">
                        {dockMeta[tab].desc}
                      </div>
                    </span>
                  </span>
                </button>
              ))
            ) : (
              <div className="studio-empty">
                <div className="ui-fs-sm ui-fw-semi ui-text-1">{tr("shell.allTabs")}</div>
                <div className="ui-fs-2xs ui-text-3 ui-mt-1">{tr("shell.reopenHint")}</div>
              </div>
            )}
          </div>,
          document.body
        )}

      {/* ==================== 3. FLOATING DIALOGS & MODALS ==================== */}
      {(inlinePreferencesTab !== null ||
        (!isTauriRuntime() &&
          (dialog === "preferences" || dialog === "vst-preferences" || dialog === "vocal-preferences" || dialog === "storage-preferences" || agentSettingsOpen))) && (
        <Preferences
          initialTab={
            inlinePreferencesTab !== null
              ? inlinePreferencesTab
              : agentSettingsOpen
                ? agentTab === "proxy"
                  ? "proxy"
                  : "model"
                : dialog === "vst-preferences"
                  ? "vst"
                  : dialog === "vocal-preferences"
                    ? "vocal"
                    : dialog === "storage-preferences"
                      ? "storage"
                      : "appearance"
          }
          close={() => {
            setInlinePreferencesTab(null);
            setDialog(null);
            closeAgentSettings();
          }}
        />
      )}
      {dialog === "branches" && (
        <StudioDialog title={tr("shell.branches")} close={() => setDialog(null)}>
          <div className="dialog-body">
            <BranchPanel />
          </div>
        </StudioDialog>
      )}
      {(dialog==="new-project"||dialog==="new-lab"||dialog==="from-lab")&&<NewProjectDialog mode={dialog==="new-project"?"arrange":dialog==="new-lab"?"lab":"from"} close={()=>setDialog(null)}/>}
      {(dialog === "dawproject-import" || dialog === "dawproject-export" || dialog === "dawproject-plugins") &&
        <DawProjectDialog key={dialog} mode={dialog} close={() => setDialog(null)} />}
      <MusicGeneration source={musicSource} open={musicOpen} close={() => setMusicOpen(false)} />
      {!isTauriRuntime() &&
        detachedTabs.map((tab) => (
          <StudioDialog key={tab} floating title={tr("shell.detachedTitle", { panel: dockMeta[tab].label })} close={() => dockBackTab(tab)}>
            <div className="detached-dialog-body">
              <PaneErrorBoundary name={dockMeta[tab].label} domain="daw">
                <DockPanel tab={tab} detached />
              </PaneErrorBoundary>
            </div>
          </StudioDialog>
        ))}
      {project.fileModalMode && <ProjectPathDialog loadProject={requestProjectLoad} />}
      {pendingProjectPath && (
        <StudioDialog title={tr("shell.openAnother")} close={() => setPendingProjectPath(undefined)}>
          <div className="dialog-body">
            <p className="ui-m-0 ui-text-2 ui-fs-sm">
              {tr("shell.switchWarning")}
            </p>
            <div className="mono inner-card ui-p-2 ui-break-anywhere">
              {pendingProjectPath}
            </div>
            <div className="ui-row-end">
              <button className="pill-btn" autoFocus data-initial-focus onClick={() => setPendingProjectPath(undefined)}>
                {tr("common.cancel")}
              </button>
              <button
                className="pill-btn cta"
                onClick={() => {
                  setPendingProjectPath(undefined);
                  void project.loadProject(pendingProjectPath);
                }}
              >
                {tr("shell.continueOpen")}
              </button>
            </div>
          </div>
        </StudioDialog>
      )}
      {startupLoading && (project.projectId || project.daemonStatus.startup?.project) ? <ProjectLoadingDialog startup={project.daemonStatus} />
        : project.projectLoading && <ProjectLoadingDialog {...project.projectLoading} />}
    </div>
  );
}

async function closeCurrent() {
  const active = useProjectStore.getState().activeProject;
  try { await flushProjectSaves(); }
  catch (error) { useProjectStore.setState({ errorMessage: failure("errors.writeProject", error) }); return; }
  const latest = useProjectStore.getState();
  if (latest.activeProject?.instance_id !== active?.instance_id) return;
  if (latest.isDirty && !await confirmUnsavedChanges("close", active?.name)) return;
  const current = useProjectStore.getState();
  if (current.activeProject?.instance_id === active?.instance_id) await current.closeProject();
}

async function exportHandoff(dry: boolean) {
  const version=useProjectStore.getState().projectVersion;
  if(!version)return;
  const notify=(message:string)=>useProjectStore.setState({saveNotice:{message},errorMessage:null});
  notify(tr("commands.handoffPending", { revision: version.revision }));
  try{
    const result=await bridge.exportHandoff(version,dry);
    if(useProjectStore.getState().projectVersion?.session_id===version.session_id)
      notify(tr("commands.handoffDone", { revision: version.revision, tracks: result.tracks, issues: result.issues.length, directory: result.directory }));
  }catch(e){
    if(useProjectStore.getState().projectVersion?.session_id===version.session_id)
      useProjectStore.setState({saveNotice:null,errorMessage: failure("errors.export", e)});
  }
}
async function exportMidi() {
  const active = useProjectStore.getState().activeProject;
  try {
    if (!active) return;
    const result = await bridge.exportMidi("arrangement.mid");
    if (useProjectStore.getState().activeProject?.instance_id === active.instance_id)
      useProjectStore.setState({saveNotice:{message:tr("commands.midiDone", { path: result.path })},errorMessage:null});
  } catch (error) {
    useProjectStore.setState({ errorMessage: failure("errors.export", error) });
  }
}

async function pickProject(open: (path: string) => void, folder: boolean) {
  if (!isTauriRuntime()) {
    useProjectStore.getState().setFileModalMode("load");
    return;
  }
  try {
    const path = await openFile({
      directory: folder,
      defaultPath: projectCollection(),
      title: folder ? tr("shell.projectFolder") : tr("shell.selectEntry"),
      filters: folder ? undefined : [{ name: tr("shell.entry"), extensions: ["humhum","humlab"] }],
    });
    if (typeof path === "string") open(path);
  } catch (error) { useProjectStore.setState({ errorMessage: failure("errors.loadProject", error) }); }
}

function Welcome({ ready, create, createLab, open, settings }: {
  ready: boolean; create(): void; createLab():void; open(path: string): void; settings(): void;
}) {
  const keymap = useKeymap();
  const recent = useProjectStore((s) => s.settingsSnapshot?.settings.preferences.recent_project_paths);
  return <main className="welcome-stage" onContextMenu={e => openMenu(e, [
    [
      item(SquarePen, tr("welcome.newProject"), create, { command: "file.new", disabled: !ready }),
      item(Activity, tr("welcome.newLab"), createLab, { command: "file.newLab", disabled: !ready }),
    ],
    [
      item(FolderOpen, tr("welcome.open"), () => pickProject(open, false), { command: "file.open", disabled: !ready }),
      item(FolderOpen, tr("shell.projectFolder"), () => pickProject(open, true), { command: "file.folder", disabled: !ready }),
    ],
    [item(Settings, tr("common.appSettings"), settings, { command: "workspace.storage" })],
  ])}>
    <section className="welcome-panel glass-surface">
      <div className="welcome-actions">
        <span className="brand-logo" aria-hidden="true" />
        <h1>humhum</h1>
        <p className="ui-text-2">{ready ? tr("welcome.subtitle") : tr("welcome.connecting")}</p>
        <button className="pill-btn cta" disabled={!ready} title={withHint(keymap, "file.new", tr("welcome.newProject"))} onClick={create}><SquarePen size={15} />{tr("welcome.newProject")}</button>
        <button className="pill-btn" disabled={!ready} title={withHint(keymap, "file.newLab", tr("welcome.newLab"))} onClick={createLab}><Activity size={15}/>{tr("welcome.newLab")}</button>
        <button className="pill-btn" disabled={!ready} title={withHint(keymap, "file.open", tr("welcome.open"))} onClick={() => void pickProject(open,false)}><FolderOpen size={15} />{tr("welcome.open")}</button>
        <button className="pill-btn" disabled={!ready} title={withHint(keymap, "file.folder", tr("shell.projectFolder"))} onClick={() => void pickProject(open,true)}>{tr("shell.projectFolder")}</button>
        <button className="pill-btn" title={withHint(keymap, "workspace.storage", tr("common.appSettings"))} onClick={settings}><Settings size={15} />{tr("common.appSettings")}</button>
      </div>
      <div className="welcome-recent">
        <h2>{tr("welcome.recent")}</h2>
        {!recent?.length && <p className="ui-text-3">{tr("welcome.empty")}</p>}
        <RecentLabs openProject={open}/>
        {Array.from(new Set(recent)).map((path) => <button key={path} title={path} disabled={!ready} onClick={() => open(path)}
          onContextMenu={e => openMenu(e, recentMenu(path, () => open(path), !ready))}>
          <strong>{path.split(/[/\\]/).at(-1)}</strong><small className="mono ui-text-3">{path}</small>
        </button>)}
      </div>
    </section>
  </main>;
}

function ProjectPathDialog({ loadProject }: { loadProject(path: string): void }) {
  const project = useProjectStore(
    useShallow((s) => ({
      fileModalMode: s.fileModalMode,
      currentProjectPath: s.currentProjectPath,
      name: s.project?.name,
      setFileModalMode: s.setFileModalMode,
      saveProject: s.saveProject,
    }))
  );
  const mode = project.fileModalMode;
  const [path, setPath] = useState(mode === "save" ? joinPath(projectCollection() ?? "", (project.name ?? tr("welcome.work")) + tr("shell.copySuffix")) : "");
  const [sessions, setSessions] = useState(true);
  const [exports, setExports] = useState(false);
  const title = mode === "save" ? tr("shell.saveAsNew") : tr("common.openProject");
  return (
    <StudioDialog title={title} close={() => project.setFileModalMode(null)}>
      <form
        className="dialog-body"
        onSubmit={(event) => {
          event.preventDefault();
          if (!path.trim()) return;
          project.setFileModalMode(null);
          if (mode === "save") void project.saveProject(path.trim(), { excludeSessions: !sessions, includeExports: exports });
          else loadProject(path.trim());
        }}
      >
        <span className="ui-fs-xs ui-text-2">
          {mode === "save" ? tr("shell.newPath") : tr("shell.absolutePathHint")}
        </span>
        <input
          className="input-box mono"
          autoFocus
          data-initial-focus
          placeholder={tr("shell.absolutePath")}
          value={path}
          onChange={(event) => setPath(event.target.value)}
        />
        {mode === "save" && <>
          {isTauriRuntime() && <button type="button" className="pill-btn" onClick={async () => {
            const target = await saveFile({ title: tr("shell.newFolder"), defaultPath: path });
            if (target) setPath(target);
          }}>{tr("shell.newLocation")}</button>}
          <label><input type="checkbox" checked={sessions} onChange={(e) => setSessions(e.target.checked)} />{tr("shell.copySessions")}</label>
          <label><input type="checkbox" checked={exports} onChange={(e) => setExports(e.target.checked)} />{tr("shell.copyExports")}</label>
        </>}
        <div className="ui-row-end">
          <button type="button" className="pill-btn" onClick={() => project.setFileModalMode(null)}>
            {tr("common.cancel")}
          </button>
          <button className="pill-btn cta" disabled={!path.trim()}>
            {mode === "save" ? tr("common.saveProject") : tr("common.openProject")}
          </button>
        </div>
      </form>
    </StudioDialog>
  );
}

export default App;
