# Revising a chorus with an agent

[简体中文](arranging-with-an-agent.zh-CN.md) · [Docs](../README.md) · [Home](../../README.md) · [First project](first-project.md)

Suppose the second chorus needs more movement, but you like the melody exactly as you played it. Try two passes on the keys and bass. Substitute your own track names and bar numbers below.

## Set up a comparison

1. Open a project with a lead and accompaniment. If you have a single passage, arrange it twice on the timeline. Here the second chorus spans bars 9–16, with separate tracks for lead, keys, bass and drums.
2. Play from bar 8. Notice where the first phrase lands. Create a checkpoint called **Original chorus** so you can audition this version later.
3. Configure a primary reasoning model under **Preferences → Agent & models**. Open the desktop assistant and select **Review proposals**. Type `@` to reference the section or tracks. Check the references in the input box.

When you use an external model, the selected service receives messages, project references and tool results. Model listening can also send audio. You can play and compare both versions locally without configuring a listening model.

## First pass · Name what should stay

> Change only the rhythm of the keys and bass in bars 9–16. Give the second chorus a more syncopated feel. Keep the lead, drums and chords intact. Read the accompaniment first and tell me which accents you plan to move off the beat before proposing the edit.

In **Tools** mode the agent can inspect clips and edit notes with individual calls. In **Script** mode it can use TypeScript to express a pattern such as a variation every two bars. Either works here. An ordinary arrangement project needs no experimental settings.

Check the tracks and bar range in the proposal. If it would rewrite the lead, decline it and explain what to keep. After applying an edit, check the piano roll, including any long notes crossing from bar 8 into bar 9.

## Second pass · Describe what you heard

Alternate between **Original chorus** and the revision. Start both at bar 8. Listen to the full mix first, then the keys and bass on their own. A bass note that anticipates the melody can move the perceived accent even when the lead notes are identical.

Suppose you like the second half, but the downbeat feels rushed. Drag the first bass note back to the beat yourself, then continue the conversation.

> I moved the first bass note of bar 9 back onto the downbeat. Read the clip again and keep my edit. Move just the first syncopated keys hit in bar 9 until after the long melody note. Keep the next seven bars as they are.

If you are unsure which part changed the feel, mute one part and replay the same passage before choosing an edit. If you prefer the original, audition the checkpoint before restoring it.

## Decide what to keep

| Question | Check |
| --- | --- |
| Did anything else change? | Compare the lead, drums, chords and material outside the range. After the second pass, check your hand-edited bass onset too. |
| Can you hear the intended parts? | Play the full mix and check mute, solo and instrument settings. Export a mix or stems when ready. |
| Which version works for you? | Listen at similar levels. Compare the first phrase, the movement in the second half and the transition into the next section. |

[Desktop assistant](../architecture/agent-harness.md) · [Script API](../agent/script.md) · [External MCP clients](../../scripts/release/MCP.md) · [Comparing multiple attempts](../research/arrangement-evaluation.md)
