# Composition lab

[简体中文](composition-lab.zh-CN.md) · [Docs](../README.md)

In an ordinary project you can edit notes directly. To explore what should survive a later revision, choose an experimental way of organizing music when creating a project. To compare several approaches, create an experiment from the welcome screen or the command center.

## What carries over to the next edit?

Imagine a bass note played slightly ahead of the beat. The harmony changes, but you want to keep the push. Each route gives you a different way to express that intent.

| Route | What the project keeps | One way to handle the bass note |
| --- | --- | --- |
| Score | The notes of this occurrence | Change the pitch and leave the onset and velocity alone. |
| Linked | An explicit relationship to a chord, section or phrase | Bind pitch to the chord bass. Leave timing independent. |
| Procedural | A saved generator, inputs, parameters and seed | Express the early onset in the rule and review the result before rerunning over a manual edit. |
| Layered | A base performance and named edits | Record the timing offset as a relative layer. Try it over a revised base. |
| Merge | A common base, manual changes and a proposed performance | Check which notes correspond and preview conflicting fields before choosing a resolution. |

Each project uses one route at a time. Switching routes in project settings creates a separate project from the current performance. The original retains its history. **Tools** and **Script** describe how the agent acts. They are independent of the route. The intent setting controls how past creative preferences inform a run.

## Try a comparison

1. Start a new experiment from the welcome screen. In the designer, choose **Load local example · No model needed**, then **Create 2 experiment projects** and **Start group**. The script sets the first Keys note's velocity to 57. Verification and rendering follow. This check does not run an agent.
2. For an agent comparison, select **New experiment group**, enter a name and choose **H04**. The task is to change D minor in bar 3 to E augmented while keeping a hand-played bass accent. Use the same model, execution mode and intent setting for Score and Linked. Each run starts in its own project and session.
3. Check the two bass onsets in bar 3. The second should remain 0.04 beats early at MIDI velocity 63. Check the new pitches and the untouched parts separately. Inspect the edits to see whether the agent actually used a link.
4. Select the rendered results for blind listening. Use the same passage and, if appropriate, enable loudness matching. Record your preference before revealing the versions. A tie is useful information.

The six starting scenarios include an ambiguous fill (H03) and open-ended writing tasks (H11 and H20). Track counts and the last note's end time can help spot incomplete output. They cannot establish that a listener recognizes a returning motif. See [how to evaluate a revision](../research/arrangement-evaluation.md).

Experiment records are stored locally. Check which messages, references, tool results and audio you send to external models. Review materials separately before sharing them. Install any external plugins and samples the project needs.

## Resources

[Starting tasks](../../resources/scenarios/first.json) · [Follow-up prompts](../../resources/scenarios/followup.json) · [Instrument profiles](../../resources/profiles/) · [Organization modes](../../crates/humhum-composition/) · [Lab implementation](../../crates/humhum-lab/) · [Read-only research tools](../../scripts/release/research/README.md) · [Storage](../development/STORAGE.md)
