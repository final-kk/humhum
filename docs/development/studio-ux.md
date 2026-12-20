# Navigating the arrangement and reviewing agent edits

[简体中文](studio-ux.zh-CN.md) · [Docs](../README.md)

## Navigate a project

The arrangement toolbar adapts to the width of the arrangement pane. In a narrow pane, open **Global lanes** to toggle sections and chords or **Arrangement zoom** to adjust X and Y. When the ruler unit and division controls collapse, open **Snap mode & ruler settings** next to the magnet.

Choose **Overview** on the arrangement toolbar for a compact map. Use the top-right arrow to detach it into a window that can also dock. Drag the white frame or its edges to pan. Click outside it to center the view there. Shift-drag or use **Zoom to selection** to zoom in time and across tracks. Double-click a clip to locate it or empty space to fit the song.

Fitting the song changes the horizontal scale and preserves collapsed tracks and individual heights. Fitting the selection uses the time selection first, then the current clip. **Back** restores the previous viewport. View history is independent of project undo. Narrow windows group navigation actions under **View**.

- Use the X slider or Ctrl + wheel to zoom time proportionally. Minimum zoom fits the project. Double-click the slider for the default from preferences.
- Use the Y slider or Ctrl + Shift + wheel to adjust track heights. Double-click the slider or choose **Default height** to restore 86 px and clear per-track overrides while preserving collapsed tracks.
- Drag a track header’s lower edge to set its height (24–240 px). Drag the right edge of the ruler’s top-left area to resize headers (142–520 px). Double-click a divider to reset it. The view is saved with the current project.

Hover over a track name to see it in full. Double-click or select a track in the arrangement and press F2 to rename it. Use the numbering action or Shift + F2 to rename a batch with `{n}` and `{name}`. Confirming creates a single edit.

The overview highlights edits by default. You can disable following or follow the assistant automatically. Layers show recent actions, edits this turn, changes since the last checkpoint and auditioned ranges. They use receipts from the current session and omit external files with no timeline position. Checkpoint counts include only commits the assistant recorded in that session. Use project history for the full diff.

## Track colors and context menus

New tracks use the track name and sound source to choose a color. Related instruments receive similar shades. Unrecognized instruments use track order. Importing a DAWproject preserves colors supplied by the file.

- Click the color dot in a track header or mixer channel, or right-click a track header or clip and choose **Track color**. Pick a swatch, enter a six-digit hex color or switch back to automatic coloring. Clips share their track’s color.
- Ctrl-click individual track headers or Shift-click to select a range. Right-click a selected header to change all selected colors together. One undo restores the entire selection’s colors.
- In the color dot menu, choose **Organize all track colors…** and select instrument or track order. **Keep manual colors** is on by default. Older tracks with the original blue `#38bdf8` and no color source are eligible for reassignment. Opening a project alone leaves its colors intact.

Right-click a note to audition it, a fader to enter an exact value or reset it, or a dock tab to organize tabs. Menus group actions by purpose. Click outside or press Esc to dismiss. Text fields offer editing actions such as cut, copy, paste and select all. Password fields hide cut and copy.

## Use the dock and export audio

Select a tab to switch panels or use **+** to add one. Hover over a tab or focus it with the keyboard to reveal its **×** close button. The button stays visible on devices without hover. Drag a tab to reorder it, or focus it and press Alt + Left or Right. If the tabs extend beyond the available space, use the mouse wheel or the arrows on the right.

Select **Export** in the title bar to open **Master & export**. Choose the format, range and stem options, then select **Render and export** to write the files. To check loudness and frequency masking, open **Audio analysis** and choose **Start analysis** or **Analyze again**.

## Start a conversation

Once you configure a model, a new chat offers four suggestions based on the project and the available references in the composer. Selecting a suggestion appends the full question to your draft and keeps existing text and references. Edit the draft before sending it.

## Review a script

