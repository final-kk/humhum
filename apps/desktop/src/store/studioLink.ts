import { create } from "zustand";
import { useEffect, useRef, useState } from "react";
import { useProjectStore, type BottomTab } from "./projectStore";
import type { Turn } from "../components/Agent/agentStore";

export interface Target {
  focusArrangement?: boolean;
  track?: string;
  clip?: string;
  note?: string;
  start?: number;
  end?: number;
  lane?: string;
  plugin?: string;
  parameter?: number;
  commit?: string;
  tab?: BottomTab;
}
export interface Bounds {
  start: number;
  end: number;
  top: number;
  bottom: number;
}
export interface Inspect {
  session?: string;
  turn?: string;
  step?: number;
  call?: string;
  clip?: string;
  track?: string;
  changes?: boolean;
}
export interface Report {
  id: string;
  title: string;
  turns: Omit<Turn, "nodes" | "attachments" | "markdown">[];
}
export interface ResourcePoint {
  partial?: boolean;
  error?: string;
  time: number;
  cpu?: number;
  available?: number;
  total?: number;
  committed?: number;
  limit?: number;
  privateBytes?: number;
  workers?: { pid: number; name: string; bytes: number }[];
  diskBps?: number;
  dsp: number;
  peak: number;
  p99: number;
  xruns: number;
  delta: number;
  frames?: number;
  incidents?: string[];
}
export interface Events {
  monitor: import("./projectStore").MonitorState | null;
  locate: Target;
  jumpRange: {version: number; range?:import("../types/schema").BeatRange; track?:string; clip?:string};
  draftFocus: {version: number; references:import("../components/Agent/agentStore").AgentReference[]};
  view: { bounds: Bounds; beats: number };
  waves: Record<string, number[]>;
  pan: { bounds: Bounds; zoom: boolean; remember: boolean };
  show: { tab: BottomTab; detach: boolean; focus?: boolean };
  request: "map" | "report" | "performance" | "monitor" | "exporting";
  exporting: boolean;
  inspect: Inspect;
  heartbeat: null;
  turnUpdate: { session: string; turn: Report["turns"][number] };
  report: { sessions: Report[]; active: string | null };
  samples: ResourcePoint[];
  layers: {
    turn: Target[];
    checkpoint: Target[];
    heard: Target[];
    latest?: Events["activity"];
    follow: "off" | "highlight" | "follow";
  };
  activity: {
    callId: string;
    targets: Target[];
    state: "running" | "changed" | "error" | "heard" | "pending";
    expiresAt?: number;
  };
  resize: { height: number };
  back: null;
  follow: "off" | "highlight" | "follow";
}
type Packet = { [K in keyof Events]: { key: K; value: Events[K]; scope: string } }[keyof Events];
function scope(s = useProjectStore.getState()) {
  return [s.activeProject?.instance_id, s.projectVersion?.session_id, s.projectVersion?.branch].join("/");
}
const channel = typeof window === "undefined" ? undefined : new BroadcastChannel("humhum-studio");
const listeners = new Set<(p: Packet) => void>();
const receive = (p: Packet) => {
  if (p.scope !== scope()) return;
  for (const fn of listeners) fn(p);
};
if (channel) channel.onmessage = (event) => receive(event.data);
export function studio<K extends keyof Events>(key: K, value: Events[K]) {
  const p = { key, value, scope: scope() } as Packet;
  receive(p);
  channel?.postMessage(p);
}
export function useStudio<K extends keyof Events>(key: K, fn: (v: Events[K]) => void) {
  const ref = useRef(fn);
  ref.current = fn;
  useEffect(() => {
    const handler = (p: Packet) => {
      if (p.key === key) ref.current(p.value as Events[K]);
    };
    listeners.add(handler);
    return () => {
      listeners.delete(handler);
    };
  }, [key]);
}
export const openPanel = (tab: BottomTab, detach = true) => studio("show", { tab, detach });

