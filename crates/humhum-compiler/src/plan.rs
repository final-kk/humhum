use crate::tempo::CompiledTempoMap;
use humhum_schema::automation::{AutomationInterpolation, AutomationPoint};
use humhum_schema::{
    CompressorParams, DspKind, DspNodeId, EqParams, GainParams, LimiterParams, NativeSynthConfig,
    PluginInstanceId, ReverbParams, TrackId,
};
use std::collections::HashMap;

#[derive(Debug, Clone, Default)]
pub struct Vst3CompileContext {
    pub skipped: std::collections::HashSet<PluginInstanceId>,
    /// Instances that are hydrating in the background or dormant; they keep their persisted
    /// `reported_latency_samples` node placeholder (`slot_idx: None`) while deferring live aux bus routes.
    pub deferred: std::collections::HashSet<PluginInstanceId>,
    /// Maps each `PluginInstanceId` to `(runtime_slot_idx, live_reported_latency_samples)`.
    pub slots: HashMap<PluginInstanceId, (usize, u32)>,
    pub buses: HashMap<PluginInstanceId, humhum_schema::routing::Vst3Buses>,
    /// Active automation IDs and their step counts, provided by each loaded instance.
    pub automation_parameters: HashMap<PluginInstanceId, HashMap<u32, u32>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CompiledPlan {
    pub revision: u64,
    pub sample_rate: u32,
    pub time_signatures: Vec<humhum_schema::TimeSignaturePoint>,
    pub total_samples: u64,
    pub total_beats: f64,
    pub playback_end_beats: f64,
    pub playback_end_samples: u64,
    pub loop_range_samples: Option<(u64, u64)>,
    pub tempo_map: CompiledTempoMap,
    pub buffer_count: usize,
    pub nodes: Vec<CompiledNode>,
    pub master_output_buffer_idx: usize,
    pub track_schedules: Vec<TrackMidiSchedule>,
    pub audio_clips: Vec<CompiledAudioClip>,
    pub track_metas: Vec<CompiledTrackMeta>,
    pub pdc_report: PdcReport,
    pub vst3_buses: HashMap<PluginInstanceId, humhum_schema::routing::Vst3Buses>,
    pub plugin_output_buffers: HashMap<PluginInstanceId, Vec<(u16, usize)>>,
    pub cue_outputs: Vec<(u16, usize)>,
    pub vst3_automation: HashMap<PluginInstanceId, Vec<(u32, AutomationCurve)>>,
}

impl CompiledPlan {
    pub fn update_track_fader(&mut self, track_id: TrackId, mixer: &humhum_schema::MixerChannel) -> bool {
        let Some(meta) = self.track_metas.iter().find(|meta| meta.track_id == track_id) else { return false; };
        let Some(buffer) = meta.output_buffer_idx else { return false; };
        let Some(node) = self.nodes.iter_mut().find(|node| node.output_buffer_idx == buffer) else { return false; };
        match &mut node.kind {
            CompiledNodeKind::GainPan { params, .. } | CompiledNodeKind::AutomatedFader { params, .. } => {
                params.gain_db = if meta.is_audible { mixer.volume_db } else { -120.0 };
                params.pan = mixer.pan;
                true
            }
            _ => false,
        }
    }

    pub fn update_master_fader(&mut self, gain_db: f32) -> bool {
        let Some(volume_db) = self.nodes.iter_mut().find_map(|node| match &mut node.kind {
            CompiledNodeKind::MasterOut { volume_db } => Some(volume_db),
            _ => None,
        }) else { return false; };
        *volume_db = gain_db;
        true
    }