Expand a host-confirmed edit in chat to compare the plan, preview, changes, failures and parameter readback. Temporary notes used to probe sounds do not count as committed notes. Select a track, clip or point on a note chart to navigate. When the note is ambiguous, navigation locates the clip and time. See history for deleted objects. Right-click a clip for related agent activity.

For a script with historical commits, audition before and after under its card. Offline rendering leaves HEAD in place. Preview up to 128 beats at once, loop the result or attenuate the louder version by RMS. The start and end snapshots can include commits from other sources during the script.

Hover over or focus the status line under chat for usage, generation speed and running tools. Speed uses the last completed request’s output and the time from the first visible event to the final output event. An unavailable rate appears as “—”. Select the line to open the execution log. Selecting a step pauses automatic following.

Turn statistics cover model usage, changes, exceptions, retries and performance. Inspect tools, scripts, host actions and receipts by session, turn, step and attempt. Interrupted attempts show only recorded activity. You can copy or export a step with common sensitive fields filtered. Check user text, code and local paths before sharing. Reasoning summaries show only content the service makes public.

The status ring shows the last measured input divided by the input budget, with an estimate until usage arrives. The cache rate divides total cached input this turn by total input this turn. UI audit details remain separate from model messages.

## Monitoring and performance

Temporary monitoring on the transport makes mute, solo and loop changes apply only to live playback. Toggle it off to clear temporary switches and restore the previous loop. The mix’s existing mute and solo constraints remain in effect. Up to 32 tracks can participate. Temporary solo applies only to instrument and audio tracks. Volume, note edits and clip mutes still change the project.

Select CPU/RAM to open the performance monitor. Windows resource sampling runs once per second. Private memory and process I/O cover the desktop, daemon and their children. DSP peaks and P99 use received telemetry frames and may miss short spikes. Correlating dropouts with actions helps diagnosis but cannot establish the cause alone.

Receipts for instruments, plug-ins and renders can include available system memory, changes in private memory across the process group and new dropouts. Scripts can call `await studio.performance()`. Dynamic metrics stay out of the system prompt.

### Stable layout for live readings

Transport labels, adjacent controls and hit areas must stay in place when BPM, CPU, RAM, DSP, dropout counts and LUFS change. `tabular-nums` equalizes individual digits. A change from `9%` to `10%` still adds a character.

- Account for placeholders, signs, decimal points, units and the longest common value. Reserve fixed columns in `ch` or `em` for the actual font. Left-align labels, right-align readings and keep the BPM field width fixed. A minimum width, automatic content flow or a fixed group width can still allow internal movement.
- Truncate extreme values inside their columns. Show the full value in the monitor or tooltip. Change only the color for alerts. Adjust spacing or collapse secondary information based on available window width, independent of readings.
- At the same window and font size, alternate `—`, `9%`, `10%`, `99%`, `100%`, `+0`, `+9999`, `-9.1 LUFS` and `-19.1 LUFS`. Switch between 99 and 100 BPM. Compare each metric column, group and adjacent button with `getBoundingClientRect()`. Positions and widths must remain unchanged and common values must fit. Repeat with narrow windows, on both sides of breakpoints and at the largest font size.

## Listening

For current project objects, `listen` accepts absolute `bars` (one-based, inclusive end) or `beats` (exclusive end). For audio, use relative `start_seconds` and `end_seconds` or only `last_seconds`. Script accepts the corresponding camelCase fields.

Excerpts are trimmed before upload and sent as 16-bit PCM WAV with the original sample rate and mono or stereo layout. [Model setup](../guides/agent-models.md) explains native listening and how to share audio. When the main model’s step budget is exceeded, shorten the ranges of all samples together.

A dedicated listener limits each request to 19 MB. Long excerpts use windows with about two seconds of overlap. A single tool call has a 96 MiB local WAV budget including overlaps. Shorten the selection if it exceeds that limit. Observations are combined in order. Comparing across batches can differ from hearing the whole piece at once. Retrying the same question in the same turn reuses successful batches. Completion clears that cache.