// The export outlives its panel when a tab is switched or detached.
let localExport: { scope: string } | undefined;
listeners.add((packet) => {
  if (packet.key === "request" && packet.value === "exporting" && localExport?.scope === packet.scope)
    studio("exporting", true);
});
export function beginAudioExport() {
  const job = { scope: scope() };
  localExport = job;
  studio("exporting", true);
  return () => {
    if (localExport !== job) return;
    localExport = undefined;
    if (scope() === job.scope) studio("exporting", false);
  };
}
export function useAudioExporting(remoteAvailable = true) {
  const current = useProjectStore(scope);
  const [busyScope, setBusyScope] = useState<string>();
  useStudio("exporting", (busy) => setBusyScope(busy ? scope() : undefined));
  useEffect(() => {
    setBusyScope(localExport?.scope);
    if (remoteAvailable) studio("request", "exporting");
  }, [current, remoteAvailable]);
  return busyScope === current && (remoteAvailable || localExport?.scope === current);
}

export const useStudioFocus = create<{
  target?: Target;
  inspect?: Inspect;
  activity?: Events["activity"];
  follow: "off" | "highlight" | "follow";
}>(() => ({ follow: "highlight" }));
// Detached views receive the original deadline, including when reopening a map.
let expiry: ReturnType<typeof setTimeout> | undefined;
useStudioFocus.subscribe(({ activity }, previous) => {
  if (activity === previous.activity) return;
  clearTimeout(expiry);
  if (activity?.expiresAt != null) {
    expiry = setTimeout(() => {
      if (useStudioFocus.getState().activity === activity) useStudioFocus.setState({ activity: undefined });
    }, Math.max(0, activity.expiresAt - Date.now()));
  }
});
listeners.add((p) => {
  if (p.key === "layers") useStudioFocus.setState({ follow: p.value.follow, activity: p.value.latest });
  if (p.key === "locate") useStudioFocus.setState({ target: p.value });
  if (p.key === "inspect") useStudioFocus.setState({ inspect: p.value });
  if (p.key === "follow") useStudioFocus.setState({ follow: p.value });
  if (p.key === "activity") useStudioFocus.setState({ activity: p.value });
});
export function inspectStep(value: Inspect) {
  studio("inspect", value);
  openPanel("inspector");
}
export const clamp = (x: number, min: number, max: number) => Math.min(max, Math.max(min, x));
export function coord(stops: number[], value: number): number {
  if (stops.length < 2) return 0;
  const i = clamp(Math.floor(value), 0, stops.length - 2);
  return stops[i] + clamp(value - i, 0, 1) * (stops[i + 1] - stops[i]);
}
export function rowAt(stops: number[], y: number): number {
  if(stops.length<2 || y<=0)return 0;
  let i=0,hi=stops.length-1;
  if(y>=stops[hi])return hi;
  while(hi-i>1){
    const mid=(hi+i)>>>1;
    if(y<stops[mid])hi=mid;
    else i=mid;
  }
  return i + (y - stops[i]) / Math.max(1, stops[i + 1] - stops[i]);
}

export function useMonitorSync(main = false) {
  const id = useProjectStore((s) => s.activeProject?.instance_id);
  const branch = useProjectStore((s) => s.projectVersion?.branch);
  const session = useProjectStore((s) => s.projectVersion?.session_id);
  useStudio("request", (what) => {
    if (main && what === "monitor") studio("monitor", useProjectStore.getState().monitoring);
  });
  useEffect(() => {
    useProjectStore.setState({ monitoring: null });
    if (!main) studio("request", "monitor");
    let receiving = false;
    const handler = (p: Packet) => {
      if (p.key !== "monitor") return;
      receiving = true;
      useProjectStore.setState({ monitoring: p.value });
      receiving = false;
    };
    listeners.add(handler);
    const off = useProjectStore.subscribe((s, old) => {
      if (
        s.monitoring &&
        s.trackIds !== old.trackIds &&
        Object.keys(s.monitoring.gates).some((k) => !s.trackIds.includes(k))
      ) {
        const gates = Object.fromEntries(
          Object.entries(s.monitoring.gates).filter(([k]) => s.trackIds.includes(k)),
        );
        useProjectStore.setState({ monitoring: { ...s.monitoring, gates } });
        return;
      }
      if (!receiving && s.monitoring !== old.monitoring)
        channel?.postMessage({ key: "monitor", scope: scope(), value: s.monitoring });
    });
    return () => {
      off();
      listeners.delete(handler);
    };
  }, [main, id, branch, session]);
}