    pub fn update_native_dsp(&mut self, node_id: DspNodeId, kind: &DspKind) -> bool {
        let Some(node) = self.nodes.iter_mut().find(|node| node.node_id == node_id) else {
            return false;
        };
        match (&mut node.kind, kind) {
            (CompiledNodeKind::ParametricEq { params }, DspKind::ParametricEq(next)) => {
                *params = *next;
                true
            }
            (CompiledNodeKind::Compressor { params, .. }, DspKind::Compressor(next)) => {
                *params = *next;
                true
            }
            (CompiledNodeKind::Limiter { params }, DspKind::Limiter(next))
                if params.lookahead_samples == next.lookahead_samples =>
            {
                *params = *next;
                true
            }
            (CompiledNodeKind::Reverb { params }, DspKind::Reverb(next)) => {
                *params = *next;
                true
            }
            (CompiledNodeKind::GainPan { params, is_track_fader: false, .. }, DspKind::Gain(next)) => {
                *params = *next;
                true
            }
            _ => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CompiledTrackMeta {
    pub track_id: TrackId,
    pub track_name: String,
    pub output_buffer_idx: Option<usize>,
    pub pre_fader_buffer_idx: Option<usize>,
    /// Routed auxiliary instrument buses, before the destination bus inserts.
    pub aux_outputs: Vec<(u16, usize)>,
    pub is_audible: bool,
    pub post_fader_latency_samples: usize,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct AutomationCurve {
    pub points: Vec<(u64, f32, AutomationInterpolation)>,
}

impl AutomationCurve {
    pub fn compile(points: &[AutomationPoint], tempo: &CompiledTempoMap, step_count: u32) -> Self {
        let mut curve = Self { points: Vec::with_capacity(points.len()) };
        let mut push = |beat, value, interpolation| {
            let sample = tempo.beat_to_sample(beat);
            let point = (sample, value, interpolation);
            if let Some(last) = curve.points.last_mut() && last.0 == sample {
                *last = point;
            } else {
                curve.points.push(point);
            }
        };
        for (index, point) in points.iter().enumerate() {
            let (value, interpolation) = if step_count == 0 { (point.value, point.interpolation) } else {
                let count = step_count as f32;
                ((point.value * count).round() / count, AutomationInterpolation::Hold)
            };
            push(point.beat, value, interpolation);
            if interpolation == AutomationInterpolation::Linear && let Some(next) = points.get(index + 1) {
                let first = tempo.segments.partition_point(|segment| segment.start_beat <= point.beat);
                for segment in tempo.segments[first..].iter().take_while(|segment| segment.start_beat < next.beat) {
                    let ratio = (segment.start_beat - point.beat) / (next.beat - point.beat);
                    push(segment.start_beat, value + (next.value - value) * ratio as f32, interpolation);
                }
            }
        }
        curve
    }

    pub fn value_at(&self, sample: u64, fallback: f32) -> f32 {
        let after = self.points.partition_point(|point| point.0 <= sample);
        match (after.checked_sub(1).and_then(|index| self.points.get(index)), self.points.get(after)) {
            (Some((a, from, AutomationInterpolation::Linear)), Some((b, to, _))) => {
                let fraction = (sample - a) as f32 / (b - a) as f32;
                from + (to - from) * fraction
            }
            (Some((_, value, _)), _) | (None, Some((_, value, _))) => *value,
            _ => fallback,
        }
    }

    pub fn block_points(&self, start: u64, frames: usize, mut emit: impl FnMut(u32, f32) -> bool) -> bool {
        if frames == 0 || self.points.is_empty() { return true; }
        let Some(end) = start.checked_add((frames - 1) as u64) else { return false; };
        let mut previous_value = self.value_at(start, 0.0);
        let mut previous_sample = start;
        if !emit(0, previous_value) { return false; }
        let first = self.points.partition_point(|point| point.0 <= start);
        for (index, &(sample, value, _)) in self.points.iter().enumerate().skip(first).take_while(|(_, point)| point.0 <= end) {
            // VST3 accepts linearly interpreted points. Send the preceding held value too
            // so it changes at the requested sample instead of constructing a ramp.
            if index.checked_sub(1).and_then(|index| self.points.get(index)).is_some_and(|point| point.2 == AutomationInterpolation::Hold)
                && sample - previous_sample > 1 && value != previous_value
                && !emit((sample - 1 - start) as u32, previous_value)
            { return false; }
            if !emit((sample - start) as u32, value) { return false; }
            previous_sample = sample;
            previous_value = value;
        }
        let end_value = self.value_at(end, previous_value);
        end_value == previous_value || emit((end - start) as u32, end_value)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CompiledNode {
    pub node_id: DspNodeId,
    pub track_id: Option<TrackId>,
    pub kind: CompiledNodeKind,
    pub inputs: Vec<BufferEdge>,
    pub output_buffer_idx: usize,
    pub inherent_latency_samples: usize,
    pub cumulative_latency_samples: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BufferEdge {
    pub input_bus: u16,
    pub source_buffer_idx: usize,
    pub gain_l: f32,
    pub gain_r: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum CompiledNodeKind {
    Sampler {track_id:TrackId, config:humhum_schema::creation::SampleInstrument, muted:bool},
    Synth {
        track_id: TrackId,
        config: NativeSynthConfig,
        muted: bool,
    },
    Vst3Instrument {
        track_id: TrackId,
        instance_id: PluginInstanceId,
        slot_idx: Option<usize>,
        latency_samples: usize,
        muted: bool,
    },
    AudioClipPlayer {
        track_id: TrackId,
        muted: bool,
    },
    ParametricEq {
        params: EqParams,
    },
    Compressor {
        params: CompressorParams,
        track_id: Option<TrackId>,
    },
    Limiter {
        params: LimiterParams,
    },
    GainPan {
        params: GainParams,
        is_track_fader: bool,
        is_audible: bool,
    },
    AutomatedFader {
        track_id: TrackId,
        params: GainParams,
        volume: AutomationCurve,
        pan: AutomationCurve,
        low_pass: AutomationCurve,
    },
    AutomatedSend {
        gain: AutomationCurve,
        bus_id: TrackId,
    },
    Reverb {
        params: ReverbParams,
    },
    Vst3Effect {
        instance_id: PluginInstanceId,
        slot_idx: Option<usize>,
        latency_samples: usize,
    },
    PdcDelay {
        delay_samples: usize,
    },
    PluginAuxOutput,
    MixBus,
    MasterOut {
        volume_db: f32,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct TrackMidiSchedule {
    pub track_id: TrackId,
    pub events: Vec<SampleMidiEvent>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SampleMidiEvent {
    pub channel: u8,
    pub sample_offset: u64,
    pub kind: RawMidiKind,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RawMidiKind {
    Keyswitch {
        note: u8,
        on: bool,
    },
    ControlChange {
        cc: u8,
        value: u8,
    },
    PitchBend {
        value: u16,
    },
    PolyPressure { key: u8, value: u8 },
    ProgramChange { program: u8 },
    ChannelPressure { value: u8 },
    SynthVoiceHint {
        id: humhum_schema::NoteId,
        articulation: humhum_schema::Articulation,
        string: Option<u8>,
        fret: Option<u8>,
        transition_from: Option<humhum_schema::NoteId>,
        attack_scale: f32,
        brightness_offset: f32,
    },
    NoteOn {
        pitch: u8,
        velocity: f32,
    },
    NoteOff {
        pitch: u8,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct CompiledAudioClip {
    pub warp: Option<CompiledWarp>,
    pub track_id: TrackId,
    pub file_path: String,
    pub start_sample: u64,
    pub end_sample: u64,
    pub trim_start_samples: u64,
    pub fade_in_elapsed_samples: u64,
    pub fade_out_remaining_samples: u64,
    pub gain_linear: f32,
    pub fade_in_samples: u64,
    pub fade_out_samples: u64,
}

impl CompiledAudioClip {
    pub fn asset_key(&self)->&str {
        self.warp.as_ref().map_or(&self.file_path,|w|&w.key)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CompiledWarp {
    pub key:String,
    pub semitones:f32,
    pub source_rate:u32,
    /// Original source frame and its target frame at the plan rate, including tempo boundaries.
    pub points:Vec<(u64,u64)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdcNodeDelay {
    pub node_id: DspNodeId,
    pub track_id: Option<TrackId>,
    pub inherent_latency: usize,
    pub cumulative_latency: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InsertedPdcDelay {
    pub delay_node_id: DspNodeId,
    pub target_node_id: DspNodeId,
    pub delay_samples: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdcReport {
    pub total_latency_samples: usize,
    pub node_delays: Vec<PdcNodeDelay>,
    pub inserted_delay_nodes: Vec<InsertedPdcDelay>,
}
