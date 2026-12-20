import { AudioLines, Pause, Play } from "lucide-react";
import { useEffect, useState } from "react";
import { tr, useLocale } from "../../i18n/index.ts";
import type { ProjectVersion } from "../../types/schema";
import { fetchGroup, useCaption } from "./CandidateCard";
import { feedbackParts, type CandidateFeedback } from "./candidateFeedback";
import { isPlayable, type CandidateGroup } from "./candidateState";
import { useCandidatePlayer } from "./useCandidatePlayer";

type Props = { text: string; feedback: CandidateFeedback; version: ProjectVersion };

export function CandidateQuote(props: Props) {
  useLocale();
  const { feedback, version, text } = props;
  const [group, setGroup] = useState<CandidateGroup | null>();
  useEffect(() => {
    let live = true;
    // A regenerated comparison must never replace the exact recording the user quoted.
    fetchGroup(version, feedback.candidate_id).then(groups => {
      if (live) setGroup(groups.find(g => g.id === feedback.candidate_id) ?? null);
    }, () => { if (live) setGroup(null); });
    return () => { live = false; };
  }, [feedback.candidate_id, version.session_id, version.branch]);
  if (!group?.entries[feedback.index]) return <>
    <div className="candidate-quote"><AudioLines size={13}/>
      {tr(group === undefined ? "audition.feedback" : "agent.previewUnavailable")}
    </div>{text}
  </>;
  return <Recording {...props} group={group} />;
}

function Recording({ text, feedback, version, group }: Props & { group: CandidateGroup }) {
  useLocale();
  const player = useCandidatePlayer(group, version.session_id);
  const { span, title } = useCaption(group);
  const label = (index: number) => index === 0
    ? group.parent_name || tr("agent.renderBaseline") : group.entries[index]?.name;
  const target = feedback.index;
  const playing = player.playing && player.selected === target;
  return <>
    <div className="candidate-quote-row">
      <button type="button" className="candidate-quote" disabled={!isPlayable(group.entries[target])}
        onClick={() => player.listen(target)}>
        {playing ? <Pause size={13} /> : <Play size={13} />}
        <span><small>{title} · {span}</small>{label(target)}</span>
      </button>
      {player.playing && !playing &&
        <button type="button" className="candidate-quote-pause" onClick={player.pause}
          aria-label={tr("audio.pause", { label: label(player.selected) })}>
          <Pause size={13}/>{label(player.selected)?.split(/[·｜|]/)[0].trim()}
        </button>}
    </div>
    <div>{feedbackParts(text, feedback).map((part, i) => {
      if (typeof part === "string") return part;
      const time = [Math.floor(part.seconds / 60), Math.floor(part.seconds % 60)]
        .map(value => String(value).padStart(2, "0")).join(":");
      const name = label(part.index);
      const caption = tr("audition.playMark", { name, time });
      return <button type="button" className="candidate-quote-mark" title={caption} key={i}
        aria-label={caption} disabled={!group.entries[part.index] || !isPlayable(group.entries[part.index])}
        onClick={() => void player.playAt(part.index, part.seconds)}>
        <Play size={10}/>{name?.split(/[·｜|]/)[0].trim()} {time}
      </button>;
    })}</div>
    {player.error && <small role="alert">{player.error}</small>}
  </>;
}
