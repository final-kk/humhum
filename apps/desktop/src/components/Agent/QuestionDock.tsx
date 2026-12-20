import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Check, PencilLine, TimerOff } from "lucide-react";
import { currentLocale, tr, useLocale } from "../../i18n/index.ts";
import { useAgentStore, type Trace } from "./agentStore";
import { QuestionAudio, questionAudioId } from "./RenderAudio";
import { fromRenderTool } from "./renderAudioState.ts";
import {
  activeAnswers, answerPayload, openQuestions, questionBatch, questionBatches, questionResponses,
  secondsLeft, timedQuestions, type QuestionBatch, type QuestionDraft,
} from "./questionState.ts";
import "../../styles/question-timeline.css";

function updateDraft(id: string, patch: QuestionDraft) {
  useAgentStore.setState(({ questionDrafts }) => ({
    questionDrafts: { ...questionDrafts, [id]: { ...questionDrafts[id], ...patch } },
  }));
}

function stillPending(runId: string, id: string) {
  const { run, sessions } = useAgentStore.getState();
  if (!run || run.id !== runId || run.cancelRequested) return false;
  const turn = sessions.find(s => s.id === run.sessionId)?.turns.find(t => t.id === runId);
  return !!turn && questionBatches(turn.trace).some(q => q.id === id && q.pending);
}

export async function engageQuestions() {
  const { run, sessions, activeId, questionDrafts } = useAgentStore.getState();
  if (!run || activeId !== run.sessionId || run.cancelRequested) return;
  const turn = sessions.find(s => s.id === activeId)?.turns.find(t => t.id === run.id);
  if (!turn) return;
  const questionIds = timedQuestions(turn.trace, questionDrafts);
  if (!questionIds.length) return;
  for (const id of questionIds) updateDraft(id, { engaging: true, error: undefined });
  try {
    const stopped = await invoke<string[]>("agent_engage_questions", { runId: run.id, questionIds });
    for (const id of questionIds) {
      if (stillPending(run.id, id)) updateDraft(id, { engaging: false, engaged: stopped.includes(id) });
    }
  } catch (e) {
    for (const id of questionIds) {
      if (stillPending(run.id, id)) updateDraft(id, { engaging: false, error: String(e) });
    }
  }
}

function Countdown({ deadline }: { deadline: number }) {
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    const tick = window.setInterval(() => {
      const time = Date.now();
      setNow(time);
      if (time >= deadline) window.clearInterval(tick);
    }, 250);
    return () => window.clearInterval(tick);
  }, [deadline]);
  const seconds = secondsLeft(deadline, now);
  return (
    <>
      <span className="question-clock" role="timer" aria-label={tr("questions.seconds", { seconds })}>
        <svg viewBox="0 0 36 36" aria-hidden>
          <circle cx="18" cy="18" r="15" opacity="0.18" />
          <circle cx="18" cy="18" r="15" pathLength="60" strokeDasharray="60" strokeDashoffset={60 - seconds} />
        </svg>
        {seconds}
      </span>
      <small>{tr(seconds ? "questions.countdown" : "questions.elapsed")}</small>
    </>
  );
}

export function QuestionDock() {
  useLocale();
  const drafts = useAgentStore(s => s.questionDrafts);
  const turn = useAgentStore(s => s.run && !s.run.cancelRequested && s.activeId === s.run.sessionId
    ? s.sessions.find(x => x.id === s.activeId)?.turns.find(t => t.id === s.run?.id) : undefined);
  if (!turn) return null;
  const pending = openQuestions(turn.trace, drafts);
  if (!pending.length) return null;
  return (
    <section className="agent-questions question-dock" aria-label={tr("questions.preference")}>
      {pending.map(batch => <Batch key={batch.id} batch={batch} trace={turn.trace} runId={turn.id} />)}
    </section>
  );
}

type QuestionEvent = { trace: Trace[]; callId: string; active: boolean };

export function QuestionPrompt({ trace, callId, active }: QuestionEvent) {
  useLocale();
  const batch = questionBatch(trace.find(tool => tool.callId === callId));
  if (!batch) return null;
  const { questions, pending } = batch;
  return (
    <div className="question-prompt">
      {questions.map((q, i) => {
        // The pending form already offers playback. Keep an inline player only
        // for recordings that do not have their own card in this turn.
        const id = active && pending ? undefined : questionAudioId(q, trace);
        const playable = id && !trace.some(tool => fromRenderTool(tool)
          .some(receipt => receipt.clips.some(clip => clip.id === id)));
        return (
          <div key={q.id} className="question-top">
            <div className="question-title">
              <span>{questions.length > 1 && (i + 1) + ". "}{q.question}</span>
              {q.range && <small>{tr("questions.range", { start: q.range.start_beat, end: q.range.end_beat })}</small>}
            </div>
            {playable && <div className="question-tools"><QuestionAudio id={id} label={q.question} /></div>}
          </div>
        );
      })}
      {!active && pending && <small className="question-outcome">{tr("questions.unanswered")}</small>}
    </div>
  );
}

