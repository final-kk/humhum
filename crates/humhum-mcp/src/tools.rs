use humhum_schema::SaveProjectArgs;
use humhum_schema::edits::*;
use humhum_schema::query::{ProjectReceiptAction, GetTrackArgs, GetClipArgs, QueryNotesArgs, QueryPage, ProjectFields};
use humhum_api::{ApiError, HumhumClient};
use humhum_schema::history::{
    BranchCreateArgs, BranchSourceArgs, BranchSwitchArgs, CompareProjectVersionsArgs, CreateCheckpointArgs,
    HistoryOperation, ListProjectHistoryArgs, MoveBranchHeadArgs,
};
use humhum_schema::profile::SetTrackProfileArgs;
use humhum_schema::vocal::{
    InspectVocalArgs, FindVocalVoicesArgs, SubmitVocalScore, VocalAction, VocalAudioArgs, VocalCatalogArgs, VocalClipArgs, VocalEdits, VocalPronunciationArgs, VocalRenderArgs,
};
use humhum_schema::vst3::{ScanVst3PluginsArgs,ListVst3PluginsArgs,PluginType,ListVst3ParametersArgs, SetVst3ParameterArgs};
use humhum_schema::vst3_adapter::{
    CallVst3AdapterCapabilityArgs, DescribeVst3AdapterCapabilityArgs,
    ListVst3AdapterCapabilitiesArgs, LoadInstrumentArgs, SearchInstrumentsArgs,
};
use humhum_schema::{
    BeatRange, BranchCommand, PluginInstanceId, TransportCommand, Vst3ParamInfo,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::str::FromStr;

#[derive(Debug)]
pub(crate) enum ToolError {
    Message(String),
    Transport(String),
}

impl ToolError {
    pub(crate) fn into_message(self) -> String {
        match self {
            Self::Message(m) | Self::Transport(m) => m,
        }
    }
}

impl From<String> for ToolError {
    fn from(s: String) -> Self {
        Self::Message(s)
    }
}

// Tool receipts and batch step parsing both need the daemon's own diagnostic.
pub(crate) fn api_message(error: ApiError) -> String {
    match error {
        ApiError::Status(status) if !status.message().is_empty() => status.message().to_owned(),
        other => other.to_string(),
    }
}

fn map_api_err(err: ApiError) -> ToolError {
    if err.is_connection_error() {
        ToolError::Transport(err.to_string())
    } else {
        ToolError::Message(api_message(err))
    }
}

#[must_use]
pub fn is_read_only_tool(name: &str) -> bool {
    matches!(
        name,
        "get_project_overview"
            | "get_audio_routing"
            | "audition_range"
            | "inspect_audio_media"
            | "get_track"
            | "get_clip"
            | "inspect_composition"
            | "query_notes"
            | "list_instrument_profiles"
            | "list_audio_devices"
            | "list_vst3_plugins"
            | "list_vst3_parameters"
            | "list_adapter_capabilities"
            | "describe_adapter_capability"
            | "search_instruments"
            | "probe_instrument"
            | "search_knowledge"
            | "find_vocal_voices"
            | "check_vocal_score"
            | "compile_vocal_phrase"
            | "check_vocal_pronunciation"
            | "vocal_status"
            | "get_vocal_clip"
            | "list_project_history"
            | "compare_project_versions"
    )
}

#[derive(Debug, Clone, Serialize)]
pub struct McpToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    #[serde(rename = "inputSchema")]
    pub input_schema: Value,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct EmptyArgs {}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RenderAndAnalyzeArgs {
    pub start_beat: Option<f64>,
    pub end_beat: Option<f64>,

}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Vst3InstanceArgs {
    pub instance_id: String,
}

fn schema_json<T: JsonSchema>() -> Value {
    serde_json::to_value(schemars::schema_for!(T)).unwrap_or_else(|_| json!({ "type": "object" }))
}

fn batch_schema() -> Value {
    let mut schema = schema_json::<ApplyProjectEdits>();
    if let Some(names) = schema["$defs"]["EditTool"]["enum"].as_array_mut() {
        names.retain(|name| name != "insert_from_reference" && name != "publish_program");
    }
    schema
}

#[must_use]
pub fn list_tools() -> Vec<McpToolSpec> {
    let mut tools = common_tools();
    tools.extend(crate::scripting::composition_tools());
    tools
}

pub fn common_tools() -> Vec<McpToolSpec> {
    vec![
        McpToolSpec { name: "get_workspace",description:"Check whether a project is open and get its active name and instance.",input_schema:serde_json::json!({"type":"object","properties":{},"additionalProperties":false}) },
        McpToolSpec { name: "close_project",description:"Close the active project and return to the welcome screen. Save pending edits first.",input_schema:serde_json::json!({"type":"object","properties":{},"additionalProperties":false}) },
        McpToolSpec { name: "new_project", description: "Create and activate a blank project. Omit model for ordinary editing or select score, linked, procedural, layered or merge. Save the current project first to retain unsaved edits.",
            input_schema: schema_json::<humhum_schema::media::NewProjectArgs>() },
        McpToolSpec { name: "open_project", description: "Open an existing project by a directory or project.humhum path relative to the project collection and activate its saved HEAD. Save current edits before switching.",
            input_schema: schema_json::<humhum_schema::media::OpenProjectArgs>() },
        McpToolSpec { name: "dawproject", description: "Exchange DAWproject files. preflight returns compatibility issues and a preparation ID. confirm_import creates and activates a new project directory. Export takes only a filename and returns the project-relative result. Also supports discard_import, verify_export, and reconnect_vst3.",
            input_schema: schema_json::<humhum_schema::dawproject::DawProjectOperation>() },
        McpToolSpec {
            name: "edit_midi_events",
            description: "Replace discrete MIDI controller and 14-bit pitch bend events in a clip-relative half-open beat range, or explicitly replace_all. For one controller use replace_cc with channel, cc, optional range and points [[beat,value]]. Channels are 1–16.",
            input_schema: schema_json::<EditMidiEvents>(),
        },
        McpToolSpec {
            name:"export_handoff",
            description:"Export one version to a new delivery folder with aligned reference mix, stems, optional dry tracks, editable MIDI, DAWproject, track map and migration notes. Returns the directory and conversion issues.",
            input_schema:schema_json::<humhum_schema::media::ExportHandoffArgs>(),
        },
        McpToolSpec {
            name: "export_midi",
            description: "Export the active arrangement as a Type 1 .mid file with editable notes, their MIDI channels, discrete controllers, pitch bend, tempo and meter maps. Muted clips are skipped. Supply only a filename. The returned path is project-relative.",
            input_schema: schema_json::<humhum_schema::media::ExportMidiArgs>(),
        },
        McpToolSpec {
            name: "find_vocal_voices",
            description: "Find singers by language. scope=installed (default) provides directly usable voice objects. scope=available lists publisher releases, installation status and language or voice-type filters. Only scope=available accepts voice_type or monolingual.",
            input_schema: schema_json::<FindVocalVoicesArgs>(),
        },
        McpToolSpec {
            name:"compile_vocal_phrase",
            description:"Read-only. Compile a score with text or grouped syllables. Dedupe voice dictionary lookups, plan consonant and vowel boundaries, breath gaps and accents. Controls use first note_key. Inspect issues, then submit the returned score. Explicit phonemes are preserved.",
            input_schema:schema_json::<humhum_schema::vocal::CompileVocalPhrase>(),
        },
        McpToolSpec {
            name: "check_vocal_pronunciation",
            description: "Check 1–64 short lyric units against the selected singer and language without editing or rendering. Look up whole dictionary words (for example city) to get their phonemes; split the returned phonemes across note syllables when needed. Also verifies explicit phoneme symbols. Use the returned errors to fix unresolved units before committing a score.",
            input_schema: schema_json::<VocalPronunciationArgs>(),
        },
        McpToolSpec {
            name: "check_vocal_score",
            description: "Validate a proposed short vocal score, using the same input as submit_vocal_score. Returns unresolved syllables, estimated vowel timing and unsupported expression parameters without committing or synthesizing. Use this for a diagnostic-only request. Submission runs this check automatically.",
            input_schema: schema_json::<SubmitVocalScore>(),
        },
        McpToolSpec {
            name: "submit_vocal_score",
            description: "Submit a short sung passage. Use a voice from find_vocal_voices and stable local note_keys. New track and clip IDs are generated. Beats are clip-relative. Syllables inherit the track language. Use check_vocal_score for pronunciation diagnostics alone or apply_project_edits with preview=true for a project diff.",
            input_schema: schema_json::<SubmitVocalScore>(),
        },
        McpToolSpec {
            name: "edit_vocal_score",
            description: "Atomically patch an existing vocal clip after reading it. Check installed voice capabilities. paint edits a clip-local range only (absolute pitch in MIDI cents or offset in cents). set_setup replaces the complete setup. set_take selects a seeded note range. set_breath inserts AP in an existing gap. set_curve replaces the whole lane.",
            input_schema: schema_json::<VocalEdits>(),
        },
        McpToolSpec {
            name: "get_vocal_clip",
            description: "Inspect the vocal score, phrases and synthesis diagnostics. Optional traces selects a ready phrase by phrase_id, parameter and relative seconds. Predicted and target pitch_cents are absolute MIDI cents. To wait for an existing render, pass its wait object to render_vocal.",
            input_schema: schema_json::<ProjectFields<InspectVocalArgs>>(),
        },
        McpToolSpec {
            name: "vocal_status",
            description: "Project-wide vocal synthesis status, grouped by clip on a single version. Wait up to 30 seconds for pending phrases. Does not re-submit successful or failed phrases.",
            input_schema: schema_json::<humhum_schema::vocal::VocalStatusArgs>(),
        },
        McpToolSpec {
            name: "render_vocal",
            description: "Synthesize a clip or wait for a previous render using its wait object. wait_seconds defaults to 20, zero returns immediately. Ready phrases include audio references for audition. Failed phrases include their errors.",
            input_schema: schema_json::<VocalRenderArgs>(),
        },
        McpToolSpec {
            name: "automation_gesture",
            description: "Arm Touch, Latch or Write for a mixer or VST3 automation lane. Start playback, send touch, move and release with the returned pass_id. Touch follows the saved curve after release; Latch holds; Write records from play. Stop or finish commits once. Cancel discards the pass. Status reports the live pass.",
            input_schema:schema_json::<humhum_schema::automation::AutomationGesture>(),
        },
        McpToolSpec {
            name: "freeze_track",
            description: "Freeze, refresh, thaw or inspect track output buses. Bus 0 is post-insert pre-fader. Use an auxiliary port's instance_id and bus_index from status, or omit outputs to freeze all routed ports. Frozen WAVs travel with native packages. Inspect stale flags after source edits.",
            input_schema: schema_json::<humhum_schema::freeze::FreezeOperation>(),
        },
        McpToolSpec {
            name: "recover_audio_asset",
            description: "Restore a missing audio asset in a closed project directory using a local WAV or FLAC. Use the relative_path returned by inspect_audio_media missing_in_package. Historical files must match their original SHA-256.",
            input_schema: schema_json::<humhum_schema::media::RecoverAudioAsset>(),
        },
        McpToolSpec {
            name: "inspect_audio_media",
            description: "List audio sources, missing-file diagnostics and all referencing events, or query signed waveform extrema for a source-frame range with up to 4096 bins.",
            input_schema: schema_json::<humhum_schema::media::InspectAudioMedia>(),
        },
        McpToolSpec {
            name: "get_audio_routing",
            description: "List the native input/output bus indexes, names, channel counts and enabled flags of loaded VST3 instances and the configured sidechain, auxiliary-output and physical cue routes. Pair 1 is master, pair 2 is hardware channels 3 and 4. Continue with next_cursor.",
            input_schema: schema_json::<ProjectFields<QueryPage>>(),
        },
        McpToolSpec {
            name: "get_project_overview",
            description: "Progressive L1 read: compact overview of active branch, paginated track indexes (up to 64 clips per track; use get_track for later clips), global context (use fields [\"global\"] for tempo_map, key, sections and chord_track), master bus, constraints, tracks, and clip indexes (without note payloads).",
            input_schema: schema_json::<ProjectFields<QueryPage>>(),
        },
        McpToolSpec {
            name: "get_track",
            description: "Read one track, its inserts, sends, clip index and recorded takes. Top-level fields include mixer (contains volume_db and pan), source, dsp_chain, sends, clips and automation. Set include_monitor_path to trace live input through the compiled graph, including plugin latency, sidechains, master and cue outputs.",
            input_schema: schema_json::<ProjectFields<GetTrackArgs>>(),
        },
        McpToolSpec {
            name: "get_clip",
            description: "Progressive L3 read: fetch a single clip's notes and expression lanes. Select top-level fields such as notes, syllables, start_beat and duration_beats directly, without a clip wrapper. Continue next_cursor with identical filters and limit to read all notes, discrete MIDI events and expression points. Optional beat_range uses a global half-open interval [start_beat, end_beat) (notes by overlap, expression points by start_beat <= global_beat < end_beat); returned note start_beat and expression beat remain relative to clip start_beat.",
            input_schema: schema_json::<ProjectFields<GetClipArgs>>(),
        },
        McpToolSpec {
            name: "query_notes",
            description: "Progressive L4 read: query notes across one or more tracks within a section_id or global beat_range [start_beat, end_beat) (beat_range takes precedence if both are provided; omitting both errors). Continue with next_cursor when present.",
            input_schema: schema_json::<ProjectFields<QueryNotesArgs>>(),
        },
        McpToolSpec {
            name: "list_instrument_profiles",
            description: "List available semantic InstrumentProfiles (articulations, keyswitches, CC mappings).",
            input_schema: schema_json::<EmptyArgs>(),
        },
        McpToolSpec {
            name: "set_global_context",
            description: "Edit project name, tempo (20–300 BPM, truncated to 3 decimals; bpm replaces the entire map, tempo_map sets individual points), meter, key, and saved loop region. Supply time_signatures to replace the full meter map, or numerator/denominator to edit beat 0. Omit fields to preserve them. Set loop_region=null to clear the saved range.",
            input_schema: schema_json::<SetGlobalContextArgs>(),
        },
        McpToolSpec {
            name: "edit_chords",
            description: "Upsert or remove one chord, replace a beat range, or explicitly replace_all. Chords use absolute project beats.",
            input_schema: schema_json::<EditChordsArgs>(),
        },
        McpToolSpec {
            name: "add_track",
            description: "Add a new Instrument, Audio, or Bus track with optional NativeSynth preset and profile.",
            input_schema: schema_json::<AddTrackArgs>(),
        },
        McpToolSpec {
            name: "write_notes",
            description: "Insert new MIDI notes using clip-relative start_beat. Omit clip_id to create a clip. Existing note IDs conflict. For linked techniques use performance.transition_from. Notes can be [pitch,start_beat,duration_beats,velocity_midi 1..127] or objects (velocity 0..1).",
            input_schema: schema_json::<WriteNotesInput>(),
        },
        McpToolSpec {
            name: "inspect_composition",
            description: "Read model (null for ordinary projects), available_operations, generator_available, musical links, sources, layers and generation revisions. For a clip_id, source includes inert program text and performance shows resolved onsets with section and chord references. Use get_clip before editing.",
            input_schema: schema_json::<ProjectFields<humhum_schema::query::InspectComposition>>(),
        },
        McpToolSpec {
            name: "edit_composition",
            description: "Edit one occurrence after get_clip. Score transform, Linked bind/refresh, Layered capture then record_layer/set_layer/rebase, Merge capture then rebase another proposal. Bake detaches without changing the realized score. Use apply_project_edits preview for comparisons.",
            input_schema: schema_json::<humhum_schema::composition::EditComposition>(),
        },
        McpToolSpec {
            name: "edit_arrangement",
            description: "Edit tracks, sections and clips. duplicate_tracks creates independent copies of track_ids (placement each/group/end, copies 1..32, optional contents) and returns duplicates by source. edit_audio_event trims edges, slips source, or adjusts gain and fades. crossfade_events uses the overlap. edit_timeline_range copies, moves or deletes a range across selected tracks. relink_audio_media replaces shared source references. move_clip supports target_track_id. split_clip returns left_clip_id and right_clip_id.",
            input_schema: schema_json::<ArrangementEdit>(),
        },
        McpToolSpec {
            name: "apply_project_edits",
            description: "Commit related edits in a single undo step. Use ordinary tool names and args. Use as to bind $alias for a primary ID or $alias.right_clip_id after a split. preview=true returns only the diff.",
            input_schema: batch_schema(),
        },
        McpToolSpec { name: "delete_notes", description: "Delete the supplied note IDs on one clip.", input_schema: schema_json::<DeleteNotesArgs>() },
        McpToolSpec {
            name: "replace_notes",
            description: "Read all get_clip notes on the current version before replacing a clip. Other events are unchanged. Notes can be [pitch,start_beat,duration_beats,velocity_midi 1..127] or objects (velocity 0..1).",
            input_schema: schema_json::<ReplaceNotesArgs>(),
        },
        McpToolSpec {
            name: "patch_notes",
            description: "Read target notes with get_clip or query_notes. Patch by patches[{note_id,...}] or select {pitch,channel,start_beat,range,note_ids} or {all:true} and set {pitch,transpose,start_beat,shift_beats,duration_beats,channel,velocity (0..1),velocity_midi (1..127)}. All fields optional. Clip-local beats, range selects onsets.",
            input_schema: schema_json::<PatchNotesInput>(),
        },
        McpToolSpec {
            name: "set_track_profile",
            description: "Assign a listed performance profile after matching its required patch and playback mode. The profile maps note techniques and expression to MIDI.",
            input_schema: schema_json::<SetTrackProfileArgs>(),
        },
        McpToolSpec {
            name: "set_expression_curve",
            description: "Edit a symbolic clip expression lane using replace_all or replace_range. Points and range are clip-relative beats.",
            input_schema: schema_json::<SetExpressionCurveArgs>(),
        },
        McpToolSpec {
            name: "edit_constraint",
            description: "Upsert or remove a cross-track constraint.",
            input_schema: schema_json::<EditConstraintArgs>(),
        },
        McpToolSpec {
            name: "update_mixer",
            description: "Edit a track or master mixer. target is a track ID or master. Set volume_db or adjust gain_delta_db. Track targets additionally support pan, solo, mute and output_bus_id.",
            input_schema: schema_json::<UpdateMixerArgs>(),
        },
        McpToolSpec {
            name: "edit_effect_chain",
            description: "Insert, remove or move one effect on target track or master. For insert use an effect such as {type: reverb, wet: 0.2} or external_vst3. Omitted native parameters use engine defaults. For move, specify before_node_id or omit it to move to the end.",
            input_schema: schema_json::<EditEffectChainArgs>(),
        },
        McpToolSpec {
            name: "update_effect",
            description: "Update enabled or selected native effect fields by target and node_id. Omitted settings retain their current values. For plugin parameters use set_vst3_parameter.",
            input_schema: schema_json::<UpdateEffectArgs>(),
        },
        McpToolSpec {
            name: "edit_audio_route",
            description: "Connect or disconnect a VST3 auxiliary output to a bus, a track to an effect sidechain, or a cue send to an output pair. Use get_audio_routing to find enabled auxiliary buses 1–7. Bus 0 is the main path. Hardware pair 2 is channels 3 and 4.",
            input_schema: schema_json::<humhum_schema::routing::EditAudioRoute>(),
        },
        McpToolSpec {
            name: "edit_send",
            description: "Upsert or remove a single auxiliary send identified by track_id and target_bus. Adjust gain_delta_db or set gain_db. replace_all explicitly replaces the whole send list.",
            input_schema: schema_json::<EditSendArgs>(),
        },
        McpToolSpec {
            name: "undo",
            description: "Undo the most recent CQRS command on the active branch.",
            input_schema: schema_json::<EmptyArgs>(),
        },
        McpToolSpec {
            name: "redo",
            description: "Redo a previously undone CQRS command on the active branch.",
            input_schema: schema_json::<EmptyArgs>(),
        },
        McpToolSpec {
            name: "branch_create",
            description: "Create an arrangement branch. Omit from for active HEAD or select a branch, commit, or checkpoint. Use branch_switch to start editing it.",
            input_schema: schema_json::<BranchCreateArgs>(),
        },
        McpToolSpec {
            name: "branch_switch",
            description: "Switch the active branch for live playback and editing.",
            input_schema: schema_json::<BranchSwitchArgs>(),
        },
        McpToolSpec {
            name: "branch_merge",
            description: "Three-way structural merge of source_branch into the active branch using their common ancestor. Preserves non-conflicting changes and rejects conflicts atomically. Use branch_replace for wholesale overwrite.",
            input_schema: schema_json::<BranchSourceArgs>(),
        },
        McpToolSpec {
            name: "branch_replace",
            description: "Wholesale overwrite of the active branch with the source branch HEAD. The active branch stays selected and its previous HEAD remains recoverable.",
            input_schema: schema_json::<BranchSourceArgs>(),
        },
        McpToolSpec {
            name: "list_project_history",
            description: "Read the commit graph, active HEAD, branch tips, named checkpoints, and recent HEAD movements. Use next_cursor to page further. Set view=branches for branch tips only.",
            input_schema: schema_json::<ListProjectHistoryArgs>(),
        },
        McpToolSpec {
            name: "create_checkpoint",
            description: "Pin an immutable project commit by name. Defaults to active HEAD. Set persist=true to save the current project in place and wait for disk confirmation. HEAD and redo stay in place.",
            input_schema: schema_json::<CreateCheckpointArgs>(),
        },
        McpToolSpec {
            name: "compare_project_versions",
            description: "Compare two historical snapshots by commit hash or checkpoint. Omit to to compare against the active HEAD. Reports changed project fields and tracks.",
            input_schema: schema_json::<CompareProjectVersionsArgs>(),
        },
        McpToolSpec {
            name: "move_branch_head",
            description: "On explicit user request, move only the active branch to a commit or checkpoint in its history. This is one undoable action. Use list_project_history to find targets first.",
            input_schema: schema_json::<MoveBranchHeadArgs>(),
        },
        McpToolSpec {
            name: "render_and_analyze",
            description: "Super-realtime headless offline bounce returning LUFS, True Peak, 64-band FFT spectrum, per-track telemetry, and cross-track masking hotspots.",
            input_schema: schema_json::<RenderAndAnalyzeArgs>(),
        },
        McpToolSpec {
            name: "transport_control",
            description: "Control runtime playback including play, pause, stop, seek, set_loop and audition_note. set_loop toggles the saved project range. Stopping or pausing recording commits the take and reports its clip IDs and version.",
            input_schema: schema_json::<TransportControlArgs>(),
        },
        McpToolSpec {
            name: "list_audio_devices",
            description: "List local audio input and output endpoints, available channel counts, and MIDI ports for the selected backend. Channel numbers start at 1.",
            input_schema: schema_json::<humhum_schema::device::ListAudioDevicesArgs>(),
        },
        McpToolSpec {
            name: "set_track_input",
            description: "Route an audio track to a mono channel or stereo pair on the current interface, or select the inbound MIDI channel for an instrument track. Channel numbers start at 1. Pass null for the default input.",
            input_schema: schema_json::<humhum_schema::device::SetTrackInputArgs>(),
        },
        McpToolSpec {
            name: "audition_range",
            description: "Audition an absolute beat range of up to eight seconds from the mix, a historical commit, a take or comp. Return measured levels; request include_audio on audio-capable MCP clients for a stereo WAV. Solo isolates the take track with its effects.",
            input_schema: schema_json::<humhum_schema::takes::RangeAudition>(),
        },
        McpToolSpec {
            name: "edit_take_comp",
            description: "Select a recorded take for an absolute beat range, or replace the whole comp. Get take IDs from get_track. The original performances remain available and the edit can be undone.",
            input_schema: schema_json::<humhum_schema::takes::EditTakeComp>(),
        },
        McpToolSpec {
            name: "recording_control",
            description: "Query input meters, latency and capture errors, arm tracks, independently monitor the full plugin chain, set local recording latency compensation, or start, stop and commit, or cancel an audio/MIDI take.",
            input_schema: schema_json::<humhum_schema::device::RecordCommand>(),
        },
        McpToolSpec {
            name: "scan_vst3_plugins",
            description: "Refresh the shared plugin and sound index. Returns totals, warnings for partial results and failures. Uses the configured VST3 roots. Use cached list_vst3_plugins or search_instruments first.",
            input_schema: schema_json::<ScanVst3PluginsArgs>(),
        },
        McpToolSpec {
            name: "list_vst3_plugins",
            description: "Filter cached plugins by name, vendor or type. Use id as plugin_id for component selection or adapter targets.",
            input_schema: schema_json::<ListVst3PluginsArgs>(),
        },
        McpToolSpec {
            name: "list_adapter_capabilities",
            description: "List available adapter capabilities for a target. Filter by category or intent; availability diagnostics and next_cursor are returned. Set include_schema=true for input and output schemas in the same response.",
            input_schema: schema_json::<ListVst3AdapterCapabilitiesArgs>(),
        },
        McpToolSpec {
            name: "search_knowledge",
            description: "Retrieve local music knowledge, roles, playing or arranging suggestions. Use kind=guide for arranging, or query an i_ ID from search_instruments for an exact match. Treat content as reference only. Search available sounds with search_instruments before loading. Never infer control mappings from prose.",
            input_schema: schema_json::<humhum_schema::knowledge::SearchKnowledgeArgs>(),
        },
        McpToolSpec {
            name: "search_instruments",
            description: "Search local playable sounds by musical role, timbre, category or name in Chinese or English. For instruments use set_track_source source {type: instrument, id}. For effects specify the exact plugin name or id, then call_adapter_capability instrument.load@1 on that instance with instrument_id.",
            input_schema: schema_json::<SearchInstrumentsArgs>(),
        },
        McpToolSpec {
            name: "save_project",
            description: "Save the current project. Supply a new collection-relative directory for Save As. The entry file is project.humhum.",
            input_schema: schema_json::<SaveProjectArgs>(),
        },
        McpToolSpec {
            name: "import_media",
            description: "Import MIDI, WAV, or FLAC files using / separated relative paths (scope project or configured import directory) at a project beat. Omit target_track_id to create matching tracks. One undo step.",
            input_schema: schema_json::<humhum_schema::media::ImportMediaArgs>(),
        },
        McpToolSpec {
            name: "export_audio",
            description: "Export the active branch as WAV 24-bit, WAV 32-bit float, or FLAC, optionally with aligned stems and target master loudness. Pass a filename only. The host returns project-relative paths under exports/<batch>/.",
            input_schema: schema_json::<humhum_schema::media::ExportAudioArgs>(),
        },
        McpToolSpec {
            name: "set_automation_lane",
            description: "Edit an automation lane with action replace_range or replace_all. Points and range use absolute project beats. VST3 targets use the native param_id.",
            input_schema: schema_json::<EditAutomationArgs>(),
        },
        McpToolSpec {
            name: "describe_adapter_capability",
            description: "Read the argument and result schemas and effects for an adapter capability on a specific target.",
            input_schema: schema_json::<DescribeVst3AdapterCapabilityArgs>(),
        },
        McpToolSpec {
            name: "call_adapter_capability",
            description: "Run a versioned adapter capability on a target. Pass the arguments from its discovered schema. Use describe_adapter_capability when you need the schema for a single capability.",
            input_schema: schema_json::<CallVst3AdapterCapabilityArgs>(),
        },
        McpToolSpec {
            name: "probe_instrument",
            description: "Probe a native synth or VST3 instrument offline. Strong attacks above tails count as signal. Ambiguous attacks get a longer gap and up to two isolated retests per scan. Test pitches at MIDI velocities without editing or playback. Reports peak, onset and residual tail per note; quiet or inconclusive is not proof of an unmapped key.",
            input_schema: schema_json::<humhum_schema::vst3_adapter::ProbeInstrumentArgs>(),
        },
        McpToolSpec {
            name: "set_track_source",
            description: "Assign a native sound, vocal voice, plugin component, or sound by short id from search_instruments to an existing track, preserving its clips. Use searched instrument selections as single calls. Native sources and plugin components can also be used in an edit batch.",
            input_schema: schema_json::<SetTrackSourceArgs>(),
        },
        McpToolSpec {
            name: "set_plugin_editor_open",
            description: "Set the native window of a loaded VST3 instance open or closed.",
            input_schema: schema_json::<PluginEditorArgs>(),
        },
        McpToolSpec {
            name: "capture_plugin_state",
            description: "Capture manual native plugin window changes into the current project and report the committed version.",
            input_schema: schema_json::<Vst3InstanceArgs>(),
        },
        McpToolSpec {
            name: "list_vst3_parameters",
            description: "Read live VST3 parameter values. Use name_query with a small limit, or param_id for exact readback by stable native ID. Set automatable_only=true to filter to automatable parameters. Results include index, native param_id, name, unit label, normalized value, step count and display text. Use next_offset to page through matches.",
            input_schema: schema_json::<ListVst3ParametersArgs>(),
        },
        McpToolSpec {
            name: "load_instruments",
            description: "Stage searched instruments on distinct tracks in parallel. Install all in one commit or leave the project unchanged.",
            input_schema: schema_json::<humhum_schema::vst3_adapter::LoadInstrumentsArgs>(),
        },
        McpToolSpec {
            name: "set_vst3_parameters",
            description: "Apply multiple distinct native param_id values on one instance in order. Verify the saved state in a fresh worker and commit once or fail atomically.",
            input_schema: schema_json::<humhum_schema::vst3::SetVst3ParametersArgs>(),
        },
        McpToolSpec {
            name: "set_vst3_parameter",
            description: "Write a normalized value to the native param_id returned by list_vst3_parameters on this instance. Reports verified readback and committed_version.",
            input_schema: schema_json::<SetVst3ParameterArgs>(),
        },
    ]
}

fn parse_plugin_instance_id(s: &str) -> Result<humhum_schema::PluginInstanceId, String> {
    humhum_schema::PluginInstanceId::from_str(s)
        .map_err(|e| format!("invalid plugin instance_id '{s}': {e}"))
}

fn validate_beat_range(r: BeatRange) -> Result<BeatRange, String> {
    if !r.start_beat.is_finite() || !r.end_beat.is_finite() || r.end_beat <= r.start_beat {
        return Err(format!(
            "invalid beat_range: start_beat ({}) must be finite and < end_beat ({})",
            r.start_beat, r.end_beat
        ));
    }
    Ok(r)
}

pub async fn dispatch_tool(
    client: &mut HumhumClient,
    name: &str,
    args: Value,
) -> Result<Value, String> {
    if name == "run_generator" {
        return crate::scripting::run(client, name, args, None).await;
    }
    dispatch_tool_detailed(client, name, args)
        .await
        .map_err(ToolError::into_message)
}

/// Provide actionable context in both MCP error content and desktop receipts.
pub fn failure_receipt(tool: &str, message: &str) -> Value {
    if message.starts_with("step ") && message.contains("\nstep ") {
        let errors: Vec<_> = message.lines().filter(|line| line.starts_with("step "))
            .map(|line| failure_receipt(tool, line)).collect();
        return json!({"tool":tool, "error":"Batch validation failed", "error_code":"batch_validation_failed",
            "step":errors[0]["step"], "failures":errors});
    }
    let (step, detail) = message
        .strip_prefix("step ")
        .and_then(|s| s.split_once(": "))
        .map_or((None, message), |(s, m)| (Some(s), m));
    let (code, hint) = if detail.contains("note read conflict") {
        ("note_read_conflict", "Read get_clip on the current branch and replan only the intended changes.")
    } else if detail.contains("alias") {
        (
            "invalid_reference",
            "Use an earlier step in this group and a declared result field.",
        )
    } else if detail.contains("unknown tool") {
        (
            "unknown_tool",
            "Consult the current tool catalog for the supported name.",
        )
    } else {
        (
            "tool_error",
            "Check the reported argument or target and retry the corrected call.",
        )
    };
    let mut result = json!({"tool":tool,"error":message,"error_code":code,"hint":hint});
    if let Some((number, name)) = step.and_then(|s| s.split_once(" (")) {
        result["step"] = json!(number.parse::<usize>().ok());
        result["step_tool"] = json!(name.trim_end_matches(')'));
    }
    if let Some(field) = detail.split('`').nth(1) {
        result["field"] = json!(field);
    }
    if result.get("field").is_none()
        && let Some((path, _)) = detail.split_once(": ")
        && !path.is_empty()
        && path != "."
        && !path.contains(' ')
    {
        result["field"] = json!(path);
    }
    result
}
pub use humhum_edit::vocal_write_ids;

pub fn vocal_audio_spec() -> McpToolSpec {
    McpToolSpec {
        name: "read_vocal_audio",
        description: "Return up to 8 seconds of a locally rendered phrase as an audio block. Call only when the user explicitly authorizes giving the waveform to this client.",
        input_schema: schema_json::<VocalAudioArgs>(),
    }
}

pub async fn read_vocal_audio(client: &mut HumhumClient, input: Value) -> Result<Vec<u8>, String> {
    let args: VocalAudioArgs = serde_json::from_value(input).map_err(|error| error.to_string())?;
    client.vocal_operation(&VocalAction::ReadAudio {
        track_id: args.clip.track_id, clip_id: args.clip.clip_id, phrase_id: args.phrase_id,
        candidate:args.candidate,offset_seconds: args.offset_seconds, duration_seconds: args.duration_seconds,
    }).await.map(|(_, audio)| audio).map_err(|error| error.to_string())
}

fn project_fields(mut result: Value, fields: Option<Vec<String>>) -> Result<Value, ToolError> {
    if let (Some(keys), Some(object)) = (fields, result.as_object_mut()) {
        if keys.is_empty() { return Err("fields cannot be empty".to_string().into()); }
        if let Some(unknown) = keys.iter().find(|k| !object.contains_key(*k)) {
            return Err(format!("unknown field {unknown}; available: {}", object.keys().cloned().collect::<Vec<_>>().join(", ")).into());
        }
        object.retain(|k, _| matches!(k.as_str(), "id" | "track_id" | "clip_id" | "version" | "next_cursor" | "page_cursor")
            || keys.contains(k));
    }
    Ok(result)
}

fn resolve_scoped(root:&str,file:&str)->Result<String,ToolError>{
    humhum_paths::resolve_under(std::path::Path::new(root),file).map(|p|p.display().to_string()).map_err(|e|ToolError::Message(e.to_string()))
}
async fn resolve_recovery(client:&mut HumhumClient,mut args:humhum_schema::media::RecoverAudioAsset)->Result<humhum_schema::media::RecoverAudioAsset,ToolError>{
    let settings=client.get_settings().await.map_err(map_api_err)?;
    let paths=&settings.settings.paths;
    args.package_path=resolve_scoped(paths.project_directory.as_deref().unwrap_or(&settings.default_projects_dir),&args.package_path)?;
    args.replacement_path=resolve_scoped(paths.import_directory.as_deref().ok_or_else(||ToolError::Message("请配置导入目录".into()))?,&args.replacement_path)?;
    Ok(args)
}

pub(crate) async fn dispatch_tool_detailed(
    client: &mut HumhumClient,
    name: &str,
    mut args: Value,
) -> Result<Value, ToolError> {
    if matches!(name, "set_vst3_parameter" | "set_vst3_parameters") {
        humhum_schema::numeric::edit_wire(&mut args).map_err(ToolError::Message)?;
    }
    let relative=|file:&str|humhum_paths::validate_relative(file).map_err(|e|ToolError::Message(e.to_string()));
    match name {
        "start_composition" => {
            let a: humhum_schema::scripting::StartComposition = serde_json::from_value(args).map_err(|e| e.to_string())?;
            let overview = crate::scripting::overview(client).await?;
            let version = serde_json::from_value(overview["version"].clone()).map_err(|e| e.to_string())?;
            let cmd = humhum_schema::Command::StartComposition {model:a.model, intent:a.intent};
            let reply = client.commit_edit_receipt(&cmd, version).await.map_err(map_api_err)?;
            Ok(json!({"model":a.model,"intent":a.intent,"available_operations":a.model.operations(),
                "committed_version":reply.project_version,"diffs":reply.diffs}))
        }
        "publish_program" | "insert_from_reference" => Err("Internal edit only".to_string().into()),
        name if crate::edits::is_edit(name) || name == "apply_project_edits" => {
            crate::edits::execute(client, name, args).await.map_err(ToolError::Message)
        }
        "get_workspace"|"close_project"=>{
            let snap=if name=="get_workspace"{client.get_workspace().await}else{client.close_project().await}.map_err(map_api_err)?;
            Ok(json!({"active":snap.active.map(|p|json!({"name":p.name,"instance_id":p.instance_id,"dirty":p.dirty})),"startup_error":snap.startup_error}))
        }
        "new_project" | "open_project" | "import_media" => {
            let invalid=|e:serde_json::Error| e.to_string();
            let action=match name {
                "new_project"=>ProjectReceiptAction::New(serde_json::from_value(args).map_err(invalid)?),
                "open_project"=>ProjectReceiptAction::Open(serde_json::from_value(args).map_err(invalid)?),
                _=>{
                    let a:humhum_schema::media::ImportMediaArgs=serde_json::from_value(args).map_err(invalid)?;
                    if a.generated.is_some() { return Err("Generated audio must be inserted from the desktop.".to_string().into()); }
                    for path in &a.paths {relative(path)?;}
                    ProjectReceiptAction::Import(a)
                },
            };
            client.project_receipt(&action).await.map_err(map_api_err)
        }
        "dawproject" => {
            use humhum_schema::dawproject::DawProjectOperation as Op;
            let a = serde_json::from_value(args).map_err(|e|e.to_string())?;
            let destination=match &a {
                Op::Preflight{source_path,..}=>{relative(source_path)?;None},
                Op::ConfirmImport{destination_path,..}=>{relative(destination_path)?;Some(destination_path.clone())},
                _=>None,
            };
            let mut reply = client.daw_project_operation(&a, None).await.map_err(map_api_err)?;
            if destination.is_some(){reply.destination_path=destination;}
            serde_json::to_value(reply).map_err(|e| e.to_string().into())
        }
        "check_vocal_score" => {
            let score = serde_json::from_value(args).map_err(|error| error.to_string())?;
            client.vocal_operation(&VocalAction::CheckScore { score, preceding: Vec::new() })
                .await.map(|(result, _)| result).map_err(map_api_err)
        }
        "compile_vocal_phrase"=>crate::phrase::compile(client,serde_json::from_value(args).map_err(|e|e.to_string())?).await.map_err(Into::into),
        "check_vocal_pronunciation" => {
            let args = serde_json::from_value(args).map_err(|error| error.to_string())?;
            client.vocal_operation(&VocalAction::CheckPronunciation { args })
                .await.map(|(result, _)| result).map_err(map_api_err)
        }
        "find_vocal_voices" => {
            let args: FindVocalVoicesArgs =
                serde_json::from_value(args).map_err(|error| error.to_string())?;
            let language = match args {
                FindVocalVoicesArgs::Installed { language, .. } => language,
                FindVocalVoicesArgs::Available { language, voice_type, monolingual, .. } => {
                    let (mut result, _) = client
                        .vocal_operation(&VocalAction::VoiceCatalog {
                            args: VocalCatalogArgs { language, voice_type, monolingual },
                        })
                        .await
                        .map_err(map_api_err)?;
                    for voice in result["catalog"].as_array_mut().into_iter().flatten() {
                        voice["availability"] = json!(if voice["installed"] == true {
                            "installed"
                        } else {
                            "requires_install"
                        });
                    }
                    return Ok(json!({"scope":"available","voices":result["catalog"]}));
                }
            };
            let (mut result, _) = client
                .vocal_operation(&VocalAction::ListVoices)
                .await
                .map_err(map_api_err)?;
            if let Some(voices) = result["voices"].as_array_mut() {
                if let Some(language) = language {
                    voices.retain(|voice| {
                        voice["supported_languages"]
                            .as_array()
                            .is_some_and(|codes| {
                                codes
                                    .iter()
                                    .any(|code| code.as_str() == Some(language.as_str()))
                            })
                    });
                }
                for voice in voices {
                    if let Some(fields) = voice.as_object_mut() {
                        fields.remove("path");
                        fields.insert("availability".into(), json!("installed"));
                    }
                }
            }
            Ok(result)
        }
        "get_vocal_clip" => {
            let ProjectFields { query: InspectVocalArgs { track_id, clip_id,traces }, fields } =
                serde_json::from_value(args).map_err(|error| error.to_string())?;
            let action=match traces{Some(query)=>VocalAction::Traces{track_id,clip_id,query},None=>VocalAction::Inspect{track_id,clip_id}};
            let (result,_)=client.vocal_operation(&action)
                .await.map_err(map_api_err)?;
            let result=project_fields(result,fields)?;
            client.note_reads.observe(name,&result,true,None)?;
            Ok(result)
        }
        "vocal_status" => {
            let args=serde_json::from_value(args).map_err(|error|error.to_string())?;
            client.vocal_operation(&VocalAction::Status{args}).await.map(|(v,_)|v).map_err(map_api_err)
        }
        "render_vocal" => {
            use tokio::time::{Duration, Instant, sleep};
            let VocalRenderArgs {
                clip: VocalClipArgs { track_id, clip_id },
                wait_seconds,
                wait_for,
            } = serde_json::from_value(args).map_err(|error| error.to_string())?;
            let deadline =
                Instant::now() + Duration::from_secs(u64::from(wait_seconds.unwrap_or(20).min(30)));
            let action = if wait_for.is_some() {
                VocalAction::Inspect { track_id, clip_id }
            } else {
                VocalAction::Render { track_id, clip_id }
            };
            let (mut result, _) = client.vocal_operation(&action).await.map_err(map_api_err)?;
            let identity = result["phrases"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|phrase| phrase["phrase_id"].as_str().map(str::to_owned))
                .collect::<Vec<_>>();
            if wait_for.as_ref().is_some_and(|ids| ids != &identity) {
                return Err(
                    "render job changed; inspect get_vocal_clip or request a new render"
                        .to_owned()
                        .into(),
                );
            }
            while Instant::now() < deadline
                && result["phrases"].as_array().is_some_and(|phrases| {
                    phrases.iter().any(|phrase| {
                        matches!(phrase["status"].as_str(), Some("queued" | "rendering"))
                    })
                })
            {
                sleep(Duration::from_millis(300)).await;
                (result, _) = client
                    .vocal_operation(&VocalAction::Inspect { track_id, clip_id })
                    .await
                    .map_err(map_api_err)?;
                let latest = result["phrases"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|phrase| phrase["phrase_id"].as_str().map(str::to_owned))
                    .collect::<Vec<_>>();
                if latest != identity {
                    result["rendered_score_changed"] = json!(true);
                    break;
                }
            }
            let phrases:Vec<_>=result["phrases"].as_array().into_iter().flatten().map(|phrase|{
                let mut row=json!({"phrase_id":phrase["phrase_id"],"status":phrase["status"]});
                if let Some(error)=phrase.get("error"){row["error"]=error.clone();}
                if phrase["status"]=="ready"{row["audio"]=json!({"track_id":track_id,"clip_id":clip_id,"phrase_id":phrase["phrase_id"]});}
                row
            }).collect();
            Ok(
                json!({"track_id":track_id,"clip_id":clip_id,"version":result["version"],"render_summary":result["render_summary"],"phrases":phrases,
                "changed":result["rendered_score_changed"]==true,"wait":{"track_id":track_id,"clip_id":clip_id,"wait_for":identity}}),
            )
        }
        "export_handoff"=>{
            let a:humhum_schema::media::ExportHandoffArgs=serde_json::from_value(args).map_err(|e|e.to_string())?;
            client.project_receipt(&humhum_schema::query::ProjectReceiptAction::Handoff{dry:a.dry}).await.map_err(map_api_err)
        }
        "export_midi" => {
            let args = serde_json::from_value(args).map_err(|error| error.to_string())?;
            let result = client.export_midi(&args).await.map_err(map_api_err)?;
            serde_json::to_value(result).map_err(|error| error.to_string().into())
        }
        "export_audio" => {
            let args = serde_json::from_value(args).map_err(|error| error.to_string())?;
            let result = client.export_audio(&args).await.map_err(map_api_err)?;
            serde_json::to_value(result).map_err(|error| error.to_string().into())
        }
        "audition_range" => {
            let mut a: humhum_schema::takes::RangeAudition = serde_json::from_value(args).map_err(|e| e.to_string())?;
            a.include_audio = false;
            let (info, _) = client.audition_range(&a).await.map_err(map_api_err)?;
            Ok(info)
        }
        "list_audio_devices" => {
            let a: humhum_schema::device::ListAudioDevicesArgs = serde_json::from_value(args).map_err(|e| e.to_string())?;
            let devices = client.list_audio_devices(a.backend).await.map_err(map_api_err)?;
            serde_json::to_value(devices).map_err(|e| ToolError::Message(e.to_string()))
        }
        "recording_control" => {
            let action = serde_json::from_value(args).map_err(|error| error.to_string())?;
            let status = client.control_recording(&action).await.map_err(map_api_err)?;
            let mut result = serde_json::to_value(&status).map_err(|error| error.to_string())?;
            if let Some(version) = status.committed_version {
                result["revision"] = json!(version.revision);
            }
            Ok(result)
        }
        "automation_gesture" => {
            let action=serde_json::from_value(args).map_err(|e|ToolError::Message(e.to_string()))?;
            client.automation_gesture(&action).await.map_err(map_api_err)
        }
        "freeze_track" => {
            let action = serde_json::from_value(args).map_err(|e|ToolError::Message(e.to_string()))?;
            client.freeze_track(&action).await.map_err(map_api_err)
        }
        "recover_audio_asset" => {
            let args = serde_json::from_value(args).map_err(|error| ToolError::Message(error.to_string()))?;
            let args=resolve_recovery(client,args).await?;
            client.recover_audio_asset(&args).await.map_err(map_api_err)?;
            Ok(json!({"restored":true}))
        }
        "inspect_audio_media" => {
            let args = serde_json::from_value(args).map_err(|error| ToolError::Message(error.to_string()))?;
            let mut args=args;
            if let humhum_schema::media::InspectAudioMedia::MissingInPackage{package_path}=&mut args{
                let settings=client.get_settings().await.map_err(map_api_err)?;
                *package_path=resolve_scoped(settings.settings.paths.project_directory.as_deref().unwrap_or(&settings.default_projects_dir),package_path)?;
            }
            let report = client.inspect_audio_media(&args).await.map_err(map_api_err)?;
            Ok(json!(report))
        }
        "get_audio_routing" | "get_project_overview" | "get_track" | "get_clip" | "query_notes" | "inspect_composition" => {
            let ProjectFields { query: args, fields }: ProjectFields<Value> =
                serde_json::from_value(args).map_err(|error| error.to_string())?;
            let query = serde_json::from_value(json!({"tool":name, "args":args})).map_err(|error| error.to_string())?;
            let raw = client.query_project(&query).await.map_err(map_api_err)?;
            let total = raw["total_note_count"].as_u64().map(|n| n as usize);
            let unsliced = raw["beat_range"].is_null();
            let result = project_fields(raw, fields)?;
            client.note_reads.observe(name, &result, unsliced, total)?;
            Ok(result)
        }
        "list_instrument_profiles" => {
            let profs = client.list_profiles().await.map_err(map_api_err)?;
            serde_json::to_value(profs).map_err(|e| ToolError::Message(e.to_string()))
        }
        "undo" | "redo" => {
            let action=if name=="undo" {ProjectReceiptAction::Undo} else {ProjectReceiptAction::Redo};
            client.project_receipt(&action).await.map_err(map_api_err)
        }
        "branch_create" | "branch_switch" | "branch_merge" | "branch_replace" => {
            let invalid=|e:serde_json::Error|e.to_string();
            let operation=match name {
                "branch_create"=>{ let a:BranchCreateArgs=serde_json::from_value(args).map_err(invalid)?;
                    BranchCommand::Create {name:a.name,from:a.from,switch_to:false} }
                "branch_switch"=>{ let a:BranchSwitchArgs=serde_json::from_value(args).map_err(invalid)?;BranchCommand::Switch{name:a.name} }
                "branch_merge"=>{ let a:BranchSourceArgs=serde_json::from_value(args).map_err(invalid)?;BranchCommand::Merge{source_branch:a.source_branch} }
                _=>{ let a:BranchSourceArgs=serde_json::from_value(args).map_err(invalid)?;BranchCommand::Replace{source_branch:a.source_branch} }
            };
            client.project_receipt(&ProjectReceiptAction::Branch(operation)).await.map_err(map_api_err)
        }
        "list_project_history" | "create_checkpoint" | "compare_project_versions" | "move_branch_head" => {
            let input_error = |error: serde_json::Error| error.to_string();
            let operation = match name {
                "list_project_history" => HistoryOperation::List { args: serde_json::from_value(args).map_err(input_error)? },
                "create_checkpoint" => HistoryOperation::Checkpoint { args: serde_json::from_value(args).map_err(input_error)? },
                "compare_project_versions" => HistoryOperation::Compare { args: serde_json::from_value(args).map_err(input_error)? },
                _ => HistoryOperation::Move { args: serde_json::from_value(args).map_err(input_error)? },
            };
            let expected = if let HistoryOperation::Move { args } = &operation {
                let inspected = client.project_history(&HistoryOperation::InspectMove { args: args.clone() }, None)
                    .await.map_err(map_api_err)?;
                Some(serde_json::from_value(inspected["version"].clone()).map_err(input_error)?)
            } else {
                None
            };
            client.project_history(&operation, expected).await.map_err(map_api_err)
        }
        "render_and_analyze" => {
            let a: RenderAndAnalyzeArgs =
                serde_json::from_value(args).map_err(|e| e.to_string())?;
            let range = match (a.start_beat, a.end_beat) {
                (Some(start_beat), Some(end_beat)) => Some(validate_beat_range(BeatRange { start_beat, end_beat })?),
                (None, None) => None,
                _ => return Err("provide a valid start_beat and end_beat together".to_string().into()),
            };
            let reply = client
                .render_and_analyze(range, None)
                .await
                .map_err(map_api_err)?;
            let mut result=serde_json::to_value(reply).map_err(|e|ToolError::Message(e.to_string()))?;
            if let Some(range)=range {result["range"]=json!(range);}
            Ok(result)
        }
        "transport_control" => {
            let a: TransportControlArgs =
                serde_json::from_value(args).map_err(|e| e.to_string())?;
            let reply = client
                .control_transport(&serde_json::from_value::<TransportCommand>(json!(a.command)).map_err(|e|e.to_string())?)
                .await
                .map_err(map_api_err)?;
            Ok(json!({
                "committed_version": reply.committed_version,
                "revision": reply.committed_version.as_ref().map(|version| version.revision),
                "recording_ended":reply.recording_ended,
                "recorded_clip_ids":reply.recorded_clip_ids,
                "undoable":reply.committed_version.is_some(),
                "is_playing": reply.is_playing,
                "playhead_beat": reply.playhead_beat,
                "loop_enabled": reply.loop_enabled,
                "metronome_enabled": reply.metronome_enabled
            }))
        }
        "scan_vst3_plugins" => {
            let _: ScanVst3PluginsArgs = serde_json::from_value(args).map_err(|e| e.to_string())?;
            let (plugins, adapter_diagnostics, scan_failures) = client
                .scan_vst3_plugins_with_diagnostics(Vec::new())
                .await
                .map_err(map_api_err)?;
            let failures = scan_failures
                .into_iter()
                .filter_map(|item| item.error)
                .chain(adapter_diagnostics.into_iter().map(|d| d.message));
            Ok(scan_summary(
                plugins.len(),
                plugins.into_iter().filter_map(|p| p.catalog),
                failures,
            ))
        }
        "list_vst3_plugins" => {
            let args: ListVst3PluginsArgs =
                serde_json::from_value(args).map_err(|e| e.to_string())?;
            let query = args.query.unwrap_or_default().trim().to_lowercase();
            let catalog = client.list_vst3_catalog().await.map_err(map_api_err)?;
            let mut plugins = Vec::new();
            for entry in catalog {
                let p = entry.descriptor;
                if args.kind.as_ref().is_some_and(|kind| {
                    matches!(kind, PluginType::Instrument) != p.is_instrument
                }) || !format!("{} {}", p.name, p.vendor).to_lowercase().contains(&query) {
                    continue;
                }
                let mut plugin = json!({
                    "id": entry.catalog_id, "name": p.name, "vendor": p.vendor,
                    "type": if p.is_instrument { "instrument" } else { "effect" }
                });
                let unindexed = entry.can_refresh_sounds && entry.catalog.is_none();
                if let Some(catalog) = entry.catalog {
                    if catalog.instruments > 0 {
                        plugin["instruments"] = catalog.instruments.into();
                    }
                    if catalog.presets > 0 {
                        plugin["presets"] = catalog.presets.into();
                    }
                    if let Some(warning) = catalog.warning {
                        plugin["warning"] = warning.into();
                    } else if catalog.instruments == 0
                        && catalog.presets == 0
                        && let Some(notice) = catalog.notice
                    {
                        plugin["notice"] = notice.into();
                    }
                }
                if let Some(error) = entry.adapter_error.or(entry.scan_error) {
                    plugin["error"] = error.into();
                } else if unindexed {
                    plugin["notice"] = "尚未建立音色索引，请刷新音色".into();
                }
                plugins.push(plugin);
            }
            Ok(json!({"plugins":plugins}))
        }
        "search_knowledge" => {
            let args: humhum_schema::knowledge::SearchKnowledgeArgs =
                serde_json::from_value(args).map_err(|e| e.to_string())?;
            let result = client.search_knowledge(&args).await.map_err(map_api_err)?;
            Ok(json!(result))
        }
        "search_instruments" => {
            let args: SearchInstrumentsArgs =
                serde_json::from_value(args).map_err(|e| e.to_string())?;
            let result = client
                .search_instruments(&args)
                .await
                .map_err(map_api_err)?;
            Ok(compact_instruments(result))
        }
        "save_project" => {
            let args: SaveProjectArgs =
                serde_json::from_value(args).map_err(|error| error.to_string())?;
            if let Some(file_path)=&args.file_path{relative(file_path)?;}
            let destination=args.file_path.clone();
            let result = client
                .save_project(args)
                .await
                .map_err(map_api_err)?;
            if !result.ok {
                return Err(result.message.into());
            }
            Ok(json!({"saved": true, "file_path": destination}))
        }
        "list_adapter_capabilities" => {
            let args: humhum_schema::vst3_adapter::ListVst3AdapterCapabilitiesArgs =
                serde_json::from_value(args).map_err(|e| e.to_string())?;
            let reply = client
                .list_adapter_capabilities(&args)
                .await
                .map_err(map_api_err)?;
            let mut result = json!(reply);
            if args.include_schema {
                for (row, capability) in result["capabilities"]
                    .as_array_mut()
                    .into_iter()
                    .flatten()
                    .zip(reply.capabilities.iter())
                {
                    let description = client
                        .describe_adapter_capability(&DescribeVst3AdapterCapabilityArgs {
                            target: args.target.clone(),
                            capability_id: capability.id.clone(),
                        })
                        .await
                        .map_err(map_api_err)?;
                    row["input_schema"] = description.input_schema;
                    row["output_schema"] = description.output_schema;
                }
            }
            Ok(result)
        }
        "describe_adapter_capability" => {
            let args = serde_json::from_value(args).map_err(|e| e.to_string())?;
            let reply = client
                .describe_adapter_capability(&args)
                .await
                .map_err(map_api_err)?;
            serde_json::to_value(reply).map_err(|e| e.to_string().into())
        }
        "call_adapter_capability" => {
            let args = serde_json::from_value(args).map_err(|e| e.to_string())?;
            let reply = client
                .call_adapter_capability(&args)
                .await
                .map_err(map_api_err)?;
            serde_json::to_value(reply).map_err(|e| e.to_string().into())
        }
        "set_track_source" => {
            if crate::edits::plannable_source(name, &args) {
                return crate::edits::execute(client, name, args)
                    .await
                    .map_err(ToolError::Message);
            }
            let a: SetTrackSourceArgs = serde_json::from_value(args).map_err(|e| e.to_string())?;
            let TrackSourceInput::Instrument { id } = a.source else {
                return Err("expected a searched instrument selection".to_owned().into());
            };
            let result = client
                .load_instrument(&LoadInstrumentArgs {
                    track_id: a.track_id,
                    instrument_id: id,
                })
                .await
                .map_err(map_api_err)?;
            serde_json::to_value(result).map_err(|e| e.to_string().into())
        }
        "set_plugin_editor_open" => {
            let a: PluginEditorArgs = serde_json::from_value(args).map_err(|e| e.to_string())?;
            let reply = if a.open {
                client.open_vst3_editor(a.instance_id).await
            } else {
                client.close_vst3_editor(a.instance_id).await
            }
            .map_err(map_api_err)?;
            Ok(json!({"ok":reply.ok,"message":reply.message,"open":a.open}))
        }
        "capture_plugin_state" => {
            let a: Vst3InstanceArgs = serde_json::from_value(args).map_err(|e| e.to_string())?;
            let id = parse_plugin_instance_id(&a.instance_id)?;
            client.project_receipt(&ProjectReceiptAction::CapturePlugin(id)).await.map_err(map_api_err)
        }
        "list_vst3_parameters" => {
            let a: ListVst3ParametersArgs =
                serde_json::from_value(args).map_err(|e| e.to_string())?;
            let id = parse_plugin_instance_id(&a.instance_id)?;
            let params = client.query_vst3_parameters(id, a.param_id).await.map_err(map_api_err)?;
            Ok(vst3_parameter_page(id, params, &a))
        }
        "probe_instrument" => {
            let a = serde_json::from_value(args).map_err(|e|e.to_string())?;
            let reply = client.probe_instrument(&a).await.map_err(map_api_err)?;
            Ok(json!(reply))
        }
        "load_instruments" => {
            let a = serde_json::from_value(args).map_err(|e|e.to_string())?;
            let rows = client.load_instruments(&a).await.map_err(map_api_err)?;
            let version = &rows.first().ok_or_else(|| ToolError::Message("missing instrument receipt".into()))?.committed_version;
            Ok(json!({"committed_version":version, "instruments":rows}))
        }
        "set_vst3_parameters" => {
            let a: humhum_schema::vst3::SetVst3ParametersArgs = serde_json::from_value(args).map_err(|e| e.to_string())?;
            let id = parse_plugin_instance_id(&a.instance_id)?;
            let reply = client.set_vst3_parameters(id, &a.parameters).await.map_err(map_api_err)?;
            Ok(json!({"ok": true, "instance_id": id, "committed_version": reply.committed_version,
                "observed_parameters": reply.observed_parameters}))
        }
        "set_vst3_parameter" => {
            let a: SetVst3ParameterArgs =
                serde_json::from_value(args).map_err(|e| e.to_string())?;
            if !a.normalized_value.is_finite() {
                return Err(ToolError::Message(
                    "normalized_value must be finite".to_string(),
                ));
            }
            let id = parse_plugin_instance_id(&a.instance_id)?;
            let requested_value = humhum_schema::numeric::Domain::Native
                .in_range(a.normalized_value, 0., 1.)
                .map_err(ToolError::Message)?;
            let reply = client
                .set_vst3_parameter_by_id(id, a.param_id, requested_value)
                .await
                .map_err(map_api_err)?;
            if reply.ok && reply.observed_parameter.is_none() {
                return Err(ToolError::Message("The daemon accepted the write without a verified readback. Inspect the live state before retrying.".into()));
            }
            Ok(
                json!({ "ok": reply.ok, "message": reply.message, "instance_id": id,
                "param_id": a.param_id, "requested_normalized_value": requested_value,
                "committed_version": reply.committed_version, "observed_parameter": reply.observed_parameter }),
            )
        }
        _ => Err(ToolError::Message(format!("unknown tool: {name}"))),
    }
}

fn scan_summary(
    plugin_count: usize,
    catalogs: impl IntoIterator<Item = humhum_schema::vst3::CatalogSummary>,
    failures: impl IntoIterator<Item = String>,
) -> Value {
    use std::collections::BTreeSet;

    let mut instruments = 0;
    let mut presets = 0;
    let mut warnings = BTreeSet::new();
    for catalog in catalogs {
        instruments += catalog.instruments;
        presets += catalog.presets;
        warnings.extend(catalog.warning);
    }
    let mut reply = json!({
        "status": "complete", "plugins": plugin_count,
        "instruments": instruments, "presets": presets,
    });
    if !warnings.is_empty() {
        reply["warnings"] = json!(warnings);
    }
    let failures: BTreeSet<_> = failures.into_iter().collect();
    if !failures.is_empty() {
        reply["failures"] = json!(failures);
    }
    reply
}

fn compact_instruments(result: humhum_schema::vst3_adapter::InstrumentSearchReply) -> Value {
    let mut response = json!({"instruments":result.instruments,"total":result.total});
    if let Some(cursor) = result.next_cursor {
        response["next_cursor"] = cursor.into();
    }
    if !result.diagnostics.is_empty() {
        response["diagnostics"] = json!(
            result
                .diagnostics
                .iter()
                .map(|d| json!({"message":d.message}))
                .collect::<Vec<_>>()
        );
    }
    response
}

fn vst3_parameter_page(
    id: PluginInstanceId,
    mut params: Vec<Vst3ParamInfo>,
    args: &ListVst3ParametersArgs,
) -> Value {
    let query = args
        .name_query
        .as_deref()
        .map(|part| part.trim().to_lowercase());
    params.retain(|param| {
        (!args.automatable_only.unwrap_or(false) || param.is_automatable)
            && args.param_index.is_none_or(|index| param.index == index)
            && query
                .as_ref()
                .is_none_or(|term| param.name.to_lowercase().contains(term))
    });
    let count = params.len();
    let offset = args.offset.unwrap_or(0).min(count);
    let limit = args.limit.unwrap_or(512).clamp(1, 512);
    let end = (offset + limit).min(count);
    let parameters: Vec<_> = params[offset..end]
        .iter()
        .map(|param| {
            let mut row = json!(param);
            if let Some(param_id) = param.param_id {
                row["parameter"] = json!({"instance_id":id,"param_id":param_id});
                row["automation_target"] =
                    json!({"type":"vst3_parameter","instance_id":id,"param_id":param_id});
            }
            row
        })
        .collect();
    let mut page = json!({ "instance_id": id, "count": count, "parameters": parameters });
    if end < count {
        page["next_offset"] = json!(end);
    }
    page
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_partial_catalog_is_searchable_and_does_not_count_as_a_failed_scan() {
        use humhum_schema::vst3::CatalogSummary;

        let partial = CatalogSummary {
            instruments: 12,
            skipped: Some(1),
            warning: Some("missing sample".into()),
            ..Default::default()
        };
        let summary = scan_summary(2, [partial.clone()], []);
        assert_eq!(summary["warnings"], json!(["missing sample"]));
        assert_eq!(summary["instruments"], 12);
        assert!(summary.get("failures").is_none());

        let mixed = scan_summary(
            3,
            [partial.clone(), partial],
            ["offline".into(), "offline".into()],
        );
        assert_eq!(mixed["warnings"], json!(["missing sample"]));
        assert_eq!(mixed["failures"], json!(["offline"]));
        assert_eq!(mixed["instruments"], 24);
        let clean = scan_summary(0, [], []);
        assert!(clean.get("warnings").is_none() && clean.get("failures").is_none());
    }

    #[test]
    fn parameter_search_can_find_indices_beyond_the_first_page() {
        let instance_id = PluginInstanceId::new();
        let params: Vec<_> = (0..40).map(|index| Vst3ParamInfo {
            index, param_id: Some(index), step_count: 0,
            name: format!("Band {index} gain"), label: "dB".into(), value: 0.5,
            default_value: 0.5, is_automatable: index % 2 == 0, text: "0.0 dB".into(),
        }).collect();
        let mut args: ListVst3ParametersArgs = serde_json::from_value(json!({
            "instance_id": instance_id, "automatable_only": true, "name_query": "  GAIN ",
            "limit": 5, "offset": 5,
        })).unwrap();
        let page = vst3_parameter_page(instance_id, params.clone(), &args);
        assert_eq!(page["count"], 20);
        assert_eq!(page["parameters"][0]["index"], 10);
        assert_eq!(page["parameters"][4]["index"], 18);
        assert_eq!(page["next_offset"], 10);

        args.param_index = Some(34);
        args.offset = None;
        let exact = vst3_parameter_page(instance_id, params, &args);
        assert_eq!(exact["count"], 1);
        assert_eq!(exact["parameters"][0]["text"], "0.0 dB");
        assert!(exact.get("next_offset").is_none());
    }

}
