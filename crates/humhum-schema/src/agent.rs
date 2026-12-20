use crate::{BeatRange, Command, ProjectVersion, SemanticNote, TrackId, command::ProjectEditGroup};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Update only specified planning fields. The host owns execution evidence.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkingMemoryUpdate {
    pub goal: Option<String>,
    pub constraints: Option<String>,
    pub phase: Option<String>,
    pub decisions: Option<String>,
    pub open_issues: Option<String>,
    pub next: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditReplacement {
    /// One-based index in the rejected batch.
    pub index: usize,
    pub tool: Option<crate::edits::EditTool>,
    pub args: serde_json::Map<String, serde_json::Value>,
    #[serde(rename = "as")]
    pub alias: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct AgentEditBatch {
    #[serde(flatten)]
    pub batch: crate::command::ProjectEditsArgs,
    /// Failed receipt from this turn. Use with replace_steps alone.
    pub retry_batch: Option<String>,
    pub replace_steps: Option<Vec<EditReplacement>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SavedProposal {
    pub id: uuid::Uuid,
    pub summary: String,
    pub base: ProjectVersion,
    pub range: BeatRange,
    pub groups: Vec<ProjectEditGroup>,
    pub selection: Vec<usize>,
    pub a_lufs: f32,
    pub b_lufs: f32,
    pub seconds: f64,
    /// Present when a tempo edit gives B its own playback timeline, even if both excerpts end at the same time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub independent_candidate_seconds: Option<f64>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ProposalOperation {
    CheckCandidateNotes {
        base: ProjectVersion,
        version: ProjectVersion,
        selection: crate::precision::NoteRegion,
    },
    AdoptNotes {
        /// The audition source and the version confirmed by the current user action.
        base: ProjectVersion,
        version: ProjectVersion,
        previous: crate::precision::EditScope,
        selection: crate::precision::NoteRegion,
        patches: Vec<crate::command::NotePatch>,
        lock: bool,
    },
    EditScope { version: ProjectVersion, update:Option<crate::precision::EditScope>, previous:Option<crate::precision::EditScope> },
    Save { proposal: SavedProposal, a_path: String, b_path: String },
    List,
    Audio { id: uuid::Uuid, candidate: bool },
    Prepare { id: uuid::Uuid, selection: Vec<usize>, target_branch: Option<String> },
    Complete { id: uuid::Uuid, version: ProjectVersion },
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ProposalResult {
    CandidateNotesChecked,
    Adopted { version: ProjectVersion, warnings: Vec<String> },
    EditScope { scope:crate::precision::EditScope },
    Saved { id: uuid::Uuid },
    List { proposals: Vec<SavedProposal> },
    Audio { path: String },
    Prepared { version: ProjectVersion, command: Box<Command>, range: BeatRange },
    Completed,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReceiptStatus { Complete, Failed, Denied, Deferred }

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ReadToolResultArgs {
    /// Read failures, issues, windows, printed, or text by meaning without a JSON Pointer.
    pub view:Option<String>,
    /// ID returned in an archived tool receipt. Omit to list archived receipts in this session.
    pub receipt_id: Option<String>,
    /// JSON Pointer within the receipt, for example /failures or /result/phrases/0.
    pub path: Option<String>,
    /// Query multiple JSON pointers together instead of path.
    pub paths: Option<Vec<String>>,
    /// Project fields of an object or of each row of an array.
    pub fields: Option<Vec<String>>,
    /// Filter a receipt listing by outcome.
    pub status: Option<ReceiptStatus>,
    /// Continuation cursor supplied by the previous page for the same query.
    pub cursor: Option<u32>,
    /// Optional exact tool name when listing receipts.
    pub tool_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ListAgentToolsArgs {
    /// Return only names starting with this prefix. Omit to list all registered names.
    pub prefix: Option<String>,
    /// Search by intent or object, such as send, reverb or 歌声.
    pub query:Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentRenderArgs {
    /// Measure these absolute beat ranges in one continuous bounce, within the main range.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub windows: Vec<crate::BeatRange>,
    /// Load even MIDI presets with no events. Use for noise, drones and final checks.
    #[serde(default)]
    pub exact: bool,
    /// One-based inclusive [first, last] measures, instead of beat endpoints.
    pub bars: Option<[u32; 2]>,
    /// Add score checks alongside signal measurements.
    #[serde(default)]
    pub review: bool,
    /// Compare temporary edits without committing. Use comparisons[].id in ask_user.questions[].audio_id.
    #[serde(default)]
    pub variants: Vec<crate::edits::EditGroup>,
    /// Render the baseline twice and compare WAV hashes and levels.
    #[serde(default)]
    pub repeat: bool,
    /// Optional start beat. Provide both endpoints or omit both for the full project.
    pub start_beat: Option<f64>,
    pub end_beat: Option<f64>,
    /// Save the stereo master for listen or ask_user. Use audio_render.id for playback.
    #[serde(default)]
    pub capture_audio: bool,
    /// Up to four track IDs whose post-fader stems should also be captured.
    #[serde(default)]
    pub stem_track_ids: Vec<TrackId>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListenArgs {
    /// Replace the question and all labels with an unprimed transcription task. Use a separate diagnostic pass for expected words.
    #[serde(default)]
    pub transcription: bool,
    /// What to listen for or compare. Omit only for transcription.
    #[serde(default)]
    pub query: String,
    pub samples: Vec<ListenSample>,
    /// Withhold filenames, track names and user labels from the listener.
    #[serde(default)]
    pub blind: bool,
    /// Multiple samples normally form one comparison. Only separate, unrelated questions may be split.
    #[serde(default)]
    pub independent: bool,
    /// Match actual selected audio to the quietest sample. Defaults on for comparisons. Set false to assess the original level balance.
    pub match_loudness: Option<bool>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListenSample {
    /// Current project, track, clip or section only. Absolute one-based inclusive bars.
    pub bars: Option<[u32; 2]>,
    /// Absolute project beats, exclusive end. Use only one window per sample.
    pub beats: Option<[f64; 2]>,
    /// The visible ID of the audio asset, track, clip, section, or project.
    pub id: uuid::Uuid,
    /// Relative to the selected audio. Omit to start at zero.
    pub start_seconds: Option<f64>,
    /// Exclusive end, in seconds relative to the selected audio.
    pub end_seconds: Option<f64>,
    /// Select only the tail. Do not combine with start_seconds or end_seconds.
    pub last_seconds: Option<f64>,
    /// A distinct number for referring to this sample in the question and answer.
    pub index: Option<i64>,
    pub label: Option<String>,
    /// Attenuation for loudness matching. Does not alter the stored asset.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gain_db: Option<f64>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct AudioChart {
    pub title: String,
    #[serde(flatten)]
    pub data: AudioChartData,
    /// Existing saved proposal to review from the chart.
    pub proposal_id: Option<uuid::Uuid>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AudioChartData {
    /// Compare actual FFT bands from archived render_and_analyze or export_audio results.
    MeasuredSpectrum {
        #[schemars(length(min = 1, max = 4))]
        receipts: Vec<SpectrumReceipt>,
    },
    EqMasking {
        low_hz: f32,
        high_hz: f32,
        series: Vec<SpectrumSeries>,
    },
    PianoRoll {
        track_id: Option<TrackId>,
        /// Absolute project beat at which the phrase enters the project tempo map. Omit to use the stopped playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        start_beat: Option<f64>,
        /// Local phrase length. Interactive audition supports up to 20 seconds and 128 notes.
        duration_beats: f64,
        notes: Vec<SemanticNote>,
    },
    ChordRibbon {
        chords: Vec<ChordPreview>,
    },
    BounceTelemetry {
        integrated_lufs: f32,
        true_peak_dbtp: f32,
        dynamic_range_lu: f32,
        #[serde(default)]
        waveform: Vec<f32>,
    },
    BranchDiff {
        source_branch: String,
        target_branch: String,
        rows: Vec<BranchDiffRow>,
    },
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SpectrumReceipt {
    pub receipt_id: String,
    pub label: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PhraseAudition {
    Start {
        id: uuid::Uuid,
        track_id: TrackId,
        start_beat: Option<f64>,
        duration_beats: f64,
        notes: Vec<PhraseNote>,
    },
    Stop { id: uuid::Uuid },
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct PhraseNote {
    pub pitch: u8,
    pub velocity: f32,
    pub start_beat: f64,
    pub duration_beats: f64,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct SpectrumSeries {
    pub label: String,
    pub points: Vec<[f32; 2]>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct ChordPreview {
    pub beat: f64,
    pub label: String,
    pub degree: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct BranchDiffRow {
    pub label: String,
    /// Value in source_branch.
    pub before: String,
    /// Value in target_branch.
    pub after: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SynthesizeSpeechArgs {
    pub text: String,
    pub instructions: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MusicInput {
    /// Project audio asset ID, or a clip ID to render its current audible region. Never a local path.
    pub reference_id: Option<uuid::Uuid>,
    /// Confirm the reference contains no speech, singing or humming.
    #[serde(default)]
    pub instrumental: bool,
    /// Original generated artifact or audio clip ID. Uses its stored provider version, ignoring local edits.
    pub continue_from: Option<uuid::Uuid>,
    /// Allow provider storage for future continuation. Requires explicit permission.
    #[serde(default)]
    pub store: bool,
    /// Request lossless WAV if supported. Otherwise provider default.
    #[serde(default)]
    pub wav: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GenerateMusicArgs {
    pub music: Option<MusicInput>,
    pub prompt: String,
    pub track_id: Option<crate::TrackId>,
    pub start_beat: Option<f64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReferenceSearchArgs {
    /// Enabled provider ID. Omit for the configured default.
    pub provider: Option<String>,
    pub count: Option<u8>,
    /// Include available page bodies in the local evidence store.
    pub need_content: Option<bool>,
    /// Song, author, edition, or other words to search for.
    pub query: String,
    pub filters: Option<ReferenceSearchFilters>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReferenceSearchFilters {
    /// Prefer this file format, for example MIDI, PDF or MusicXML.
    pub format: Option<String>,
    /// Limit the search to this domain when it is known.
    pub domain: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListSourcesArgs {
    /// Zero-based offset in the session attachment list, newest first.
    #[serde(skip_serializing_if="Option::is_none")]
    pub offset: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all="snake_case")]
pub enum SourceScope { Once, Turn, Session }

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PinSourceArgs {
    /// Attachment ID from list_sources.
    pub source_id: String,
    pub scope: SourceScope,
    /// image, page_image, frame or audio. Audio pins keep a listen selector.
    #[serde(skip_serializing_if="Option::is_none")]
    pub view: Option<String>,
    /// One-based tile/page, frame seconds, or audio start_seconds and end_seconds.
    #[serde(skip_serializing_if="Option::is_none")]
    pub range: Option<std::collections::BTreeMap<String, f64>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UnpinSourceArgs {
    pub source_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SourceAnalysisArgs {
    pub source_id: String,
    /// Seconds relative to the original audio or video, up to 60 seconds per call.
    #[serde(skip_serializing_if="Option::is_none")]
    pub range: Option<std::collections::BTreeMap<String,f64>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReferenceInspectArgs {
    /// Session attachment ID from list_sources.
    pub source_id: Option<String>,
    /// Fetch provider ID, or http for original files. Only for a URL or candidate.
    pub provider: Option<String>,
    pub candidate_id: Option<String>,
    pub url: Option<String>,
    /// Use a browser for a page with JavaScript links.
    pub browser: Option<bool>,
    /// Exact label returned by browser_actions when a download requires a click.
    pub download_label: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReferenceReadArgs {
    /// Fetch provider ID, or http for original files. Only for a URL or candidate.
    pub provider: Option<String>,
    pub source_id: Option<String>,
    pub candidate_id: Option<String>,
    pub url: Option<String>,
    pub view: Option<String>,
    /// Copy the fields in suggested_read for this source.
    pub range: Option<std::collections::BTreeMap<String, f64>>,
    /// Use the cursor from next_read to continue.
    pub cursor: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReferenceEditArgs {
    /// Evidence ID returned after reading note events or notation.
    pub evidence_id: String,
    /// Project instrument track receiving the excerpt.
    pub track_id: TrackId,
    /// Absolute project beat where the excerpt begins.
    pub start_beat: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentQuestion {
    pub id: String,
    pub question: String,
    /// Zero to four choices. Free text and skip are always available.
    #[serde(default)]
    #[schemars(length(max = 4))]
    pub options: Vec<String>,
    pub receipt_id: Option<String>,
    /// A create_note_candidates group ID for the current branch. Mutually exclusive with audio_id.
    pub candidate_id: Option<String>,
    /// A session render ID from comparisons[].id, audio_render.id or audio_render.stems[].id.
    pub audio_id: Option<String>,
    pub range: Option<crate::BeatRange>,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AskUserArgs {
    #[schemars(length(min = 1, max = 12))]
    pub questions: Vec<AgentQuestion>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AnalyzeMusicArgs {
    /// Inclusive one-based bars. Up to 64 per page.
    pub bars:[u32;2],
    #[serde(default)]
    pub tracks:Vec<crate::TrackId>,
    /// Also measure the rendered mix per bar and save a local audition.
    #[serde(default)]
    pub measure:bool,
}
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CompareAudioArgs{
    /// Baseline first, then candidates or independent tracks. Select equal-duration windows.
    pub samples:Vec<ListenSample>,
    /// The second sample is a rerender of the baseline, estimating the source variation.
    #[serde(default)]
    pub repeat:bool,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct JudgeAudioArgs {
    /// Optional model ID must match the user's active binding.
    pub model: Option<String>,
    pub input: DecisionInput,
    /// 1–1000 independent questions. Keys use letters, numbers, dash or underscore (max 64).
    pub questions: std::collections::BTreeMap<String,DecisionQuestion>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum DecisionInput {
    Text(String),
    One(DecisionContent),
    Many(Vec<DecisionContent>),
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag="type", rename_all="snake_case", deny_unknown_fields)]
pub enum DecisionContent {
    Text { text: String },
    Audio { sample: ListenSample },
    Image { source_id: uuid::Uuid, #[serde(skip_serializing_if="Option::is_none")] resolution: Option<String> },
    Video { source_id: uuid::Uuid, #[serde(skip_serializing_if="Option::is_none")] resolution: Option<String> },
    Document { source_id: uuid::Uuid, #[serde(skip_serializing_if="Option::is_none")] resolution: Option<String>,
        #[serde(skip_serializing_if="Option::is_none")] processing: Option<String> },
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag="type",rename_all="snake_case",deny_unknown_fields)]
pub enum DecisionQuestion {
    Noul { instructions: Instructions },
    Choice { instructions: Instructions, criteria: std::collections::BTreeMap<String,String> },
    Score { instructions: Instructions, criteria: Vec<String> },
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Instructions {
    String(String),
    One(InstructionText),
    Many(Vec<InstructionText>),
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag="type",rename_all="snake_case",deny_unknown_fields)]
pub enum InstructionText { Text { text: String } }
