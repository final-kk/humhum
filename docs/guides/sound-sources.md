# Instruments, effects and virtual singers

[简体中文](sound-sources.zh-CN.md) · [Docs](../README.md) · [Your first project](first-project.md)

## Start with the built-in instruments

On the timeline, choose **Track → Built-in synth**. Try `Studio Grand` for melody, `Electric Bass` for bass and `Studio Acoustic Kit` for the beat. All 16 presets work without plug-ins, sample libraries or a knowledge pack.

## Use local VST3 plug-ins

1. Install and activate each plug-in following the vendor’s instructions. Install any required sound libraries separately.
2. Open **Preferences → VST3 plug-ins & instruments** and expand that section. Use the default folders or add your own under **Custom VST3 folders**.
3. Enable **Scan instruments and presets inside plug-ins** and select **Save and rescan**. With this option off, scanning updates only the plug-in list, leaving the sound index intact.
4. Add instruments from **Track → External VST3** and effects from the mixer’s effects rack. After editing a plug-in in its own window, choose **Sync** on the track or **Sync state** in the rack to save those changes to the project.

### The plug-in opens, but its sounds are missing

Try **Refresh sounds** for that plug-in in the catalog. humhum can index standard programs exposed by the plug-in and VST3 preset files. Vendor-specific libraries, snapshots and editing features may require a separate adapter.

Copy the complete adapter folder into `adapter/` beside `humhum-desktop.exe`. For example, `adapter/kontakt-vst3/` should contain `manifest.json` or `manifest.toml` directly. Rescan VST3 plug-ins. Developers can start with the [Dexed example](adapter-development.md) and [adapter protocol](../protocols/vst3-adapter.md).

## Help the agent find the right sound

Scanning finds local sounds. A knowledge pack adds aliases, descriptions and arranging guidance. Without a pack, playback and catalog search still work, but an agent asked for “a soft pad that leaves room for the vocal” may miss a suitable local instrument or effect. Try naming the plug-in and preset, then audition the same phrase with each candidate.

In MCP Tools mode, the agent can use `search_knowledge` for arranging suggestions and sound descriptions on demand, then `search_instruments` to check which sounds are available locally.

**We plan to include a Native Instruments (NI) knowledge pack by default in releases.** The AI-generated descriptions may be inaccurate. Use them for reference only and audition the sounds yourself. The current [build from source](../development/portable.md) omits the pack, its search model and vendor adapters. Install NI plug-ins and sound libraries separately.

Open **Preferences → Music knowledge base → Import knowledge pack** and select the `.hkb` file. The pack alone supports full-text search. For semantic search, select **Import model folder** to install the matching text embedding model. See [Linking sounds and correcting entries](music-knowledge.md).

## Add a virtual singer

humhum currently uses DiffSinger ONNX for local singing synthesis. This is an interim solution. We plan to support other vocal generation methods alongside it.

1. Install a compatible ONNX voicebank and vocoder separately. The voicebank folder should contain `dsconfig.yaml`. Put a bundled vocoder in its `dsvocoder/` subfolder. For shared vocoders, see [voicebank setup](../development/portable.md#virtual-singers).
2. Under **Preferences → Virtual singers (DiffSinger)**, add the voicebank folder and choose **Save and refresh voicebanks**.
3. Choose a singer under **Track → Virtual singer**, draw notes, assign lyrics and audition the phrase.

### Edit a sung phrase in the piano roll

Select a vocal clip and synthesize it. The solid line shows target pitch and the dashed line shows the singer’s prediction when available. Choose a lane to draw, connect or move points, erase a region, or edit pitch directly over the notes. Select notes to straighten, smooth, lock or clear a range. A lock captures the displayed control values. Re-synthesis may also change neighboring audio because the model uses phrase context.

The singer determines which lanes and settings appear. Multi-color singers can mix weighted voices and fade to another color. Use the phoneme row to move boundaries. Set the syllable language, pronunciation and duration weights in the pronunciation controls. To add an audible breath, select the note before a gap and specify the duration in milliseconds.

Open the singing and retake controls to compare the original with candidates. Only applying a take writes that choice. Keep the same singer, models and render settings for repeatable comparisons. Freeze the track to preserve exact audio.
