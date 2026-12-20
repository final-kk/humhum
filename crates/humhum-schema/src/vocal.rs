use crate::{ClipId, NoteId, TrackId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VocalBackend {
    Diffsinger,
    VocalRender,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct VocalVoice {
    pub backend: VocalBackend,
    pub voice_id: String,
    /// Language code from the singer's supported_languages, chosen for the lyrics. This is the track default; individual syllables may request another supported language.
    pub language: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VocalScore {
    #[serde(default, skip_serializing_if = "VocalTuning::empty")]
    pub tuning: VocalTuning,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub syllables: Vec<VocalSyllable>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub curves: BTreeMap<VocalParameter, Vec<VocalPoint>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub vibrato: BTreeMap<NoteId, VocalVibrato>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VocalSyllable {
    /// First note is the onset. Additional notes carry the same vowel.
    pub note_ids: Vec<NoteId>,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pronunciation: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub phonemes: Vec<VocalPhoneme>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pronunciation_locked: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VocalPhoneme {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_percent: Option<u16>,
    /// A symbol supported by the selected voicebank, optionally qualified by language, such as en/iy.
    pub symbol: String,
    /// Optional boundary relative to the first note onset. A negative consonant boundary is legal.
    pub start_ms: Option<f64>,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum VocalParameter {
    PitchCents,
    PitchExpression,
    SpeakerMix,
    BreathinessDb,
    VoicingDb,
    FormantSemitones,
    PronunciationSpeed,
    TensionDb,
    EnergyDb,
    /// Dry waveform gain in dB after synthesis. Available with every DiffSinger bank.
    GainDb,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VocalPoint {
    pub beat: f64,
    pub value: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(default)]
pub struct VocalVibrato {
    pub attack_ms: u16,
    pub release_ms: u16,
    pub phase_deg: i16,
    pub asymmetry: i8,
    pub replace_pitch: bool,
    pub link_percent: i8,
    pub rate_hz: f32,
    pub depth_cents: f32,
    pub delay_ms: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SubmitVocalScore {
    pub destination: VocalDestination,
    pub notes: Vec<VocalNoteInput>,
    pub lyrics: VocalLyricsInput,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub curves: BTreeMap<VocalParameter, Vec<VocalPoint>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum VocalDestination {
    NewTrack {
        #[serde(default = "TrackId::new")]
        #[schemars(transform = omit_generated_default)]
        track_id: TrackId,
        track_name: String,
        voice: VocalVoice,
        #[serde(default = "ClipId::new")]
        #[schemars(transform = omit_generated_default)]
        clip_id: ClipId,
        clip_name: String,
        start_beat: f64,
        duration_beats: f64,
    },
    NewClip {
        track_id: TrackId,
        #[serde(default = "ClipId::new")]
        #[schemars(transform = omit_generated_default)]
        clip_id: ClipId,
        clip_name: String,
        start_beat: f64,
        duration_beats: f64,
    },
    ReplaceClip {
        track_id: TrackId,
        clip_id: ClipId,
    },
}

impl VocalDestination {
    pub fn ids(&self) -> (TrackId, ClipId) {
        match *self {
            Self::NewTrack {
                track_id, clip_id, ..
            }
            | Self::NewClip {
                track_id, clip_id, ..
            }
            | Self::ReplaceClip { track_id, clip_id } => (track_id, clip_id),
        }
    }
}

pub fn vocal_note_id(clip: ClipId, key: &str) -> NoteId {
    NoteId::from_uuid(Uuid::new_v5(&clip.as_uuid(), key.as_bytes()))
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, JsonSchema)]
pub struct VocalNoteInput {
    pub note_key: String,
    pub pitch: u8,
    pub start_beat: f64,
    pub duration_beats: f64,
    /// Note dynamics from 0 to 1. A value of 0.8 is neutral, lower values sing more quietly.
    pub velocity: f32,
    pub vibrato: Option<VocalVibrato>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum VocalLyricsInput {
    /// One written character per note. Use syllables for English and other alphabetic lyrics.
    Text {
        text: String,
    },
    Syllables {
        syllables: Vec<VocalSyllableInput>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, JsonSchema)]
pub struct VocalSyllableInput {
    /// First note is the onset. Subsequent notes sustain this pronunciation across a melisma.
    pub note_keys: Vec<String>,
    pub text: String,
    /// Optional language override from this singer’s supported_languages for this syllable.
    pub language: Option<String>,
    /// Optional dictionary lookup text. Use explicit phonemes for a word split into partial syllables, rather than looking up each fragment as a word.
    pub pronunciation: Option<String>,
    /// Voicebank phonemes for this syllable. If supplied, bypass the lyric dictionary lookup.
    #[serde(default)]
    pub phonemes: Vec<VocalPhoneme>,
    #[serde(default)]
    pub pronunciation_locked: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VocalEdits {
    pub track_id: TrackId,
    pub clip_id: ClipId,
    pub edits: Vec<VocalEdit>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct VocalClipArgs {
    pub track_id: TrackId,
    pub clip_id: ClipId,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct VocalRenderArgs {
    #[serde(flatten)]
    pub clip: VocalClipArgs,
    /// Optional bounded wait for the current phrases, defaults to 20 seconds.
    pub wait_seconds: Option<u8>,
    /// Phrase IDs from an existing render receipt. Wait or inspect without scheduling synthesis.
    pub wait_for: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct VocalAudioArgs {
    /// Optional uncommitted A/B preview against the given ready phrase.
    pub candidate: Option<VocalCandidate>,
    #[serde(flatten)]
    pub clip: VocalClipArgs,
    pub phrase_id: String,
    pub offset_seconds: Option<f64>,
    pub duration_seconds: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum VocalEdit {
    SetSetup {
        setup: VocalSetup,
    },
    /// Edit only [start_beat,end_beat). Absolute pitch uses MIDI cents (A4 = 6900).
    Paint {
        region: VocalRegion,
    },
    /// Reserve audible inhalation at the end of an existing gap after this note. Zero removes it.
    SetBreath {
        note_id: NoteId,
        duration_ms: u16,
    },
    /// Re-predict this note range. Null restores the original.
    SetTake {
        note_id: NoteId,
        take: Option<VocalTake>,
    },
    SetSyllable {
        syllable: VocalSyllable,
    },
    DeleteSyllable {
        first_note_id: NoteId,
    },
    SetCurve {
        parameter: VocalParameter,
        points: Vec<VocalPoint>,
    },
    SetVibrato {
        note_id: NoteId,
        value: Option<VocalVibrato>,
    },
}

pub const VOCAL_PROTOCOL_VERSION: u32 = 2;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VocalSynthesisRequest {
    #[serde(default)]
    pub tuning: VocalTuning,
    #[serde(default)]
    pub clock: Vec<[f64; 3]>,
    pub protocol_version: u32,
    pub voice: VocalVoice,
    /// Available time before the first note in the project, for consonant pre-roll.
    pub leading_space_seconds: f64,
    /// Ordered notes in seconds relative to the phrase onset.
    pub notes: Vec<VocalTimedNote>,
    pub syllables: Vec<VocalSyllable>,
    pub curves: BTreeMap<VocalParameter, Vec<VocalTimedPoint>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VocalTimedNote {
    pub id: NoteId,
    pub pitch: u8,
    pub start_seconds: f64,
    pub duration_seconds: f64,
    pub velocity: f32,
    pub vibrato: Option<VocalVibrato>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VocalTimedPoint {
    pub seconds: f64,
    pub value: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VocalVoiceInfo {
    pub capabilities: VocalCapabilities,
    /// Singer identity and its default language. Set voice.language to a supported language when creating a track.
    pub voice: VocalVoice,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice_type: Option<VocalVoiceType>,
    pub supported_languages: Vec<String>,
    pub languages: Vec<VocalLanguageInfo>,
    pub parameters: Vec<VocalParameter>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct VocalLanguageInfo {
    pub code: String,
    /// The installed bank offers text lookup for this language; otherwise use verified phonemes.
    pub has_dictionary: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VocalVoiceType {
    Female,
    Male,
    Androgynous,
    Variable,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(untagged, deny_unknown_fields)]
pub enum FindVocalVoicesArgs {
    Installed {
        #[serde(default)]
        scope: InstalledScope,
        language: Option<String>,
    },
    Available {
        scope: AvailableScope,
        language: Option<String>,
        voice_type: Option<VocalVoiceType>,
        #[serde(default)]
        monolingual: bool,
    },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VocalCatalogArgs {
    pub language: Option<String>,
    pub voice_type: Option<VocalVoiceType>,
    /// Require a release explicitly documented as being single-language.
    #[serde(default)]
    pub monolingual: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct VocalCatalogEntry {
    pub id: String,
    pub name: String,
    pub voice_type: Option<VocalVoiceType>,
    /// Languages documented by the publisher; the installed package may require a dictionary or vocoder.
    pub languages: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recorded_languages: Vec<String>,
    #[serde(default)]
    pub monolingual: bool,
    pub release_url: String,
    pub terms_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct VocalCatalogItem {
    #[serde(flatten)]
    pub entry: VocalCatalogEntry,
    pub installed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice: Option<VocalVoice>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct VocalPronunciationArgs {
    pub voice: VocalVoice,
    /// A small group of words, syllables, or explicit phonemes to check without rendering.
    #[schemars(length(min = 1, max = 64))]
    pub units: Vec<VocalPronunciationInput>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct VocalPronunciationInput {
    pub text: String,
    /// Optional language override for this word or syllable.
    pub language: Option<String>,
    /// Optional text to look up in the chosen language's dictionary.
    pub pronunciation: Option<String>,
    /// Optional voicebank symbols to validate directly.
    #[serde(default)]
    pub phonemes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct VocalPronunciationCheck {
    pub index: usize,
    pub text: String,
    pub language: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vowel_index: Option<usize>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub phonemes: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct VocalRenderSummary {
    pub total: usize,
    pub ready: usize,
    pub failed: usize,
    pub pending: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VocalRenderResult {
    #[serde(default)]
    pub traces: VocalTraces,
    pub sample_rate: u32,
    pub samples: usize,
    pub onset_offset_samples: i64,
    pub peak: f32,
    pub rms: f32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waveform_peaks: Vec<f32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pronunciations: Vec<VocalRenderedPronunciation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modeled_pitch_hz: Option<[f32; 2]>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unsupported_parameters: Vec<VocalParameter>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VocalRenderedPronunciation {
    pub first_note_id: NoteId,
    pub language: String,
    /// Estimated onset of the first vowel in milliseconds relative to the note onset.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vowel_onset_ms: Option<f64>,
    pub phonemes: Vec<VocalPhoneme>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VocalStatusArgs {
    /// Wait for unfinished phrases only. Zero (default) snapshots current progress.
    #[schemars(range(max = 30))]
    pub wait_seconds: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum VocalAction {
    Status {
        args: VocalStatusArgs,
    },
    ListVoices,
    VoiceCatalog {
        #[serde(flatten)]
        args: VocalCatalogArgs,
    },
    CheckScore {
        score: SubmitVocalScore,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        preceding: Vec<crate::Command>,
    },
    CheckPronunciation {
        #[serde(flatten)]
        args: VocalPronunciationArgs,
    },
    Traces {
        track_id: TrackId,
        clip_id: ClipId,
        query: TraceQuery,
    },
    Inspect {
        track_id: TrackId,
        clip_id: ClipId,
    },
    Render {
        track_id: TrackId,
        clip_id: ClipId,
    },
    ReadAudio {
        candidate: Option<VocalCandidate>,
        track_id: TrackId,
        clip_id: ClipId,
        phrase_id: String,
        offset_seconds: Option<f64>,
        duration_seconds: Option<f64>,
    },
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InstalledScope {
    #[default]
    Installed,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AvailableScope {
    Available,
}

fn omit_generated_default(schema: &mut schemars::Schema) {
    schema.remove("default");
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CompileVocalPhrase {
    pub score: SubmitVocalScore,
    #[serde(default)]
    pub controls: Vec<WordTiming>,
    /// Optional default consonant lead in ms. Without a request, leave timing to the singer.
    pub consonant_ms: Option<f64>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WordTiming {
    pub note_key: String,
    pub vowel_offset_ms: Option<f64>,
    pub consonant_ms: Option<f64>,
    /// Reserve quiet time at the end of this syllable without moving the next note.
    pub breath_ms: Option<f64>,
    /// Multiplier for note dynamics. Values below one soften this word.
    pub emphasis: Option<f32>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct VocalTuning {
    pub setup: VocalSetup,
    pub regions: Vec<VocalRegion>,
    pub breaths: BTreeMap<NoteId, u16>,
    pub takes: BTreeMap<NoteId, VocalTake>,
}
impl VocalTuning {
    fn empty(&self) -> bool {
        self == &Self::default()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct VocalSetup {
    pub speaker_weights: BTreeMap<String, u16>,
    pub speaker: Option<String>,
    pub blend: Option<String>,
    pub vocoder: Option<String>,
    pub steps: Option<u16>,
    pub prediction_steps: Option<u16>,
    pub speedup: Option<u16>,
    pub depth_permille: Option<u16>,
    pub split_ms: Option<u16>,
    pub padding_ms: Option<u16>,
    pub max_preroll_ms: Option<u16>,
    pub max_overlap_ms: Option<u16>,
    pub score_pitch: bool,
    pub manual_variance: bool,
    pub intensity_percent: u8,
    pub tone_only: bool,
    pub seed: u32,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VocalTake {
    pub end_note_id: NoteId,
    pub scope: TakeScope,
    pub seed: u32,
}
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TakeScope {
    Pitch,
    Variance,
    Both,
}
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CurveMode {
    Auto,
    Offset,
    Absolute,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VocalRegion {
    pub parameter: VocalParameter,
    pub mode: CurveMode,
    pub start_beat: f64,
    pub end_beat: f64,
    #[serde(default)]
    pub points: Vec<VocalPoint>,
    #[serde(default)]
    pub fade_ms: u16,
    // Distance from each surviving edge to the original fade boundary after a split.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade_trim_beats: Option<[f64; 2]>,
}
impl VocalRegion {
    pub fn value(&self, t: f64) -> Option<f32> {
        let first = self.points.first()?;
        let i = self.points.partition_point(|p| p.beat <= t);
        if i == 0 {
            return Some(first.value);
        }
        let a = self.points[i - 1];
        Some(match self.points.get(i) {
            None => a.value,
            Some(b) => a.value + (b.value - a.value) * ((t - a.beat) / (b.beat - a.beat)) as f32,
        })
    }
    pub fn sample(&self, t: f64) -> Option<f32> {
        if t < self.start_beat || t >= self.end_beat {
            return None;
        }
        self.value(t)
    }
}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VocalCapabilities {
    pub speakers: Vec<String>,
    pub vocoders: Vec<String>,
    pub pitch: bool,
    pub predicted: Vec<VocalParameter>,
    pub pitch_retake: bool,
    pub variance_retake: bool,
    pub breath: bool,
    pub prediction_steps: bool,
    pub steps: bool,
    pub speedup: bool,
    pub max_depth_permille: Option<u16>,
    pub seeded: bool,
}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VocalTraces {
    pub seconds: Vec<f64>,
    pub predicted: BTreeMap<VocalParameter, Vec<f32>>,
    pub target: BTreeMap<VocalParameter, Vec<f32>>,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct TraceQuery {
    pub phrase_id: String,
    pub parameter: Option<VocalParameter>,
    pub max_points: Option<u16>,
    pub start_seconds: Option<f64>,
    pub end_seconds: Option<f64>,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct InspectVocalArgs {
    pub track_id: TrackId,
    pub clip_id: ClipId,
    pub traces: Option<TraceQuery>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VocalCandidate {
    pub note_id: NoteId,
    pub take: Option<VocalTake>,
}
