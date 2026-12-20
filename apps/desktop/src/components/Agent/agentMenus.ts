import { Archive, ArchiveRestore, Copy, Crosshair, Hash, MessageSquare, Pin, PinOff, SquarePen, Trash2, X } from "lucide-react";
import { tr } from "../../i18n";
import { confirmAction } from "../../services/dialogs";
import { useProjectStore } from "../../store/projectStore";
import { studio } from "../../store/studioLink";
import { copyText, item, type MenuGroups } from "../Studio/menuActions";
import { renameItem } from "../Studio/valueMenus";
import { useAgentStore, type AgentReference } from "./agentStore";

export function newChat() {
  return item(SquarePen, tr("agent.newChat"), () => {
    useAgentStore.getState().createSession();
    requestAnimationFrame(() => window.dispatchEvent(new CustomEvent("humhum:composer-focus")));
  }, { disabled: !useProjectStore.getState().project });
}

export function sessionGroups(id?: string | null, select?: () => void): MenuGroups {
  const state = useAgentStore.getState();
  const session = state.sessions.find(s => s.id === id);
  if (!session || !id) return [[newChat()]];
  const running = state.run?.sessionId === id;
  const remove = async () => {
    const accepted = await confirmAction(() => ({
      title: tr("agent.delete"), confirmLabel: tr("common.delete"), danger: true,
      message: tr("context.deleteSessionHint", { name: session.title }),
    }));
    const latest = useAgentStore.getState();
    if (accepted && latest.activeProjectSessionId === state.activeProjectSessionId && latest.sessions.some(s => s.id === id))
      await latest.deleteSession(id);
  };
  return [
    [
      state.activeId !== id && item(MessageSquare, tr("context.openSession"), select ?? (() => state.selectSession(id))),
      renameItem(session.title, title => state.renameSession(id, title)),
      newChat(),
    ],
    [item(Copy, tr("context.copyTitle"), () => copyText(session.title)),
      item(Hash, tr("agent.copyId"), () => copyText(id))],
    [
      item(session.archived ? ArchiveRestore : Archive, tr(session.archived ? "agent.restore" : "agent.archive"), () => state.archiveSession(id)),
      item(Trash2, tr("agent.delete"), remove, { disabled: running, danger: true }),
    ],
  ];
}

export function referenceGroups(ref: AgentReference, pinned?: boolean): MenuGroups {
  const state = useAgentStore.getState();
  const available = ref.available !== false;
  const locate = () => studio("locate", {
    track: ref.track_id, clip: ref.clip_id, start: ref.start_beat, end: ref.end_beat,
    note: ref.kind === "note" ? ref.id : undefined,
    tab: ref.kind === "note" || ref.kind === "expression" ? "piano-roll" : ref.kind === "effect" ? "mixer" : undefined,
  });
  return [
    [
      !!(ref.track_id || ref.clip_id || ref.start_beat !== undefined) &&
        item(Crosshair, tr("context.goToObject"), locate, { disabled: !available }),
      item(pinned ? PinOff : Pin, tr(pinned ? "context.referenceUnpin" : "context.referencePin"),
        () => pinned === undefined ? state.pinReference(ref) : state.togglePin(ref), { disabled: !pinned && !available }),
    ],
    [item(Copy, tr("context.copyName"), () => copyText(ref.label)), item(Hash, tr("context.copyId"), () => copyText(ref.id))],
    [pinned !== undefined && item(X, tr("context.referenceRemove"), () => state.removeReference(ref))],
  ];
}
