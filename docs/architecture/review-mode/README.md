# Review mode

[简体中文](README.zh-CN.md) · [Documentation](../../README.md) · [Candidate shortcuts](shortcut-ideas.md)

**Status — Independent design draft for later discussion.** This directory records the problem, possible interactions and existing capabilities. Entry points, layout, bindings and delivery order remain open. The [current desktop shortcut plan](../keyboard-shortcuts.md) excludes this work from implementation and acceptance tests.

**Once an agent has done much of the production work, how can musicians make musical decisions faster?**

A musician may hear something wrong long before they can explain it. Review mode would let them finish the song, mark moments to keep or revisit and return to the right place with the music in context. We could try the same workflow in the arrangement, Copilot and assistant layouts before deciding whether it needs a dedicated workspace.

## Walk through a chorus

1. **Hear the whole song.** The second chorus feels rushed on entry. Flag it for another listen. Mark the bass at the end of the phrase as worth keeping. Playback continues and the player retains focus. The musician can hide the agent’s explanation on the first pass.
2. **Replay the lead-in.** The first marker lands in bar 9. Start playback at bar 8. Preserve the original timestamp and the preceding musical context, and let the listener refine the range. They can record an impression even if they cannot identify the instrument.
3. **Compare the same phrase.** Start with the original and candidate in the full mix. Offer loudness matching and blind listening. When stems or separate renders are available, temporarily isolate or exclude keys and bass. Restore monitoring and focus on exit.
4. **Leave local feedback.** Attach “Keep the bass on the beat, bring the keys in later and preserve the ending” to the marker. Collect comments in the agent draft or edit a note by hand. Preserve the draft text and let the user decide when to send comments or request changes.
5. **Revisit the next version.** Return to affected phrases with the earlier comments visible. Keep each comment attached to its source version and flag affected passages for another listen. After a manual change to the first chorus, the system could suggest a similar passage in the second. Locate and audition it before deciding whether to include it in a candidate.

A newly generated song may have no previous version. Full playback, markers and comments should each work without a comparison.

## What to hear and what to apply

Organize changes by musical position. Several edits to bass and kick in one phrase could share a listening range. Distant edits need separate ranges. List changes to buses, reverb or the whole song separately. Show receipts or history when a location is uncertain. Session receipts only cover recorded operations.

A listening range may span several proposal groups, and a single group may affect several passages. A listener can express a preference for just two beats. If the proposal cannot apply those beats independently, show its actual scope and let the listener request a narrower proposal.

| Action | Meaning | Boundary |
| --- | --- | --- |
| Mark as reviewed | The user checked this passage in a specific version | Playing through it does not automatically mark it reviewed |
| Express a preference | Prefer the original, prefer the candidate or remain undecided | Leave the project unchanged and the phrase unlocked |
| Select proposal groups | Choose which combination of edits to preview | A changed selection needs a matching preview |
| Approve a proposal | Authorize the reviewed groups for submission | Require an explicit action and validate project instance, branch, version and actual steps |

## Existing capabilities and constraints

- [Proposal previews and approval](../../agent/tools.md) already support group selection, refreshed previews and A/B playback. The current proposal player restarts each version at the beginning of its beat range when the tempo map changes or durations differ by more than 10 milliseconds. Switch at the same position only when timing permits. Keep blind audition labels anonymous.
- [Historical playback and temporary monitoring](../../development/studio-ux.md) have different scopes. Compare committed results by rendering snapshots offline without moving HEAD. A script history audition covers up to 128 beats, so distant changes need separate locations. Temporary monitoring affects live playback only. A stereo mix alone cannot solo an individual track.
- A marker should identify the version, position, range and monitoring target heard at the time. Preserve relevant selection references. Drafts, preferences and comments do not trigger model calls. Listening and a generic Enter action never imply approval. Recheck references after project updates and follow the [desktop agent approval rules](../agent-harness.md).

## Questions for the next design session

- Would musicians rather hear the song uninterrupted first or work through a list of changes? How should the two paths share progress?
- How many beats of lead-in help listeners find a marked moment? How should tempo changes, pickups and sustained notes across bars affect the range?
- Which review marks become stale after a phrase edit, bus processing or a global tempo change? How should the interface communicate uncertain impact?
- Would automatic advance interrupt a second listen? How can a musician take over editing at any point?

Use the [second chorus scenario](../../guides/arranging-with-an-agent.md) to compare workflows. Observe time to locate an issue, playback interruptions, missed passages and unintended actions. Listener testing is still pending.

Interaction references include VS Code’s [change review and collected feedback](https://code.visualstudio.com/docs/agents/run/review-code-edits), [inline chat](https://code.visualstudio.com/docs/chat/inline-chat) and [next edit suggestions](https://code.visualstudio.com/docs/editing/ai-powered-suggestions).
