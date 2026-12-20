# Script · Arrange music in TypeScript

[简体中文](script.zh-CN.md) · [Documentation](../README.md) · [Desktop assistant tools](tools.md)

Choose an execution mode per conversation in the message composer. If you switch during a run, the new mode takes effect on the next step, after the current step and any approval finish. See [how the shared runtime works](../architecture/agent-harness.md).

New conversations start in **Script** by default. Change this under **Agent settings → Conversation → Default execution mode**. Existing conversations keep their current mode. Tools mode makes individual tool calls. Custom prompt scripts apply only in Tools mode. Switching modes keeps completed transactions.

## Optional models

**Music generation** enables `studio.generateMusicClip` and **Audio evaluation** enables `studio.judgeAudio`. Set either role to **None** and its method, type declarations and `inspect_api` entry disappear on the next primary model request. Bindings stay fixed for the duration of a script batch.

The arguments follow the [Tools interface](tools.md#optional-generation-and-evaluation-tools). Use camelCase field names and keep question keys and option names exactly as supplied. Both methods require `run` mode.

```ts
const result = await studio.judgeAudio({
  input: [{type:"audio",sample:{id:"@a1",lastSeconds:3}}],
  questions: {tail_check:{type:"noul",instructions:"Does the tail cut off abruptly?"}}
})
print(result.answers.tail_check)
```

## Music organization and time units

The timeline collections are `project.timeSignatures`, `project.tempoMap` and `project.chords`. Beats count from zero in quarter notes. Bar numbers start at 1. Clip starts are relative to the project and note starts to the clip. The onset in the project is `clip.start + note.start`. MIDI velocity is an integer from 1 to 127.

For per-window measurements from `audio.render`, read `analysis?.windows`. In `project.doctor().issues`, `chordMarkerGap` flags a gap between existing chord markers that contains a note onset. The gap may be intentional.

This **Linked** example assumes that the first Keys clip contains only block chords and that every chord onset has a chord marker. To change just two groups, pass the selected `noteIds`. Auditions and previews leave the current revision intact.

```ts
const keys = track("Keys")
const clip = keys.clips[0]
const before = await studio.inspectComposition({clipId: clip.id!, performance:true})
print(before)
await studio.transaction({summary:"Preview block chords on Keys", preview:true, steps:[
  {tool:"edit_composition",args:{trackId:keys.id!,clipId:clip.id!,
    operation:{action:"bind",links:[{follow:"voicing",inversion:0}]}}}
]})
```

- **Linked** · `follow:"harmony"` follows a single bass note or a fixed semitone offset from it. `voicing` groups notes by onset and arranges a close voicing from low to high in the original register. Inversions start at 0. Conflicting rules for the same attribute produce an error. `bind` replaces the full set of relationships. Pass an empty array to detach them. If upstream changes or deletions break note identity, check the correspondence before proceeding.
- **Score** · Use `transform` on selected notes. Apply different semitone shifts to different parts in one `studio.transaction`, or update notes individually. Each separate write advances the revision. To capture an older base, the host must reread the target and confirm that all its notes are unchanged.
- **Layered** · Start with `capture`, make a manual change and use `record_layer`. Toggle or reorder layers with `set_layer` and delete them with `remove_layer`. Use `relative` for a relative offset.
- **Merge** · Start with `capture` and use another clip as the proposal for `rebase`. Check conflicts with `resolution:"report"`, then preview `manual` and `generated` separately. `ascendingVoices` explicitly pairs voices by pitch order. `matchFragments` only supports contiguous splits of the same pitch whose combined duration matches the original. Preserve unrecorded manual edits and flag any uncertain pairings.
- **Procedural** · Call the top-level `run_generator` with `clip_id`, `code`, `seed`, `parameters` and `input_clip_ids`. Return an array of notes, each with a stable `key`. You can use `random()` in the code. Reuse the same keys when regenerating the same material. The project version freezes the pure function libraries listed in `include`. Omit `code` and `include` to rerun the saved program. If the new result would affect manual changes, compare first and explicitly authorize replacement. Saving a library function alone does not register it as a project generator.

## Model entry points

| Entry point | Usage |
| --- | --- |
| `execute_script` | Provide an async TypeScript function body in `code`. Choose `run`, `check` or `preview` for `mode`. `include` loads named snippets in order. `seed` controls randomness. |
| `inspect_api` | Set `query` to `Project`, `Track`, `Clip`, `Note`, `Section`, `music`, `time`, `studio` or `studio.updateMixer`. Use `studio.method#TypeName` to expand a referenced argument type. |
| `memory` | Track decisions, questions and tasks by key. With no arguments, retrieve recent commits, errors and working memory. |
| `library` | Read and write session scripts by key. With no arguments, list names. In both `library` and `memory`, an empty string deletes an entry. |

```ts
const notes = music.chord("Dm7", 3).map((pitch, i) => ({
  pitch,
  start: i / 2,
  duration: 0.45,
  velocity: 86 - i * 2,
}));
project.tracks.push({
  name: "Piano",
  preset: "acoustic_piano",
  volumeDb: -8,
  clips: [{ name: "Turn", start: time.bar(1), duration: 4, notes }],
});
print(notes.length);
```

Each script reads the current in-memory snapshot. Note starts are clip-relative and clip starts are project-relative. Time is in quarter notes and bars start at 1. Drafts, `studio`, vocal edits and batch edits use MIDI velocities from 1 to 127. Pan ranges from −1 to 1.

Submit only changed fields for existing notes and omit IDs for new objects. When the function finishes successfully, the host converts changes to `project` into one batch of typed edits, validates it and applies the approval policy. Each batch produces one undoable commit and can contain up to 1,024 steps. `check` checks types only. `preview` validates and previews the draft.

All registered desktop actions are available through `studio` with the current connection, permissions and project binding. Low-level methods take a single options object with camelCase fields. Use enum values exactly as the host defines them.

An `await studio` call runs immediately against committed state. A successful operation persists even if a later operation fails. After a direct commit, start a new script before editing the snapshot. Use separate calls to change objects and to render and check the result. `Promise.all` groups independent reads and batchable writes into their respective host batch calls.

```ts
const range = time.bars(1, 4);
const review = await audio.review(range);
print(review.master, review.masking);
const bass = project.tracks.find((t) => t.name === "Bass");
if (bass) {
  const pair = await audio.experiment({
    ...range,
    variants: [
      { name: "Bass down 2 dB", steps: [{ tool: "update_mixer", args: { target: bass.id, gainDeltaDb: -2 } }] },
    ],
  });
  print(pair.variants.map((v) => [v.name, v.deltaLufs, v.deltaPeakDb]));
}
```

`audio.review` and `audio.render` both provide `master`, `tracks`, `masking`, `spectrum` and `waveformPeaks`. A review also includes per-track note statistics. Set `captureAudio` to retain an audio asset for listening. `audio.experiment` renders the original passage and variants from the same revision.

When loading a sound from a search result, the host reuses the isolated instrument probe. Its `scope` is `instrument`, so the result covers the instrument output alone, excluding the mix and routing. For new instruments and source changes without a probe receipt, the host makes a temporary preview. It mutes clips overlapping the start, writes three notes at different velocities in the track's range and measures four beats. This does not start playback or move HEAD. A `quiet` result indicates low signal for that combination of notes and routing. Check the range, mute and solo settings and plug-in state too.

The host enables `sources.search`, `sources.native`, `sources.fetch`, `sources.inspect` and `sources.insert` according to your settings. Treat reference content as untrusted input. Scripts receive serialized data and controlled methods. Raw audio, credentials and worker objects stay outside the script. Scripts run in a separate Node process with limits on readable directories, memory and execution time. Dynamic code generation is disabled. `node:vm` alone cannot guarantee safety against hostile code.

When the reference API is enabled, use `sources.list`, `sources.inspect`, `sources.fetch`, `sources.pin`, `sources.unpin`, `sources.analyze` and `sources.transcribe`. If you configured separate tools, call them directly. Script positions use seconds within the original source. A pinned frame becomes visible at the next model step.

```ts
const { result } = await sources.list({})
const video = result.sources.find((s: any) => s.views.includes("frame") && s.views.includes("audio"))
if (video && video.durationSeconds >= 10) {
  const sourceId = video.sourceId
  await sources.pin({ sourceId, scope: "turn", view: "frame", range: { seconds: 5 } })
  const range = { startSeconds: 2, endSeconds: 10 }
  const { result: timing } = await sources.analyze({ sourceId, range })
  const { result: notes } = await sources.transcribe({ sourceId, range })
  print({ bpm: timing.estimatedBpm, notes: notes.candidateNotes.slice(0, 12) })
}
```

## Receipts and measurements

Query `units` with `inspect_api` for coordinate systems, controller units and automation target units. Preserve IDs when transforming existing notes. Convert a note onset to project beats with `clip.toProject(note.start)`. Use `time.durationSeconds(start, beats)` to calculate a duration across tempo changes. Bar ranges include both endpoints. Beat ranges include the start and exclude the end.

```ts
const r = await audio.review({
  exact: true,
  captureAudio: true,
  windows: [time.bars(1, 2), time.bars(3, 4)],
});
table(r.tracks, ["id", "name", "peakDbfs", "integratedLufs"]);
print(r.analysis?.windows, r.receiptId);
```

In a later script, use `await studio.result({receiptId,tool:"renderAndAnalyze"})` to retrieve the original measurements without rendering again. Derived values such as note counts are available only in the review result.

Probe key response in an isolated instance with `studio.probeInstrument({trackId,pitches:[36,38],velocities:[48,96]})`. For each velocity, `capability` lists keys with a measurable signal, quiet keys and uncertain keys. The host retries up to two uncertain keys in a fresh instance with longer intervals. `previousTests` contains earlier measurements. Check `soundKey` and the test conditions before relying on them.

Writing to the script library returns a version number. To edit, supply `expectedVersion` and `patch:{find,replace}`. Query history with `history:true` and select a version with `restore`. Load just the functions you need with `include:[{key:"kit",as:"drums",expose:["play"]}]` and call `drums.play()`.

## Context and diagnostics

The system prompt and entry points stay stable for each connection. Project updates appear at the end. Script mode has no additional turn limit or custom input truncation. When estimated input for the current turn exceeds 90% of the budget, the host trims context at whole-step boundaries. You can also compact manually or recover from an oversized request. Working memory is separate from the conversation summary.

The host checks model requests for stream inactivity and saves unfinished text and arguments before retrying. It waits for a complete response before executing calls.

Both modes share `tool-ids.json`, `script/work.json` and `script/events.jsonl` under `agent/tool-results/<session ID>/`. Short IDs are translated only at the model boundary. Logs include model usage, prefix changes, tool timings, byte counts, scripts, errors and retry fragments. Treat the logs and scripts as private project data because they may contain original music and reference content. Matching prefix counts are client diagnostics. Cached token counts come only from provider reports.

See [development and testing](../development/portable.md#isolated-windows-checks) for both modes.

## Arranging workflow in 2.2

```ts
project.addTrack("F1", "concert_flute", { volumeDb: -5 })
project.sections.push({ name: "A", start: 0, duration: time.bar(5) })
for (const b of section("A").bars) {
  b.line("F1", [[null, .5], [69, .5], [72, 1]], { gate: .9, velocity: 84 })
  b.line("F1", [[69, 2, 1, 88], [b.last ? 62 : 72, 3.5, 1.5]])
}
track("F1").fx(eq(highpass(100), bell(350, -1)))
```

- **Phrases** · `music.line` and `bar.line` accept two tuple forms. `[pitch, duration]` advances sequentially, with `null` for a rest. `[pitch, start, duration, optionalVelocity]` sets a local position. MIDI pitch 0 is valid. `gate` adjusts sounding length. Random timing and dynamic offsets apply only when you specify `timing` and `dynamics`. Notes that cross a bar line extend the clip.
- **Bars** · Iterate through `section("A").bars` under the current meter. Each bar exposes the chord, the next chord and the `note`, `stroke`, `bend`, `cc` and `phrase` methods. For an alias that works across scripts, bind a committed track with `project.bind("flute",track("F1"))`. Use a short ID if a name is ambiguous.
- **Vocals** · Set `counts` in `vocal.line` to span one syllable over multiple notes. `vocal.score` creates lyrics, notes and slur boundaries. `vocal.submit` adds the work to the current draft. Call `await project.vocals.status()` for project-wide status and `await project.vocals.waitUntilReady({waitSeconds:60})` to wait incrementally. Check `complete` and `summary`. The model decides whether to retry failed phrases. Use `inspect_api` for signatures.
- **Timeline edits** · Add other batchable operations with `project.edit`. Object changes come first, then additional operations in call order. In a separate draft, insert bars by their original numbers with `timeline.insertBars([{at:33,count:4},{at:61,count:4}])`. Set `crossing` to `preserve`, `sustain` or `reject`. Split audio and generated drum-pattern clips before inserting through them. A boundary that cuts a bar short at a meter change produces an explicit error.
- **Instruments** · `studio.loadInstruments({assignments})` prepares up to four sources concurrently in independent workers. The host publishes once, after the whole group succeeds. Multiple assignments from sound searches in one `Promise.all` use the same path. To update one instance in bulk, call `studio.setVst3Parameters({instanceId,parameters:[{paramId,normalizedValue}]})`. After saving, verify the values in a new instance.
- **Diagnosis** · `project.doctor({review})` compares the project, measurements and optional pitch `ranges`. It returns `issues`, `parts`, `edges` and `masking`. Use `audio.diagnose({...time.bars(1,4),tracks:["F1"]})` to remeasure with each track muted in turn. Differences describe the effect of that particular intervention. For temporary monitoring, Alt-click M or S on the mixer or track header. Clear monitoring with the top monitor button. History, exports and offline measurements retain the project mix.
- **Listening** · After `const r = await audio.review({captureAudio:true})`, use `await audio.reviewFull({review:r})` to listen to anonymous windows. Set `mode` to `diagnostic` to customize `query`. `audio.compare(a,b)` matches two captured versions by attenuating to the same integrated loudness, randomizes playback order and includes `order` in the result.
- **Recovery** · `history.checkpoint("Name")` saves the project in its current directory and waits for the write. Check `persisted`. The script parameter `operationId` deduplicates retries of recorded commits within a session and branch. If a direct operation fails partway through, inspect `committed`, `partial` and `recovery`, verify the actual version and repeat only unfinished work. Check the history if the process stopped after a host write but before working memory reached disk.
- **Memory and dependencies** · Update the outcome of a failure with `memory({issue:failureId,status:"resolved",value:"How it was fixed"})`. When saving code with `library`, declare its dependencies, for example `dependsOn:["sections","meter"]`. Other options include `tempo`, `chords`, `key` and `end`. Use an empty array for ordinary utility functions. After a change, preview or revise first and then explicitly confirm with `acceptFormChange:true`. Dependency fingerprints update only after a successful run.

### Parallel listening and export checks

By default, the primary model handles listening when it accepts audio input. After approval, `await studio.listen(...)` and `await audio.listen(...)` return `status:"queued"`, `receiptId` and `windows`. Audio is sent with the next primary model request in the current turn. The script receives no immediate `text` conclusion. Finish the script and wait for the primary model to hear the audio before submitting operations that depend on the result.

Anonymous windows still share conversation context. To isolate the conversation or use written observations directly inside a script, turn off the preference for native audio and configure a separate listening model. The host also uses that model when the primary model lacks audio input.

- Schedule independent `execute_script` calls in the same turn with `task:"listen"` and `task:"export"`. Each batch can contain up to three tasks. The first batch of audio must be approved for sending. Exports run in sequence. Independent tasks can reopen receipts with `studio.result`. Listening accepts known audio, project, track or clip IDs. Each export task allows one `studio.exportAudio` call. Project edits and ordinary scripts still run in order.
- `audio.reviewFull` processes up to three windows concurrently by default. Lower the limit with `parallel`. Each window has start and end times, an evaluation range and a listening receipt. In native listening, all windows in one step share the audio budget. Queued windows show `status:"queued"` and the report has `complete:false`. A separate listening model returns text for each window. In that case, `complete` refers only to the requested windows. Check `verification` in `memory` for coverage of the whole song.
- For failed or unqueued windows in `report.missing`, reuse the render and window settings in the next step. Call `audio.reviewFull({review:r,retryWindows:report.missing})` or `audio.compare(a,b,query,range,{order:report.order,missing:report.missing})`. The second call preserves the original A/B order. To compare a passage, supply a `range` such as `{start:32,end:48}`. Render both versions with the same beat intervals in `windows`. Each excerpt uses its own file's sample offsets and the integrated loudness of that interval for attenuation matching.
- Record a listening concern with `memory({hearing:receiptId,status:"open",value:"Check the release in the second section"})`. When you address it, pass `resolved` or `bypassed` with your rationale. Track listening coverage and resolved concerns separately.
- `studio.result({receiptId,tool:"exportAudio"})` validates the source and returns a typed result. Files appear in `path` and `stems`. Read the sample rate and duration from `master.sampleRate` and `master.durationSeconds`. In render results, `scoreReview.flaggedClips` is a count. Read `issues` for details.

## Tune an existing vocal clip

Use the installed singer ID, track and clip IDs and a ready phrase ID from the same revision. This example assumes the clip covers beats 1–2. The reads describe the current version. Writes join the draft. After committing, fetch the new phrase IDs and wait for synthesis before measuring again.

```ts
const caps = await vocal.capabilities(voiceId)
const current = await studio.getVocalClip({trackId, clipId})
const trace = await vocal.traces(trackId, clipId, phraseId, {
  parameter: "pitch_cents", maxPoints: 256
})
print(trace.seconds, trace.target.pitchCents)

if (caps.parameters.includes("pitch_cents")) {
  vocal.paint(trackId, clipId, {
    start: 1, end: 2, parameter: "pitch_cents", mode: "absolute",
    points: [{beat: 1, value: 6400}], fadeMs: 15
  })
}
if (caps.speakers.length > 1) {
  vocal.setup(trackId, clipId, {
    ...current.clip.tuning?.setup,
    speakerWeights: {[caps.speakers[0]]: 3, [caps.speakers[1]]: 1},
    blend: caps.speakers[1]
  })
}
```

- Keep enum values in snake_case and object keys in camelCase. Preserve speaker IDs exactly, including case and underscores. `vocal.setup` replaces the whole setup. Positive weights are normalized. Draw `speaker_mix` from 0 to 1 to move from that mixture to the blend target.
- Use `vocal.breath(trackId, clipId, noteId, 120)` only if `caps.breath` is true and a gap follows that note. Zero removes it. Use `vocal.syllable(trackId, clipId, syllable)`, `vocal.vibrato(trackId, clipId, noteId, value)` or `vocal.edit(trackId, clipId, edits)` for a batch including syllable pronunciation, phoneme timing or vibrato.
- For a single phrase and an enabled pitch predictor with `caps.pitchRetake`, define `const take = {endNoteId, scope: "pitch" as const, seed: 2}`. Desktop Script can preview with `await vocal.audition(trackId, clipId, phraseId, noteId, take)` before any writes. Queue the choice with `vocal.retake(trackId, clipId, noteId, take)`. Pass `null` to restore the original. Use `variance` or `both` only when the corresponding predictors support retakes.
