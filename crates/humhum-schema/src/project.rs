use crate::ids::{
    ChordEventId, ClipId, ConstraintId, DspNodeId, NoteId, PluginInstanceId, SectionId, TrackId,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use uuid::Uuid;

pub const CURRENT_SCHEMA_VERSION: u32 = 2;

#[must_use]
pub fn is_valid_blob_hash(hash: &str) -> bool {
    hash.len() == 64
        && hash
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Root immutable declarative project state tree (Single Source of Truth).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectState {
    pub schema_version: u32,
    pub id: Uuid,
    pub name: String,
    pub global: GlobalContext,
    pub master: MasterBus,
    pub tracks: Vec<Track>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub audio_routes: Vec<crate::routing::AudioRoute>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub constraints: Vec<CrossTrackConstraint>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub automation: Vec<crate::automation::AutomationLane>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub take_groups: Vec<crate::takes::TakeGroup>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub frozen_outputs: Vec<crate::freeze::FrozenOutput>,
}

impl Default for ProjectState {
    fn default() -> Self {
        Self::new("Untitled Project")
    }
}

impl ProjectState {
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            schema_version: CURRENT_SCHEMA_VERSION,
            id: Uuid::new_v4(),
            name: name.into(),
            global: GlobalContext::default(),
            master: MasterBus::default(),
            tracks: Vec::new(),
            audio_routes: Vec::new(),
            constraints: Vec::new(),
            automation: Vec::new(),
            take_groups: Vec::new(),
            frozen_outputs: Vec::new(),
        }
    }

    pub fn all_clips(&self) -> impl Iterator<Item = &Clip> {
        self.tracks.iter().flat_map(|track| &track.clips).chain(self.take_groups.iter().flat_map(|group| &group.takes))
            .chain(self.frozen_outputs.iter().map(|port| &port.clip))
    }

    pub fn all_clips_mut(&mut self) -> impl Iterator<Item = &mut Clip> {
        self.tracks.iter_mut().flat_map(|track| &mut track.clips).chain(self.take_groups.iter_mut().flat_map(|group| &mut group.takes))
            .chain(self.frozen_outputs.iter_mut().map(|port| &mut port.clip))
    }

    pub fn audio_media(&self)->impl Iterator<Item=(ClipId,&str,&str)> {
        self.all_clips().filter_map(|c|match &c.content {
            ClipContent::Audio(a)=>Some((c.id,c.name.as_str(),a.file_path.as_str())), _=>None
        }).chain(self.tracks.iter().filter_map(|t|match &t.source {
            SoundSource::Sampler(s)=>Some((t,s)), _=>None
        }).flat_map(|(t,s)|s.zones.iter().map(move |z|(z.id,t.name.as_str(),z.file_path.as_str()))))
    }

    pub fn update_media_paths<E>(&mut self,mut update:impl FnMut(&mut String)->Result<(),E>)->Result<(),E> {
        for clip in self.all_clips_mut() {
            if let ClipContent::Audio(a)=&mut clip.content { update(&mut a.file_path)?; }
        }
        for track in &mut self.tracks {
            if let SoundSource::Sampler(s)=&mut track.source {
                for z in &mut s.zones { update(&mut z.file_path)?; }
            }
        }
        Ok(())
    }

    /// Collects all content-addressed binary blob hashes (`blobs/<sha256>.bin`) referenced by this state.
    #[must_use]
    pub fn referenced_blobs(&self) -> HashSet<String> {
        let mut blobs = HashSet::new();
        for slot in &self.master.dsp_chain {
            if let DspKind::ExternalVst3(cfg) = &slot.kind
                && let Some(hash) = &cfg.state_blob
            {
                blobs.insert(hash.clone());
            }
        }
        for track in &self.tracks {
            if let SoundSource::ExternalVst3(cfg) = &track.source
                && let Some(hash) = &cfg.state_blob
            {
                blobs.insert(hash.clone());
            }
            for slot in &track.dsp_chain {
                if let DspKind::ExternalVst3(cfg) = &slot.kind
                    && let Some(hash) = &cfg.state_blob
                {
                    blobs.insert(hash.clone());
                }
            }
        }
        blobs
    }
}

