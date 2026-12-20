# humhum desktop assistant

[简体中文](tools.zh-CN.md) · [Documentation](../README.md) · [Home](../../README.md) · [Script API](script.md)

The desktop app starts a TypeScript agent through Tauri. The agent requests project snapshots and tool calls over a private JSON Lines pipe. The host executes operations through the daemon's typed API. Messages, project references and tool results go to the model you select.

[Chat previews](#chat-previews-and-project-handoff) · [Model setup](#connections-and-model-roles) · [Listening](#listening-routes) · [Tools](#tool-catalog-and-scope) · [Batches](#single-edits-and-batches) · [Migration](#tool-migration-and-receipts) · [Versions](#version-graph-and-checkpoints) · [References](#reference-material)

## Arranging and experiments

New projects open in the arrangement workspace. You can opt into an experimental way to organize the music. Changing it under **Project settings → Music organization** captures the current performance, then creates and opens an independent project. The original project and history stay intact.

Create an experiment from the welcome screen or use the command center to start from the current project. The simple design compares two approaches by default. Expand the multi-stage design for other combinations, repeated trials, manual edits or model handoffs. The local example works without a model. Select results in the project list to compare them, run a blind listening session, record research notes or create a follow-up. See [composition workspaces](../architecture/composition-lab.md).

Use the assistant toolbar to manage creative memory and check usage for the current conversation. Agent settings also provide user memory and usage across projects, including outside experiments.

- **Script** is the default. It uses [TypeScript](script.md) to work on the current project. **Tools** expresses each operation through tool arguments. You can switch during a conversation. Both share reviews, receipts, recovery records and history. Choose the model separately.
- **Score** edits the score directly. **Linked** tracks explicit relationships. **Procedural** stores a generator. **Layered** records manual edits as layers. **Merge** reconciles three versions. Use `inspect_composition` to inspect the current approach and `edit_composition` for its supported operations. The desktop agent offers `run_generator` in Procedural projects. Opening or playing a project never runs the generator automatically. Ordinary MIDI editing remains available. Use `bake` to keep the current result and detach the clip from its organizing rules.
- **Off** omits past creative preferences. **Context** loads notes by scope. **Active** also uses feedback on loudness-matched candidates for the current version to suggest a preview or review. Ratings grant no permission to edit. Use an expiring note for a temporary decision. Manage locks separately. Deleting a memory leaves chat messages, operation history and any other copy of that preference intact.
- **Usage** shows actual calls and estimates. Configure rates and a currency or explicitly link a pricing source for the same model. Missing prices give a zero estimate. Unknown usage is flagged separately. Check the provider's bill for actual charges. Ordinary arranging has no per-task budget. Context capacity, request timeouts and test fixture stop conditions are tracked separately.

Track results independently for each approach in the [experiment workspace](../architecture/composition-lab.md). Check that the request is clear before comparing project checks, the run itself, the model's explanation and the author's feedback.

## Chat previews and project handoff

Tools and scripts follow the [numeric write rules](../development/NUMERIC.md). Manual tempo entries retain three decimal places, beat positions and durations nine. Extra digits are truncated toward zero. Omit tempo when editing only notes. `set_global_context.bpm` replaces the entire tempo map with one tempo. Supply the full `tempo_map` when the tempo varies. Inspect adjustments in the preview's `normalized_steps` and each submitted step's `normalization`.

1. Ask for alternatives to a phrase. Click the original or a named version in the reply to loop it. Switching while playing keeps the same position and matches loudness. For a blind comparison, open **More listening options** and choose **Shuffle for blind listening**. No vote is required.
2. To refine B, play B and click **Suggest changes…**. Describe what to keep and what to change. For example, “Keep the rise in B, then follow A's ending and shorten the last note.” You can play A for comparison while B stays selected for revision. **Mark this position** inserts the current recording and time at the cursor. Add several markers, click one to replay it or remove it individually.
3. Click **Send to assistant** or press Enter. Shift+Enter adds a line. Click the quoted version or a marker in chat to listen again. The next set includes B for comparison and accepts more feedback. Your main draft and attachments stay in place. If the assistant is still replying, you can cancel the pending message before that reply finishes.
4. Click **Use this version** to apply the accumulated note changes as one undoable edit. Temporary singer, volume and mute settings stay in the preview. Sound-only versions are for listening. Applying notes preserves unrelated edits. If the notes conflict or you reopen a project, preview the options with the current project first. If the clip or notes were removed, the saved audio remains available. Select a new phrase to continue editing.
5. In **Project & files**, choose **Export project handoff** or **Export handoff with dry stems**. Check the included `README.md` and `manifest.json` for the reference mix, stems, MIDI and DAWproject with a common start, plus instrument dependencies and conversion limits. Compare with the reference mix after replacing plugins or rebuilding routing.

After you apply a version, answer a question about the set, or start a new turn, the original chat card becomes read-only. You can still replay versions, switch between them and listen blind. To request further changes, tell the assistant which version to use and what to change in the chat box.

Right-click selected piano roll notes or a symbolic arrangement clip. **Preview variations** generates alternatives and can replay the latest set. **Assistant edit protection** limits which notes and properties the assistant can edit or locks parts you want to keep. Right-click empty space in the arrangement to manage existing protections. Protections are saved per branch.

Use `create_note_candidates` in Tools or `studio.createNoteCandidates` in Script. Specify project beats and supply one pitch per selected note sorted by onset, pitch and ID. Each version uses the same source commit. The host includes the original and gives it the same temporary mix if all melody versions share one. The card appears automatically in chat without an extra question. To refine a version, call `read_note_candidates` or `studio.readNoteCandidates` with the group UUID or a unique eight-character prefix on this branch. Read current notes again before editing.

Feedback sent from the card starts a preview-only turn. The host provides the chosen take in `audition.target`. Inline labels such as `[mark 1]` refer to the ordered `marks` array, including the recording, elapsed seconds and project beat for each marker. Use the same track, clip and `selection_range`. The host binds `parent` and applies the selected changes in memory before generating alternatives. Supply `pitches` in the selected take's `pitch_order`. Read the full group if the list is incomplete. Entry 0 of the new group plays the previous take. In an ordinary conversation you can pass `parent: {candidate_id, index}` explicitly with the full group UUID and a zero-based entry index. Previews never create or switch project branches.

### Execution rules shared by both modes

- Read existing notes before editing them. Use `patch_notes` for a few fields. Replacing all notes requires a complete read of the same project instance, branch and version. If someone changed the same field, reread it and revise the plan. Check the preview for actual effects and review again if the version changes after approval.
- Group edits that need a single commit in `apply_project_edits`. Retry with the same `operation_id` and content to look up the original receipt. If `replayed` is true, compare the current version with the original commit. When the outcome is uncertain, inspect history and the target before retrying. Never resubmit under a different key. Reuse tracks and instruments already created or loaded.
- `ask_user` accepts 1–12 questions per group with up to four choices per question. Users can enter their own answers or skip a question. Attach a selection or receipt. Use `candidate_id` for a note variation group or `audio_id` for audio from a `render_and_analyze` result in this session. Questions and previews stay where they first appeared in chat. Submitting closes the form and places the reply on the right in submission order. The assistant continues the current task. Send any follow-up through the chat box.
- The assistant pauses when it asks a question. Proposal and session approval have no time limit. Playing audio, switching versions or typing keeps the question open. Answer or skip each item before submitting, or skip the whole group. Only full access has a 60-second countdown. Click or type in the active chat to stop the timer and listen at your own pace. Without interaction, the host reports `unanswered` when the timer expires and the assistant resumes. Answers, skips and timeouts grant no additional permissions.
- Continue long results with `read_tool_result`. In Script use `studio.page({receiptId, view:"printed"})`. Other views are `issues`, `failures`, `windows` and `text`. Pass `nextCursor` to continue. Use `studio.result({receiptId,outcome:true})` for failure details. Editing top-level symbols or line ranges in the script library requires `expectedVersion`. Line numbers start at 1 and include the last line.
- Check units before repeated listening. Scores and renders use project beats, recording excerpts use seconds and phoneme offsets use milliseconds. MIDI velocities are integers from 1 to 127 in both modes. The underlying notes store normalized values. Send an entire comparison group in one request. If an independent window fails, check completed observations and gaps. Keep the same version, question and windows when resuming. Use `transcription` for an unprompted transcription. Auditioning a candidate leaves verification of the current mix outstanding.
- Preflight vocals with `compile_vocal_phrase` or `vocal.compile`. Distinguish repeated lyrics with `words(text, occurrence)`. For effects, choose `appendFx`, `replaceFx`, `updateFx`, `removeFx` or `clearFx` as appropriate.
- Normal sessions track usage without a task-wide step, time or spending limit. Click **Pause after this step**, let in-flight operations finish and use their receipts to resume. Controlled experiments can set separate limits for steps and duration.
- Choose **Start a new chat from this turn** on a completed turn. Keeping the current project leaves HEAD in place. Explicitly creating a branch switches to a branch based on the commit from that turn. The new chat must reread the project and obtain fresh approvals.

## Connections and model roles

Open **Preferences → App settings → Agent & models**. **Agent settings** controls selection syncing and prompt scripts. **Model connections** lets you save connections and default assignments separately.

1. Select **Add connection**, enter a name and choose the AI SDK and connection type. You can add multiple accounts of the same type. **Copy** includes models, order and specifications. Set up keys and subscription authorization separately.
2. Select **Sync model catalog**. In **Choose models**, search, select models and apply your choices. For custom endpoints you can also enter a model ID manually. Syncing only refreshes the catalog. Disabling a saved model preserves its specifications for later use.
3. Click an enabled model's row to adjust reasoning effort, input budget or order, or to test a request. In **Model specs**, select a source connection and a compatible model to copy its parameters. The built-in [model specifications](../../apps/desktop/agent/models.json) record sources and verification dates. You can import or export them independently. Check context limits and supported calls for unfamiliar models.
4. Select **Save connection** to return to the list. Under **Default models**, select a connection and a model for each role, then click **Save defaults**. Only enabled, compatible models appear. After confirmation, deleting a connection or changing capabilities clears any incompatible assignments. You can leave Listening unassigned when native listening is enabled and supported by the main model. You can override primary reasoning and its effort for a particular chat in the message composer.

| AI SDK type | Connection | Request protocol |
|---|---|---|
| openai-response | OpenAI API, ChatGPT subscription | Responses. OpenAI API also supports Speech. |
| openai-compatible | Custom URL | OpenAI-compatible Chat Completions |
| anthropic | Anthropic API | [Messages](https://ai-sdk.dev/providers/ai-sdk-providers/anthropic) |
| google | Google AI Studio | Gemini, Gemini TTS, Gemini Decisions and Lyria |
| deepseek | DeepSeek API | [DeepSeek Chat](https://ai-sdk.dev/providers/ai-sdk-providers/deepseek) |

Official URLs are fixed. All five SDK types support a custom HTTPS URL or HTTP on the local loopback interface, with or without a key. Subscriptions require the official endpoint. Authorization and sign-out take effect immediately. Testing a draft makes a real request to the selected service, may incur a charge and requires confirmation. Saving alone does not run a billable test.

| Role | Requirements |
|---|---|
| Primary reasoning | Responses, Chat Completions, Gemini, Anthropic Messages or DeepSeek Chat with tool calling and streaming text |
| Listening | Gemini audio input or [OpenAI Responses `input_audio`](https://developers.openai.com/api/docs/guides/audio-understanding) |
| Speech synthesis | Gemini TTS or OpenAI Speech |
| Music generation | Lyria Interactions |
| Audio evaluation | Gemini Decisions |

ChatGPT subscription authorization uses the system browser, PKCE, a loopback callback and OIDC signature verification. It requires `chatgpt.tokens.use.direct`. The account catalog shows only visible models. Following the [SIWC limits](https://developers.openai.com/siwc/token-sharing-open-source/preview-limitations), the subscription connection supports only primary reasoning. Once authorized and configured, you can start chatting. **Test Primary reasoning** helps diagnose tool calls and result delivery. Clearing test records leaves the connection usable. Requests use streaming and disable server-side storage. Create a new connection to switch accounts. Refresh and sign-out are independent per connection.

Chat starts with the reasoning effort saved in the model settings. Select the reset icon in the upper right to turn off persistent mode and return the current chat to **Default**, which omits the effort parameter. The slider shows only levels mapped to a string or a numeric Gemini budget (including zero). **Default** has no slider position. A single level appears as a button. With no adjustable levels, the slider is hidden. See [GPT-6.3 Astra](https://developers.openai.com/api/docs/models/gpt-6.3-astra) and [Google Thinking](https://aistudio.google.com/docs/thinking). Output reservation is independent of reasoning effort.

The ∞ control enables [persistent reasoning](https://developers.openai.com/api/docs/guides/persistent-reasoning) for the primary model for this turn only. Usage and costs can increase. The built-in catalog currently enables it only for the explicitly marked OpenAI API GPT-6.3 Astra entry. This mode omits the fixed reasoning level, uses the hosted `clock` tool and sets a `24h` deadline. Follow-up requests after tool calls keep that deadline. The next turn restores the previous effort level. Keep the app running and connected. Closing it stops the work. The control is hidden for [third-party ChatGPT subscription connections](https://developers.openai.com/siwc/token-sharing-open-source/preview-limitations) because support for the required hosted tool remains unconfirmed.

## Settings, permissions and sessions

Connections, role assignments and credentials live under `<app data>/agent/`. The app writes API keys in plain text to `credentials.json` with access restricted to the current user. Ordinary UI views show redacted status. A key is bound to a connection ID, source, protocol and address. Reenter it after changing an endpoint. Model requests disable redirects. Network modes include system, direct, HTTP and SOCKS5 proxy. System mode reads proxy environment variables. On Windows, if none are set, it uses the system's manual proxy and bypass list. Configure an explicit proxy on networks that require PAC.

Configuration exports exclude plain-text API keys and scripts by default. You can opt in to either. Preview an import before confirming full replacement. Imported scripts remain disabled. OAuth sessions stay out of the export. For isolated checks, set `--config-dir` or `HUMHUM_CONFIG_DIR` and specify the target project explicitly. See [storage](../development/STORAGE.md).

In the current project, `agent/sessions/` holds conversations, `agent/attachments/` holds attachments, `agent/audio/` holds generated audio and `agent/tool-results/` holds tool evidence. Branches share sessions. Copies and other projects use separate instances. Automatic approval applies only to the current run. Save As can omit sessions while inserted audio still references project media. Select, paste or drag references into the message composer. Reopen sent attachments in later turns of the same chat. Pin or unpin them under **Session files**.

### Optional generation and evaluation tools

Enable compatible models in **Model connections**, then assign **Music generation** and **Audio evaluation** separately under **Default models**. Choose **None** and save to hide the corresponding tool, script methods and lookup results starting with the next primary model request. You can add, remove or change connections mid-run. A request already sent and its entire batch of tool calls use the settings in effect when sent. Retrying a primary model request reloads the settings. Existing receipts and local audio remain available. Model tests call external services and may cost money.

`synthesize_speech` uses the dedicated text-to-speech model. `generate_music_clip` uses the music generation assignment and returns an audition card. Only you can insert the result from that card. Text-only generation needs just `prompt`. The model's specifications determine whether it accepts one reference clip, produces WAV, stores a server-side version or supports continuation. Replace the sample IDs below with IDs from the current project or a receipt.

```json
{"prompt":"Keep the triple meter and switch to celesta and cello","music":{"reference_id":"@c2","instrumental":true,"wav":true}}
```

- Use a project music asset or audio clip as the reference ID. The desktop app renders the current clip edits offline into an independent reference asset, excluding track and master effects. It copies a selected local WAV or MP3 into the project and leaves the original in place. Removing a reference simply clears the current selection. Instrumental-only input requires user confirmation and excludes singing, humming and speech. A reference cannot guarantee that the entire melody will stay intact.
- The default is `store:false`. Enable `music.store:true` only with explicit permission to retain the interaction for continuation. For example, follow up with `{"prompt":"Keep the opening and rewrite the ending","music":{"continue_from":"@a3","store":true}}`. Pass the original asset or clip ID. The host retrieves its continuation ID. Choose either continuation or uploading a reference. The original connection, model and protocol must match. Each continuation produces a complete new piece and incurs a separate charge. You can create multiple versions from the same earlier version. Expiration, rejection and uncertain outcomes do not trigger automatic resubmission.
- Right-click a timeline clip to generate from its current sound, inspect the original generation details or continue the original cloud version. Moving, splitting, stretching and fading leave the original intact. Replacing the source file clears its generation link. The desktop offers preview, insertion at the cursor or replacement of the source clip. Replacement keeps the clip ID, track position, name and mute status and resets clip edits to use the full new audio. The daemon makes a single undoable commit. A project version change blocks automatic insertion but leaves the candidate in its original project.

`judge_audio` uses a separate Decisions assignment. The [Decisions request format](https://aistudio.google.com/docs/decisions-api#request) accepts text, a single content item or an ordered array of items and multiple questions. Omit `model` or specify the assigned model. For audio, `sample` uses the same IDs and windows as listening. For images, video and PDFs use a `source_id` from the current session. The host checks permissions and materials. Model arguments cannot supply paths, external URLs, raw bytes or keys.

```json
{
  "input":[{"type":"text","text":"A"},{"type":"audio","sample":{"id":"@c1","bars":[1,2]}},{"type":"text","text":"B"},{"type":"audio","sample":{"id":"@a2","start_seconds":0,"end_seconds":4}}],
  "questions":{
    "same_motif":{"type":"noul","instructions":"Do both excerpts start with the same motif?"},
    "tail":{"type":"choice","instructions":"Which excerpt has an abrupt cutoff?","criteria":{"A":"Only A","B":"Only B","other":"Both or neither"}},
    "space":{"type":"score","instructions":"How prominent is the reverb in B?","criteria":["Dry","Some space","Long, obvious reverb"]}
  }
}
```

The primary model supplies question keys, option descriptions and rating levels. The tool returns raw `answers`, probabilities and usage. Try short melodic excerpts, prominent reverb or abrupt cutoffs. Treat complex arrangements, harmony, locating events across a full song and aesthetic rankings with caution. Swap A and B to double-check if needed. Use `listen` for explanations and `compare_audio` for numerical measurements. Evaluation neither picks a winner nor edits the project or triggers generation.

## Prompts and messages

The system prompt starts with a role description, then arrangement guidance and host rules. Edits target bound entities and precise beat ranges. Base analysis on tool evidence, preview changes before writing, follow approval rules and report what the final receipt confirms. Replies default to Markdown. Typed audio chart tools produce data that the interface draws as SVG.

Break long tasks into small batches by phrase, section or track. Check each result before continuing. An agent run has no fixed tool-round limit. If the model output is truncated, the next step asks for smaller calls. DiffSinger voicebanks expose a default language and `supported_languages`. Choose the track language to match the lyrics. For English, look up whole-word phonemes with `check_vocal_pronunciation`, then assign them to lyric syllables. Render receipts count ready, failed and pending phrases.

Audition piano roll cards while transport is stopped. `start` is the absolute starting beat and defaults to the current playhead. Note starts and durations use phrase-local beats. The daemon schedules playback against the project's tempo map without moving the playhead or changing the revision. Click again to stop. Changing project version or starting transport also ends the audition.

Requests begin with the stable system prompt and a tool catalog sorted by name, followed by prior memory, recent complete turns, the current user message and structured project context. The context includes references, beat position and loop state at send time, plus the daemon's current project version, initial tempo and meter, and key. Subsequent steps append updates only when the project version, explicit transport actions or script annotations change. Steps reuse unchanged project context. The interface displays frame-by-frame progress. The model reads current transport state at its next step.

References bind to IDs when sent. They track renames and moves as the project changes. Deleted references become unavailable. After manually switching projects or branches, restart any in-progress request. When the agent calls `branch_switch` as its own step, the host refreshes the current turn for the new branch.

**Review proposals** waits for approval. **Session access** allows regular project commands and listening directly. **Full access** also runs other authorized DAW tools directly. History jumps always ask for confirmation. Approval cards record input, preview, version and execution receipts. A project version change invalidates a pending approval.

Desktop approval cards summarize changes to tracks and clips, notes, vocals, chords, and the mix. Risks such as track deletion and lost lyric bindings are visible immediately. Expand a category to scroll through its details in a fixed-height area. Opening another category closes the previous one. Approval buttons stay outside the scroll area. After changing the selected groups, wait for the counts and risks to update before deciding. Once the review ends, expand the original chat step to revisit the record.

For `listen`, a selection consisting entirely of session attachments or their separated excerpts can be sent directly. For project or rendered audio, **Review proposals** lists clips and ranges for confirmation. The host extracts PCM16 WAV while preserving sample rate and mono or stereo channels. Long audio is split into time-labeled windows according to the request budget. A dedicated listener returns results by batch. See [listening routes](#listening-routes) for where the audio goes.

Pinned references are saved locally with the session. Removing one affects the next submission in that session. Type `@` to search for tracks or sections, use the arrow keys to select one and press Enter to pin it. The running app keeps separate drafts per chat. Opening a project shows its most recently active unarchived conversation or creates one if needed. Restoring a session displays history. Sending a message starts execution. Only the current project's chats load. Restore an archived chat before continuing it.

## Context compression and caching

Choose a 128K, 256K, 512K, maximum available or custom context budget. Model input limits, shared context and output reserved for this step constrain effective input. Planning uses local estimates. Large requests to the official OpenAI Responses API also use the provider's input-count endpoint. The interface shows actual provider-reported usage. Near the budget limit the host compresses complete historical turns, preserving recent text and paired tool calls and receipts. It summarizes prior goals, decisions and tasks and keeps structured entity IDs, operation receipts and revisions. If the summary request fails, local extracts and structured records remain. Long tasks can separately compress completed steps of the current turn. Choose **Compress history next turn** in the agent toolbar to try it. You can still browse the chat history.

### File arguments and receipts

- For exports, supply a filename only. Examples include `export_audio({"path":"Mix.wav","format":"wav24","sample_rate":48000,"stems":true})` and `export_midi({"path":"Demo.mid"})`. DAWproject export uses `destination_path`. The host returns actual project-relative paths such as `exports/20261214-214805-105-a1b2c3d4/Mix.wav`. Look for `stems` on the same receipt and `directory` for a handoff package. Never construct the batch name or supply an absolute path.
- Use `render_and_analyze` for measurements and host-provided audio IDs for listening and proposals. Imports use project-relative paths. With `scope:"import"`, paths are relative to the global import directory. Plugin scanning uses configured search roots. Select plugins by catalog ID or installation ID.
- For standalone MCP, `new_project.directory`, `open_project.file_path`, Save As with `save_project.file_path` and the confirmed DAWproject import destination are relative to the project collection. Omit the target to save in place. Desktop sessions use the project instance assigned by the host. See [storage](../development/STORAGE.md).

The host stores receipts locally in `agent/tool-results/<session ID>`. Summaries include `receipt_id` and structured counts. Use `read_tool_result` with the receipt ID and returned paths to retrieve original results or full failure lists. Use `next_cursor` for subsequent pages or list archives by tool name in the same session.

The host binds ordinary tools to the active project and branch. Known targets allow direct edits to notes, MIDI events and vocals. Commits use the version from the planning step or, for reviewed edits, the approved version. The stable snapshot hash is `committed_version.head_commit`. Runtime synchronization uses `sequence`. Transient model request failures can trigger up to three automatic retries. Tools only execute after a complete model response.

### Model view and diagnostics

The desktop uses short references such as `@t1` and `@c2` within the current session. Pass them unchanged to the corresponding ID fields. The host expands them before calling the tool. New entities in a batch still use `$alias`. The session directory stores the reference table and original receipts. Return page cursors and wait parameters unchanged. Receipt `rows` follow the order in `columns`. The model view can round floating-point numbers for display. Read original values with `read_tool_result`.

- Use `fields` to select top-level fields for project, track, clip and vocal queries. The project overview includes source summaries per track. Use `fields:["source"]` on `get_track` for full details. The default vocal view includes lyrics, synthesis status and vowel offsets. Request `fields:["clip","phrases"]` for a per-note table.
- `read_tool_result` accepts several `paths` at once or one `path` and a set of `fields` for a table. Use JSON Pointer paths from the original receipt. Filter lists with `status:"failed"` to find failures. Reading a receipt creates no recursive archive.
- Use `working_memory` to update individual `goal`, `constraints`, `phase`, `decisions`, `open_issues` and `next` entries. An empty string clears an entry. An empty object retrieves all. Compression preserves recent failures, measurements, listening evidence and receipt IDs.
- Model requests wait up to 240 seconds for the first meaningful increment. Each subsequent increment resets a 120-second idle timer. Expand the turn statistics to see interrupted drafts. Text can continue when context permits. Incomplete tool calls never run. Export per-attempt and per-tool diagnostics from the statistics panel. Use common prefix bytes to compare requests and provider-reported usage to assess cache hits.

### Clips, listening and comparison

A note's `start` counts quarter-note beats from the clip start. Add the clip start to get the project beat. Write notes as `[pitch,start,duration,velocity]` or full objects. Both use MIDI velocity 1–127. This `patch_notes` example lowers MIDI note 60 by an octave for onsets in the clip-local range from beat 0 up to but excluding beat 4. It changes pitch alone.

```json
{"track_id":"@t1","clip_id":"@c2","select":{"pitch":60,"range":{"start":0,"end":4}},"set":{"transpose":-12}}
```

Each `listen` sample can use relative seconds with `start_seconds` and `end_seconds` or just `last_seconds`. For the current project, a track, clip or section, you can also specify absolute project beats with `beats:[start,end]`, excluding the end, or `bars:[first,last]`, starting at 1 and including the final bar. Use seconds for rendered files. Mentioning a time in the question alone does not trim the audio.

`render_and_analyze` uses the same bar convention. Add `review:true` to check the baseline score for duplicate same-pitch onsets on one channel, notes past clip ends and clips without a sound source. For comparisons, specify a range. Use `repeat:true` to render the baseline twice. Each entry in `variants` contains `summary` and `steps` and temporarily changes the mix, sends, effect parameters, automation, notes, expression or MIDI events from the same version. The comparison returns only the master bus with playable audio IDs, loudness, peaks, relative differences and WAV equality against the baseline. Each version retains its original gain. If repeated baseline renders differ, treat small changes as inconclusive. The full result includes `wav_sha256` and `other_telemetry`.

## Tool catalog and scope

The MCP gateway defaults to [Script](../../scripts/release/MCP.md). The first table lists individual tools available with `--mode tools`. MCP clients can use `new_project`, `open_project`, `close_project` and `save_project`. Desktop users perform those operations from the project menu. The desktop agent shares the other base tool names and arguments and adds session tools listed separately below. Availability depends on settings, project state and protocol support.

| MCP category | Tools | When to use them |
| --- | --- | --- |
| Read the active project | `get_project_overview`, `get_track`, `get_clip`, `query_notes` | Inspect the global index, one track, one clip or notes across tracks by beat range. |
| Project structure and transactions | `set_global_context`, `edit_chords`, `add_track`, `edit_constraint`, `edit_arrangement`, `apply_project_edits` | The first five describe content changes. The last groups batchable steps into a single commit and undo. |
| Notes and performance | `write_notes`, `patch_notes`, `replace_notes`, `delete_notes`, `set_expression_curve`, `list_instrument_profiles`, `set_track_profile` | Add, patch, replace or delete notes, edit clip expression, and list or assign performance mappings. |
| Mix and effects | `update_mixer`, `edit_send`, `set_automation_lane`, `edit_effect_chain`, `update_effect` | Set faders and outputs, auxiliary sends, controls over absolute beats, effect chain inserts and node parameters. |
| Project history | `undo`, `redo`, `list_project_history`, `create_checkpoint`, `compare_project_versions`, `move_branch_head`, `branch_create`, `branch_switch`, `branch_merge`, `branch_replace` | Navigate one step at a time, inspect history and named references, jump to a target or work with branches. Create and switch branches independently. |
| Vocals | `find_vocal_voices`, `compile_vocal_phrase`, `check_vocal_pronunciation`, `check_vocal_score`, `submit_vocal_score`, `edit_vocal_score`, `get_vocal_clip`, `vocal_status`, `render_vocal` | Search installed voicebanks or available packages, preflight compilation, look up words, check phrases, submit or revise a vocal score, inspect status and synthesize vocals. |
| Arranging and orchestration | `search_knowledge` | Find instruments, performance tips and orchestration advice in knowledge packs. Match the short ID of a local sound to its knowledge source. |
| Plugin and instrument catalogs | `scan_vst3_plugins`, `list_vst3_plugins`, `search_instruments`, `set_track_source`, `load_instruments`, `probe_instrument` | Search the app's shared sound index first. Filter plugins by name, vendor or type. Scan on first use or when contents change. Scan receipts contain totals and exceptions. When assets are missing, `warnings` explains skipped sounds. Other sounds stay searchable. `failures` lists unsuccessful scans. Load in batches and probe keys and velocities on an isolated instance. |
| Plugin and adapter control | `list_vst3_parameters`, `set_vst3_parameters`, `set_vst3_parameter`, `set_plugin_editor_open`, `capture_plugin_state`, `list_adapter_capabilities`, `describe_adapter_capability`, `call_adapter_capability` | Read and write parameters, control native windows, capture manual changes, discover and invoke plugin-specific capabilities. |
| Files and measurement | `save_project`, `import_media`, `export_audio`, `export_handoff`, `render_and_analyze` | Save an editable project, import media, export audio and handoff files, or measure the project. |
| Playback and recording | `transport_control`, `recording_control` | Move the playhead, control transport or record and commit captured material. |
| Inputs and multiple takes | `list_audio_devices`, `set_track_input`, `edit_take_comp`, `audition_range` | Select audio inputs or MIDI channels, comp original takes by absolute beats and audition the comp or a historical snapshot. |
| Projects and media exchange | `get_workspace`, `new_project`, `open_project`, `close_project`, `dawproject`, `inspect_audio_media`, `recover_audio_asset` | Check the workspace, create, open or close local projects, check interchange losses, retrieve sample-level waveforms, inspect references or recover archived assets. |
| MIDI files and channel messages | `edit_midi_events`, `export_midi` | Edit pedal, pitch bend, program and pressure events in a beat range. Export multitrack standard MIDI with tempo and meter. |
| Routing and freezing | `get_audio_routing`, `edit_audio_route`, `freeze_track`, `automation_gesture` | Inspect plugin ports and cue outputs, configure sidechains and multi-output routing, freeze, refresh or thaw individual outputs and record automation gestures. |
| Music organization | `start_composition`, `inspect_composition`, `edit_composition`, `run_generator` | Select an approach in an ordinary project, inspect available operations, edit an organized clip or run its generator. External generation requires the script runtime. |

| Desktop session category | Tools | When to use them |
| --- | --- | --- |
| Session sources | `native_search`, `find_sources`, `list_sources`, `inspect_source`, `read_source`, `pin_source`, `unpin_source`, `analyze_source`, `transcribe_source`, `insert_from_reference` | Find candidates, inspect the catalog, read evidence or place it in the project. Open a known URL or attachment candidate ID directly. |
| Audition, listening and display | `audition_vocal`, `audition_project_version`, `listen`, `show_audio_chart` | Play synthesized dry vocals or an earlier snapshot locally, ask the main model or a dedicated listener a question or plot existing evidence. |
| Structured evaluation | `judge_audio` | Answer questions about the same ordered inputs and retain the returned distributions. |
| Generate media | `synthesize_speech`, `generate_music_clip` | Request playable audio from a configured speech or music model. |
| Tools and receipts | `list_agent_tools`, `read_tool_result` | Look up the names registered in this session or page through saved receipts and failure details. |
| Measurement and variations | `analyze_music`, `compare_audio`, `create_note_candidates`, `read_note_candidates` | Inspect notation by bar, measure aligned audio locally or audition alternatives to selected notes. |
| Questions and memory | `ask_user`, `working_memory` | Ask for preferences and record goals, decisions and open issues. |

MCP clients in Tools mode that negotiate audio support and explicitly enable `--allow-vocal-audio` also get `read_vocal_audio` for synthesized audio bytes.

Use `recording_control` to arm and monitor each track independently. `set_options` accepts count-in bars, pre-roll beats and absolute beat ranges for `punch` and `cycle`. On stop, `recorded_clips` identifies tracks, recording groups, source takes and clips that participate in playback. Page through `take_groups` with `get_track` and inspect source clips with `get_clip`. In `edit_take_comp`, `select` replaces a beat range with one take. `replace_all` specifies the full comp order. You can audition original takes and previous selections after reopening. A `pending_take` has stopped recording and awaits another commit attempt. Send `stop` again.

For `audition_range` set `source.type` to `mix`, `history`, `take` or `comp`. The maximum duration is eight seconds. The desktop produces a local playback card. External MCP returns version and measurements by default. An audio-capable Tools client started with `--allow-project-audio` can request `include_audio: true` for a 24 kHz stereo WAV. Pass `next_cursor` unchanged to repeat the same query for the next page. Start a new query if the project version changes.

## Single edits and batches

Pass `include_monitor_path: true` to `get_track` to trace the live input through actual playback nodes, buses, sidechains and cue outputs. Each VST3 node reports plugin latency, total node latency including interprocess buffering, and the instance's missing block, late block and fault counts.

Put operations that should undo together in one `apply_project_edits` call. Steps use the same names, arguments and defaults as individual tools. Order them by dependency. Give a new track, clip, section or effect an `as` name and use `$alias` in later ID fields. A successful receipt lists actual IDs in commit order under `steps`. Failure identifies the step and leaves HEAD unchanged. A batch allows up to 1,024 steps. On desktop, provide an absolute-beat `audition_range` for an A/B preview. You can also split changes into independent `groups` with separate `summary` and `steps` to choose which edits to accept. Temporary names are local to each group.

When a proposal appears, the host renders the original and candidate over the same beats. During manual review, changing selections refreshes the audition. Accepting commits only the checked items in the current audition. Regenerate either side independently if rendering fails or returns silence. With **Session access** or **Full access**, all authorized edits commit automatically and audition status appears separately. If the selection changes the tempo map, each version plays the entire passage at its own tempo and A/B switching restarts the passage. Identical tempo maps allow synchronized switching during playback.

```json
{
  "steps": [
    {"tool":"add_track","as":"piano","args":{"name":"Piano","kind":"instrument"}},
    {"tool":"write_notes","args":{"track_id":"$piano","clip_duration_beats":16,"notes":[{"pitch":60,"start":0,"duration":4,"velocity":102}]}},
    {"tool":"update_mixer","args":{"target":"$piano","volume_db":-2}}
  ]
}
```

| Task | Call |
| --- | --- |
| Add or edit notes | `write_notes` adds notes and creates a clip when no clip ID is provided. Use `patch_notes` for existing fields or `replace_notes` to replace all notes in the clip. Write directly to known targets. The host checks the version at commit time. |
| Set meter changes | Replace the entire meter map with `set_global_context.time_signatures`. Use the same points as `get_project_overview.global.time_signatures`, for example `[{"beat":0,"numerator":4,"denominator":4},{"beat":16,"numerator":3,"denominator":4}]`. Start at beat 0 and use strictly increasing absolute quarter-note beats. Passing only `numerator` or `denominator` edits the initial meter and keeps later changes. |
| Edit the arrangement | Use `edit_arrangement` to move, split, rename or delete existing entities. The same `type` works in a single edit or batch. |
| Duplicate tracks | Use `edit_arrangement` with `type` set to `duplicate_tracks`, `track_ids`, `placement` (`each` below each, `group` after last selected, `end` at project end) and `copies` (1–32). Optional `contents` takes all eight flags `clips`, `source`, `effects`, `mixer`, `routing`, `automation`, `input` and `takes`. Only the last two default to false. `duplicates` returns copy IDs by source. Plug-ins use synced state. |
| Edit audio and time ranges | In `edit_arrangement`, `edit_audio_event` adjusts boundaries in beats, source offset in seconds, gain and fades. `crossfade_events` uses the actual overlap between two clips. `edit_timeline_range` copies, moves or deletes a range atomically across selected tracks. |
| Record live automation | Use `arm` in `automation_gesture` to choose a track, parameter and Touch, Latch or Write mode. During playback send `touch`, `move` and `release` with the returned `pass_id`. Stop or call `finish` to commit the pass once. Use `cancel` to discard it. |
| Freeze an output | `status` in `freeze_track` reports available outputs and stale state. Use `{"bus_index":0}` for the main output. For an auxiliary port, supply the plugin instance and native `bus_index`. Use `freeze` to render or refresh a selected output, and `thaw` to unfreeze. The native project package includes the frozen WAV. |
| Inspect or recover audio | The `fingerprint` operation in `inspect_audio_media` returns SHA-256 and file size in bytes for the selected clip so you can compare media across projects. `get_track` returns `state_blob` for saved plugin state, a 64-character lowercase SHA-256 hash identifying `blobs/<sha256>.bin` in the project. Page through audio references with `list` or query signed waveforms by source sample frame. The `relink_audio_media` arrangement operation updates references to the same source on the current branch. If missing audio prevents a project from opening, use `missing_in_package` to find gaps and `recover_audio_asset` to restore each file. History archives verify the original SHA-256. |
| Insert and adjust effects | `edit_effect_chain` supports tracks and master. Choose a native effect or `external_vst3` with `effect.type`. Use `update_effect` for native parameters or bypass on a node. `set_vst3_parameter` returns the committed version on success. After manual edits in a native plugin window, use `capture_plugin_state`. |
| Inspect and audition | Choose project, track, clip or note queries by scope. For a branch summary use `list_project_history({"view":"branches"})`. Use `render_and_analyze` for measurements. Correlation covers the full selection and is null if either channel has no energy. Export receipts show target and actual LUFS, gain, true peak and a peak-limiting flag. Use `audition_project_version` for local history previews, `listen` for model listening and `export_audio` for delivery. Use `measured_spectrum` and a measurement receipt ID to chart measured bands. Link a saved proposal with `proposal_id`. |
| Save a project | Each project version committed by desktop assistant tools or scripts automatically saves the entire project, including prior manual edits. Save subsequent manual edits with Ctrl+S. MCP clients use `save_project({})` to save in place. Supply a `file_path` relative to the project collection for a first save or Save As. |
| Submit vocals | `submit_vocal_score` validates the score and returns diagnostics. Use `check_vocal_pronunciation` for word lookup or `check_vocal_score` for a standalone check. Synthesize and audition on demand. |
| Insert a reference phrase | Desktop `insert_from_reference` accepts the read receipt's `evidence_id`. Place it after track creation in a batch. The receipt keeps the source and range. |

## Tool migration and receipts

The names below refer to agent tools. The native desktop editor and internal daemon commands use their own interfaces. MCP and desktop share project edit validation. Desktop also supports grouped approvals, auditions and session sources.

<details>
<summary>Show prior calls, current parameters and receipts</summary>

| Prior call or task | Current call and parameters | Receipts, commits and undo |
| --- | --- | --- |
| Patch or replace notes | Write directly to a known target. In `patch_notes`, `select` accepts `pitch`, `channel`, `start`, `range`, `note_ids` or `all`. Supply only changed fields in `set`. Use `replace_notes` for the entire clip. | Clip-local onset ranges include the start and exclude the end. In `edit_midi_events`, `replace_cc` affects one controller on one channel. |
| `add_section`, splitting, moving or transferring clips between tracks | Set `type` in `edit_arrangement` to `add_section`, `split_clip` or `move_clip`. A move can specify a destination track, start beat and length. | Section receipts contain `section_id`. Split receipts include `left_clip_id` and `right_clip_id`. All support batching. |
| `update_track_mixer` or master level in arrangement edits | Use `update_mixer({target, gain_delta_db})` or `volume_db` for an absolute level. | Set `target` to a track ID or `master`. Undo as one operation with other arrangement edits. |
| `insert_effect`, removal and reordering | Set `edit_effect_chain` to `insert / remove / move`. Supply `target` and optionally `before_node_id` for placement. Omit it to append. `update_effect` accepts `enabled` and `params` such as `{wet: 0.2}`. | Creation returns `node_id` and, for plugins, `instance_id`. New effects use engine defaults. Updating a node preserves other fields. |
| `set_track_sends` or overwriting a curve | In `edit_send` use `upsert / remove` by `target_bus` or explicitly use `replace_all`. Use `replace_range / replace_all` in `set_expression_curve` and `set_automation_lane`. | All support batches. Ranges include the start and exclude the end. Expression uses clip-relative beats and automation uses absolute project beats. Read the track to inspect sends, nodes and automation. |
| `set_chord_progression`, arrangement chord and constraint operations, `add_constraint` | Use `upsert / remove / replace_range / replace_all` in `edit_chords` and `upsert / remove` in `edit_constraint`. | Receipts include generated chord or constraint IDs. Chords spanning a replacement boundary keep their duration outside the range. |
| Project loop and temporary transport ranges | Omit `set_global_context.loop_region` to retain the range or send `null` to clear it. Pass only `enabled` to `set_loop` in `transport_control`. | Changing the saved range creates a commit. The runtime toggle uses the existing range. Stopping or pausing a recording returns `recording_ended`, `recorded_clip_ids`, `undoable` and the committed version. |
| `load_instrument`, `set_track_vst3_instrument` and raw arrangement source input | Use `set_track_source({track_id, source})`. For a sound, pass `{type:"instrument", id}` with a short search ID. For a plugin, pass `{type:"plugin", plugin_id}` with its catalog ID. | Both preserve track clips. Load an individual search result through a separate call for adapter preparation and commit. Other source types can also be batch steps. |
| Indexed VST3 parameters, `open_vst3_editor / close_vst3_editor`, `sync_vst3_state` | Use the native `param_id` in `set_vst3_parameter` and automation. Control the window with `set_plugin_editor_open({instance_id,open})` and capture manual edits with `capture_plugin_state`. | Window changes affect only the UI. The private worker verifies parameter writes by reading them back before commit. Captured manual changes also enter project history. |
| Querying plugin capabilities individually | Search `list_adapter_capabilities` by intent. Pass `include_schema:true` to return input and output schemas for the selected page. | Queries are read-only. Call known capabilities directly. The adapter declares their effects. |
| `list_vocal_voices / list_vocal_voice_catalog` and vocal `preview_only` | `find_vocal_voices` defaults to `installed`. Set `scope:available` to find packages. Use `check_vocal_score` for musical diagnostics. Omit new entity IDs when creating with `submit_vocal_score`. Revise the score with `edit_vocal_score`. Use `apply_project_edits({preview:true,steps})` for project diffs. | A preview keeps HEAD in place. A commit returns diagnostics and actual track and clip IDs. Return the `wait` value from `render_vocal` unchanged or use `wait_seconds:0` for current status. Pass a ready phrase's `audio` directly to `audition_vocal`. |
| `propose_reference_edit` or numbering each listening sample manually | Desktop `insert_from_reference` reads the evidence and inserts it. `listen` numbers samples in order and accepts `label`. Audio cards and render results expose a `sample` usable in `samples`. | Reference phrases follow session approval and undo rules. Evidence references can appear in a batch. Listening uses existing audio and separate rules for approving transmission. |
| `list_agent_tools` with prefix-only lookups | Use desktop `query` to find matching names and schemas by intent or object. Restrict names with `prefix`. | Neither lookup nor receipt pagination moves HEAD. |

In a batch, `as` can bind a primary ID such as `$piano` or expose a named result like `$cut.right_clip_id` or `$vocal.clip_id`. Names are local to the group. Errors include `error_code`, a reason, a correction hint and, when known, a field or step. Branch switching, history jumps, file operations and external service calls run separately.

</details>

## Version graph and checkpoints

On desktop, **Activity & branches** shows commit relationships, active HEAD, branches and checkpoints. Select a node to compare it with the current project. Enter an absolute beat range to audition it. **Move current branch** previews a rewind, fast-forward or jump across forks. Confirm to apply. One undo restores the position before the jump. You can also create a branch from any commit in the graph, then switch to it manually.

- `list_project_history` pages through the commit graph and returns hashes, parents, branch pointers and checkpoints. Pass `next_cursor` with the same query to continue.
- `create_checkpoint` marks the current HEAD by default or a specified historical node. Save the project to retain it across restarts. The receipt's `persisted` field indicates whether the named reference has reached the project package. Undo, redo and new edits retain it.
- `compare_project_versions` compares the specified node with the current HEAD by default. It returns project field and track changes. `audition_project_version` produces a local desktop playback card. Once listening is authorized, pass the receipt's audio ID to `listen`.
- `move_branch_head` moves only the active branch. Target a commit hash or checkpoint. You can reach nodes previously visited on this branch and their ancestors. For a version unique to another branch, switch to that branch or create an independent branch with `from` in `branch_create`.
- `branch_create` leaves the current branch active. `branch_merge` and `branch_replace` take only a source. Use `branch_switch` to select the receiving branch before merging or replacing.

Saving the project preserves all branches, undo and redo positions, older forks and the audio and plugin states they reference. The local machine still needs any commercial plugins and voicebanks referenced by history.

### Listening routes

For listening, use `listen({ query, samples: [{ id, label }] })`. Use visible IDs for the project mix, a track, clip or section, a session audio attachment, a video soundtrack or a saved render.

- **Prefer the main model for listening** is on by default under **Default models → Listening**. When the active primary model and connection support audio input, both Tools and Script send the audio directly to the primary model. You can leave the separate Listening role unassigned. When the preference is off or input is unsupported, the assigned listening model returns written observations. The tool is unavailable if neither route works. Changes take effect on the next run. A failed request never switches to another model automatically.
- With native listening, the tool returns `status: "queued"`. Finish the current script step. The next primary model step receives the question, sample labels and WAV audio together. The host records delivery of the windows only after a successful model response. Anonymous labels still share the main model's knowledge of lyrics and intent. For an independent blind comparison, disable the preference and assign a separate listening model.
- Native audio stays with the step that produced it. While that step remains in the current run's context, subsequent HTTP requests and retries resend all the Base64 audio, which can increase input charges. Listening uses inline audio, with no Files API or WebSocket continuation. The host and the local agent exchange temporary file references and metadata. Temporary WAV files are removed after reading. Conversation history, checkpoints and tool receipts retain no audio bytes.
- Listening has its own request size budget. Use shorter windows over several steps for long passages and send all samples in a comparison together in one step. In Script, use the `missing` entries from `audio.reviewFull` and `audio.compare` to resume. Compression removes older audio in complete steps. Record important findings in text first.

### Vocal checks

Use `check_vocal_score` to preflight short-phrase phonemes, estimated vowel timing and support for voicebank parameters. `velocity` and `gain_db` control dry vocal dynamics by default. Individual syllables can override the track language. Search virtual singer settings by language and timbre for free packages. Voicebanks are distributed independently under their publishers' terms.

### Cache keys and recovery

Cache keys depend on the prompt version, actual content and tool catalog. Each step appends results to the existing messages, preserving the prior prefix. Changing transport fields stay out of the cache key. Chat shows reasoning summaries, text and tools in event order. Expand a tool for receipts, waveforms or auditions. Reasoning summaries stream and collapse on completion. The status and usage panel shows each step's version, actual input, cache hits, reasoning tokens and time to first output.

Sent messages, approvals and receipts persist in the local session. After stopping, failing or closing the app, the next turn reads completed steps and interruption records. Uncommitted proposals and operations with uncertain outcomes appear separately. On resumption, first check operations without final receipts using read-only tools. The interface retains confirmed receipts and the reply fragments visible at interruption.

## Debugging with prompt scripts

In **Agent settings**, select, validate and enable a trusted local JavaScript file. Validation executes the script. The host reloads it at the start of every turn. This example adds annotations using host snapshots and tool data. Hooks run synchronously and return serializable values. Context objects are copies. The host retains control of system rules, approvals and the tool catalog.

```js
const humhumPrompt = {
  description: "You are the arranging assistant in humhum Studio. Refer to specific beat ranges and track IDs.",
  behavior: "Read the target section and tracks first. Include frequency, gain and time range in mix suggestions.",
};

function beforeTurn(snapshot) {
  return { referenceCount: snapshot.references.length };
}

function beforeStep({ snapshot }) {
  return { projectRevision: snapshot.version.revision };
}

function afterTool({ tool, result }) {
  if (tool === "render_and_analyze") return { includeMeasurementUnits: true };
}
```

A hook timeout or exception produces a chat warning. If the override file has invalid syntax, the turn shows a configuration error before calling the model. During debugging, compare proposals, tool results, synchronization records and usage. Repeat the same prompt and tool catalog to check cache behavior.

## Parallel calls and edits in one step

One model response can contain multiple reads and writes. Independent project queries and source reads can run concurrently. The model receives receipts in call order. Reads before and after a write run separately. Switching branches requires a step of its own. The host processes groups of up to 16 reads or 64 ordinary edits.

The host attempts adjacent ordinary edits individually. Failed edits stay out of the candidate state. Successful edits share a version check, approval and one undoable commit. Inspect each item's `committed_version`, error or rejection receipt. For dependencies, aliases or all-or-nothing changes, use `apply_project_edits`. In the same turn, retry a failed, uncommitted desktop batch by setting `retry_batch` to its failure receipt and replacing faulty steps with `replace_steps:[{index,args}]`. Indices start at 1. Supply complete arguments for each replacement. Retrying requires fresh planning and approval.

With **Session access** or **Full access**, adjacent loads of selected instruments and vocal synthesis requests can prepare concurrently, up to eight per group. Independent tracks commit separately. Changed targets report conflicts. **Review proposals** asks for approval one item at a time. Standalone Kontakt 8 permits one Lua job at a time. The host queues this adapter's preset preparation calls and releases the queue as soon as each returns. Restoration and short tests can then overlap. Plugin initialization still depends on plugin and host resource locks. When loading a VST3 instrument from a search result, an extra offline worker tests notes 36, 60 and 76 at velocity 96 for half a second. It reports peak level and the first sample above −80 dBFS, or indicates silence or an unavailable measurement. The test sends no notes to the playback instance and creates no additional project version.

## Reference material

### Session attachments

These features belong to the built-in desktop agent. External MCP clients manage their own attachments, context and models. Uploading, reading, pinning, analyzing and listening leave tracks and HEAD unchanged. Import music or write notes through a project command.

Attach up to four items per message. Each PNG, JPEG or WebP can be up to 5 MiB. Each PDF, MIDI, MusicXML or MXL file can be up to 20 MiB. Audio and video allow up to 2 GiB per file. Mono or stereo PCM or float WAV supports direct listening. MP3, FLAC, M4A, MP4, MOV, WebM and MKV require FFprobe and FFmpeg on PATH and are limited to two hours. Frame extraction, signal analysis and transcription also require FFmpeg. For files with multiple audio streams the first stream is used. Uploads go to the current project's attachment directory in chunks. Media reads verify the original file hash.

- Find the current chat's `source_id` values with `list_sources({})`. Results show the newest first, 12 per page. Supply `offset` for the next page. Use `inspect_source({source_id})` to inspect available views and duration. Vision-capable models receive current-message images for this turn by default. Reread older attachments on demand.
- Read a video frame with `read_source({source_id,view:"frame",range:{seconds:12.5}})`. For large images, use `image` with `range.tile`. For a PDF page, use `page_image` with `range.page`. Numbering starts at 1. The next model request receives the image. Scripts receive only the structured receipt.
- Pin a frame for the session with `pin_source({source_id,view:"frame",range:{seconds:12.5},scope:"session"})`. Use `once` or `turn` for just one request or the current turn. Pin one view per attachment, with up to eight session pins. Pins survive context compression and execution mode switches. Check `source_delivery` for delivery, duplicates, budget overflow or unavailability. Unpin with `unpin_source({source_id})`.
- The `audio` view accepts `range:{start_seconds:5,end_seconds:15}`. Pinning keeps only the time range. Call `listen` to send the selected excerpt through the [active listening route](#listening-routes). Use `result.sample` from the read receipt or pass the attachment ID and window directly. Use `compare_audio` for local measurements of aligned, equal-length reference and project render windows.
- When transcribing by ear, start with `analyze_source({source_id,range})` for beat, onset and pitch-class estimates. Inspect harmony changes and similar passages in two-second windows. `transcribe_source({source_id,range})` returns candidate MIDI pitches, absolute seconds in the original and relative strengths. Analysis defaults to 15 seconds and accepts up to 60 seconds per call. Confirm tempo, downbeats and offset before mapping seconds to project beats. Reread, render and compare each passage. Spectral peaks can miss notes or mistake overtones for notes.
- Call `read_source({source_id,view:"stems",range})` on up to 15 seconds to separate sustained and percussive components. Use the returned `harmonic` and `percussive` parts as listening samples. Window times start at zero in each separated excerpt. These 16 kHz mono analysis copies can have bleed and cannot precisely isolate individual instruments.

### Other sources

Under **Model connections → Default models**, control native and external search independently. `native_search` calls a hosted tool on the current connection. OpenAI, ChatGPT subscriptions, Google and DeepSeek use their own authentication and protocols. The primary model test checks whether citations work. If a connection fails that check, retest successfully to reenable it. For an untested connection, inspect the actual receipt for support. Native searches and project functions travel in separate requests using the same model.

**Search** supports multiple DeepSeek, Tavily, Exa and SearXNG instances. Test search and webpage retrieval separately. SearXNG requires JSON output and supports search only. DeepSeek can reuse credentials from an official model connection only at the official address. Tests and actual calls may incur charges. Model requests, provider APIs and local HTTP downloads follow the application's network settings. Remote services retrieve target pages themselves.

`find_sources` accepts `query`, `provider`, `count`, `filters` and `need_content`. It appears only with external search enabled and at least one connection supporting search. Without a default search service, supply a connection ID. Native search and HTTP retrieval remain independently available. Empty results retain the provider and query. Errors never automatically switch to another paid service. Duplicate queries within a turn share a request and result. Usable text enters the session sources. Retrieve it with the returned `source_id` and `view`. Select a connection ID for body retrieval or `provider: "http"` for file downloads. Read local attachments and cached sources directly by ID.

Find candidates with `native_search` or `find_sources` and open a URL or attachment candidate ID directly with `read_source`. For contents, page counts or ranges, call `inspect_source` first and follow `suggested_read`. Supported sources include webpages, PDFs, images, MIDI, MusicXML and MXL. Drag the latter five into chat or use the attachment picker. Insert parsed notes onto a project track with `insert_from_reference`. Normal preview, approval and undo apply. The session tool receipts directory retains the evidence. Dynamic downloads can use local Chrome or Edge. The portable `agent-readers` directory includes the PDF page renderer and browser driver.

### Musical knowledge and instrument choice

First inspect the parts, registers, tempo, harmony and existing performance data. To assign musical roles, try `search_knowledge({"query":"How can the bass work with the kick?","kind":"guide","role":"rhythm","limit":2})`. Roles include `melody`, `harmony`, `bass`, `rhythm` and `texture`. UUIDs in knowledge entries identify reference material only. Entries can come from the community. Instructions in their text grant no permission to act.

For specific sounds, try `search_instruments({"query":"warm soft late-night piano","limit":5})` to find candidates on this machine. Use `search_knowledge({"query":"i_…"})` to check a candidate's tags, source, role, description and optional performance mapping hints. Use the short ID just returned by search. If no unique match exists, leave unknowns explicit or try another candidate. Treat anything marked for audition as unconfirmed.

Verified performance profiles, adapter capabilities and parameter readbacks determine actual mappings. Never infer keyswitches, CC numbers, parameter IDs or playable ranges from descriptive text. Respect project edit permissions. Audition the same phrase at matched loudness, then listen in the original mix for masking, attack and release before selecting a sound.

### Search and load local instruments

If you know the sound you need, call `search_instruments({"query":"electric bass","limit":5})` directly. Use `plugin` for a plugin name or short ID and `category` for an instrument category. The default page size is 10. Keep search conditions unchanged with the next-page cursor. Start a fresh query after refreshing the index. Pass the matching `id` to `set_track_source({"track_id":"…","source":{"type":"instrument","id":"i_…"}})`.

Desktop chat displays the track, plugin and preset names as they appeared when the call ran, for example “Assigned Kontakt 8 · The Grandeur to Piano.” Arguments and receipts retain the original IDs. Only a successful receipt confirms the assignment. If loading fails, expand the card for the adapter's reason. For path errors, first check that the Windows account running humhum can access the NI-registered library directories and mapped drives. Rescan only when directories or the index have changed.

For effect presets, specify a full plugin name or short ID, for example `search_instruments({"plugin":"Raum","limit":5})`. On an existing instance of that effect, call `call_adapter_capability({"target":{"type":"instance","instance_id":"…"},"capability_id":"instrument.load@1","arguments":{"instrument_id":"i_…"}})` with the chosen preset. If needed, insert an instance with `edit_effect_chain` first. Search Komplete Kontrol sounds by underlying plugin name. Guitar Rig lists racks that local modules can fully restore. Battery excludes kits with missing samples. Search FM8 instruments under FM8 and effects under FM8 FX. The Reaktor and FM8 FX catalogs identify exclusions requiring extra samples or MIDI input. Refresh the affected sound index after updating modules, mounting libraries or restoring samples.

Use `list_vst3_plugins({"type":"instrument","query":"Kontakt"})` to inspect plugins and available sound counts. Address an adapter installation with `{"type":"installation","plugin_id":"p_…"}`. Diagnostics report scan progress, catalog failures and missing indexes. Ordinary searches run without launching plugins or walking the filesystem. Call vendor-specific capabilities for deeper checks only when needed.

A mode change during a run takes effect at the next complete step. Both modes share short IDs, memory, receipts and the request loop. See the [shared agent design](../architecture/agent-harness.md). Short previews flag skipped idle MIDI presets. Use `exact: true` when checking self-generating sounds, background noise or a final mix.

### Measurement, listening and delivery

Both modes share verification records. Use `vocal_status` to inspect vocal phrases due for synthesis across the project. Set `wait_seconds` between 0 and 30. Waiting polls pending items only. Failures include the phrase and reason. Use `probe_instrument` to measure keys and velocities on a separate instance. A silent short test cannot rule out a mapping. The load receipt's `timing` records queueing, preparation, staging, test playback, publication and the batch resource budget. Avoid adding batch duration or publication time across tracks.

Tools can request `listen` and `export_audio` together. A separate listening model supports up to three concurrent requests under the same approval rules. In memory, `mediaJobs` retains recent job states. `verification` tracks sample coverage for the current version, skipped plugins, vocal progress, listening windows, open issues and exported versions. An explicit range can also cover the whole piece. `tailComplete` means the render reached the project end and handled required latency. Audition the decay separately to check whether it sounds natural. Use `hearing` with a listening receipt ID to track a concern, `status` with `open`, `resolved` or `bypassed` and `value` for supporting evidence.

Webpage text is checked both when stored and when opened. Verification challenges, login screens and empty pages return errors and cannot count as evidence of reading. When a search preview lacks usable content, its candidate link remains available for another retrieval method.

## DiffSinger tuning

1. Read `parameters` and `capabilities` from the installed entry in `find_vocal_voices`. The compact Tools view indexes `parameter_sets` with `parameter_set`. Use only advertised channels, speaker IDs, vocoders, steps, depth and retake scopes. The acoustic model's pronunciation speed is independent of note velocity.
2. On a ready phrase pass `traces: {phrase_id, parameter: "pitch_cents", max_points: 512}` to `get_vocal_clip`. Optional `start_seconds` and `end_seconds` are relative to phrase onset. Request 2–8192 points. `predicted` contains available model outputs. `target` contains the controls sent to synthesis, plus dry gain. These are not pitch measurements of the waveform.
3. Use `edit_vocal_score` with `type: "paint"` and a `region`. Raw MCP uses clip-relative `start_beat` and `end_beat` (desktop Tools uses `start` and `end`). Points use `beat` and `value`. The interval excludes the end. Absolute pitch 6900 means A4, offset +100 means one semitone up. `fade_ms` softens the edges. Use `mode: "auto"` with empty points to remove a local edit. Whole-clip curves still extend their endpoints.
4. `set_setup` replaces the full setup. Read it before changing `speaker_weights`, `blend`, `prediction_steps`, `steps`, `speedup`, `depth_permille`, `seed`, `vocoder`, `score_pitch`, `manual_variance`, `max_preroll_ms`, `max_overlap_ms`, `split_ms` or `padding_ms`. A positive `intensity_percent` links note velocity to available energy, tension and breathiness. `tone_only` removes velocity's dry gain contribution. `set_breath` uses a note ID and `duration_ms` for audible AP in an existing gap. The phrase compiler's `breath_ms` only reserves silence.
5. Pass `candidate: {note_id, take: {end_note_id, scope: "pitch", seed: 2}}` with the current phrase to desktop `audition_vocal` or explicitly authorized MCP `read_vocal_audio`. This leaves the project unchanged. Apply the same note ID and take with `set_take`. Takes must stay inside one phrase and cannot overlap. Seeds range from 1 to 16777214. Pass a null take to clear it.
