import { create } from "zustand";
import { bridge } from "../services/bridge";
import type { AutomationGesture, AutomationPass, AutomationTarget, AutomationPoint } from "../types/schema";

export const useAutomationStore = create<{pass:AutomationPass; error:string}>(() => ({pass:{mode:"read"},error:""}));
let pending = Promise.resolve();
export function sendAutomation(action:AutomationGesture) {
  pending = pending.then(async () => {
    try { const pass = await bridge.automationGesture(action); useAutomationStore.setState({pass,error:""}); }
    catch (e) { useAutomationStore.setState({error:String(e)}); }
  });
  return pending;
}

export function matchesPass(pass:AutomationPass,trackId:string|undefined,target:AutomationTarget) {
  return !!pass.pass_id && (pass.track_id ?? undefined)===trackId && !!pass.target && sameTarget(pass.target,target);
}
export function sameTarget(a:AutomationTarget,b:AutomationTarget) {
  if (a.type==="vst3_parameter") return b.type==="vst3_parameter" && a.param_id===b.param_id && a.instance_id===b.instance_id;
  if (a.type==="reverb_send") return b.type==="reverb_send" && a.bus_id===b.bus_id;
  return a.type===b.type;
}
export function curveValue(points:AutomationPoint[],beat:number) {
  let lo=0,hi=points.length;
  while (lo<hi) {const mid=(lo+hi)>>>1; if(points[mid].beat<=beat) lo=mid+1; else hi=mid;}
  const prev=points[lo-1],next=points[lo];
  if (!prev) return next?.value;
  if (!next || prev.interpolation==="hold") return prev.value;
  return prev.value+(next.value-prev.value)*(beat-prev.beat)/(next.beat-prev.beat);
}
