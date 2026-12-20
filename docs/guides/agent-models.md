# Choose models for the desktop assistant

[简体中文](agent-models.zh-CN.md) · [Docs](../README.md) · [Home](../../README.md) · [Arrange a chorus](arranging-with-an-agent.md)

Start with **Primary reasoning**. A model without audio input can read notes, chords and sections, propose changes, and check local render measurements. You can play the result yourself.

## Connect a model

1. Open **Preferences → Agent & models → Model connections**. Select **Add connection**, give it a name, choose the SDK and connection type, and enter the key or authorize the account as prompted.
2. Select **Sync model catalog**, then **Choose models**. Enable the models you want and select **Save connection**. Syncing alone only updates the catalog.
3. Under **Default models**, select a connection and a model for **Primary reasoning**. Choose any additional roles you need, then **Save defaults**. Each list shows enabled models compatible with that role.
4. Open a project and choose **Review proposals** in the assistant. Try a read-only request first.

> Read the bass and keys in bars 9–10. Which bass notes start before a chord change? Give me the beat positions. Leave the project unchanged.

If a model is missing from a list, check the connection, enabled models and protocol settings. Primary reasoning requires streaming and tool calls. Listening requires native audio input through a supported Responses or Gemini connection. The subscription connection supports primary reasoning only. Model tests contact the selected service and may incur charges.

## What the assistant can hear

Under **Default models → Listening**, **Prefer the main model for listening** is on by default. Select **Save defaults** to apply changes on the next run.

- **When the main model and connection support audio**, `listen` includes selected WAV excerpts in the main model’s next request. You can leave **Listening** unassigned. While that step remains in context, humhum resends the excerpts with later requests in the same run. Each request may incur audio input charges. Audio travels inline over HTTP without the Files API or WebSockets.
- **When the switch is off or audio input is unsupported**, assign a **Listening** model. It receives the question and excerpts in a separate request and returns written observations. For a blind comparison, turn the switch off so the listener won’t see the conversation, even if both roles use the same model.

| Question | What happens |
| --- | --- |
| Did the new bass part raise the peak level? | Ask for `compare_audio` on equal-length excerpts of the original and revision. humhum measures them locally. The primary model can read the numbers without receiving the waveform. |
| Why does the bass sound late in bar 9? | Ask the assistant to use `listen` on bar 9 and check the bass note positions against what it hears. |
| Which take has an abrupt cutoff? | With **Audio evaluation**, `judge_audio` sends ordered samples and questions to a separately assigned Decisions model. Ask for “A only, B only, both or neither” and the returned probabilities. The result leaves both takes unchanged. |

For a comparison, send both takes together and include enough of the tail to hear the release. Check which windows the tool covered. If a window failed, ask to retry it. A model's preference can differ from yours.

**Before sharing audio**, check the selected service and range. Playing the timeline or referencing a clip in chat does not stream the mix. In **Review proposals**, `listen` asks before sending project or rendered audio to either model. Requests containing only session attachments can send the selected excerpts without another prompt. Broader access modes can also skip the listening prompt. External services may receive messages, project references and tool results even when you use only primary reasoning.

## Optional ways to generate audio

- **Music generation** enables `generate_music_clip`. Try “Make a short, airy transition into the chorus, with no drums.” The assistant returns an audio preview. Play it and use the card's insert action if you want it on the timeline. A reference clip or continuation depends on model capabilities. Check whether continuation requires the service to retain the interaction.
- **Speech synthesis** enables `synthesize_speech`. Try “Read ‘One, two, three, four’ quietly as a spoken cue.” The result is a playable speech card. For a sung melody, use a vocal track with notes and lyrics.

These settings apply to the desktop assistant. [External MCP clients](../../scripts/release/MCP.md) manage their own models and context. See [assistant settings and permissions](../agent/tools.md) for details.