/// Global musical theory, timing, and transport context.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GlobalContext {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub composition: Option<Box<crate::composition::Composition>>,
    pub sample_rate: u32,
    pub tempo_map: Vec<TempoPoint>,
    /// Original SMF conductor events for comparison after tempo edits.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub imported_midi_tempo: Vec<MidiTempoEvent>,
    pub time_signatures: Vec<TimeSignaturePoint>,
    pub key_signature: KeySignature,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sections: Vec<SectionMarker>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chord_track: Vec<ChordEvent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loop_region: Option<BeatRange>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_end_beat: Option<f64>,
}

impl Default for GlobalContext {
    fn default() -> Self {
        Self {
            composition: None,
            sample_rate: 48_000,
            imported_midi_tempo: Vec::new(),
            tempo_map: vec![TempoPoint {
                beat: 0.0,
                bpm: 120.0,
            }],
            time_signatures: vec![TimeSignaturePoint {
                beat: 0.0,
                numerator: 4,
                denominator: 4,
            }],
            key_signature: KeySignature::default(),
            sections: Vec::new(),
            chord_track: Vec::new(),
            loop_region: None,
            project_end_beat: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BeatRange {
    pub start_beat: f64,
    pub end_beat: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TempoPoint {
    pub beat: f64,
    /// Authored values use up to three decimal places. Imported events retain source precision.
    #[schemars(range(min = 20.0, max = 300.0))]
    pub bpm: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MidiTempoEvent {
    pub beat: f64,
    pub micros_per_quarter: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TimeSignaturePoint {
    pub beat: f64,
    pub numerator: u8,
    pub denominator: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ScaleMode {
    Major,
    Minor,
    Dorian,
    Phrygian,
    Lydian,
    Mixolydian,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct KeySignature {
    /// Pitch class 0..=11 where 0 = C, 1 = C#, ..., 11 = B.
    pub root_pitch_class: u8,
    pub mode: ScaleMode,
}

impl Default for KeySignature {
    fn default() -> Self {
        Self {
            root_pitch_class: 0,
            mode: ScaleMode::Major,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SectionMarker {
    pub id: SectionId,
    pub name: String,
    pub start_beat: f64,
    pub duration_beats: f64,
    #[serde(default = "default_section_color")]
    pub color: String,
}

fn default_section_color() -> String {
    "#3b82f6".to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ChordQuality {
    Major,
    Minor,
    Maj7,
    Min7,
    Dom7,
    Sus2,
    Sus4,
    Dim,
    Aug,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ChordEvent {
    pub id: ChordEventId,
    pub start_beat: f64,
    pub duration_beats: f64,
    /// Pitch class 0..=11 (0 = C).
    pub root_pitch_class: u8,
    pub quality: ChordQuality,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bass_pitch_class: Option<u8>,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MasterBus {
    pub volume_db: f32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dsp_chain: Vec<DspSlot>,
}

impl Default for MasterBus {
    fn default() -> Self {
        Self {
            volume_db: 0.0,
            dsp_chain: vec![DspSlot {
                id: DspNodeId::new(),
                enabled: true,
                kind: DspKind::Limiter(LimiterParams::default()),
            }],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TrackKind {
    Instrument,
    Audio,
    Bus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TrackColorMode {
    Instrument,
    Order,
    Manual,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Track {
    pub id: TrackId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<crate::device::TrackInput>,
    pub name: String,
    #[serde(default = "default_track_color")]
    pub color: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_mode: Option<TrackColorMode>,
    pub kind: TrackKind,
    pub source: SoundSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<String>,
    pub mixer: MixerChannel,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sends: Vec<SendRoute>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dsp_chain: Vec<DspSlot>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clips: Vec<Clip>,
}

fn default_track_color() -> String {
    "#10b981".to_string()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Vst3InstrumentSelection {
    pub instrument_id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Vst3PluginConfig {
    pub instance_id: PluginInstanceId,
    pub plugin_id: String,
    /// Empty when an imported VST3 ClassID is waiting for a local installation.
    pub installation_id: String,
    /// Only populated on host-private copies at the worker boundary.
    #[serde(skip)]
    pub plugin_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class_id: Option<String>,
    pub plugin_name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub vendor: String,
    pub is_instrument: bool,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub reported_latency_samples: u32,
    /// Content-addressed SHA-256 reference to `blobs/<sha256>.bin`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_blob: Option<String>,
    /// Name and ID of the last explicitly loaded sound. Playback uses the saved state above.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instrument_selection: Option<Vst3InstrumentSelection>,
}

impl Vst3PluginConfig {
    #[must_use]
    pub fn has_state(&self) -> bool {
        self.state_blob.is_some()
    }
}

fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SoundSource {
    Sampler(crate::creation::SampleInstrument),
    NativeSynth(NativeSynthConfig),
    ExternalVst3(Vst3PluginConfig),
    Vocal(crate::vocal::VocalVoice),
    AudioPlayer,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NativeSynthPreset {
    ElectricPiano,
    WarmPad,
    PluckBass,
    DrumKit,
    SoftJazzKit,
    AcousticGuitar,
    UprightBass,
    HammondOrgan,
    JazzBrass,
    BluesGuitar,
    AcousticPiano,
    FeltPiano,
    SoloCello,
    ConcertFlute,
    SoloViolin,
    OrchestralStrings,
}

impl NativeSynthPreset {
    pub fn is_acoustic_piano(self) -> bool {
        matches!(self, Self::AcousticPiano | Self::FeltPiano)
    }

    pub fn uses_waveguide(self) -> bool {
        use NativeSynthPreset::*;
        matches!(self, PluckBass | UprightBass | AcousticGuitar | BluesGuitar | SoloViolin |
            SoloCello | OrchestralStrings | JazzBrass | ConcertFlute)
    }

    /// Zero-based General MIDI programs that have a matching instrument in the native bank.
    pub fn for_midi_program(program: u8) -> Option<Self> {
        Some(match program {
            0 => Self::AcousticPiano,
            4 | 5 => Self::ElectricPiano,
            16 => Self::HammondOrgan,
            24 | 25 => Self::AcousticGuitar,
            26..=31 => Self::BluesGuitar,
            32 => Self::UprightBass,
            33 | 34 => Self::PluckBass,
            40 => Self::SoloViolin,
            42 => Self::SoloCello,
            48 | 49 => Self::OrchestralStrings,
            61 => Self::JazzBrass,
            73 => Self::ConcertFlute,
            89 => Self::WarmPad,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NativeSynthConfig {
    pub preset: NativeSynthPreset,
    pub attack_ms: f32,
    pub decay_ms: f32,
    pub sustain: f32,
    pub release_ms: f32,
    pub cutoff_hz: f32,
    pub resonance: f32,
    pub detune_cents: f32,
    pub brightness: f32,
}

impl NativeSynthConfig {
    #[must_use]
    pub fn from_preset(preset: NativeSynthPreset) -> Self {
        match preset {
            NativeSynthPreset::ElectricPiano => Self {
                preset,
                attack_ms: 4.0,
                decay_ms: 420.0,
                sustain: 0.32,
                release_ms: 260.0,
                cutoff_hz: 6200.0,
                resonance: 0.15,
                detune_cents: 4.0,
                brightness: 0.62,
            },
            NativeSynthPreset::WarmPad => Self {
                preset,
                attack_ms: 240.0,
                decay_ms: 600.0,
                sustain: 0.78,
                release_ms: 680.0,
                cutoff_hz: 2400.0,
                resonance: 0.25,
                detune_cents: 12.0,
                brightness: 0.45,
            },
            NativeSynthPreset::PluckBass => Self {
                preset,
                attack_ms: 2.0,
                decay_ms: 260.0,
                sustain: 0.25,
                release_ms: 140.0,
                cutoff_hz: 1800.0,
                resonance: 0.30,
                detune_cents: 2.0,
                brightness: 0.58,
            },
            NativeSynthPreset::DrumKit => Self {
                preset,
                attack_ms: 1.0,
                decay_ms: 180.0,
                sustain: 0.0,
                release_ms: 80.0,
                cutoff_hz: 12_000.0,
                resonance: 0.10,
                detune_cents: 0.0,
                brightness: 0.70,
            },
            NativeSynthPreset::SoftJazzKit => Self {
                preset,
                attack_ms: 1.0,
                decay_ms: 240.0,
                sustain: 0.0,
                release_ms: 110.0,
                cutoff_hz: 9300.0,
                resonance: 0.15,
                detune_cents: 0.0,
                brightness: 0.43,
            },
            NativeSynthPreset::AcousticGuitar => Self {
                preset,
                attack_ms: 3.0,
                decay_ms: 560.0,
                sustain: 0.32,
                release_ms: 270.0,
                cutoff_hz: 5500.0,
                resonance: 0.28,
                detune_cents: 1.8,
                brightness: 0.63,
            },
            NativeSynthPreset::UprightBass => Self {
                preset,
                attack_ms: 6.0,
                decay_ms: 360.0,
                sustain: 0.28,
                release_ms: 180.0,
                cutoff_hz: 950.0,
                resonance: 0.22,
                detune_cents: 1.5,
                brightness: 0.42,
            },
            NativeSynthPreset::HammondOrgan => Self {
                preset,
                attack_ms: 3.0,
                decay_ms: 140.0,
                sustain: 0.88,
                release_ms: 95.0,
                cutoff_hz: 5200.0,
                resonance: 0.12,
                detune_cents: 6.0,
                brightness: 0.65,
            },
            NativeSynthPreset::JazzBrass => Self {
                preset,
                attack_ms: 38.0,
                decay_ms: 280.0,
                sustain: 0.74,
                release_ms: 190.0,
                cutoff_hz: 3600.0,
                resonance: 0.22,
                detune_cents: 7.0,
                brightness: 0.62,
            },
            NativeSynthPreset::BluesGuitar => Self {
                preset,
                attack_ms: 3.0,
                decay_ms: 480.0,
                sustain: 0.36,
                release_ms: 210.0,
                cutoff_hz: 3200.0,
                resonance: 0.18,
                detune_cents: 3.0,
                brightness: 0.64,
            },
            NativeSynthPreset::AcousticPiano => Self {
                preset,
                attack_ms: 3.0,
                decay_ms: 2100.0,
                sustain: 0.04,
                release_ms: 520.0,
                cutoff_hz: 4600.0,
                resonance: 0.08,
                detune_cents: 1.4,
                brightness: 0.55,
            },
            NativeSynthPreset::FeltPiano => Self {
                preset,
                attack_ms: 5.5,
                decay_ms: 1850.0,
                sustain: 0.035,
                release_ms: 610.0,
                cutoff_hz: 2750.0,
                resonance: 0.065,
                detune_cents: 1.1,
                brightness: 0.32,
            },
            NativeSynthPreset::SoloCello => Self {
                preset,
                attack_ms: 68.0,
                decay_ms: 260.0,
                sustain: 0.84,
                release_ms: 240.0,
                cutoff_hz: 2100.0,
                resonance: 0.24,
                detune_cents: 3.5,
                brightness: 0.54,
            },
            NativeSynthPreset::ConcertFlute => Self {
                preset,
                attack_ms: 52.0,
                decay_ms: 180.0,
                sustain: 0.86,
                release_ms: 190.0,
                cutoff_hz: 4800.0,
                resonance: 0.14,
                detune_cents: 1.8,
                brightness: 0.62,
            },
            NativeSynthPreset::SoloViolin => Self {
                preset,
                attack_ms: 58.0,
                decay_ms: 220.0,
                sustain: 0.85,
                release_ms: 220.0,
                cutoff_hz: 3800.0,
                resonance: 0.22,
                detune_cents: 4.0,
                brightness: 0.64,
            },
            NativeSynthPreset::OrchestralStrings => Self {
                preset,
                attack_ms: 210.0,
                decay_ms: 520.0,
                sustain: 0.86,
                release_ms: 620.0,
                cutoff_hz: 2900.0,
                resonance: 0.16,
                detune_cents: 10.5,
                brightness: 0.48,
            },
        }
    }
}

impl Default for NativeSynthConfig {
    fn default() -> Self {
        Self::from_preset(NativeSynthPreset::AcousticPiano)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum OutputTarget {
    Master,
    Bus { bus_id: TrackId },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MixerChannel {
    pub volume_db: f32,
    /// Stereo pan from -1.0 (hard left) to +1.0 (hard right).
    pub pan: f32,
    pub mute: bool,
    pub solo: bool,
    pub output_target: OutputTarget,
}

impl Default for MixerChannel {
    fn default() -> Self {
        Self {
            volume_db: -3.0,
            pan: 0.0,
            mute: false,
            solo: false,
            output_target: OutputTarget::Master,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SendRoute {
    pub target_bus: TrackId,
    pub gain_db: f32,
    pub pre_fader: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DspSlot {
    pub id: DspNodeId,
    pub enabled: bool,
    pub kind: DspKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DspKind {
    ParametricEq(EqParams),
    Compressor(CompressorParams),
    Limiter(LimiterParams),
    Gain(GainParams),
    Reverb(ReverbParams),
    ExternalVst3(Vst3PluginConfig),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EqFilterType {
    LowShelf,
    Bell,
    HighShelf,
    HighPass,
    LowPass,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EqBand {
    pub enabled: bool,
    pub filter_type: EqFilterType,
    pub freq_hz: f32,
    pub gain_db: f32,
    pub q: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EqParams {
    pub bands: [EqBand; 4],
}

impl Default for EqParams {
    fn default() -> Self {
        Self {
            bands: [
                EqBand {
                    enabled: true,
                    filter_type: EqFilterType::HighPass,
                    freq_hz: 40.0,
                    gain_db: 0.0,
                    q: 0.707,
                },
                EqBand {
                    enabled: true,
                    filter_type: EqFilterType::Bell,
                    freq_hz: 320.0,
                    gain_db: 0.0,
                    q: 1.0,
                },
                EqBand {
                    enabled: true,
                    filter_type: EqFilterType::Bell,
                    freq_hz: 2400.0,
                    gain_db: 0.0,
                    q: 1.0,
                },
                EqBand {
                    enabled: true,
                    filter_type: EqFilterType::HighShelf,
                    freq_hz: 8500.0,
                    gain_db: 0.0,
                    q: 0.707,
                },
            ],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CompressorParams {
    pub threshold_db: f32,
    pub ratio: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
    pub knee_db: f32,
    pub makeup_db: f32,
}

impl Default for CompressorParams {
    fn default() -> Self {
        Self {
            threshold_db: -18.0,
            ratio: 3.0,
            attack_ms: 12.0,
            release_ms: 140.0,
            knee_db: 4.0,
            makeup_db: 1.5,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LimiterParams {
    pub ceiling_db: f32,
    pub release_ms: f32,
    /// Lookahead delay in samples; explicitly reported to the PDC graph solver.
    pub lookahead_samples: u32,
}

impl Default for LimiterParams {
    fn default() -> Self {
        Self {
            ceiling_db: -1.0,
            release_ms: 80.0,
            lookahead_samples: 64,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GainParams {
    pub gain_db: f32,
    pub pan: f32,
}

impl Default for GainParams {
    fn default() -> Self {
        Self {
            gain_db: 0.0,
            pan: 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ReverbParams {
    pub room_size: f32,
    pub damping: f32,
    pub wet: f32,
    pub dry: f32,
    pub width: f32,
    pub pre_delay_ms: f32,
}

impl Default for ReverbParams {
    fn default() -> Self {
        Self {
            room_size: 0.72,
            damping: 0.48,
            wet: 0.35,
            dry: 0.85,
            width: 0.90,
            pre_delay_ms: 18.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Clip {
    pub id: ClipId,
    pub name: String,
    pub start_beat: f64,
    pub duration_beats: f64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub muted: bool,
    pub content: ClipContent,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClipContent {
    Symbolic(SymbolicClip),
    Audio(AudioClip),
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
pub struct SymbolicClip {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drummer: Option<crate::creation::DrumRecipe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub midi_events: Vec<MidiChannelEvent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vocal: Option<crate::vocal::VocalScore>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<SemanticNote>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub expression_lanes: Vec<ExpressionLane>,
}

/// Discrete channel messages keep their original order when they share a beat.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MidiChannelEvent {
    pub beat: f64,
    /// MIDI channel, one-based.
    pub channel: u8,
    #[serde(flatten)]
    pub message: MidiChannelMessage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MidiChannelMessage {
    ControlChange { cc: u8, value: u8 },
    PitchBend { value: u16 },
    PolyPressure { key: u8, value: u8 },
    ProgramChange { program: u8 },
    ChannelPressure { value: u8 },
}

fn first_channel() -> u8 { 1 }
fn is_first_channel(channel: &u8) -> bool { *channel == 1 }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AudioGeneration {
    pub artifact_id: uuid::Uuid,
    pub provider_id: uuid::Uuid,
    pub model: String,
    pub protocol: crate::agent_config::Protocol,
    pub generated_at_unix: u64,
    pub source_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_continuation_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AudioClip {
    /// Original generation, independent of local playback edits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generation: Option<AudioGeneration>,
    #[serde(default, skip_serializing_if="Option::is_none")]
    pub warp: Option<crate::creation::AudioWarp>,
    pub file_path: String,
    pub trim_start_sec: f64,
    pub gain_db: f32,
    pub fade_in_ms: f32,
    pub fade_out_ms: f32,
    /// Source and envelope anchors retained when a cut hides part of an event.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_window: Option<AudioSourceWindow>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AudioSourceWindow {
    pub original_trim_sec: f64,
    pub leading_sec: f64,
    pub trailing_sec: f64,
    /// Set when the user redraws the fade or slides the media under the event.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade_in_elapsed_sec: Option<f64>,
}

impl AudioClip {
    pub fn window(&self) -> AudioSourceWindow {
        self.source_window.unwrap_or(AudioSourceWindow {
            original_trim_sec: self.trim_start_sec, leading_sec: 0.0, trailing_sec: 0.0, fade_in_elapsed_sec: None,
        })
    }
}

#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Default,
    Serialize,
    Deserialize,
    JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Articulation {
    #[default]
    Normal,
    Legato,
    Staccato,
    Spiccato,
    Pizzicato,
    Accent,
    HammerOn,
    PullOff,
    Slide,
    AttackMute,
    PalmMute,
    NaturalHarmonic,
    ArtificialHarmonic,
    BodyHit,
    StringSlap,
    LeftHandTap,
}

impl Articulation {
    #[must_use]
    pub fn is_normal(&self) -> bool {
        *self == Self::Normal
    }
}

fn is_zero_f32(v: &f32) -> bool {
    *v == 0.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SemanticNote {
    pub id: NoteId,
    /// MIDI channel, one-based.
    #[serde(default = "first_channel", skip_serializing_if = "is_first_channel")]
    pub channel: u8,
    /// MIDI note number 0..=127.
    pub pitch: u8,
    /// Beat offset relative to clip `start_beat`.
    pub start_beat: f64,
    pub duration_beats: f64,
    /// Normalized velocity 0.0..=1.0.
    pub velocity: f32,
    #[serde(default, skip_serializing_if = "Articulation::is_normal")]
    pub articulation: Articulation,
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub humanize_offset_ms: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub performance: Option<NotePerformance>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
pub struct NotePerformance {
    /// One-based string number as written in the source tablature.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub string: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fret: Option<u8>,
    /// The earlier note on this track that leads into this note.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transition_from: Option<NoteId>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct NoteInput {
    /// Optional stable note ID. Provide IDs when creating or editing linked notes.
    pub id: Option<NoteId>,
    #[serde(default = "first_channel", skip_serializing_if = "is_first_channel")]
    pub channel: u8,
    pub pitch: u8,
    /// Beat offset relative to the clip.
    pub start_beat: f64,
    pub duration_beats: f64,
    pub velocity: f32,
    pub articulation: Option<Articulation>,
    pub humanize_offset_ms: Option<f32>,
    pub performance: Option<NotePerformance>,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ExpressionKind {
    Dynamics,
    Expression,
    Brightness,
    Vibrato,
    PitchBend,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ExpressionLane {
    pub kind: ExpressionKind,
    pub points: Vec<ExpressionPoint>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ExpressionPoint {
    /// Beat offset relative to clip `start_beat`.
    pub beat: f64,
    /// Normalized value 0.0..=1.0 (for PitchBend: 0.5 is center).
    pub value: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CrossTrackConstraint {
    /// Aligns or generates bass notes following the global chord track roots.
    BassFollowChordRoot {
        id: ConstraintId,
        track_id: TrackId,
        octave: i8,
        rhythm_step_beats: f64,
    },
    /// Shifts overlapping notes in target_track away from reference_track by octaves.
    RegisterAvoidance {
        id: ConstraintId,
        target_track_id: TrackId,
        reference_track_id: TrackId,
        min_semitone_gap: u8,
    },
}

impl CrossTrackConstraint {
    #[must_use]
    pub fn id(&self) -> ConstraintId {
        match self {
            Self::BassFollowChordRoot { id, .. } | Self::RegisterAvoidance { id, .. } => *id,
        }
    }
}
