# Did the revision improve the arrangement?

[简体中文](arrangement-evaluation.zh-CN.md) · [Docs](../README.md) · [Composition lab](../architecture/composition-lab.md) · [Home](../../README.md)

An agent keeps every note of the lead and adds the syncopation you asked for. On playback, the new bass accents make the original phrase hard to recognize. The edit can pass every structural check and you may still prefer the original.

The three comparisons below are proposed studies. **They have no reported listening results or rankings.** The lab can keep a shared starting point, independent runs, stage records and listening feedback. Researchers still need to arrange the groups, control access to information and organize listening sessions.

## Keep three questions separate

| Question | What to record | How to read it |
| --- | --- | --- |
| Did the edit meet the request? | Changes in the target passage, preserved notes and human edits, changes outside the requested area, render completeness | List the conditions you checked. Mark anything else untested. |
| How much effort did it take? | Time from request to the first qualifying render, model turns, tool errors and recovery, usage and human interventions | A turn can contain multiple calls. Distinguish a valid refusal from an editing mistake or a service failure. |
| Would the author keep it? | Who heard which versions, the excerpt, loudness matching, preference and reasons | Allow a tie, rejection of all takes or no listening data. Keep model judgments separate from listener choices. |

For speed comparisons, set the same time limit in advance. Report both the proportion of runs that met the requirements within the limit and how long successful runs took. When the author participates, also identify the first version they would keep. Without a listener, report only the verified project outcomes and execution costs.

## 1. Can the agent pick a take the author likes?

Give the same model the same material in several independent sessions. Save every attempt, including incomplete ones. Mark which versions meet the explicit constraints. Then give the author and the composing model the same set of playable takes to judge independently.

- Hide the creator, generation order and version notes. Shuffle playback order separately. Decide in advance whether to include the original.
- For an audio judgment, confirm that the model received the same excerpts. Label a decision based only on notes as a score-based judgment.
- Record whether the author would keep any take. Where they would, check whether the model chose one of those takes. Report sets with no acceptable take separately.

If the author likes a take that the model overlooks, investigate selection. If the author rejects every take, examine how the agent interpreted the request and what it could express with the available tools.

## 2. Which information helps the model decide?

Use the [second chorus task](../guides/arranging-with-an-agent.md). Keep the model version, initial project, prompt, editable range and budget fixed. Test four inputs in separate runs.

| Group | Notes and project structure | Additional measurements | Original audio |
| --- | --- | --- | --- |
| A | Yes | — | — |
| B | Yes | Yes | — |
| C | Yes | — | Yes |
| D | Yes | Yes | Yes |

Measurements might include onset differences, velocity changes or overlapping passages. In a separate comparison, add a harmonic or stylistic interpretation. Check whether the agent changes an intentional suspension, pickup or late entrance. Keep the original events available and log what the model actually reads. If tools still expose omitted information, the comparison tests the effect of the default presentation only.

Use the same excerpt for blind listening across groups. Include a passage the author wants left alone to see when the model elects to leave it intact. Report each model separately.

## 3. At what point does another pass lose the original idea?

Keep the first draft and give the agent a consistent goal for several revisions. Record the intended change and render a fixed version after each pass. Shuffle the draft and revisions, then listen before revealing their order.

- Which pass first met the explicit requirements? Which would the author keep?
- If a later version sounds worse, can you isolate a part and a beat? Revert only that change and listen again.
- Did the agent notice the problem before receiving feedback? Could it preserve the earlier improvements?

Restoring one edit can help explain this piece. Test the same hypothesis again with material you have not used for tuning.

## Leave a record another person can check

Record the starting revision, prompt, model and tools, organization route, intent setting, information actually used on each pass, failures and retries, excerpts and conclusions. Report the sample size and missing observations. Check permission to share audio and remove personal paths, conversation content and connection details before publishing.

[Experiment workspace](../architecture/composition-lab.md) · [Scenario checks](../../crates/humhum-lab/src/scenarios.rs) · [Reading experiment records](../../scripts/release/research/README.md)
