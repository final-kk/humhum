import { useMessage } from "../../i18n/useMessage.ts";
import { turnStatus } from "./turnStatus.ts";
import { tr, useLocale } from "../../i18n/index.ts";
import { copyText, item, openMenu } from "../Studio/menuActions";
import { textEditGroups } from "../Studio/textEditGroups";
import { newChat, referenceGroups, sessionGroups } from "./agentMenus";
import {
  Archive,
  ArchiveRestore,
  ArrowDown,
  ArrowUp,
  ArrowUpRight,
  AudioLines,
  AudioWaveform,
  Check,
  ChevronDown,
  CirclePlus,
  Copy,
  Drum,
  GitFork,
  Ellipsis,
  Inbox,
  Layers,
  ListMusic,
  MessageSquare,
  Minimize2,
  Music,
  Paperclip,
  Pencil,
  Piano,
  Pin,
  RotateCcw,
  Search,
  SlidersHorizontal,
  Sparkles,
  Square,
  SquarePen,
  Trash2,
  X,
} from "lucide-react";
import { memo, useCallback, useEffect, useId, useMemo, useRef, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { candidates, modelKey, supportsPersistent } from "../../../agent/modelCatalog.ts";
import { ChatModelPicker } from "./ChatModelPicker";
import { executionModes, defaultExecution } from "./executionMode";
import type { SourceAttachment } from "../../../agent/protocol.ts";
import { useProjectStore } from "../../store/projectStore";
import type { ProjectVersion } from "../../types/schema";
import { Select } from "../Studio/Select";
import { useKeymap, withActionHints, withHint } from "../../shortcuts/commands";
import { TextArea } from "../Studio/TextArea";
import { mentionQuery, referenceKey } from "./agentReferences";
import { appendStarter, starterPrompts } from "./starterPrompts";
import {
  activeReferences,
  canUseSession,
  selectionReferences,
  sessionDraftKey,
  useAgentStore,
  type AgentReference,
  type ApprovalMode,
  type Turn,
} from "./agentStore";
import { SourceTray } from "./SourceTray";
import { AttachmentThumbnail, stageAttachment } from "./GeneratedMedia";
import { responseText } from "./interruptedTurn";
import { ChatMarkdown } from "./markdown/ChatMarkdown";
import { StatusStrip } from "./StatusStrip";
import { SavedProposals } from "./ProposalAudio";
import { TurnFisheyeRail } from "./TurnFisheyeRail";
import { useConversationScroll } from "./useConversationScroll";

const EMPTY_ATTACHMENTS: SourceAttachment[] = [];

const approvals = [
  { value: "proposal", get label() { return tr("agent.approval"); } },
  { value: "session", get label() { return tr("agent.sessionAccess"); } },
  { value: "full", get label() { return tr("agent.fullAccess"); } },
] as const;

function formatClock(ts?: number): string {
  if (!ts) return "";
  const date = new Date(ts);
  const hh = String(date.getHours()).padStart(2, "0");
  const mm = String(date.getMinutes()).padStart(2, "0");
  return `${hh}:${mm}`;
}

export const SessionList = memo(function SessionList() {
  useLocale();
  const { sessions, activeId, runSessionId, createSession, selectSession, renameSession, archiveSession, deleteSession } =
    useAgentStore(
      useShallow((s) => ({
        sessions: s.sessions,
        activeId: s.activeId,
        runSessionId: s.run?.sessionId ?? null,
        createSession: s.createSession,
        selectSession: s.selectSession,
        renameSession: s.renameSession,
        archiveSession: s.archiveSession,
        deleteSession: s.deleteSession,
      }))
    );
  const { projectId, projectName } = useProjectStore(
    useShallow((s) => ({
      projectId: s.project?.id ?? null,
      projectName: s.project?.name ?? null,
    }))
  );
  const [archived, setArchived] = useState(false);
  const [query, setQuery] = useState("");
  const [editingId, setEditingId] = useState<string | null>(null);
  const [editingTitle, setEditingTitle] = useState("");

  const visible = useMemo(() => {
    const q = query.trim().toLowerCase();
    return sessions
      .filter(
        (session) =>
          Boolean(projectId && session.projectId === projectId) &&
          session.archived === archived &&
          (!q || session.title.toLowerCase().includes(q))
      )
      .sort((a, b) => (b.lastActivityAt ?? b.createdAt ?? 0) - (a.lastActivityAt ?? a.createdAt ?? 0));
  }, [sessions, projectId, archived, query]);

  const commitRename = (id: string) => {
    if (editingTitle.trim()) renameSession(id, editingTitle);
    setEditingId(null);
  };

  return (
    <aside className="floating-card card-sessions" data-domain="agent"
      onContextMenu={e => openMenu(e, [
        [newChat()],
        [item(Archive, tr("agent.archived"), () => setArchived(!archived), { checked: archived })],
      ])}>
      <div className="sess-head">
        <button
          type="button"
          className="sess-new-btn"
          disabled={!projectId}
          onClick={() => {
            setArchived(false);
            setQuery("");
            createSession();
            window.dispatchEvent(new CustomEvent("humhum:composer-focus"));
          }}
        >
          <span className="ui-row">
            <SquarePen size={14} />
            <span>{tr("agent.create")}</span>
          </span>
        </button>

        <div className="sess-search-wrap">
          <Search size={13} className="sess-search-icon" />
          <input
            className="input-box sess-search-input"
            placeholder={tr("agent.searchHint")}
            aria-label={tr("agent.search")}
            value={query}
            onChange={(event) => setQuery(event.target.value)}
          />
        </div>

        <div className="sess-tabs">
          <button
            type="button"
            className={`sess-tab ${!archived ? "active" : ""}`}
            onClick={() => setArchived(false)}
          >
            {tr("agent.current")}
          </button>
          <button
            type="button"
            className={`sess-tab ${archived ? "active" : ""}`}
            onClick={() => setArchived(true)}
          >
            {tr("agent.archived")}
          </button>
        </div>
      </div>

      <div className="sess-section-label" title={projectName ?? undefined}>
        {projectName ? tr("agent.conversation", { project: projectName }) : tr("agent.projectChat")}
      </div>

      <div className="sess-list">
        {visible.map((session) => {
          const isRunning = runSessionId === session.id;
          const isEditing = editingId === session.id;
          return (
            <div
              className={`sess-item ${session.id === activeId ? "active" : ""}`}
              key={session.id}
              data-active={session.id === activeId}
              onContextMenu={e => openMenu(e, sessionGroups(session.id))}
            >
              {isEditing ? (
                <input
                  className="sess-rename-input"
                  value={editingTitle}
                  autoFocus
                  onChange={(event) => setEditingTitle(event.target.value)}
                  onBlur={() => commitRename(session.id)}
                  onKeyDown={(event) => {
                    if (event.key === "Enter") commitRename(session.id);
                    else if (event.key === "Escape") setEditingId(null);
                  }}
                />
              ) : (
                <button
                  type="button"
                  className="sess-item-main"
                  onClick={() => selectSession(session.id)}
                  onDoubleClick={() => {
                    setEditingId(session.id);
                    setEditingTitle(session.title);
                  }}
                >
                  {isRunning ? (
                    <span className="sess-running-dot" title={tr("agent.running")} />
                  ) : (
                    <MessageSquare size={12.5} className="ui-shrink-0 ui-opacity-70" />
                  )}
                  <span className="sess-item-title">{session.title}</span>
                </button>
              )}

              <div className="sess-item-actions">
                {!isEditing && (
                  <button
                    type="button"
                    className="icon-btn xs"
                    title={tr("agent.rename")}
                    onClick={() => {
                      setEditingId(session.id);
                      setEditingTitle(session.title);
                    }}
                  >
                    <Pencil size={11.5} />
                  </button>
                )}
                <button
                  type="button"
                  className="icon-btn xs"
                  title={archived ? tr("agent.restore") : tr("agent.archive")}
                  onClick={() => archiveSession(session.id)}
                >
                  {archived ? <ArchiveRestore size={12} /> : <Archive size={12} />}
                </button>
                <button
                  type="button"
                  className="icon-btn xs danger"
                  title={isRunning ? tr("agent.cannotDelete") : tr("agent.delete")}
                  disabled={isRunning}
                  onClick={() => void deleteSession(session.id)}
                >
                  <Trash2 size={11.5} />
                </button>
              </div>
            </div>
          );
        })}
        {visible.length === 0 && (
          <div className="studio-empty">
            {projectId ? (archived ? tr("agent.noArchive") : tr("agent.start")) : tr("agent.waiting")}
          </div>
        )}
      </div>
    </aside>
  );
});

const TurnArticle = memo(function TurnArticle({
  turn,
  active,
  stopping,
  projectVersion,
  onFillPrompt,
  onRetry,
  canRetry,
}: {
  turn: Turn;
  active: boolean;
  stopping?: boolean;
  projectVersion: ProjectVersion | null;
  onFillPrompt: (text: string) => void;
  onRetry: (turn: Turn) => void;
  canRetry: boolean;
}) {
  useLocale();
  const [copyStatus, setCopyStatus] = useState<"copied" | "failed">();
  const [promptCopied, setPromptCopied] = useState(false);
  const answer = active ? "" : responseText(turn);
  const visibleRefs = useMemo(() => turn.references.filter((ref) => ref.kind !== "branch"), [turn.references]);
  const fork = useRef<() => void>(null);
  function turnMenu(e: React.MouseEvent<HTMLElement>, prompt: boolean) {
    const quote = () => {
      const state = useAgentStore.getState();
      const key = sessionDraftKey(state.activeId);
      const quoted = answer.split("\n").map(line => "> " + line).join("\n") + "\n\n";
      state.setDraft(key, appendStarter(state.drafts[key] ?? "", quoted));
      requestAnimationFrame(focusComposer);
    };
    openMenu(e, [
      [
        prompt && !!turn.user && item(Copy, tr("agent.copyPrompt"), () => copyText(turn.user)),
        !prompt && !!answer && item(Copy, tr("agent.copyReply"), () => copyText(answer)),
        !prompt && !!turn.error && item(Copy, tr("context.copyError"), () => copyText(turn.error!)),
        !prompt && !!answer && item(MessageSquare, tr("context.morePrompt"), quote),
      ],
      [
        !!turn.user && !turn.candidateFeedback && item(Pencil, tr("agent.editPrompt"), () => onFillPrompt(turn.user)),
        !active && !!turn.user && turn.lifecycle === "failed" &&
          item(RotateCcw, tr("common.retry"), () => onRetry(turn), { disabled: !canRetry }),
        !active && item(GitFork, tr("fork.open"), () => fork.current?.(),
          { disabled: !projectVersion || !!useAgentStore.getState().run }),
      ],
    ]);
  }

  return (
    <article className="chat-turn" data-turn-id={turn.id} onContextMenu={e => turnMenu(e, false)}>
      <div className="chat-user-row" onContextMenu={e => turnMenu(e, true)}>
        <div className="agent-user-bubble">
          {visibleRefs.length > 0 && (
            <div className="ui-row-wrap ui-mb-1">
              {visibleRefs.map((ref) => (
                <span
                  className="badge badge-xs"
                  data-unavailable={ref.available === false}
                  key={referenceKey(ref)}
                  title={ref.id}
                  onContextMenu={e => openMenu(e, referenceGroups(ref))}
                >
                  {ref.label}
                </span>
              ))}
            </div>
          )}
          {turn.candidateFeedback && projectVersion
            ? <CandidateQuote key={JSON.stringify([projectVersion.session_id, projectVersion.branch, turn.id])}
                text={turn.user} feedback={turn.candidateFeedback} version={projectVersion} />
            : turn.user && <div>{turn.user}</div>}
          {!!turn.attachments?.length && (
            <div className="agent-media-attachments">
              {turn.attachments.map((attachment) => (
                <AttachmentThumbnail key={attachment.id} attachment={attachment} />
              ))}
            </div>
          )}
        </div>
        <div className="chat-user-meta">
          {turn.inherited && <small>{tr("agent.beforeFork")}</small>}
          {!active && <ForkButton turn={turn} reviewRef={fork}/>}
          {turn.createdAt ? <span className="mono">{formatClock(turn.createdAt)}</span> : null}
          {turn.user && (
            <>
              <button
                type="button"
                className="icon-btn xs"
                title={tr("agent.copyPrompt")}
                onClick={async () => {
                  try {
                    await navigator.clipboard.writeText(turn.user);
                    setPromptCopied(true);
                    window.setTimeout(() => setPromptCopied(false), 1400);
                  } catch {
                    // ignore
                  }
                }}
              >
                {promptCopied ? <Check size={11.5} /> : <Copy size={11.5} />}
              </button>
              <button
                type="button"
                className="icon-btn xs"
                title={tr("agent.editPrompt")}
                onClick={() => onFillPrompt(turn.user)}
              >
                <RotateCcw size={11.5} />
              </button>
            </>
          )}
        </div>
      </div>

      <div className="chat-assistant-body">
        <ChatMarkdown turn={turn} active={active} projectVersion={projectVersion} />

        <TaskProgress turn={turn} />
        {active && !turn.markdown && (
          <div className="chat-preparing">
            <span className="chat-live-dot" aria-hidden="true" />
            <span>{stopping ? tr("agent.stopping") : turnStatus(turn.status) ?? tr("agent.preparing")}</span>
          </div>
        )}

        {!active && turn.lifecycle === "failed" && (
          <div className="chat-error-card" role="alert">
            <span>{turn.error ?? turnStatus(turn.status) ?? tr("agent.failed")}</span>
            {turn.user && (
              <button
                type="button"
                className="pill-btn compact"
                disabled={!canRetry}
                onClick={() => onRetry(turn)}
              >
                <RotateCcw size={12} />
                <span>{tr("common.retry")}</span>
              </button>
            )}
          </div>
        )}

        {!active && (turn.lifecycle === "cancelled" || turn.lifecycle === "disconnected") && (
          <div className="chat-interrupted-note">{turnStatus(turn.status) ?? tr("agent.interrupted")}</div>
        )}
      </div>

      <div className="chat-turn-footer">
        {!active && answer && (
          <div className="agent-run-actions">
            <button
              className="icon-btn agent-copy-response"
              type="button"
              aria-label={tr("agent.copyReply")}
              title={tr("agent.copyReply")}
              onClick={async () => {
                try {
                  await navigator.clipboard.writeText(answer);
                  setCopyStatus("copied");
                  window.setTimeout(() => setCopyStatus(undefined), 1600);
                } catch {
                  setCopyStatus("failed");
                }
              }}
            >
              {copyStatus === "copied" ? <Check size={13.5} /> : <Copy size={13.5} />}
            </button>
            <span role="status" className={copyStatus === "failed" ? "agent-tool-note" : "agent-sr-only"}>
              {copyStatus === "copied" ? tr("agent.copiedReply") : copyStatus === "failed" ? tr("common.clipboardError") : ""}
            </span>
          </div>
        )}
      </div>
    </article>
  );
});

function focusComposer() {
  window.dispatchEvent(new CustomEvent("humhum:composer-focus"));
}

const SessionPickerPopover = memo(function SessionPickerPopover({
  activeId,
  projectId,
  runSessionId,
  onSelect,
  onCreate,
  onClose,
}: {
  activeId: string | null;
  projectId: string | null;
  runSessionId: string | null;
  onSelect: (id: string) => void;
  onCreate: () => void;
  onClose: () => void;
}) {
  useLocale();
  const sessions = useAgentStore((s) => s.sessions);
  const projectSessions = useMemo(
    () =>
      sessions
        .filter((item) => Boolean(projectId && item.projectId === projectId) && !item.archived)
        .sort((a, b) => (b.lastActivityAt ?? b.createdAt ?? 0) - (a.lastActivityAt ?? a.createdAt ?? 0)),
    [sessions, projectId]
  );

  return (
    <div className="popover-menu left glass-surface chat-session-picker">
      <button
        type="button"
        className="cmd-item"
        disabled={!projectId}
        onClick={() => {
          onCreate();
          onClose();
          requestAnimationFrame(focusComposer);
        }}
      >
        <SquarePen size={13} />
        <span>{tr("agent.newChat")}</span>
      </button>
      {projectSessions.length > 0 && <div className="chat-picker-divider" />}
      <div className="chat-picker-list">
        {projectSessions.map((item) => (
          <button
            key={item.id}
            type="button"
            className={`cmd-item${item.id === activeId ? " active" : ""}`}
            onContextMenu={e => openMenu(e, sessionGroups(item.id, () => { onSelect(item.id); onClose(); }))}
            onClick={() => {
              onSelect(item.id);
              onClose();
            }}
          >
            {runSessionId === item.id ? (
              <span className="sess-running-dot" />
            ) : (
              <MessageSquare size={12.5} className="ui-shrink-0 ui-opacity-70" />
            )}
            <span className="ui-flex-1 ui-truncate">
              {item.title}
            </span>
            {item.id === activeId && <Check size={12.5} className="ui-shrink-0" />}
          </button>
        ))}
      </div>
    </div>
  );
});

const AgentHeader = memo(function AgentHeader({ isSplitMode }: { isSplitMode: boolean }) {
  useLocale();
  const {
    activeId,
    sessionTitle,
    sessionArchived,
    sessionProjectId,
    turnCount,
    runSessionId,
    compactNext,
    createSession,
    selectSession,
    archiveSession,
    setCompact,
  } = useAgentStore(
    useShallow((s) => {
      const session = s.sessions.find((item) => item.id === s.activeId);
      return {
        activeId: s.activeId,
        sessionTitle: session?.title ?? null,
        sessionArchived: session?.archived ?? false,
        sessionProjectId: session?.projectId ?? null,
        turnCount: session?.turns.length ?? 0,
        runSessionId: s.run?.sessionId ?? null,
        compactNext: s.compactNext,
        createSession: s.createSession,
        selectSession: s.selectSession,
        archiveSession: s.archiveSession,
        setCompact: s.setCompact,
      };
    })
  );

  const { projectId, projectVersion, activeBranch, revision } = useProjectStore(
    useShallow((s) => ({
      projectId: s.project?.id ?? null,
      projectVersion: s.projectVersion,
      activeBranch: s.activeBranch,
      revision: s.revision,
    }))
  );

  const [pickerOpen, setPickerOpen] = useState(false);
  const [proposalsOpen, setProposalsOpen] = useState(false);
  const [menuStatus, setMenuStatus] = useMessage();
  const more = useRef<HTMLDetailsElement>(null);
  const pickerRef = useRef<HTMLDivElement>(null);
  const proposalsRef = useRef<HTMLDivElement>(null);

  const writable = activeId
    ? canUseSession({ archived: sessionArchived, projectId: sessionProjectId }, projectId ?? undefined)
    : Boolean(projectId);

  useEffect(() => {
    if (more.current) more.current.open = false;
    setMenuStatus("");
    setPickerOpen(false);
  }, [activeId]);

  useEffect(() => {
    if (!pickerOpen && !proposalsOpen) return;
    const onPointerDown = (event: PointerEvent) => {
      const target = event.target as Node;
      if (pickerOpen && !pickerRef.current?.contains(target)) setPickerOpen(false);
      if (proposalsOpen && !proposalsRef.current?.contains(target)) setProposalsOpen(false);
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        setPickerOpen(false);
        setProposalsOpen(false);
      }
    };
    window.addEventListener("pointerdown", onPointerDown);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("pointerdown", onPointerDown);
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [pickerOpen, proposalsOpen]);

  useEffect(() => {
    if (!menuStatus) return;
    const timer = window.setTimeout(() => setMenuStatus(""), 2000);
    return () => window.clearTimeout(timer);
  }, [menuStatus]);

  return (
    <>
      <header className="agent-card-head" onContextMenu={e => openMenu(e, [
        [item(Minimize2, tr("agent.compressNext"), () => setCompact(!compactNext), {
          checked: compactNext, disabled: !writable || !!runSessionId || turnCount < 2,
        })],
        ...sessionGroups(activeId),
      ])}>
        <div className={isSplitMode ? "agent-head-inner split" : "agent-head-inner"}>
          <div className="ui-row ui-min-w-0">
            <span className="ui-text-accent ui-row-tight ui-shrink-0">
              <Sparkles size={15} />
            </span>

            {isSplitMode ? (
              <div className="popover-anchor ui-min-w-0" ref={pickerRef}>
                <button
                  type="button"
                  className="chat-session-trigger"
                  aria-expanded={pickerOpen}
                  onClick={() => setPickerOpen((open) => !open)}
                  title={tr("agent.switchChat")}
                >
                  <span className="chat-session-trigger-title">{sessionTitle ?? tr("agent.newSession")}</span>
                  <ChevronDown size={13} className="ui-shrink-0 ui-opacity-70" />
                </button>
                {pickerOpen && (
                  <SessionPickerPopover
                    activeId={activeId}
                    projectId={projectId}
                    runSessionId={runSessionId}
                    onSelect={selectSession}
                    onCreate={createSession}
                    onClose={() => setPickerOpen(false)}
                  />
                )}
              </div>
            ) : (
              <span className="ui-fw-semi ui-fs-md ui-truncate">
                {sessionTitle ?? tr("agent.newSession")}
              </span>
            )}
          </div>

          <div className="ui-row-tight ui-shrink-0">
            <span className="badge mono" title={tr("agent.sync")}>
              {activeBranch} · r{revision}
            </span>

            {projectVersion && <PersonalTools version={projectVersion}/>}
            {projectId && (
              <div className="popover-anchor" ref={proposalsRef}>
                <button
                  type="button"
                  className={`icon-btn compact${proposalsOpen ? " active" : ""}`}
                  title={tr("agent.proposals")}
                  aria-expanded={proposalsOpen}
                  onClick={() => setProposalsOpen((open) => !open)}
                >
                  <Inbox size={13.5} />
                </button>
                {proposalsOpen && (
                  <div className="popover-menu right glass-surface chat-proposals-popover">
                    <SavedProposals key={projectVersion?.session_id ?? projectId} version={projectVersion} />
                  </div>
                )}
              </div>
            )}

            <button
              type="button"
              className={`icon-btn compact${compactNext ? " active" : ""}`}
              title={tr("agent.compressNext")}
              aria-label={tr("agent.compressNext")}
              aria-pressed={compactNext}
              disabled={!writable || Boolean(runSessionId) || turnCount < 2}
              onClick={() => setCompact(!compactNext)}
            >
              <Minimize2 size={13.5} />
            </button>
            <button
              type="button"
              className="icon-btn compact"
              title={tr("agent.newChat")}
              disabled={!projectId}
              onClick={() => {
                createSession();
                requestAnimationFrame(focusComposer);
              }}
            >
              <CirclePlus size={14} />
            </button>
            <details
              className="agent-more"
              ref={more}
              onBlur={(event) => {
                if (!event.currentTarget.contains(event.relatedTarget)) event.currentTarget.open = false;
              }}
              onKeyDown={(event) => {
                if (event.key === "Escape" && !event.nativeEvent.isComposing && event.nativeEvent.keyCode !== 229) {
                  event.preventDefault();
                  event.stopPropagation();
                  event.currentTarget.open = false;
                  event.currentTarget.querySelector("summary")?.focus();
                }
              }}
            >
              <summary className="icon-btn agent-more-trigger" aria-label={tr("agent.more")} title={tr("agent.more")}>
                <Ellipsis size={16} />
              </summary>
              <div className="agent-more-menu glass-surface">
                <button
                  className="cmd-item"
                  type="button"
                  disabled={!activeId}
                  onClick={async () => {
                    if (!activeId) return;
                    try {
                      await navigator.clipboard.writeText(activeId);
                      setMenuStatus(() => tr("agent.copiedId"));
                    } catch {
                      setMenuStatus(() => tr("common.clipboardError"));
                    }
                    if (more.current) {
                      more.current.open = false;
                      more.current.querySelector("summary")?.focus();
                    }
                  }}
                >
                  <Copy size={14} />
                  <span>{tr("agent.copyId")}</span>
                </button>
                {activeId && (
                  <button
                    className="cmd-item"
                    type="button"
                    onClick={() => {
                      archiveSession(activeId);
                      if (more.current) more.current.open = false;
                    }}
                  >
                    {sessionArchived ? <ArchiveRestore size={14} /> : <Archive size={14} />}
                    <span>{sessionArchived ? tr("agent.restoreCurrent") : tr("agent.archiveCurrent")}</span>
                  </button>
                )}
              </div>
            </details>
          </div>
        </div>
      </header>
      {menuStatus && (
        <div className="agent-menu-status" role="status">
          {menuStatus}
        </div>
      )}
    </>
  );
});

function useComposerReferences(writable: boolean) {
  const { settings, focused, activePins, excludedReferences } = useAgentStore(
    useShallow((s) => {
      const source = s.sessions.find((item) => item.id === s.activeId) ?? s.draftMeta;
      return { settings: s.settings, focused: s.focused, activePins: source.pins, excludedReferences: source.excludedReferences };
    })
  );
  const { project, activeBranch, revision, selectedTrackId, selectedClipId } = useProjectStore(
    useShallow((s) => ({
      project: s.project,
      activeBranch: s.activeBranch,
      revision: s.revision,
      selectedTrackId: s.selectedTrackId,
      selectedClipId: s.selectedClipId,
    }))
  );
  const visibleTrayRefs = useMemo(
    () => writable
      ? activeReferences(
          { settings, focused },
          { pins: activePins, excludedReferences },
          selectionReferences(),
          project,
          activeBranch
        ).filter((ref) => ref.kind !== "branch")
      : [],
    [writable, settings, focused, activePins, excludedReferences, project, activeBranch, revision, selectedTrackId, selectedClipId]
  );
  return { activePins, visibleTrayRefs };
}

const starterIcons = {
  song: Sparkles, melody: Music, chords: Piano, drums: Drum,
  structure: ListMusic, range: Layers, clip: Music, track: AudioLines,
  layers: Layers, masking: AudioWaveform, mix: SlidersHorizontal,
};

function ChatStarters() {
  useLocale();
  const empty = useProjectStore((s) => s.trackIds.length === 0);
  const { visibleTrayRefs } = useComposerReferences(true);

  function fill(prompt: string) {
    const state = useAgentStore.getState();
    const key = sessionDraftKey(state.activeId);
    state.setDraft(key, appendStarter(state.drafts[key] ?? "", prompt));
    requestAnimationFrame(focusComposer);
  }

  return (
    <div className="chat-starters">
      {starterPrompts(empty, visibleTrayRefs).map(({ id, label, prompt }) => {
        const Icon = starterIcons[id];
        return (
          <button key={id} type="button" className="chat-starter" title={prompt} onClick={() => fill(prompt)}
            onContextMenu={e => openMenu(e, [[item(Pencil, tr("agent.editPrompt"), () => fill(prompt)),
              item(Copy, tr("agent.copyPrompt"), () => copyText(prompt))]])}>
            <Icon size={16} aria-hidden="true" />
            <span>{label}</span>
            <ArrowUpRight size={15} aria-hidden="true" />
          </button>
        );
      })}
    </div>
  );
}

const ChatTranscript = memo(function ChatTranscript({
  scroll,
  isSplitMode,
}: {
  scroll: ReturnType<typeof useConversationScroll>;
  isSplitMode: boolean;
}) {
  useLocale();
  const {
    activeId,
    turns,
    sessionArchived,
    sessionProjectId,
    sessionChatModel,
    runId,
    runCancelRequested,
    view,
  } = useAgentStore(
    useShallow((s) => {
      const session = s.sessions.find((item) => item.id === s.activeId);
      return {
        activeId: s.activeId,
        turns: session?.turns,
        sessionArchived: session?.archived ?? false,
        sessionProjectId: session?.projectId ?? null,
        sessionChatModel: session?.chatModel ?? s.draftMeta.chatModel,
        runId: s.run?.id ?? null,
        runCancelRequested: s.run?.cancelRequested ?? false,
        view: s.settings,
      };
    })
  );

  const { projectId, projectVersion } = useProjectStore(
    useShallow((s) => ({
      projectId: s.project?.id,
      projectVersion: s.projectVersion,
    }))
  );

  const selectedModel = sessionChatModel ?? view?.settings.bindings.chat;
  const provider = view?.settings.providers.find(p=>p.id===selectedModel?.providerId);
  const connectedCredential = view?.settings.bindings.chat && provider && (provider.custom?.requiresKey === false || view.credentials[provider.id]);
  const writable = activeId
    ? canUseSession({ archived: sessionArchived, projectId: sessionProjectId }, projectId)
    : Boolean(projectId);

  const handleFillPrompt = useCallback((text: string) => {
    const st = useAgentStore.getState();
    st.setDraft(sessionDraftKey(st.activeId), text);
    requestAnimationFrame(focusComposer);
  }, []);

  const [feedbackError, reportFeedbackError] = useMessage();
  const feedbackRun = useAgentStore(s => s.run?.ready && s.run.sessionId === s.activeId ? s.run.id : null);
  const last = turns?.at(-1);
  const sentFeedback = last?.candidateFeedback && last.id === feedbackRun ? last.id : null;
  useEffect(() => {
    if (sentFeedback) scroll.followLatest();
  }, [sentFeedback, scroll.followLatest]);

  const handleRetry = useCallback(
    (turn: Turn) => {
      const st = useAgentStore.getState();
      const pid = useProjectStore.getState().project?.id;
      const curSession = st.sessions.find((item) => item.id === st.activeId);
      const canSend = st.activeId ? canUseSession(curSession, pid) : Boolean(pid);
      if (!canSend || st.run) return;
      scroll.followLatest();
      reportFeedbackError();
      if (turn.candidateFeedback) {
        void st.sendFeedback(turn.user, turn.candidateFeedback).catch(error => {
          reportFeedbackError(() => tr("audition.feedbackFailed") + " · " + String(error));
        });
      } else void st.send(turn.user);
    },
    [scroll, reportFeedbackError]
  );

  return (
    <div className="agent-transcript">
      <div
        className="agent-scroll"
        aria-label={tr("agent.messages")}
        role="region"
        tabIndex={0}
        data-following={scroll.following}
        data-empty={!turns?.length}
        ref={scroll.viewport}
        onContextMenu={e => openMenu(e, [
          [newChat(), item(ArrowDown, tr("agent.latest"), scroll.followLatest, { disabled: !turns?.length })],
          [!!activeId && item(Copy, tr("agent.copyId"), () => copyText(activeId))],
        ])}
        onScroll={scroll.onScroll}
        onWheelCapture={(event) => {
          if (event.deltaY < 0 && !event.ctrlKey) scroll.pause();
        }}
        onKeyDown={(event) => {
          if (event.target === event.currentTarget && ["ArrowUp", "PageUp", "Home"].includes(event.key)) {
            scroll.pause();
          }
        }}
      >
        <div className="agent-editorial-col" ref={scroll.content}>
          {!turns?.length && (
            <div className="chat-empty-state">
              <strong>{tr("agent.title")}</strong>
              <p>{connectedCredential ? tr("agent.hint") : tr("agent.setup")}</p>
              {connectedCredential && writable && <ChatStarters />}
            </div>
          )}

          {turns?.map((turn) => (
            <TurnArticle
              key={turn.id}
              turn={turn}
              active={runId === turn.id}
              stopping={runId === turn.id && runCancelRequested}
              projectVersion={projectVersion}
              onFillPrompt={handleFillPrompt}
              onRetry={handleRetry}
              canRetry={writable && !runId}
            />
          ))}
          {feedbackError && <p role="alert">{feedbackError}</p>}
        </div>
      </div>
      {!isSplitMode && !!turns?.length && (
        <TurnFisheyeRail turns={turns} runId={runId} scroll={scroll} />
      )}
      {!!turns?.length && !scroll.following && (
        <button
          className="pill-btn agent-scroll-latest"
          type="button"
          onClick={() => {
            scroll.followLatest();
            scroll.viewport.current?.focus({ preventScroll: true });
          }}
        >
          <ArrowDown size={13} />
          <span>{tr("agent.latest")}</span>
        </button>
      )}
    </div>
  );
});

const AgentComposer = memo(function AgentComposer({
  scroll,
}: {
  scroll: ReturnType<typeof useConversationScroll>;
}) {
  useLocale();
  const {
    activeId,
    sessionId,
    sessionArchived,
    sessionProjectId,
    sessionProjectName,
    sessionApproval,
    sessionChatModel,
    sessionReasoning,
    runningPersistent,
    draftMeta,
    hasRun,
    cancelRequested,
    settings,
    compactNext,
    draft,
    attachments,
    createSession,
    archiveSession,
    setDraft,
    setAttachments,
    pinReference,
    togglePin,
    removeReference,
    setApproval,
    harnessMode, runningMode, setMode,
    setChatModel,
    setReasoning,
    send,
    cancel,
  } = useAgentStore(
    useShallow((s) => {
      const session = s.sessions.find((item) => item.id === s.activeId);
      const key = sessionDraftKey(session?.id ?? null);
      return {
        activeId: s.activeId,
        sessionId: session?.id ?? null,
        sessionArchived: session?.archived ?? false,
        sessionProjectId: session?.projectId ?? null,
        sessionProjectName: session?.projectName,
        sessionApproval: session?.approval,
        sessionChatModel: session?.chatModel,
        sessionReasoning: session?.reasoning,
        runningPersistent: s.run?.sessionId === session?.id && session?.turns.at(-1)?.effort === "persistent",
        draftMeta: s.draftMeta,
        hasRun: Boolean(s.run),
        cancelRequested: s.run?.cancelRequested ?? false,
        settings: s.settings,
        compactNext: s.compactNext,
        draft: s.drafts[key] ?? "",
        attachments: s.attachmentDrafts[key] ?? EMPTY_ATTACHMENTS,
        createSession: s.createSession,
        archiveSession: s.archiveSession,
        setDraft: s.setDraft,
        setAttachments: s.setAttachments,
        pinReference: s.pinReference,
        togglePin: s.togglePin,
        removeReference: s.removeReference,
        setApproval: s.setApproval,
        runningMode: s.run && s.run.sessionId === session?.id ? s.run.mode : undefined,
        harnessMode: session ? session.mode ?? defaultExecution() : s.draftMeta.mode ?? defaultExecution(s.settings?.settings.behavior),
        setMode: s.setMode,
        setChatModel: s.setChatModel,
        setReasoning: s.setReasoning,
        send: s.send,
        cancel: s.cancel,
      };
    })
  );

  const {
    projectId,
    trackIds,
    trackMetaById,
    sections,
  } = useProjectStore(
    useShallow((s) => ({
      projectId: s.project?.id,
      trackIds: s.trackIds,
      trackMetaById: s.trackMetaById,
      sections: s.globalContext?.sections,
    }))
  );

  const mentionListId = useId();
  const [authorization, setAuthorization] = useState<{ key: string; mode: ApprovalMode }>();
  const [caret, setCaret] = useState<number>();
  const [highlight, setHighlight] = useState(0);
  const [dismissed, setDismissed] = useState<string>();
  const keymap = useKeymap();
  const editor = useRef<HTMLTextAreaElement>(null);
  const imageInput = useRef<HTMLInputElement>(null);
  const attachmentBusy = useRef(false);
  const [imageError, setImageError] = useMessage();
  const [addingImages, setAddingImages] = useState(false);
  const [dragging, setDragging] = useState(false);

  const draftKey = sessionDraftKey(sessionId);
  const authorize = authorization?.key === draftKey ? authorization.mode : undefined;
  const writable = sessionId
    ? canUseSession({ archived: sessionArchived, projectId: sessionProjectId }, projectId)
    : Boolean(projectId);

  const { activePins, visibleTrayRefs } = useComposerReferences(writable);
  const config = settings?.settings;
  const binding = config?.bindings.chat;
  const selectedModel = (sessionId ? sessionChatModel : draftMeta.chatModel) ?? binding;
  const available = config && binding ? candidates(config, "chat") : [];
  const current = available.find(m => modelKey(m.id) === modelKey(selectedModel));
  const canPersist = !!current && supportsPersistent(current, config?.providers.find(p => p.id === current.id.providerId)?.source);
  const [persistentKey, setPersistentKey] = useState<string>();
  const target = canPersist ? JSON.stringify([draftKey, modelKey(selectedModel)]) : undefined;
  const persistent = !!target && persistentKey === target;
  useEffect(() => setPersistentKey(undefined), [target]);

  const mention = writable && draft !== dismissed && caret !== undefined ? mentionQuery(draft, caret) : undefined;
  const choices = (
    mention
      ? [
          ...trackIds.map((id) => ({
            kind: "track" as const,
            id,
            label: trackMetaById[id]?.name ?? id,
            track_id: id,
          })),
          ...(sections ?? []).map((section) => ({
            kind: "section" as const,
            id: section.id,
            label: section.name,
            start_beat: section.start_beat,
            end_beat: section.start_beat + section.duration_beats,
          })),
        ]
      : []
  ).filter((item) =>
    `${item.label} ${item.kind === "track" ? tr("common.track") : tr("common.section")}`.toLowerCase().includes(mention?.query ?? "")
  );
  const selectedChoice = Math.min(highlight, choices.length - 1);

  useEffect(() => {
    setAuthorization(undefined);
    setCaret(undefined);
    setDismissed(undefined);
    setHighlight(0);
    setImageError(undefined);
    setDragging(false);
  }, [activeId]);

  useEffect(() => {
    const onFocusComposer = () => editor.current?.focus();
    window.addEventListener("humhum:composer-focus", onFocusComposer);
    return () => window.removeEventListener("humhum:composer-focus", onFocusComposer);
  }, []);

  const submit = useCallback(() => {
    if (!current || !writable || (!draft.trim() && !attachments.length) || hasRun || attachmentBusy.current) return;
    scroll.followLatest();
    void send(draft.trim(), persistent ? current.id : undefined);
    setPersistentKey(undefined);
    setDraft(draftKey, "");
    setCaret(undefined);
    setDismissed(undefined);
  }, [current, persistent, writable, draft, attachments.length, hasRun, scroll, send, setDraft, draftKey]);

  async function attachFiles(files: File[]) {
    if (!writable || hasRun || attachmentBusy.current || !files.length) return;
    if (files.length + attachments.length > 4) {
      setImageError(() => tr("agent.attachmentsLimit"));
      return;
    }
    attachmentBusy.current = true;
    setAddingImages(true);
    setImageError(undefined);
    try {
      const added = [];
      const instance = useAgentStore.getState().activeProjectSessionId;
      if (!instance) throw new Error(tr("common.openFirst"));
      for (const file of files) added.push(await stageAttachment(file, instance));
      if (useAgentStore.getState().activeProjectSessionId !== instance) return;
      const current = useAgentStore.getState().attachmentDrafts[draftKey] ?? [];
      setAttachments(draftKey, [...current, ...added]);
    } catch (error) {
      setImageError(String(error));
    } finally {
      attachmentBusy.current = false;
      setAddingImages(false);
    }
  }

  function pickReference(reference: AgentReference) {
    if (!mention) return;
    pinReference(reference);
    setDraft(draftKey, draft.slice(0, mention.start) + draft.slice(mention.end));
    setCaret(undefined);
    requestAnimationFrame(() => {
      editor.current?.focus();
      editor.current?.setSelectionRange(mention.start, mention.start);
    });
  }

  const currentApproval = sessionId ? sessionApproval ?? "proposal" : draftMeta.approval;

  const composerActions = () => [
    [
      item(Paperclip, tr("agent.attach"), () => imageInput.current?.click(), { disabled: !writable || hasRun || addingImages }),
      item(Pin, tr("agent.reference"), () => {
        const input = editor.current;
        if (!input) return;
        input.focus();
        document.execCommand("insertText", false, "@");
      }, { disabled: !writable }),
    ],
    [!!draft && item(Copy, tr("agent.copyPrompt"), () => copyText(draft))],
  ];

  return (
    <div className="composer-dock">
      <div className="composer-glow-overlay" aria-hidden="true" />
      <div className="composer-top-refraction" aria-hidden="true" />
      {(compactNext || visibleTrayRefs.length > 0) && (
        <div
          className="ctx-tray"
          role="region"
          aria-label={tr("agent.references")}
          title={withActionHints(keymap, tr("agent.references"), "agent.pin")}
          tabIndex={0}
          onWheel={(event) => {
            if (Math.abs(event.deltaY) > Math.abs(event.deltaX)) {
              event.currentTarget.scrollLeft += event.deltaY;
            }
          }}
        >
          {compactNext && (
            <span className="ctx-chip pinned">
              <span className="ctx-chip-kind">{tr("agent.policy")}</span>
              <span>{tr("agent.compress")}</span>
            </span>
          )}
          {visibleTrayRefs.map((ref) => {
            const isPinned = activePins?.some((item) => referenceKey(item) === referenceKey(ref)) ?? false;
            return (
              <span
                className={`ctx-chip ${isPinned ? "pinned" : ""}`}
                data-unavailable={ref.available === false}
                key={referenceKey(ref)}
                title={ref.label}
                onContextMenu={e => openMenu(e, referenceGroups(ref, isPinned))}
              >
                <span className="ctx-chip-kind">
                  {ref.kind === "track"
                    ? tr("common.track")
                    : ref.kind === "clip"
                      ? tr("common.clip")
                      : ref.kind === "note"
                        ? tr("common.note")
                        : ref.kind === "range"
                          ? tr("common.range")
                          : ref.kind === "section"
                            ? tr("common.section")
                            : ref.kind === "chord"
                              ? tr("common.chord")
                              : ref.kind === "effect"
                                ? tr("common.effect")
                                : ref.kind === "masking"
                                  ? tr("common.conflict")
                                  : ref.kind === "expression"
                                    ? tr("common.expression")
                                    : tr("common.reference")}
                </span>
                <span className="ctx-chip-label">
                  {ref.label}
                  {ref.available === false ? tr("agent.unavailable") : ""}
                </span>
                <button
                  type="button"
                  className="ctx-chip-btn"
                  title={tr("agent.pin", { label: ref.label })}
                  aria-pressed={isPinned}
                  onClick={() => togglePin(ref)}
                >
                  <Pin size={10.5} />
                </button>
                <button
                  type="button"
                  className="ctx-chip-btn"
                  title={tr("agent.remove", { label: ref.label })}
                  onClick={() => removeReference(ref)}
                >
                  <X size={10.5} />
                </button>
              </span>
            );
          })}
        </div>
      )}

      <StatusStrip />
      <div
        className="composer-shell"
        onContextMenu={event => openMenu(event, composerActions())}
        data-dragging={dragging ? "true" : undefined}
        onDragOver={(event) => {
          if (event.dataTransfer.types.includes("Files")) {
            event.preventDefault();
            if (!dragging) setDragging(true);
          }
        }}
        onDragLeave={(event) => {
          if (!event.currentTarget.contains(event.relatedTarget as Node | null)) setDragging(false);
        }}
        onDrop={(event) => {
          setDragging(false);
          if (event.dataTransfer.files.length) {
            event.preventDefault();
            void attachFiles([...event.dataTransfer.files]);
          }
        }}
      >
        {!writable && (
          <div className="studio-notice studio-notice-inline" data-tone="warn">
            <span>
              {!projectId
                ? tr("agent.connecting")
                : sessionArchived
                  ? tr("agent.archivedChat")
                  : sessionProjectName
                    ? tr("agent.otherProject", { name: sessionProjectName })
                    : tr("agent.foreign")}
            </span>
            <div className="ui-row-tight ui-shrink-0">
              {sessionId && sessionArchived && (
                <button type="button" className="pill-btn compact" onClick={() => archiveSession(sessionId)}>
                  {tr("agent.restore")}
                </button>
              )}
              {projectId && (
                <button type="button" className="pill-btn compact active" onClick={createSession}>
                  {tr("agent.create")}
                </button>
              )}
            </div>
          </div>
        )}

        {mention && (
          <div
            className="popover-menu left glass-surface composer-mention-menu"
            id={mentionListId}
            role="listbox"
            aria-label={tr("agent.mention")}
          >
            <div className="composer-mention-title">
              {tr("agent.reference")}
            </div>
            {choices.map((ref, index) => (
              <button
                type="button"
                role="option"
                tabIndex={-1}
                id={`${mentionListId}-${index}`}
                aria-selected={selectedChoice === index}
                key={referenceKey(ref)}
                className={`cmd-item ${selectedChoice === index ? "selected" : ""}`}
                onMouseDown={(event) => event.preventDefault()}
                onPointerMove={() => setHighlight(index)}
                onClick={() => pickReference(ref)}
              >
                <span>
                  {ref.kind === "track" ? tr("common.track") : tr("common.section")} · {ref.label}
                </span>
              </button>
            ))}
            {!choices.length && (
              <div className="studio-empty" role="status">
                {tr("agent.noMatch")}
              </div>
            )}
          </div>
        )}

        {writable && authorize && (
          <div className="studio-notice studio-notice-inline" data-tone="warn">
            <span>
              {authorize === "full"
                ? tr("agent.fullAccessPrompt")
                : tr("agent.sessionAccessPrompt")}
            </span>
            <div className="ui-row-tight ui-shrink-0">
              <button type="button" className="pill-btn compact" onClick={() => setAuthorization(undefined)}>
                {tr("common.cancel")}
              </button>
              <button
                type="button"
                className="pill-btn compact cta"
                onClick={() => {
                  setApproval(authorize);
                  setAuthorization(undefined);
                }}
              >
                {tr("agent.enable")}
              </button>
            </div>
          </div>
        )}

        {sessionId && <SourceTray key={sessionId} disabled={!writable || hasRun} />}
        {attachments.length > 0 && (
          <div className="agent-media-attachments">
            {attachments.map((attachment) => (
              <AttachmentThumbnail
                key={attachment.id}
                attachment={attachment}
                remove={() => {
                  setImageError(undefined);
                  setAttachments(
                    draftKey,
                    attachments.filter((item) => item.id !== attachment.id)
                  );
                }}
              />
            ))}
          </div>
        )}
        {imageError && (
          <div role="alert" className="studio-notice" data-tone="danger">
            {imageError}
          </div>
        )}
        <input
          hidden
          ref={imageInput}
          type="file"
          accept=".png,.jpg,.jpeg,.webp,.pdf,.mid,.midi,.xml,.musicxml,.mxl,.wav,.flac,.mp3,.m4a,.mp4,.mov,.webm,.mkv"
          multiple
          onChange={(event) => {
            void attachFiles(Array.from(event.currentTarget.files ?? []));
            event.currentTarget.value = "";
          }}
        />
        <TextArea
          ref={editor}
          variant="borderless"
          className="composer-textarea"
          data-custom-edit-menu=""
          onContextMenu={event => {
            const input = event.currentTarget;
            const active = () => editor.current === input && sessionDraftKey(useAgentStore.getState().activeId) === draftKey;
            const attach = writable && !hasRun && !addingImages ? attachFiles : undefined;
            openMenu(event, [...textEditGroups(input, attach, active), ...composerActions()]);
          }}
          autoGrow
          maxRowsHeight={150}
          aria-label={tr("agent.sendTo")}
          title={keymap.get("agent.focus")?.keys.length ? withHint(keymap, "agent.focus", tr("shortcuts.focus")) : undefined}
          rows={2}
          value={draft}
          placeholder={tr("agent.placeholder")}
          readOnly={!writable}
          aria-controls={mention ? mentionListId : undefined}
          aria-activedescendant={mention && selectedChoice >= 0 ? `${mentionListId}-${selectedChoice}` : undefined}
          onPaste={(event) => {
            const files = [...event.clipboardData.files];
            if (files.length) {
              event.preventDefault();
              void attachFiles(files);
            }
          }}
          onBlur={() => setCaret(undefined)}
          onSelect={(event) =>
            setCaret(
              event.currentTarget.selectionStart === event.currentTarget.selectionEnd
                ? event.currentTarget.selectionStart
                : undefined
            )
          }
          onChange={(event) => {
            setDraft(draftKey, event.target.value);
            setCaret(event.target.selectionStart);
            setDismissed(undefined);
            setHighlight(0);
          }}
          onKeyDown={(event) => {
            if (event.nativeEvent.isComposing || event.keyCode === 229) return;
            if (mention && event.key === "Escape") {
              event.preventDefault();
              setDismissed(draft);
              return;
            }
            if (mention && choices.length && (event.key === "ArrowDown" || event.key === "ArrowUp")) {
              event.preventDefault();
              const next = (selectedChoice + (event.key === "ArrowDown" ? 1 : choices.length - 1)) % choices.length;
              setHighlight(next);
              document.getElementById(`${mentionListId}-${next}`)?.scrollIntoView({ block: "nearest" });
              return;
            }
            if (event.key === "Enter" && !event.shiftKey) {
              event.preventDefault();
              if (event.repeat) return;
              if (mention && choices[selectedChoice]) pickReference(choices[selectedChoice]);
              else if (mention) setDismissed(draft);
              else submit();
            }
          }}
        />

        <div className="composer-controls-row">
          <div className="composer-controls-left">
            <button
              type="button"
              className="icon-btn compact composer-fixed-ctl"
              aria-label={tr("agent.attach")}
              title={tr("agent.types")}
              disabled={!writable || hasRun || addingImages}
              onClick={() => imageInput.current?.click()}
            >
              <Paperclip size={14} />
            </button>
            <Select
              value={harnessMode}
              label={tr("agent.mode")}
              variant="ghost"
              searchable={false}
              className="composer-fixed-ctl"
              options={executionModes()}
              disabled={!writable}
              onChange={setMode}
            />
            {runningMode && runningMode !== harnessMode && <small role="status">{tr("agent.nextMode", { mode: tr(`agent.${runningMode}`) })}</small>}
            <Select
              value={currentApproval}
              variant="ghost"
              searchable={false}
              className="composer-fixed-ctl"
              options={approvals}
              label={tr("agent.permissions")}
              disabled={!writable || hasRun}
              onChange={(mode) => {
                if (mode === "proposal") setApproval(mode);
                else setAuthorization({ key: draftKey, mode });
              }}
            />
            <ChatModelPicker
              key={draftKey}
              config={config}
              models={available}
              current={current}
              persistent={persistent || runningPersistent}
              onPersistent={canPersist ? enabled => setPersistentKey(enabled ? target : undefined) : undefined}
              reasoning={sessionId ? sessionReasoning : draftMeta.reasoning}
              disabled={!writable || hasRun || !binding}
              onModel={setChatModel}
              onReasoning={setReasoning}
            />
          </div>

          {hasRun ? (
            <button
              type="button"
              className="send-circle-btn danger"
              title={cancelRequested ? tr("agent.stopPending") : withHint(keymap, "agent.stop", tr("agent.stop"))}
              disabled={cancelRequested}
              onClick={() => void cancel()}
            >
              <Square size={12} fill="currentColor" />
            </button>
          ) : (
            <button
              type="button"
              className="send-circle-btn"
              title={tr("agent.send")}
              disabled={!current || !writable || addingImages || (!draft.trim() && !attachments.length)}
              onClick={submit}
            >
              <ArrowUp size={15} />
            </button>
          )}
        </div>
      </div>
    </div>
  );
});

import { engageQuestions, QuestionDock } from "./QuestionDock";
import { ForkButton } from "./ForkButton";
import { TaskProgress } from "./TaskProgress";
import { PersonalTools } from "./PersonalTools";
import { CandidateQuote } from "./CandidateQuote";

export const AgentPanel = memo(function AgentPanel({ width }: { width?: number }) {
  useLocale();
  const activeId = useAgentStore((s) => s.activeId);
  const scroll = useConversationScroll(activeId);
  function onChatInteraction(event: React.SyntheticEvent) {
    if (!(event.target instanceof Element) || event.target.closest(".agent-status-open")) return;
    if (event.target.closest(".agent-transcript, .question-dock, .composer-dock"))
      void engageQuestions();
  }

  return (
    <aside
      className="floating-card card-agent"
      data-domain="agent"
      data-layout={width === undefined ? "full" : "split"}
      style={width === undefined ? undefined : { width: `${width}%` }}
      onClickCapture={onChatInteraction}
      onInput={onChatInteraction}
    >
      <AgentHeader isSplitMode={width !== undefined} />
      <ChatTranscript scroll={scroll} isSplitMode={width !== undefined} />
      <QuestionDock />
      <AgentComposer scroll={scroll} />
    </aside>
  );
});