export function QuestionReply({ trace, callId }: QuestionEvent) {
  useLocale();
  const batch = questionBatch(trace.find(tool => tool.callId === callId));
  if (!batch || batch.pending) return null;
  const { answers, skipped, missing } = questionResponses(batch);
  const numbers = (values: number[]) => new Intl.ListFormat(currentLocale()).format(values.map(String));
  return (
    <div className="question-reply">
      {answers.length > 0 && (
        <div className="chat-user-row">
          <div className="agent-user-bubble">
            {answers.map(({ number, text }) => (
              <div key={number}>{batch.questions.length > 1 && number + ". "}{text}</div>
            ))}
          </div>
        </div>
      )}
      {batch.timedOut && <small className="question-outcome">{tr("questions.timedOut")}</small>}
      {skipped.length > 0 && <small className="question-outcome">
        {skipped.length === batch.questions.length ? tr("questions.skipped")
          : tr("questions.skippedItems", { numbers: numbers(skipped) })}
      </small>}
      {missing.length > 0 && <small className="question-outcome">
        {missing.length === batch.questions.length ? tr("questions.unanswered")
          : tr("questions.unansweredItems", { numbers: numbers(missing) })}
      </small>}
    </div>
  );
}

function Batch({ batch, trace, runId }: { batch: QuestionBatch; trace: Trace[]; runId: string }) {
  const { id, deadline, questions } = batch;
  const draft = useAgentStore(s => s.questionDrafts[id]);
  const answers = activeAnswers(questions, draft);
  const filled = questions.filter(q => Object.hasOwn(answers, q.id) &&
    (answers[q.id] === null || answers[q.id]?.trim())).length;
  const answer = (key: string, value: string | null) =>
    updateDraft(id, { answers: { ...draft?.answers, [key]: value }, custom: { ...draft?.custom, [key]: false } });

  async function send(skipAll = false) {
    const state = useAgentStore.getState();
    if (!stillPending(runId, id) || state.run?.sessionId !== state.activeId || state.questionDrafts[id]?.submitted) return;
    if (!skipAll && filled !== questions.length) return;
    const payload = answerPayload(questions, skipAll ? {} : answers);
    updateDraft(id, { submitted: true, error: undefined });
    try {
      await invoke("agent_answer_questions", { runId, questionId: id, answers: payload });
    } catch (e) {
      if (stillPending(runId, id)) updateDraft(id, { submitted: false, error: String(e) });
      return;
    }
    useAgentStore.getState().recordAnswer(runId, id, payload);
  }

  return (
    <div className="question-batch">
      <div className="question-heading">
        <strong>{tr("questions.ask")}</strong>
        {deadline == null ? <small>{tr("questions.waiting")}</small>
          : draft?.engaged ? <small><TimerOff size={13} aria-hidden />{tr("questions.engaged")}</small>
          : <Countdown deadline={deadline} />}
      </div>
      <div className="question-list">
        {questions.map(q => {
          const audio = questionAudioId(q, trace);
          const hasOptions = !!q.options?.length;
          const custom = !hasOptions || draft?.custom?.[q.id] === true;
          const value = Object.hasOwn(answers, q.id) ? answers[q.id] : undefined;
          const skip = (
            <button type="button" className="question-skip" aria-pressed={value === null}
              onClick={() => answer(q.id, null)}>{tr("common.skip")}</button>
          );
          return (
            <div className="question-row" key={q.id} role="group" aria-label={q.question}>
              <div className="question-top">
                <div className="question-title">
                  <strong>{q.question}</strong>
                  {q.range && <small>{tr("questions.range", { start: q.range.start_beat, end: q.range.end_beat })}</small>}
                </div>
                {(audio || hasOptions) && (
                  <div className="question-tools">
                    {audio && <QuestionAudio id={audio} label={q.question} />}
                    {hasOptions && (
                      <button type="button" className="question-custom" aria-expanded={custom}
                        onClick={() => updateDraft(id, { custom: { ...draft?.custom, [q.id]: !custom } })}>
                        <PencilLine size={13} aria-hidden />{tr("questions.custom")}
                      </button>
                    )}
                    {hasOptions && questions.length > 1 && skip}
                  </div>
                )}
              </div>
              {hasOptions && (
                <div className="question-options">
                  {q.options?.map((v, i) => {
                    const selected = !custom && value === v;
                    return (
                      <button type="button" key={i} aria-pressed={selected} onClick={() => answer(q.id, v)}>
                        <span className="question-letter" aria-hidden>{String.fromCharCode(65 + i)}</span>
                        <span>{v}</span>
                        {selected && <Check size={15} aria-hidden />}
                      </button>
                    );
                  })}
                </div>
              )}
              {custom && (
                <div className="question-input">
                  <input className="input-box" aria-label={q.question} placeholder={tr("questions.input")} maxLength={2000}
                    autoFocus={hasOptions && custom}
                    value={value ?? ""}
                    onChange={e => updateDraft(id, {
                      custom: { ...draft?.custom, [q.id]: true }, text: { ...draft?.text, [q.id]: e.target.value },
                    })} />
                  {!hasOptions && questions.length > 1 && skip}
                </div>
              )}
            </div>
          );
        })}
      </div>
      {draft?.error && <p role="alert">{draft.error}</p>}
      <div className="question-actions">
        {questions.length > 1 && (
          <small>{tr("questions.progress", { filled, total: questions.length })}</small>
        )}
        <button type="button" onClick={() => void send(true)}>{tr(questions.length > 1 ? "questions.skipAll" : "common.skip")}</button>
        <button type="button" className="question-primary" disabled={filled !== questions.length}
          onClick={() => void send()}>{tr("questions.submit")}</button>
      </div>
    </div>
  );
}
