mod resources;
pub(crate) use resources::{PreparedResources, ResourceLayout};
use resources::GraphResources;
use crate::monitor::MonitorReceiver;
use crate::assets::AudioAssetSnapshot;
use crate::error::Vst3RenderFault;
use crate::phrase::{PhrasePlayback, PhraseStart};
use crate::vst3_bridge::Vst3AudioBridge;
use crate::vst3_ports::Ports;
use humhum_worker_ipc::{AUX_BUSES, BusInput};
use crate::vst3_realtime::{RealtimeVst3Time, VST3_REALTIME_FRAMES};
use humhum_compiler::{
    CompiledNodeKind, CompiledPlan, CompiledTempoMap, RawMidiKind,
};
use humhum_dsp::{
    Compressor, CorrelationMeter, LookaheadLimiter, LoudnessMeter, ParametricEq, PdcDelayLine,
    PolySynth, SmoothedParam, SpectrumAnalyzer, StereoReverb, db_to_linear, sanitize_sample,
};
use humhum_schema::{
    BeatRange, CompressorParams, DspNodeId, EqParams, LimiterParams, LiveParamCommand,
    MAX_TELEMETRY_TRACKS, PluginInstanceId, RealtimeMeterFrame, ReverbParams, SPECTRUM_BAND_COUNT,
    TrackId, TrackMeterSnapshot, TransportSnapshot,
};
use humhum_worker_ipc::{FLAG_OFFLINE, FLAG_PLAYING, IpcRtError, SHM_MAX_MIDI_EVENTS, SHM_MAX_PARAM_EVENTS, ShmMidiEvent, ShmParamEvent, Vst3Block};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

pub const MAX_BLOCK_SIZE: usize = 512;
pub const MAX_GRAPH_BUFFERS: usize = 1024;
pub const MAX_DSP_SLOTS: usize = 384;
pub const MAX_PDC_DELAY_SLOTS: usize = 128;
pub const MAX_PDC_DELAY_SAMPLES: usize = 16_384;
const MAX_AUDITION_VOICES: usize = 16;
const MAX_LIVE_TRACK_OVERRIDES: usize = 64;
const MAX_LIVE_DSP_OVERRIDES: usize = 32;
static NEXT_VST3_EPOCH: AtomicU64 = AtomicU64::new(1);
const VST3_TIMELINE_FRAMES: usize = MAX_PDC_DELAY_SAMPLES + MAX_BLOCK_SIZE;

#[derive(Debug, Clone, Copy)]
struct LiveTrackOverride {
    active: bool,
    track_id: TrackId,
    volume_db: Option<f32>,
    pan: Option<f32>,
}

impl LiveTrackOverride {
    const fn empty() -> Self {
        Self {
            active: false,
            track_id: TrackId::from_uuid(uuid::Uuid::nil()),
            volume_db: None,
            pan: None,
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum LiveDspOverrideKind {
    Eq(EqParams),
    Comp(CompressorParams),
    Limiter { ceiling_db: f32, release_ms: f32 },
    Reverb(ReverbParams),
}

#[derive(Debug, Clone, Copy)]
struct LiveDspOverride {
    active: bool,
    node_id: DspNodeId,
    kind: LiveDspOverrideKind,
}

impl LiveDspOverride {
    const fn empty() -> Self {
        Self {
            active: false,
            node_id: DspNodeId::from_uuid(uuid::Uuid::nil()),
            kind: LiveDspOverrideKind::Limiter {
                ceiling_db: -1.0,
                release_ms: 80.0,
            },
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct MasterGainSmoother {
    gain: SmoothedParam,
    initialized: bool,
}

impl MasterGainSmoother {
    fn new(sample_rate: f32) -> Self {
        Self {
            gain: SmoothedParam::new(1.0, sample_rate, 7.0),
            initialized: false,
        }
    }

    #[inline]
    fn set_target(&mut self, target: f32) {
        if !self.initialized {
            self.gain.reset(target);
            self.initialized = true;
        } else {
            self.gain.set_target(target);
        }
    }

    #[inline]
    fn next_gain(&mut self) -> f32 {
        self.gain.advance()
    }
}

#[derive(Debug, Clone, Copy)]
struct AuditionVoice {
    active: bool,
    track_id: Option<TrackId>,
    pitch: u8,
    velocity: f32,
    pending_note_on: bool,
    pending_note_off: bool,
    remaining_samples: u64,
}

impl AuditionVoice {
    const fn inactive() -> Self {
        Self {
            active: false,
            track_id: None,
            pitch: 60,
            velocity: 0.8,
            pending_note_on: false,
            pending_note_off: false,
            remaining_samples: 0,
        }
    }
}

#[derive(Debug, Clone)]
struct StereoBlock {
    l: [f32; MAX_BLOCK_SIZE],
    r: [f32; MAX_BLOCK_SIZE],
}

impl Default for StereoBlock {
    fn default() -> Self {
        Self {
            l: [0.0; MAX_BLOCK_SIZE],
            r: [0.0; MAX_BLOCK_SIZE],
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct TransportCursor {
    pub is_playing: bool,
    pub sample_pos: u64,
    pub loop_enabled: bool,
    pub loop_range_override: Option<BeatRange>,
    pub is_recording: bool,
}

pub(crate) fn effective_loop_bounds(cursor: &TransportCursor, plan: &CompiledPlan) -> Option<(u64, u64)> {
    if !cursor.loop_enabled {
        return None;
    }
    cursor
        .loop_range_override
        .map(|r| (plan.tempo_map.beat_to_sample(r.start_beat), plan.tempo_map.beat_to_sample(r.end_beat)))
        .or(plan.loop_range_samples)
        .filter(|&(ls, le)| le > ls)
}

impl TransportCursor {
    #[must_use]
    pub fn snapshot(&self, tempo: &CompiledTempoMap) -> TransportSnapshot {
        TransportSnapshot {
            is_playing: self.is_playing,
            playhead_beat: tempo.sample_to_beat(self.sample_pos),
            playhead_sec: (self.sample_pos as f64) / f64::from(tempo.sample_rate.max(1)),
            loop_enabled: self.loop_enabled,
            metronome_enabled: false,
        }
    }
}

#[derive(Default, Clone, Copy)]
struct MonitorGates {
    entries: [Option<(TrackId, bool)>; 32],
    solo: bool,
    active: bool,
}

impl MonitorGates {
    fn closed(&self, id: TrackId, bus: bool) -> bool {
        self.active && self.entries.iter().flatten().find(|g| g.0 == id)
            .map_or(self.solo && !bus, |g| !g.1)
    }
}

/// Hard-real-time audio graph executor. Graph resources are prepared before publication;
/// `process_block` is strictly allocation-free, lock-free, I/O-free, and panic-free.
pub struct AudioGraphExecutor {
    pub(crate) live_automation: Option<humhum_schema::automation::LiveAutomationValue>,
    live_track_overrides: [LiveTrackOverride; MAX_LIVE_TRACK_OVERRIDES],
    live_dsp_overrides: [LiveDspOverride; MAX_LIVE_DSP_OVERRIDES],
    live_master_volume_db: Option<f32>,
    monitor_gates: MonitorGates,
    previous_gates: Option<MonitorGates>,
    master_gain_smoother: MasterGainSmoother,
    sample_rate: u32,
    metronome: bool,
    count_in_elapsed: u64,
    count_in_total: u64,
    count_in_period: u32,
    count_in_meter: u8,
    tone_remaining: u32,
    vst3_bridge: Option<Arc<Vst3AudioBridge>>,
    is_offline: bool,
    offline_fault: Option<Vst3RenderFault>,
    vst3_clock: RealtimeVst3Time,
    vst3_timeline: Box<[u64]>,
    vst3_origin: u64,
    resources: Box<GraphResources>,
    pub(crate) monitor: Option<Box<MonitorReceiver>>,
    track_gr_db: [(Option<TrackId>, f32); MAX_TELEMETRY_TRACKS],
    master_lufs: LoudnessMeter,
    master_spectrum: SpectrumAnalyzer,
    master_corr: CorrelationMeter,
    pub(crate) cue: Box<Ports<MAX_BLOCK_SIZE>>,
    cue_offset: usize,
    port_inputs: Box<Ports<MAX_BLOCK_SIZE>>,
    port_outputs: Box<Ports<MAX_BLOCK_SIZE>>,
    scratch_in_l: [f32; MAX_BLOCK_SIZE],
    scratch_in_r: [f32; MAX_BLOCK_SIZE],
    scratch_delay_out_l: [f32; MAX_BLOCK_SIZE],
    scratch_delay_out_r: [f32; MAX_BLOCK_SIZE],
    scratch_midi: [ShmMidiEvent; SHM_MAX_MIDI_EVENTS],
    scratch_parameters: [ShmParamEvent; SHM_MAX_PARAM_EVENTS + 1],
    audition_voices: [AuditionVoice; MAX_AUDITION_VOICES],
    audition_tail_samples: u64,
    pub(crate) phrase: PhrasePlayback,
    pub(crate) jam: crate::jam::Player,
}

impl AudioGraphExecutor {
    pub fn prepare(
        plan: &CompiledPlan, vst3_bridge: Option<Arc<Vst3AudioBridge>>, is_offline: bool,
    ) -> Result<Self, crate::AudioError> {
        let layout = ResourceLayout::for_plan(plan)?;
        Ok(Self::new(plan.sample_rate, vst3_bridge, is_offline, &layout))
    }

    pub(crate) fn before_first_plan(sample_rate: u32) -> Self {
        Self::new(sample_rate, None, false, &ResourceLayout::default())
    }

    fn new(sample_rate: u32, vst3_bridge: Option<Arc<Vst3AudioBridge>>, is_offline: bool, layout: &ResourceLayout) -> Self {
        let sr_f = sample_rate.max(8_000) as f32;
        Self {
            sample_rate: sample_rate.max(8_000),
            metronome: false,
            count_in_elapsed: 0, count_in_total: 0, count_in_period: 1, count_in_meter: 1,
            tone_remaining: 0,
            vst3_bridge,
            is_offline,
            live_automation:None,
            live_track_overrides: [LiveTrackOverride::empty(); MAX_LIVE_TRACK_OVERRIDES],
            live_dsp_overrides: [LiveDspOverride::empty(); MAX_LIVE_DSP_OVERRIDES],
            live_master_volume_db: None,
            monitor_gates: MonitorGates::default(),
            previous_gates: None,
            master_gain_smoother: MasterGainSmoother::new(sr_f),
            offline_fault: None,
            vst3_clock: RealtimeVst3Time { epoch: NEXT_VST3_EPOCH.fetch_add(1, Ordering::Relaxed), stream_frame: 0, reset_at_loop: false },
            vst3_timeline: vec![0; VST3_TIMELINE_FRAMES].into_boxed_slice(),
            vst3_origin: 0,
            resources: Box::new(GraphResources::new(layout, sample_rate)),
            monitor: None,
            track_gr_db: [(None, 0.0); MAX_TELEMETRY_TRACKS],
            master_lufs: LoudnessMeter::new(sr_f),
            master_spectrum: SpectrumAnalyzer::new(sr_f),
            master_corr: CorrelationMeter::new(sr_f),
            cue: Box::default(), cue_offset: 0,
            port_inputs: Box::default(),
            port_outputs: Box::default(),
            scratch_in_l: [0.0; MAX_BLOCK_SIZE],
            scratch_in_r: [0.0; MAX_BLOCK_SIZE],
            scratch_delay_out_l: [0.0; MAX_BLOCK_SIZE],
            scratch_delay_out_r: [0.0; MAX_BLOCK_SIZE],
            scratch_midi: [ShmMidiEvent::default(); SHM_MAX_MIDI_EVENTS],
            scratch_parameters: [ShmParamEvent::default(); SHM_MAX_PARAM_EVENTS + 1],
            audition_voices: [AuditionVoice::inactive(); MAX_AUDITION_VOICES],
            audition_tail_samples: 0,
            phrase: PhrasePlayback::default(),
            jam: crate::jam::Player::new(sample_rate),
        }
    }

    #[must_use]
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub(crate) fn monitor_track(&mut self, id: Option<TrackId>, mute: bool, solo: bool, playing: bool) {
        if self.is_offline { return; }
        if playing && self.previous_gates.is_none() {
            self.previous_gates = Some(self.monitor_gates);
        }
        if let Some(track) = id {
            for gate in &mut self.monitor_gates.entries {
                if gate.is_some_and(|(key,_)|key==track) { *gate = None; }
            }
            if (mute || solo) && let Some(slot) = self.monitor_gates.entries.iter_mut().find(|g|g.is_none()) {
                *slot = Some((track,solo));
            }
        } else {
            self.monitor_gates.entries.fill(None);
        }
        self.monitor_gates.solo = self.monitor_gates.entries.iter().flatten().any(|g| g.1);
        self.monitor_gates.active = self.monitor_gates.entries.iter().any(Option::is_some);
    }

    pub(crate) fn apply_live_param(&mut self, cmd: LiveParamCommand) {
        if self.is_offline {
            return;
        }
        match cmd {
            LiveParamCommand::SetTrackVolume { track_id, volume_db } => {
                if !volume_db.is_finite() {
                    return;
                }
                let clamped = volume_db.clamp(-120.0, 24.0);
                if let Some(slot) = self.find_or_alloc_track_override(track_id) {
                    slot.volume_db = Some(clamped);
                }
            }
            LiveParamCommand::SetTrackPan { track_id, pan } => {
                if !pan.is_finite() {
                    return;
                }
                let clamped = pan.clamp(-1.0, 1.0);
                if let Some(slot) = self.find_or_alloc_track_override(track_id) {
                    slot.pan = Some(clamped);
                }
            }
            LiveParamCommand::SetMasterVolume { volume_db } => {
                if volume_db.is_finite() {
                    self.live_master_volume_db = Some(volume_db.clamp(-120.0, 24.0));
                }
            }
            LiveParamCommand::SetEq { node_id, params } => {
                if params.bands.iter().all(|b| b.freq_hz.is_finite() && b.gain_db.is_finite() && b.q.is_finite()) {
                    self.set_dsp_override(node_id, LiveDspOverrideKind::Eq(params));
                }
            }
            LiveParamCommand::SetCompressor { node_id, params } => {
                if [params.threshold_db, params.ratio, params.attack_ms, params.release_ms, params.knee_db, params.makeup_db]
                    .iter()
                    .all(|v| v.is_finite())
                {
                    self.set_dsp_override(node_id, LiveDspOverrideKind::Comp(params));
                }
            }
            LiveParamCommand::SetLimiter { node_id, ceiling_db, release_ms } => {
                if ceiling_db.is_finite() && release_ms.is_finite() {
                    self.set_dsp_override(
                        node_id,
                        LiveDspOverrideKind::Limiter {
                            ceiling_db: ceiling_db.clamp(-24.0, 0.0),
                            release_ms: release_ms.clamp(5.0, 2000.0),
                        },
                    );
                }
            }
            LiveParamCommand::SetReverb { node_id, params } => {
                if [params.room_size, params.damping, params.wet, params.dry, params.width, params.pre_delay_ms]
                    .iter()
                    .all(|v| v.is_finite())
                {
                    self.set_dsp_override(node_id, LiveDspOverrideKind::Reverb(params));
                }
            }
            LiveParamCommand::ClearTrack { track_id } => {
                for slot in &mut self.live_track_overrides {
                    if slot.active && slot.track_id == track_id {
                        *slot = LiveTrackOverride::empty();
                    }
                }
            }
            LiveParamCommand::ClearMaster => {
                self.live_master_volume_db = None;
            }
            LiveParamCommand::ClearDsp { node_id } => {
                for slot in &mut self.live_dsp_overrides {
                    if slot.active && slot.node_id == node_id {
                        *slot = LiveDspOverride::empty();
                    }
                }
            }
            LiveParamCommand::ClearAll => {
                self.live_track_overrides.fill(LiveTrackOverride::empty());
                self.live_dsp_overrides.fill(LiveDspOverride::empty());
                self.live_master_volume_db = None;
            }
        }
    }

    fn find_or_alloc_track_override(&mut self, track_id: TrackId) -> Option<&mut LiveTrackOverride> {
        if let Some(pos) = self.live_track_overrides.iter().position(|s| s.active && s.track_id == track_id) {
            return Some(&mut self.live_track_overrides[pos]);
        }
        if let Some(pos) = self.live_track_overrides.iter().position(|s| !s.active) {
            self.live_track_overrides[pos] = LiveTrackOverride {
                active: true,
                track_id,
                volume_db: None,
                pan: None,
            };
            return Some(&mut self.live_track_overrides[pos]);
        }
        None
    }

    fn set_dsp_override(&mut self, node_id: DspNodeId, kind: LiveDspOverrideKind) {
        if let Some(pos) = self.live_dsp_overrides.iter().position(|s| s.active && s.node_id == node_id) {
            self.live_dsp_overrides[pos].kind = kind;
            return;
        }
        if let Some(pos) = self.live_dsp_overrides.iter().position(|s| !s.active) {
            self.live_dsp_overrides[pos] = LiveDspOverride {
                active: true,
                node_id,
                kind,
            };
        }
    }
}

#[inline]
fn lookup_track_override(
    is_offline: bool,
    overrides: &[LiveTrackOverride],
    track_id: TrackId,
) -> Option<(Option<f32>, Option<f32>)> {
    if is_offline {
        return None;
    }
    overrides
        .iter()
        .find(|s| s.active && s.track_id == track_id)
        .map(|s| (s.volume_db, s.pan))
}

#[inline]
fn lookup_dsp_override(
    is_offline: bool,
    overrides: &[LiveDspOverride],
    node_id: DspNodeId,
) -> Option<LiveDspOverrideKind> {
    if is_offline {
        return None;
    }
    overrides
        .iter()
        .find(|s| s.active && s.node_id == node_id)
        .map(|s| s.kind)
}

impl AudioGraphExecutor {

    pub(crate) fn set_metronome(&mut self, enabled: bool) {
        self.metronome = enabled;
    }

    pub(crate) fn start_count_in(&mut self, playback: crate::recording::RecordPlayback) {
        self.count_in_elapsed = 0;
        self.count_in_period = playback.click_period_samples.max(1);
        self.count_in_meter = playback.clicks_per_bar.max(1);
        self.count_in_total = u64::from(playback.count_clicks) * u64::from(self.count_in_period);
    }

    pub(crate) fn cancel_count_in(&mut self) { self.count_in_total = 0; }

    pub(crate) fn test_tone(&mut self, duration_ms: u32) {
        self.tone_remaining = duration_ms.clamp(100, 3000).saturating_mul(self.sample_rate) / 1000;
    }

    pub fn trigger_audition_note(
        &mut self,
        track_id: TrackId,
        pitch: u8,
        velocity: f32,
        duration_ms: u32,
    ) {
        let safe_pitch = pitch.min(127);
        let safe_vel = if velocity.is_finite() {
            velocity.clamp(0.05, 1.0)
        } else {
            0.8
        };
        let safe_ms = duration_ms.clamp(40, 4000);
        let dur_samples = ((u64::from(safe_ms) * u64::from(self.sample_rate)) / 1000).max(64);
        let tail_samples = dur_samples + u64::from(self.sample_rate) * 2;
        self.audition_tail_samples = self.audition_tail_samples.max(tail_samples);

        if let Some(existing) = self
            .audition_voices
            .iter_mut()
            .find(|v| v.active && v.track_id == Some(track_id) && v.pitch == safe_pitch)
        {
            existing.velocity = safe_vel;
            existing.pending_note_off = true;
            existing.pending_note_on = true;
            existing.remaining_samples = dur_samples;
            return;
        }

        let slot_idx = self
            .audition_voices
            .iter()
            .position(|v| !v.active)
            .unwrap_or_else(|| {
                let mut best_i = 0;
                let mut min_rem = u64::MAX;
                for (i, v) in self.audition_voices.iter().enumerate() {
                    if v.remaining_samples < min_rem {
                        min_rem = v.remaining_samples;
                        best_i = i;
                    }
                }
                best_i
            });

        self.audition_voices[slot_idx] = AuditionVoice {
            active: true,
            track_id: Some(track_id),
            pitch: safe_pitch,
            velocity: safe_vel,
            pending_note_on: true,
            pending_note_off: false,
            remaining_samples: dur_samples,
        };
    }

    #[must_use]
    pub fn has_active_audition(&self) -> bool {
        self.phrase.current().is_some() || self.audition_tail_samples > 0 || self.audition_voices.iter().any(|v| v.active)
    }

    pub(crate) fn set_vst3_bridge(&mut self, next: Option<Arc<Vst3AudioBridge>>) {
        if matches!((&self.vst3_bridge, &next), (Some(current), Some(new)) if Arc::ptr_eq(current, new))
            || (self.vst3_bridge.is_none() && next.is_none())
        {
            return;
        }
        self.next_vst3_epoch();
        self.vst3_bridge = next;
    }

    fn next_vst3_epoch(&mut self) {
        self.vst3_clock = RealtimeVst3Time {
            epoch: NEXT_VST3_EPOCH.fetch_add(1, Ordering::Relaxed), stream_frame: 0, reset_at_loop: false,
        };
    }

    pub(crate) fn start_phrase(&mut self, start: PhraseStart) {
        if self.has_active_audition() { self.release_all_notes(); }
        self.phrase.begin(start);
    }

    fn clear_audition_voices(&mut self) {
        self.audition_voices = [AuditionVoice::inactive(); MAX_AUDITION_VOICES];
        self.audition_tail_samples = 0;
        self.phrase.clear();
    }

    fn advance_audition_voices(&mut self, frames: u64) {
        for v in &mut self.audition_voices {
            if !v.active {
                continue;
            }
            if v.pending_note_on {
                v.pending_note_on = false;
                v.pending_note_off = false;
                v.remaining_samples = v.remaining_samples.saturating_sub(frames);
            } else if v.remaining_samples <= frames {
                v.active = false;
                v.remaining_samples = 0;
                v.pending_note_off = false;
            } else {
                v.remaining_samples -= frames;
            }
        }
        self.audition_tail_samples = self.audition_tail_samples.saturating_sub(frames);
    }

    pub fn reset_all_voices_and_state(&mut self) {
        self.clear_audition_voices();
        self.resources.synths.reset_all(|s| s.reset());
        self.resources.samplers.reset_all(|s|s.reset());
        self.resources.eqs.reset_all(|e| e.reset());
        self.resources.comps.reset_all(|c| c.reset());
        self.resources.limiters.reset_all(|l| l.reset());
        self.resources.reverbs.reset_all(|r| r.reset());
        self.resources.delays.reset_all(|d| d.reset());
        self.master_lufs.reset();
        self.master_spectrum.reset();
        self.master_corr.reset();
        self.send_vst3_all_notes_off(true);
    }

    pub fn release_all_notes(&mut self) {
        self.release_native_notes();
        self.send_vst3_all_notes_off(false);
    }

    fn release_native_notes(&mut self) {
        self.clear_audition_voices();
        for synth in self.resources.synths.values_mut() {
            synth.release_all_notes();
        }
    }

    fn send_vst3_all_notes_off(&mut self, flush_tail: bool) {
        self.next_vst3_epoch();
        if let Some(bridge) = &self.vst3_bridge {
            bridge.reset_realtime(self.vst3_clock.epoch, flush_tail);
        }
    }

    /// Processes up to `MAX_BLOCK_SIZE` stereo samples strictly without allocations or locks.
    pub fn process_block(
        &mut self,
        plan: &CompiledPlan,
        assets: &AudioAssetSnapshot,
        cursor: &mut TransportCursor,
        out_l: &mut [f32],
        out_r: &mut [f32],
        meter_out: &mut RealtimeMeterFrame,
    ) {
        let frames = out_l.len().min(out_r.len()).min(MAX_BLOCK_SIZE);
        if frames == 0 {
            return;
        }
        assets.begin_render_block();
        let cue_mask = plan.cue_outputs.iter().fold(0u16, |mask, &(pair, _)| mask | 1u16.checked_shl(u32::from(pair.saturating_sub(1))).unwrap_or(0));
        self.cue.clear(cue_mask, frames);
        self.cue_offset = 0;
        let monitoring = self.monitor.as_ref().is_some_and(|monitor| monitor.active());
        self.cleanup_monitor(plan, !monitoring);
        let quantum = if self.vst3_bridge.as_ref().is_some_and(|bridge| bridge.is_realtime()) {
            VST3_REALTIME_FRAMES
        } else { frames };
        if !cursor.is_playing {
            if !self.has_active_audition() && self.tone_remaining == 0 && !monitoring {
                out_l[..frames].fill(0.0);
                out_r[..frames].fill(0.0);
                meter_out.transport = cursor.snapshot(&plan.tempo_map);
                meter_out.transport.metronome_enabled = self.metronome;
                meter_out.master_peak_l = 0.0;
                meter_out.master_peak_r = 0.0;
                meter_out.master_rms_l = 0.0;
                meter_out.master_rms_r = 0.0;
                return;
            }
            for (left, right) in out_l[..frames].chunks_mut(quantum).zip(out_r[..frames].chunks_mut(quantum)) {
                self.process_sub_block(plan, assets, cursor.sample_pos, left.len(), left, right, false);
            }
        } else {
            // Recording and offline renders can extend beyond the playback end.
            let loop_bounds = effective_loop_bounds(cursor, plan);
            let playback_end = (!self.is_offline && !cursor.is_recording).then_some(plan.playback_end_samples);

            let mut offset = 0usize;
            while offset < frames {
                let remaining = (frames - offset).min(quantum);
                if self.count_in_elapsed < self.count_in_total {
                    let size = (self.count_in_total - self.count_in_elapsed).min(remaining as u64) as usize;
                    let (left, right) = (&mut out_l[offset..offset + size], &mut out_r[offset..offset + size]);
                    self.process_sub_block(plan, assets, cursor.sample_pos, size, left, right, false);
                    for (l, r) in left.iter_mut().zip(right) {
                        let elapsed = self.count_in_elapsed;
                        self.count_in_elapsed += 1;
                        let phase = elapsed % u64::from(self.count_in_period);
                        let length = u64::from(self.sample_rate) / 80;
                        if phase < length {
                            let beat = elapsed / u64::from(self.count_in_period);
                            let hz = if beat.is_multiple_of(u64::from(self.count_in_meter)) { 1760.0 } else { 1000.0 };
                            let angle = std::f32::consts::TAU * hz * phase as f32 / self.sample_rate as f32;
                            let value = angle.cos() * (1.0 - phase as f32 / length as f32) * 0.18;
                            *l = sanitize_sample(*l + value);
                            *r = sanitize_sample(*r + value);
                        }
                    }
                    offset += size;
                    continue;
                }

                if let Some(end) = playback_end
                    && cursor.sample_pos >= end
                {
                    out_l[offset..frames].fill(0.0);
                    out_r[offset..frames].fill(0.0);
                    cursor.sample_pos = end;
                    cursor.is_playing = false;
                    self.release_all_notes();
                    break;
                }

                let loop_wrap = loop_bounds.and_then(|(ls, le)| {
                    (cursor.sample_pos < le && cursor.sample_pos + (remaining as u64) >= le)
                        .then(|| (((le - cursor.sample_pos) as usize).max(1).min(remaining), ls, le))
                });
                let stop_at_end = playback_end.filter(|&end| {
                    cursor.sample_pos < end
                        && cursor.sample_pos + (remaining as u64) >= end
                        && loop_wrap.is_none_or(|(_, _, le)| end < le)
                });

                if let Some(end) = stop_at_end {
                    let chunk_len = ((end - cursor.sample_pos) as usize).min(remaining);
                    if chunk_len > 0 {
                        self.process_sub_block(
                            plan,
                            assets,
                            cursor.sample_pos,
                            chunk_len,
                            &mut out_l[offset..offset + chunk_len],
                            &mut out_r[offset..offset + chunk_len],
                            true,
                        );
                    }
                    let tail_start = offset + chunk_len;
                    out_l[tail_start..frames].fill(0.0);
                    out_r[tail_start..frames].fill(0.0);
                    cursor.sample_pos = end;
                    cursor.is_playing = false;
                    self.release_all_notes();
                    break;
                }

                let (chunk_len, wrapped_to) = match loop_wrap {
                    Some((until_end, ls, _)) => (until_end, Some(ls)),
                    None => (remaining, None),
                };

                let start_sample = cursor.sample_pos;
                self.process_sub_block(
                    plan,
                    assets,
                    start_sample,
                    chunk_len,
                    &mut out_l[offset..offset + chunk_len],
                    &mut out_r[offset..offset + chunk_len],
                    true,
                );

                cursor.sample_pos = if let Some(loop_start) = wrapped_to {
                    self.release_native_notes();
                    self.vst3_clock.reset_at_loop = true;
                    loop_start
                } else {
                    start_sample + (chunk_len as u64)
                };
                offset += chunk_len;
            }
        }

        if self.tone_remaining > 0 {
            let step = std::f32::consts::TAU * 440.0 / self.sample_rate as f32;
            for (left, right) in out_l[..frames].iter_mut().zip(&mut out_r[..frames]) {
                if self.tone_remaining == 0 { break; }
                let sample = (self.tone_remaining as f32 * step).sin() * 0.1
                    * (self.tone_remaining as f32 / 240.0).min(1.0);
                *left = sanitize_sample(*left + sample);
                *right = sanitize_sample(*right + sample);
                self.tone_remaining -= 1;
            }
        }

        // Update Master & Track metering snapshots (zero allocation)
        self.master_lufs.process_loudness(&out_l[..frames], &out_r[..frames]);
        self.master_spectrum.process(&out_l[..frames], &out_r[..frames]);
        self.master_corr.process(&out_l[..frames], &out_r[..frames]);

        let (m_pk_l, m_pk_r, m_rms_l, m_rms_r) = compute_block_levels(&out_l[..frames], &out_r[..frames]);
        meter_out.transport = cursor.snapshot(&plan.tempo_map);
        meter_out.transport.metronome_enabled = self.metronome;
        meter_out.master_peak_l = m_pk_l;
        meter_out.master_peak_r = m_pk_r;
        meter_out.master_rms_l = m_rms_l;
        meter_out.master_rms_r = m_rms_r;
        meter_out.master_lufs_m = self.master_lufs.momentary_lufs();
        meter_out.stereo_correlation = self.master_corr.correlation();
        let bands = self.master_spectrum.bands_db();
        meter_out.fft_bands_db[..SPECTRUM_BAND_COUNT].copy_from_slice(bands);
        let scope_length = meter_out.stereo_scope.len();
        for (index, pair) in meter_out.stereo_scope.iter_mut().enumerate() {
            let sample = frames.saturating_sub(1) * index / (scope_length - 1);
            *pair = [out_l.get(sample).copied().unwrap_or(0.0), out_r.get(sample).copied().unwrap_or(0.0)];
        }

        let t_count = plan.track_metas.len().min(MAX_TELEMETRY_TRACKS);
        meter_out.track_count = t_count;
        for (i, meta) in plan.track_metas.iter().take(t_count).enumerate() {
            let mut snap = TrackMeterSnapshot {
                track_id: meta.track_id,
                gain_reduction_db: self.lookup_track_gr(meta.track_id),
                ..Default::default()
            };
            if let Some(buf_idx) = meta.output_buffer_idx
                && buf_idx < self.resources.buffers.len()
            {
                let blk = &self.resources.buffers[buf_idx];
                let (pl, pr, rl, rr) = compute_block_levels(&blk.l[..frames], &blk.r[..frames]);
                snap.peak_l = pl;
                snap.peak_r = pr;
                snap.rms_l = rl;
                snap.rms_r = rr;
                if let Some(lm) = self.resources.track_lufs.get(meta.track_id) {
                    lm.process_loudness(&blk.l[..frames], &blk.r[..frames]);
                    snap.lufs_m = lm.momentary_lufs();
                }
            }
            meter_out.tracks[i] = snap;
        }
    }

    /// Helper used exclusively during offline bounce to record per-track outputs after each block.
    #[inline]
    pub fn track_buffer_slice(&self, buffer_idx: usize, frames: usize) -> Option<(&[f32], &[f32])> {
        let blk = self.resources.buffers.get(buffer_idx)?;
        let n = frames.min(MAX_BLOCK_SIZE);
        Some((&blk.l[..n], &blk.r[..n]))
    }

    pub(crate) fn take_offline_fault(&mut self) -> Option<Vst3RenderFault> {
        self.offline_fault.take()
    }

    pub(crate) fn cleanup_monitor(&mut self, plan: &CompiledPlan, stopping: bool) {
        if let Some(monitor) = &mut self.monitor {
            monitor.cleanup(stopping, |id, channels| {
                if let Some(sampler)=self.resources.samplers.get(id){sampler.silence_channels(channels);}
                if let Some(synth) = self.resources.synths.get(id) {
                    for ch in 0..16 {
                        if channels & (1 << ch) != 0 {
                            synth.control_change_on(ch + 1, 64, 0);
                            synth.control_change_on(ch + 1, 120, 0);
                            synth.pitch_bend(ch + 1, 8192);
                        }
                    }
                } else if let Some(bridge) = &self.vst3_bridge
                    && let Some(slot) = plan.nodes.iter().find_map(|node| match node.kind {
                        CompiledNodeKind::Vst3Instrument { track_id, slot_idx, .. } if track_id == id => slot_idx,
                        _ => None,
                    })
                {
                    bridge.reset_monitored_slot(slot, self.vst3_clock.epoch, channels);
                }
            });
        }
    }

    fn clear_track_gr(&mut self) {
        self.track_gr_db = [(None, 0.0); MAX_TELEMETRY_TRACKS];
    }

    fn set_track_gr(&mut self, track_id: TrackId, gr_db: f32) {
        for slot in &mut self.track_gr_db {
            if slot.0 == Some(track_id) || slot.0.is_none() {
                slot.0 = Some(track_id);
                slot.1 = slot.1.max(gr_db);
                return;
            }
        }
    }

    #[must_use]
    fn lookup_track_gr(&self, track_id: TrackId) -> f32 {
        for slot in &self.track_gr_db {
            if slot.0 == Some(track_id) {
                return slot.1;
            }
        }
        0.0
    }

    #[allow(clippy::too_many_arguments)]
    fn process_sub_block(
        &mut self,
        plan: &CompiledPlan,
        assets: &AudioAssetSnapshot,
        start_sample: u64,
        frames: usize,
        out_l: &mut [f32],
        out_r: &mut [f32],
        render_timeline: bool,
    ) {
        self.clear_track_gr();

        let used_bufs = plan.buffer_count.min(self.resources.buffers.len());
        for buf in &mut self.resources.buffers[..used_bufs] {
            buf.l[..frames].fill(0.0);
            buf.r[..frames].fill(0.0);
        }

        let end_sample = start_sample + (frames as u64);
        let block_bpm = plan.tempo_map.bpm_at_sample(start_sample);
        let block_beat = plan.tempo_map.sample_to_beat(start_sample);
        let vst3_time = self.vst3_clock;
        if vst3_time.stream_frame == 0 { self.vst3_origin = start_sample; }
        if self.vst3_bridge.is_some() {
            for frame in 0..frames {
                let offset = (vst3_time.stream_frame.wrapping_add(frame as u64) % VST3_TIMELINE_FRAMES as u64) as usize;
                if let Some(position) = self.vst3_timeline.get_mut(offset) { *position = start_sample.saturating_add(frame as u64); }
            }
        }
        self.vst3_clock.stream_frame = self.vst3_clock.stream_frame.saturating_add(frames as u64);
        self.vst3_clock.reset_at_loop = false;
        let vst3_flags = (if self.is_offline { FLAG_OFFLINE } else { 0 })
            | (if render_timeline { FLAG_PLAYING } else { 0 });

        for node in &plan.nodes {
            let render_fault = |instance_id, cause| Vst3RenderFault {
                revision: plan.revision,
                track_id: node.track_id,
                instance_id,
                start_sample,
                end_sample,
                cause,
            };
            if node.output_buffer_idx >= self.resources.buffers.len() {
                continue;
            }

            // Sum node inputs into `scratch_in_l/r` (zero alloc).
            self.scratch_in_l[..frames].fill(0.0);
            self.scratch_in_r[..frames].fill(0.0);
            self.port_inputs.mask = 0;
            for edge in &node.inputs {
                if edge.source_buffer_idx >= self.resources.buffers.len() {
                    continue;
                }
                let src = &self.resources.buffers[edge.source_buffer_idx];
                if edge.input_bus != 0 {
                    let idx = usize::from(edge.input_bus) - 1;
                    if let Some(port) = self.port_inputs.audio.get_mut(idx) {
                        if self.port_inputs.mask & (2 << idx) == 0 {
                            self.port_inputs.mask |= 2 << idx;
                            port.left[..frames].fill(0.0);
                            port.right[..frames].fill(0.0);
                        }
                        for i in 0..frames {
                            port.left[i] += src.l[i] * edge.gain_l;
                            port.right[i] += src.r[i] * edge.gain_r;
                        }
                    }
                    continue;
                }
                for i in 0..frames {
                    self.scratch_in_l[i] += src.l[i] * edge.gain_l;
                    self.scratch_in_r[i] += src.r[i] * edge.gain_r;
                }
            }

            let outputs = match node.kind {
                CompiledNodeKind::Vst3Instrument { instance_id, .. } | CompiledNodeKind::Vst3Effect { instance_id, .. } =>
                    plan.plugin_output_buffers.get(&instance_id).map(Vec::as_slice).unwrap_or_default(),
                _ => &[],
            };
            let output_mask = outputs.iter().fold(0u16, |mask, &(bus, _)| mask | (1u16.checked_shl(u32::from(bus)).unwrap_or(0)));
            let mut views = [BusInput::default(); AUX_BUSES];
            let auxiliary_inputs = self.port_inputs.views(&mut views, frames);
            self.port_outputs.clear(output_mask, frames);
            let out_buf = &mut self.resources.buffers[node.output_buffer_idx];

            match &node.kind {
                CompiledNodeKind::Sampler {track_id,muted,..} => {
                    out_buf.l[..frames].fill(0.);out_buf.r[..frames].fill(0.);
                    let Some(voices)=self.resources.samplers.get(*track_id) else {continue;};
                    let Some(bank)=assets.banks.get(track_id) else {continue;};
                    voices.bind(bank);
                    if *muted {
                        voices.reset();
                        if let Some(m)=&mut self.monitor {m.discard_midi(*track_id);}
                        continue;
                    }
                    if let Some(m)=&mut self.monitor {m.midi(*track_id,SHM_MAX_MIDI_EVENTS,|msg|voices.midi(bank,msg));}
                    for v in &self.audition_voices {
                        if v.active && v.track_id==Some(*track_id) {
                            if v.pending_note_off {voices.off(bank,1,v.pitch);}
                            if v.pending_note_on {voices.on(bank,1,v.pitch,v.velocity);}
                            else if v.remaining_samples<=frames as u64 {voices.off(bank,1,v.pitch);}
                        }
                    }
                    let (events,start)=self.phrase.for_track(*track_id).unwrap_or_else(||{
                        let events=render_timeline.then(||plan.track_schedules.iter().find(|s|s.track_id==*track_id)).flatten()
                            .map_or(&[][..],|s|s.events.as_slice());
                        (events,start_sample)
                    });
                    voices.render(bank,events,start,&mut out_buf.l[..frames],&mut out_buf.r[..frames]);
                }
                CompiledNodeKind::Synth {
                    track_id,
                    config,
                    muted,
                } => {
                    if *muted {
                        out_buf.l[..frames].fill(0.0);
                        out_buf.r[..frames].fill(0.0);
                        if let Some(monitor) = &mut self.monitor { monitor.discard_midi(*track_id); }
                        if let Some(synth) = self.resources.synths.get(*track_id) {
                            synth.update_config(config);
                            synth.reset();
                        }
                        continue;
                    }
                    let Some(synth) = self.resources.synths.get(*track_id) else {
                        continue;
                    };
                    synth.update_config(config);

                    if let Some(monitor) = &mut self.monitor {
                        monitor.midi(*track_id, SHM_MAX_MIDI_EVENTS, |[status, key, value]| {
                            let channel = (status & 15) + 1;
                            match status & 0xf0 {
                                0x90 if value != 0 => synth.note_on_channel(channel, key, f32::from(value) / 127.0),
                                0x80 | 0x90 => synth.note_off_channel(channel, key),
                                0xa0 => synth.pressure(channel, Some(key), value),
                                0xc0 => synth.program_change(channel, key),
                                0xd0 => synth.pressure(channel, None, key),
                                0xb0 => synth.control_change_on(channel, key, value),
                                0xe0 => synth.pitch_bend(channel, u16::from(key) | (u16::from(value) << 7)),
                                _ => {}
                            }
                        });
                    }

                    let mut releases = [(0u64, 0u8); MAX_AUDITION_VOICES];
                    let mut count = 0;
                    for v in &self.audition_voices {
                        if !v.active || v.track_id != Some(*track_id) {
                            continue;
                        }
                        if v.pending_note_off {
                            synth.note_off(v.pitch);
                        }
                        if v.pending_note_on {
                            synth.note_on(v.pitch, v.velocity);
                        } else if v.remaining_samples <= frames as u64 {
                            releases[count] = (v.remaining_samples, v.pitch);
                            count += 1;
                        }
                    }

                    // A click can end inside a block, including during timeline playback.
                    // Split at the release sample so buffer size cannot change note length.
                    let (events, origin) = self.phrase.for_track(*track_id).or_else(|| {
                        if !render_timeline { return None; }
                        plan.track_schedules.iter().find(|s| s.track_id == *track_id)
                            .map(|s| (s.events.as_slice(), start_sample))
                    }).unwrap_or((&[], start_sample));
                    releases[..count].sort_unstable();
                    let mut offset = 0;
                    for &(sample, pitch) in &releases[..count] {
                        let stop = sample as usize;
                        render_synth_with_schedule(synth, events, origin + offset as u64,
                            &mut out_buf.l[offset..stop], &mut out_buf.r[offset..stop]);
                        synth.note_off(pitch);
                        offset = stop;
                    }
                    render_synth_with_schedule(synth, events, origin + offset as u64,
                        &mut out_buf.l[offset..frames], &mut out_buf.r[offset..frames]);
                }
                CompiledNodeKind::Vst3Instrument {
                    track_id,
                    instance_id,
                    slot_idx,
                    latency_samples,
                    muted,
                    ..
                } => {
                    if *muted {
                        let channels = self.monitor.as_mut().map_or(0, |monitor| monitor.discard_midi(*track_id));
                        if channels != 0 && let (Some(slot), Some(bridge)) = (*slot_idx, &self.vst3_bridge)
                        {
                            bridge.reset_monitored_slot(slot, self.vst3_clock.epoch, channels);
                        }
                        out_buf.l[..frames].fill(0.0);
                        out_buf.r[..frames].fill(0.0);
                        continue;
                    }
                    let (Some(slot), Some(bridge)) = (*slot_idx, self.vst3_bridge.as_ref()) else {
                        if self.is_offline {
                            self.offline_fault = Some(render_fault(*instance_id, IpcRtError::SlotNotReady));
                            return;
                        }
                        out_buf.l[..frames].fill(0.0);
                        out_buf.r[..frames].fill(0.0);
                        continue;
                    };
                    let mut midi_count = 0usize;
                    if let Some((events, elapsed)) = self.phrase.for_track(*track_id) {
                        midi_count = pack_midi_for_block(events, elapsed, elapsed + frames as u64, frames, &mut self.scratch_midi);
                    } else if render_timeline
                        && let Some(sched) = plan.track_schedules.iter().find(|s| s.track_id == *track_id)
                    {
                        midi_count = pack_midi_for_block(
                            &sched.events,
                            start_sample,
                            end_sample,
                            frames,
                            &mut self.scratch_midi,
                        );
                    }
                    for v in &self.audition_voices {
                        if !v.active || v.track_id != Some(*track_id) {
                            continue;
                        }
                        if v.pending_note_off && midi_count < self.scratch_midi.len() {
                            self.scratch_midi[midi_count] = ShmMidiEvent {
                                sample_offset: 0,
                                status: 0x80,
                                data1: v.pitch.min(127),
                                data2: 0,
                                _pad: 0,
                            };
                            midi_count += 1;
                        }
                        if v.pending_note_on && midi_count < self.scratch_midi.len() {
                            self.scratch_midi[midi_count] = ShmMidiEvent {
                                sample_offset: 0,
                                status: 0x90,
                                data1: v.pitch.min(127),
                                data2: ((v.velocity.clamp(0.0, 1.0) * 127.0).round() as u8)
                                    .clamp(1, 127),
                                _pad: 0,
                            };
                            midi_count += 1;
                        } else if !v.pending_note_on
                            && v.remaining_samples <= (frames as u64)
                            && midi_count < self.scratch_midi.len()
                        {
                            let off = (v.remaining_samples as u32)
                                .min(frames.saturating_sub(1) as u32);
                            self.scratch_midi[midi_count] = ShmMidiEvent {
                                sample_offset: off,
                                status: 0x80,
                                data1: v.pitch.min(127),
                                data2: 0,
                                _pad: 0,
                            };
                            midi_count += 1;
                        }
                    }
                    if let Some(monitor) = &mut self.monitor {
                        monitor.midi(*track_id, self.scratch_midi.len() - midi_count, |[status, data1, data2]| {
                            self.scratch_midi[midi_count] = ShmMidiEvent { sample_offset: 0, status, data1, data2, _pad: 0 };
                            midi_count += 1;
                        });
                    }
                    let parameters = pack_parameter_events(&mut self.scratch_parameters, plan, *instance_id, start_sample, frames, None, self.live_automation);
                    let block = Vst3Block { auxiliary_inputs, output_mask, frames, midi: &self.scratch_midi[..midi_count], parameters, left: &[], right: &[],
                        flags: vst3_flags, bpm: block_bpm, playhead_sample: start_sample as i64, playhead_beat: block_beat };
                    if self.is_offline {
                        if let Err(cause) = bridge.process_synchronous(slot, block, &mut out_buf.l[..frames], &mut out_buf.r[..frames], Some(&mut self.port_outputs)) {
                            self.offline_fault = Some(render_fault(*instance_id, cause));
                            return;
                        }
                    } else {
                        bridge.process_realtime_slot(slot, block, vst3_time, *latency_samples, &mut self.port_outputs,
                            &mut out_buf.l[..frames], &mut out_buf.r[..frames]);
                    }
                }
                CompiledNodeKind::AudioClipPlayer { track_id, muted } => {
                    out_buf.l[..frames].fill(0.0);
                    out_buf.r[..frames].fill(0.0);
                    if !*muted && render_timeline {
                        render_audio_clips(
                            *track_id, &plan.audio_clips, assets, start_sample, frames,
                            &mut out_buf.l[..frames], &mut out_buf.r[..frames],
                        );
                    }
                    if let Some(monitor) = &mut self.monitor {
                        monitor.mix_audio(*track_id, &mut out_buf.l[..frames], &mut out_buf.r[..frames], *muted);
                    }
                }
                CompiledNodeKind::ParametricEq { params } => {
                    out_buf.l[..frames].copy_from_slice(&self.scratch_in_l[..frames]);
                    out_buf.r[..frames].copy_from_slice(&self.scratch_in_r[..frames]);
                    let effective = match lookup_dsp_override(self.is_offline, &self.live_dsp_overrides, node.node_id) {
                        Some(LiveDspOverrideKind::Eq(live_params)) => live_params,
                        _ => *params,
                    };
                    if let Some(eq) = self.resources.eqs.get(node.node_id) {
                        eq.update_params(&effective);
                        eq.process_in_place(&mut out_buf.l[..frames], &mut out_buf.r[..frames]);
                    }
                }
                CompiledNodeKind::Compressor { params, track_id } => {
                    out_buf.l[..frames].copy_from_slice(&self.scratch_in_l[..frames]);
                    out_buf.r[..frames].copy_from_slice(&self.scratch_in_r[..frames]);
                    let effective = match lookup_dsp_override(self.is_offline, &self.live_dsp_overrides, node.node_id) {
                        Some(LiveDspOverrideKind::Comp(live_params)) => live_params,
                        _ => *params,
                    };
                    let mut gr_to_record: Option<(TrackId, f32)> = None;
                    if let Some(comp) = self.resources.comps.get(node.node_id) {
                        comp.update_params(effective);
                        comp.process_in_place(&mut out_buf.l[..frames], &mut out_buf.r[..frames]);
                        if let Some(tid) = track_id {
                            gr_to_record = Some((*tid, comp.last_gain_reduction_db()));
                        }
                    }
                    if let Some((tid, gr)) = gr_to_record {
                        self.set_track_gr(tid, gr);
                    }
                }
                CompiledNodeKind::Limiter { params } => {
                    out_buf.l[..frames].copy_from_slice(&self.scratch_in_l[..frames]);
                    out_buf.r[..frames].copy_from_slice(&self.scratch_in_r[..frames]);
                    let effective = match lookup_dsp_override(self.is_offline, &self.live_dsp_overrides, node.node_id) {
                        Some(LiveDspOverrideKind::Limiter { ceiling_db, release_ms }) => LimiterParams {
                            ceiling_db,
                            release_ms,
                            lookahead_samples: params.lookahead_samples,
                        },
                        _ => *params,
                    };
                    if let Some(lim) = self.resources.limiters.get(node.node_id) {
                        lim.update_params(effective);
                        lim.process_in_place(&mut out_buf.l[..frames], &mut out_buf.r[..frames]);
                    }
                }
                CompiledNodeKind::GainPan { params, is_track_fader, is_audible } => {
                    let (gain_db, pan) = if *is_track_fader {
                        let live = node.track_id.and_then(|tid| {
                            lookup_track_override(self.is_offline, &self.live_track_overrides, tid)
                        });
                        let db = if *is_audible {
                            live.and_then(|(v, _)| v).unwrap_or(params.gain_db)
                        } else {
                            -120.0
                        };
                        let pan = live.and_then(|(_, p)| p).unwrap_or(params.pan);
                        (db, pan)
                    } else {
                        (params.gain_db, params.pan)
                    };
                    let gain = db_to_linear(gain_db);
                    let pan = pan.clamp(-1.0, 1.0);
                    let angle = (pan + 1.0) * 0.25 * std::f32::consts::PI;
                    let gl = gain * angle.cos() * std::f32::consts::SQRT_2;
                    let gr = gain * angle.sin() * std::f32::consts::SQRT_2;
                    if *is_track_fader && !self.is_offline
                        && let Some(smoother) = node.track_id.and_then(|tid| self.resources.fader_smoothers.get(tid))
                    {
                        smoother.set_target(gl, gr);
                        for i in 0..frames {
                            let (sl, sr) = smoother.next_gains();
                            out_buf.l[i] = sanitize_sample(self.scratch_in_l[i] * sl);
                            out_buf.r[i] = sanitize_sample(self.scratch_in_r[i] * sr);
                        }
                    } else {
                        for i in 0..frames {
                            out_buf.l[i] = sanitize_sample(self.scratch_in_l[i] * gl);
                            out_buf.r[i] = sanitize_sample(self.scratch_in_r[i] * gr);
                        }
                    }
                }
                CompiledNodeKind::AutomatedFader { track_id, params, volume, pan, low_pass } => {
                    use humhum_schema::automation::AutomationTarget;
                    let live = self.live_automation.filter(|p|p.track_id==Some(*track_id));
                    let override_for = |target| live.filter(|p|p.target==target).map(|p|p.value);
                    let live_track = lookup_track_override(self.is_offline, &self.live_track_overrides, *track_id);
                    let (v,p,f) = (
                        override_for(AutomationTarget::Volume).or_else(|| live_track.and_then(|(v, _)| v)),
                        override_for(AutomationTarget::Pan).or_else(|| live_track.and_then(|(_, p)| p)),
                        override_for(AutomationTarget::LowPass),
                    );
                    let use_filter = !low_pass.points.is_empty();
                    let filter = self.resources.automation_filters.get(*track_id);
                    let mut filter = filter;
                    let smooth_live = !self.is_offline && live_track.is_some();
                    let mut last_gains = (0.0_f32, 0.0_f32);
                    let mut smoother = self.resources.fader_smoothers.get(*track_id);
                    for i in 0..frames {
                        let sample = start_sample.saturating_add(i as u64);
                        let gain = db_to_linear(v.unwrap_or_else(||volume.value_at(sample, params.gain_db)));
                        let angle = (p.unwrap_or_else(||pan.value_at(sample, params.pan)).clamp(-1.0, 1.0) + 1.0) * 0.25 * std::f32::consts::PI;
                        let (mut l, mut r) = (self.scratch_in_l[i], self.scratch_in_r[i]);
                        if use_filter && let Some(state) = filter.as_deref_mut() {
                            let sr = self.sample_rate as f32;
                            let cutoff = f.unwrap_or_else(||low_pass.value_at(sample, 20_000.0)).clamp(20.0,sr*0.45);
                            let weight = 1.0 - (-std::f32::consts::TAU * cutoff / sr).exp();
                            state[0] += (l - state[0]) * weight;
                            state[1] += (r - state[1]) * weight;
                            l = state[0];
                            r = state[1];
                        }
                        let target_gl = gain * angle.cos() * std::f32::consts::SQRT_2;
                        let target_gr = gain * angle.sin() * std::f32::consts::SQRT_2;
                        let (gl, gr) = if let Some(s) = smoother.as_deref_mut() {
                            if smooth_live {
                                s.set_target(target_gl, target_gr);
                                s.next_gains()
                            } else {
                                last_gains = (target_gl, target_gr);
                                (target_gl, target_gr)
                            }
                        } else {
                            (target_gl, target_gr)
                        };
                        out_buf.l[i] = sanitize_sample(l * gl);
                        out_buf.r[i] = sanitize_sample(r * gr);
                    }
                    if !smooth_live && !self.is_offline && let Some(s) = smoother {
                        s.reset_to(last_gains.0, last_gains.1);
                    }
                }
                CompiledNodeKind::AutomatedSend { gain, bus_id } => {
                    let live = self.live_automation.filter(|p| p.track_id==node.track_id
                        && p.target == (humhum_schema::automation::AutomationTarget::ReverbSend {bus_id:*bus_id}));
                    for i in 0..frames {
                        let gain = db_to_linear(live.map_or_else(||gain.value_at(start_sample.saturating_add(i as u64), -90.0),|p|p.value));
                        out_buf.l[i] = sanitize_sample(self.scratch_in_l[i] * gain);
                        out_buf.r[i] = sanitize_sample(self.scratch_in_r[i] * gain);
                    }
                }
                CompiledNodeKind::Reverb { params } => {
                    out_buf.l[..frames].copy_from_slice(&self.scratch_in_l[..frames]);
                    out_buf.r[..frames].copy_from_slice(&self.scratch_in_r[..frames]);
                    let effective = match lookup_dsp_override(self.is_offline, &self.live_dsp_overrides, node.node_id) {
                        Some(LiveDspOverrideKind::Reverb(live_params)) => live_params,
                        _ => *params,
                    };
                    if let Some(rev) = self.resources.reverbs.get(node.node_id) {
                        rev.update_params(effective);
                        rev.process_in_place(&mut out_buf.l[..frames], &mut out_buf.r[..frames]);
                    }
                }
                CompiledNodeKind::Vst3Effect { instance_id, slot_idx, latency_samples } => {
                    if let (Some(slot), Some(bridge)) = (*slot_idx, self.vst3_bridge.as_ref()) {
                        let upstream = node.cumulative_latency_samples.saturating_sub(node.inherent_latency_samples);
                        let delayed = |offset: usize| {
                            let frame = vst3_time.stream_frame.saturating_add(offset as u64);
                            let preceding = upstream.min(MAX_PDC_DELAY_SAMPLES) as u64;
                            frame.checked_sub(preceding).and_then(|frame| self.vst3_timeline.get(frame as usize % VST3_TIMELINE_FRAMES))
                                .copied().unwrap_or(self.vst3_origin)
                        };
                        let automation_start = delayed(0);
                        let parameters = pack_parameter_events(&mut self.scratch_parameters, plan, *instance_id,
                            automation_start, frames, (upstream != 0).then_some(&delayed as &dyn Fn(usize) -> u64),self.live_automation);
                        let block = Vst3Block { auxiliary_inputs, output_mask, frames, midi: &[], parameters, left: &self.scratch_in_l[..frames], right: &self.scratch_in_r[..frames],
                            flags: vst3_flags, bpm: plan.tempo_map.bpm_at_sample(automation_start), playhead_sample: automation_start as i64,
                            playhead_beat: plan.tempo_map.sample_to_beat(automation_start) };
                        if self.is_offline {
                            if let Err(cause) = bridge.process_synchronous(slot, block, &mut out_buf.l[..frames], &mut out_buf.r[..frames], Some(&mut self.port_outputs)) {
                                self.offline_fault = Some(render_fault(*instance_id, cause));
                                return;
                            }
                        } else {
                            bridge.process_realtime_slot(slot, block, vst3_time, *latency_samples, &mut self.port_outputs,
                                &mut out_buf.l[..frames], &mut out_buf.r[..frames]);
                        }
                    } else if self.is_offline {
                        self.offline_fault = Some(render_fault(*instance_id, IpcRtError::SlotNotReady));
                        return;
                    } else {
                        out_buf.l[..frames].copy_from_slice(&self.scratch_in_l[..frames]);
                        out_buf.r[..frames].copy_from_slice(&self.scratch_in_r[..frames]);
                    }
                }
                CompiledNodeKind::PdcDelay { delay_samples } => {
                    if let Some(del) = self.resources.delays.get((node.node_id, *delay_samples)) {
                        del.set_delay_samples(*delay_samples);
                        del.process(
                            &self.scratch_in_l[..frames],
                            &self.scratch_in_r[..frames],
                            &mut self.scratch_delay_out_l[..frames],
                            &mut self.scratch_delay_out_r[..frames],
                        );
                        out_buf.l[..frames].copy_from_slice(&self.scratch_delay_out_l[..frames]);
                        out_buf.r[..frames].copy_from_slice(&self.scratch_delay_out_r[..frames]);
                    } else {
                        out_buf.l[..frames].copy_from_slice(&self.scratch_in_l[..frames]);
                        out_buf.r[..frames].copy_from_slice(&self.scratch_in_r[..frames]);
                    }
                }
                CompiledNodeKind::PluginAuxOutput => {}
                CompiledNodeKind::MixBus => {
                    for i in 0..frames {
                        out_buf.l[i] = sanitize_sample(self.scratch_in_l[i]);
                        out_buf.r[i] = sanitize_sample(self.scratch_in_r[i]);
                    }
                }
                CompiledNodeKind::MasterOut { volume_db } => {
                    let effective_db = if self.is_offline {
                        *volume_db
                    } else {
                        self.live_master_volume_db.unwrap_or(*volume_db)
                    };
                    let target_gain = db_to_linear(effective_db);
                    if self.is_offline {
                        for i in 0..frames {
                            out_buf.l[i] = sanitize_sample(self.scratch_in_l[i] * target_gain);
                            out_buf.r[i] = sanitize_sample(self.scratch_in_r[i] * target_gain);
                        }
                    } else {
                        self.master_gain_smoother.set_target(target_gain);
                        for i in 0..frames {
                            let gain = self.master_gain_smoother.next_gain();
                            out_buf.l[i] = sanitize_sample(self.scratch_in_l[i] * gain);
                            out_buf.r[i] = sanitize_sample(self.scratch_in_r[i] * gain);
                        }
                    }
                }
            }
            // Gate sources before sends and effects without disturbing MIDI or plugin state.
            let bus = matches!(node.kind, CompiledNodeKind::MixBus);
            let source = bus || matches!(node.kind, CompiledNodeKind::Sampler {..} | CompiledNodeKind::Synth {..}
                | CompiledNodeKind::Vst3Instrument {..} | CompiledNodeKind::AudioClipPlayer {..});
            let mut closed = false;
            let mut ramp = false;
            if source && let Some(id) = node.track_id {
                closed = self.monitor_gates.closed(id, bus);
                ramp = self.previous_gates.as_ref().is_some_and(|prev| prev.closed(id, bus) != closed);
            }
            // A short ramp prevents clicks when switching M/S during playback.
            let gain = |i: usize| {
                let x = if ramp { (i + 1) as f32 / frames.max(1) as f32 } else { 1. };
                if closed { 1. - x } else { x }
            };
            if (closed || ramp) && let Some(out) = self.resources.buffers.get_mut(node.output_buffer_idx) {
                for (i, (l, r)) in out.l.iter_mut().zip(&mut out.r).take(frames).enumerate() {
                    let scale = gain(i);
                    *l *= scale;
                    *r *= scale;
                }
            }
            for &(bus, target) in outputs {
                if let (Some(src), Some(dest)) = (self.port_outputs.audio.get(usize::from(bus).wrapping_sub(1)), self.resources.buffers.get_mut(target)) {
                    for i in 0..frames {
                        dest.l[i] = sanitize_sample(src.left[i]) * gain(i);
                        dest.r[i] = sanitize_sample(src.right[i]) * gain(i);
                    }
                }
            }
        }
        self.previous_gates = None;

        for &(pair, buffer) in &plan.cue_outputs {
            if let (Some(src), Some(dst)) = (self.resources.buffers.get(buffer), self.cue.audio.get_mut(usize::from(pair).wrapping_sub(2)))
                && let Some(end) = self.cue_offset.checked_add(frames).filter(|&end| end <= MAX_BLOCK_SIZE) {
                dst.left[self.cue_offset..end].copy_from_slice(&src.l[..frames]);
                dst.right[self.cue_offset..end].copy_from_slice(&src.r[..frames]);
            }
        }
        self.cue_offset += frames;
        if plan.master_output_buffer_idx < self.resources.buffers.len() {
            let master = &self.resources.buffers[plan.master_output_buffer_idx];
            out_l[..frames].copy_from_slice(&master.l[..frames]);
            out_r[..frames].copy_from_slice(&master.r[..frames]);
        } else {
            out_l[..frames].fill(0.0);
            out_r[..frames].fill(0.0);
        }
        if self.metronome && render_timeline {
            mix_metronome(plan, start_sample, &mut out_l[..frames], &mut out_r[..frames]);
        }
        self.advance_audition_voices(frames as u64);
        self.phrase.advance(frames as u64);
    }
}

fn mix_metronome(plan: &CompiledPlan, start_sample: u64, out_l: &mut [f32], out_r: &mut [f32]) {
    let tempo = &plan.tempo_map;
    let end_sample = start_sample + out_l.len() as u64;
    let click_samples = (u64::from(tempo.sample_rate) / 100).max(1);
    let mut region_start = start_sample;
    while region_start < end_sample {
        let mut region_end = end_sample;
        let mut signature: Option<&humhum_schema::TimeSignaturePoint> = None;
        for point in &plan.time_signatures {
            if !point.beat.is_finite() { continue; }
            let sample = tempo.beat_to_sample(point.beat);
            if sample > region_start {
                region_end = region_end.min(sample);
            } else if signature.is_none_or(|current| current.beat <= point.beat) {
                signature = Some(point);
            }
        }
        let (origin, numerator, denominator) = signature.map_or((0.0, 4, 4),
            |point| (point.beat.max(0.0), point.numerator.max(1), point.denominator.max(1)));
        let beat_interval = 4.0 / f64::from(denominator);
        // A click that started in the prior callback can still have an audible tail.
        let earliest_beat = tempo.sample_to_beat(region_start.saturating_sub(click_samples));
        let mut pulse = ((earliest_beat - origin) / beat_interval).floor().max(0.0) as u64;
        loop {
            let mark = tempo.beat_to_sample(origin + pulse as f64 * beat_interval);
            if mark >= region_end { break; }
            let frequency = if pulse.is_multiple_of(u64::from(numerator)) { 1500.0 } else { 1050.0 };
            let phase = std::f32::consts::TAU * frequency / tempo.sample_rate.max(1) as f32;
            let from = region_start.max(mark);
            let to = region_end.min(mark.saturating_add(click_samples));
            for sample in from..to {
                let offset = (sample - mark) as f32;
                let click = (offset * phase).sin() * 0.12 * (1.0 - offset / click_samples as f32);
                let frame = (sample - start_sample) as usize;
                if let (Some(left), Some(right)) = (out_l.get_mut(frame), out_r.get_mut(frame)) {
                    *left = sanitize_sample(*left + click);
                    *right = sanitize_sample(*right + click);
                }
            }
            pulse = pulse.saturating_add(1);
            if pulse == u64::MAX { break; }
        }
        region_start = region_end;
    }
}

fn render_synth_with_schedule(
    synth: &mut PolySynth,
    events: &[humhum_compiler::SampleMidiEvent],
    start_sample: u64,
    out_l: &mut [f32],
    out_r: &mut [f32],
) {
    let frames = out_l.len().min(out_r.len());
    let end_sample = start_sample.saturating_add(frames as u64);
    // Binary search for first event in [start_sample, end_sample).
    let mut idx = events.partition_point(|e| e.sample_offset < start_sample);
    let mut cur_sample = start_sample;

    while cur_sample < end_sample {
        // Dispatch all events landing at cur_sample
        while idx < events.len() && events[idx].sample_offset == cur_sample {
            dispatch_midi_event(synth, events[idx]);
            idx += 1;
        }
        let next_event_sample = if idx < events.len() && events[idx].sample_offset < end_sample {
            events[idx].sample_offset
        } else {
            end_sample
        };
        let slice_len = (next_event_sample - cur_sample) as usize;
        let offset = (cur_sample - start_sample) as usize;
        let safe_end = (offset + slice_len).min(frames);
        if safe_end > offset {
            synth.render(&mut out_l[offset..safe_end], &mut out_r[offset..safe_end]);
        }
        cur_sample = next_event_sample;
    }
}

fn dispatch_midi_event(synth: &mut PolySynth, event: humhum_compiler::SampleMidiEvent) {
    match event.kind {
        RawMidiKind::Keyswitch { .. } => {}
        RawMidiKind::PolyPressure { key, value } => synth.pressure(event.channel, Some(key), value),
        RawMidiKind::ProgramChange { program } => synth.program_change(event.channel, program),
        RawMidiKind::ChannelPressure { value } => synth.pressure(event.channel, None, value),
        RawMidiKind::PitchBend { value } => synth.pitch_bend(event.channel, value),
        RawMidiKind::ControlChange { cc, value } => synth.control_change_on(event.channel, cc, value),
        RawMidiKind::SynthVoiceHint {
            attack_scale, brightness_offset, id, articulation, string, fret, transition_from,
        } => {
            synth.set_voice_hint(attack_scale, brightness_offset);
            synth.set_performance(humhum_dsp::synth::Performance {
                id: Some(id), articulation, string, fret, transition_from,
            });
        }
        RawMidiKind::NoteOn { pitch, velocity } => synth.note_on_channel(event.channel, pitch, velocity),
        RawMidiKind::NoteOff { pitch } => synth.note_off_channel(event.channel, pitch),
    }
}

fn pack_parameter_events<'a>(scratch: &'a mut [ShmParamEvent; SHM_MAX_PARAM_EVENTS + 1], plan: &CompiledPlan,
    instance: PluginInstanceId, start_sample: u64, frames: usize, delayed: Option<&dyn Fn(usize) -> u64>,
    live:Option<humhum_schema::automation::LiveAutomationValue>) -> &'a [ShmParamEvent] {
    let mut len = 0;
    let Some(lanes) = plan.vst3_automation.get(&instance) else { return &scratch[..0]; };
    // A delayed edge may cross a loop boundary or still contain its initial silence.
    // Split the parameter span where the source time stops being contiguous.
    let mut spans = [(0usize, 0u64, 0usize, false); MAX_BLOCK_SIZE];
    let mut span_count = 1;
    spans[0] = (0, start_sample, frames, false);
    if let Some(position) = delayed {
        span_count = 0;
        let mut offset = 0usize;
        while offset < frames && span_count < spans.len() {
            let start = position(offset);
            let held = offset + 1 < frames && position(offset + 1) == start;
            let mut end = offset + 1;
            while end < frames && position(end) == start.saturating_add(if held { 0 } else { (end - offset) as u64 }) {
                end += 1;
            }
            spans[span_count] = (offset, start, end - offset, held);
            span_count += 1;
            offset = end;
        }
    }
    'lanes: for (param_id, curve) in lanes {
        if let Some(value) = live.filter(|v| v.target == (humhum_schema::automation::AutomationTarget::Vst3Parameter {instance_id:instance,param_id:*param_id})) {
            let Some(event) = scratch.get_mut(len) else { break };
            *event = ShmParamEvent { param_id:*param_id,sample_offset:0,value:value.value };
            len+=1;
            continue;
        }
        for (index, &(offset, start, count, held)) in spans[..span_count].iter().enumerate() {
            let mut last = 0;
            let mut emit = |sample_offset, value| {
                let Some(event) = scratch.get_mut(len) else { return false; };
                last = sample_offset;
                *event = ShmParamEvent { param_id: *param_id, sample_offset: offset as u32 + sample_offset, value };
                len += 1;
                true
            };
            let emitted = if held { emit(0, curve.value_at(start, 0.0)) } else { curve.block_points(start, count, &mut emit) };
            if !emitted { break 'lanes; }
            if index + 1 < span_count && last + 1 < count as u32 {
                let tail = count.saturating_sub(1);
                let sample = start + if held { 0 } else { tail as u64 };
                let Some(event) = scratch.get_mut(len) else { break 'lanes; };
                *event = ShmParamEvent { param_id: *param_id, sample_offset: (offset + tail) as u32, value: curve.value_at(sample, 0.0) };
                len += 1;
            }
        }
    }
    &scratch[..len]
}

fn pack_midi_for_block(
    events: &[humhum_compiler::SampleMidiEvent],
    start_sample: u64,
    end_sample: u64,
    frames: usize,
    dst: &mut [ShmMidiEvent; SHM_MAX_MIDI_EVENTS],
) -> usize {
    let mut idx = events.partition_point(|e| e.sample_offset < start_sample);
    let mut count = 0usize;
    let max_offset = frames.saturating_sub(1) as u32;

    while idx < events.len() && events[idx].sample_offset < end_sample && count < dst.len() {
        let ev = events[idx];
        let rel = ((ev.sample_offset - start_sample) as u32).min(max_offset);
        let channel_bits = ev.channel.saturating_sub(1).min(15);
        let packed = match ev.kind {
            RawMidiKind::Keyswitch { note, on } => Some(ShmMidiEvent {
                sample_offset: rel,
                status: (if on { 0x90 } else { 0x80 }) | channel_bits,
                data1: note.min(127),
                data2: if on { 100 } else { 0 },
                _pad: 0,
            }),
            RawMidiKind::PolyPressure { key, value } => Some(ShmMidiEvent {
                sample_offset: rel, status: 0xa0 | channel_bits, data1: key, data2: value, _pad: 0,
            }),
            RawMidiKind::ProgramChange { program } => Some(ShmMidiEvent {
                sample_offset: rel, status: 0xc0 | channel_bits, data1: program, data2: 0, _pad: 0,
            }),
            RawMidiKind::ChannelPressure { value } => Some(ShmMidiEvent {
                sample_offset: rel, status: 0xd0 | channel_bits, data1: value, data2: 0, _pad: 0,
            }),
            RawMidiKind::ControlChange { cc, value } => Some(ShmMidiEvent {
                sample_offset: rel,
                status: 0xB0 | channel_bits,
                data1: cc.min(127),
                data2: value.min(127),
                _pad: 0,
            }),
            RawMidiKind::PitchBend { value } => {
                let v = value.min(16_383);
                Some(ShmMidiEvent {
                    sample_offset: rel,
                    status: 0xE0 | channel_bits,
                    data1: (v & 0x7F) as u8,
                    data2: ((v >> 7) & 0x7F) as u8,
                    _pad: 0,
                })
            }
            RawMidiKind::NoteOn { pitch, velocity } => Some(ShmMidiEvent {
                sample_offset: rel,
                status: 0x90 | channel_bits,
                data1: pitch.min(127),
                data2: ((velocity.clamp(0.0, 1.0) * 127.0).round() as u8).clamp(1, 127),
                _pad: 0,
            }),
            RawMidiKind::NoteOff { pitch } => Some(ShmMidiEvent {
                sample_offset: rel,
                status: 0x80 | channel_bits,
                data1: pitch.min(127),
                data2: 0,
                _pad: 0,
            }),
            RawMidiKind::SynthVoiceHint { .. } => None,
        };
        if let Some(m) = packed {
            dst[count] = m;
            count += 1;
        }
        idx += 1;
    }
    count
}

fn render_audio_clips(
    track_id: TrackId,
    clips: &[humhum_compiler::CompiledAudioClip],
    assets: &AudioAssetSnapshot,
    start_sample: u64,
    frames: usize,
    out_l: &mut [f32],
    out_r: &mut [f32],
) {
    assets.note_position(start_sample);
    let end_sample = start_sample.saturating_add(frames as u64);
    for clip in clips {
        if clip.track_id != track_id {
            continue;
        }
        if clip.end_sample <= start_sample || clip.start_sample >= end_sample {
            continue;
        }
        let first = start_sample.max(clip.start_sample);
        let last = end_sample.min(clip.end_sample);
        let output_offset = (first - start_sample) as usize;
        let source = clip.trim_start_samples.saturating_add(first - clip.start_sample);
        assets.visit(clip.asset_key(), source, (last - first) as usize, |chunk, left, right| {
            let offset = output_offset + chunk;
            let len = left.len().min(right.len());
            let Some(output_l) = out_l.get_mut(offset..offset + len) else { return; };
            let Some(output_r) = out_r.get_mut(offset..offset + len) else { return; };
            for (i, ((out_l, out_r), (&left, &right))) in output_l.iter_mut().zip(output_r).zip(left.iter().zip(right)).enumerate() {
                let sample = first + (chunk + i) as u64;
                let elapsed = (sample - clip.start_sample).saturating_add(clip.fade_in_elapsed_samples);
                let remaining = (clip.end_sample - sample).saturating_add(clip.fade_out_remaining_samples);
                let mut env = clip.gain_linear;
                if elapsed < clip.fade_in_samples { env *= elapsed as f32 / clip.fade_in_samples as f32; }
                if remaining < clip.fade_out_samples { env *= remaining as f32 / clip.fade_out_samples as f32; }
                *out_l = sanitize_sample(*out_l + left * env);
                *out_r = sanitize_sample(*out_r + right * env);
            }
        });
    }
}

fn compute_block_levels(left: &[f32], right: &[f32]) -> (f32, f32, f32, f32) {
    let n = left.len().min(right.len());
    if n == 0 {
        return (0.0, 0.0, 0.0, 0.0);
    }
    let mut pk_l = 0.0_f32;
    let mut pk_r = 0.0_f32;
    let mut sq_l = 0.0_f32;
    let mut sq_r = 0.0_f32;
    for i in 0..n {
        let l = left[i];
        let r = right[i];
        pk_l = pk_l.max(l.abs());
        pk_r = pk_r.max(r.abs());
        sq_l += l * l;
        sq_r += r * r;
    }
    let inv = 1.0 / (n as f32);
    (pk_l, pk_r, (sq_l * inv).sqrt(), (sq_r * inv).sqrt())
}

#[cfg(test)]
mod tests {
    use super::*;
    use humhum_compiler::compile;
    use humhum_schema::{
        NativeSynthConfig, NativeSynthPreset, ProjectState, SoundSource, Track, TrackKind,
    };
    use std::collections::HashMap;

    #[test]
    fn vst3_midi_packets_preserve_channel_offset_and_full_bend() {
        use humhum_compiler::SampleMidiEvent;
        let events = [
            SampleMidiEvent { channel: 16, sample_offset: 11, kind: RawMidiKind::ControlChange { cc: 64, value: 127 } },
            SampleMidiEvent { channel: 2, sample_offset: 12, kind: RawMidiKind::PitchBend { value: 12345 } },
            SampleMidiEvent { channel: 3, sample_offset: 12, kind: RawMidiKind::NoteOn { pitch: 62, velocity: 1. } },
            SampleMidiEvent { channel: 4, sample_offset: 13, kind: RawMidiKind::ProgramChange { program: 31 } },
            SampleMidiEvent { channel: 5, sample_offset: 13, kind: RawMidiKind::ChannelPressure { value: 67 } },
            SampleMidiEvent { channel: 6, sample_offset: 13, kind: RawMidiKind::PolyPressure { key: 64, value: 105 } },
        ];
        let mut dst = [ShmMidiEvent::default(); SHM_MAX_MIDI_EVENTS];
        assert_eq!(pack_midi_for_block(&events, 10, 14, 4, &mut dst), 6);
        assert_eq!((dst[3].status,dst[3].data1,dst[3].data2), (0xc3,31,0));
        assert_eq!((dst[4].status,dst[4].data1,dst[4].data2), (0xd4,67,0));
        assert_eq!((dst[5].status,dst[5].data1,dst[5].data2), (0xa5,64,105));
        assert_eq!((dst[0].status, dst[0].data1, dst[0].data2, dst[0].sample_offset), (0xbf, 64, 127, 1));
        assert_eq!((dst[1].status, dst[1].data1, dst[1].data2, dst[1].sample_offset), (0xe1, 57, 96, 2));
        assert_eq!((dst[2].status, dst[2].data1, dst[2].data2), (0x92, 62, 127));
    }

    #[test]
    fn test_tone_sounds_when_paused_and_leaves_transport_unchanged() {
        let state = ProjectState::new("Test tone");
        let plan = compile(&state, 1, &HashMap::new()).unwrap();
        let assets = AudioAssetSnapshot::default();
        let mut executor = AudioGraphExecutor::prepare(&plan, None, false).unwrap();
        let mut cursor = TransportCursor { sample_pos: 12_345, ..Default::default() };
        let mut left = [0.0; 480];
        let mut right = [0.0; 480];
        let mut meter = RealtimeMeterFrame::default();
        executor.test_tone(100);
        for _ in 0..10 {
            executor.process_block(&plan, &assets, &mut cursor, &mut left, &mut right, &mut meter);
            assert!(left.iter().any(|sample| sample.abs() > 0.01));
            assert_eq!(left, right);
            assert_eq!(cursor.sample_pos, 12_345);
            assert!(!meter.transport.is_playing);
        }
        executor.process_block(&plan, &assets, &mut cursor, &mut left, &mut right, &mut meter);
        assert!(left.iter().all(|sample| *sample == 0.0));
    }

    #[test]
    fn metronome_clicks_at_a_meter_change_inside_an_audio_block() {
        let mut state = ProjectState::new("Mixed meter click");
        let anchor = 0.125;
        state.global.time_signatures.push(humhum_schema::TimeSignaturePoint { beat: anchor, numerator: 6, denominator: 8 });
        let plan = compile(&state, 1, &HashMap::new()).unwrap();
        let assets = AudioAssetSnapshot::default();
        let mut executor = AudioGraphExecutor::prepare(&plan, None, false).unwrap();
        let boundary = plan.tempo_map.beat_to_sample(anchor);
        let mut cursor = TransportCursor { sample_pos: boundary - 64, is_playing: true, ..Default::default() };
        let mut left = [0.0; 128];
        let mut right = [0.0; 128];
        let mut meter = RealtimeMeterFrame::default();
        executor.set_metronome(true);
        executor.process_block(&plan, &assets, &mut cursor, &mut left, &mut right, &mut meter);
        assert!(left[..64].iter().all(|sample| *sample == 0.0));
        assert!(left[64..].iter().any(|sample| sample.abs() > 0.05));
        assert_eq!(left, right);
        assert!(meter.transport.metronome_enabled);
        assert_eq!(cursor.sample_pos, boundary + 64);
    }

    #[test]
    fn count_in_leaves_playhead_at_entry_and_starts_mid_buffer() {
        let plan = compile(&ProjectState::new("count-in"), 0, &HashMap::new()).unwrap();
        let mut executor = AudioGraphExecutor::prepare(&plan, None, false).unwrap();
        let mut cursor = TransportCursor { is_playing: true, sample_pos: 2048, ..Default::default() };
        executor.start_count_in(crate::recording::RecordPlayback { start_beat: 0., cycle: None, count_clicks: 2,
            click_period_samples: 75, clicks_per_bar: 2 });
        let (mut l, mut r, mut meter) = ([0.; 128], [0.; 128], RealtimeMeterFrame::default());
        let assets = AudioAssetSnapshot::default();
        executor.process_block(&plan, &assets, &mut cursor, &mut l, &mut r, &mut meter);
        assert_eq!(cursor.sample_pos, 2048);
        assert!(l[0] > 0.1 && l[75] > 0.1);
        executor.process_block(&plan, &assets, &mut cursor, &mut l, &mut r, &mut meter);
        assert_eq!(cursor.sample_pos, 2048 + 106);
        assert!(l[22..].iter().all(|s| *s == 0.0));
    }

    #[test]
    fn monitor_mix_is_reversible_and_excluded_from_offline_audio() {
        let mut state = ProjectState::new("monitor");
        state.master.dsp_chain.clear();
        let id = TrackId::new();
        state.tracks.push(Track {
            id, input:None, name:"monitor".into(), color:"#10b981".into(), color_mode:None, kind: TrackKind::Instrument,
            source: SoundSource::NativeSynth(NativeSynthConfig::from_preset(NativeSynthPreset::ElectricPiano)),
            profile_id:None,mixer:Default::default(),sends:vec![],dsp_chain:vec![],clips:vec![],
        });
        let plan=compile(&state,1,&HashMap::new()).unwrap();
        let assets=AudioAssetSnapshot::default();
        let other=TrackId::new();
        for offline in [false,true] {
            let mut exec=AudioGraphExecutor::prepare(&plan,None,offline).unwrap();
            let mut cursor=TransportCursor::default();
            for (gate,mute,solo,open) in [(Some(id),true,false,false),(None,false,false,true),(Some(other),false,true,false),(Some(id),false,true,true)] {
                exec.monitor_track(gate,mute,solo,false);
                exec.trigger_audition_note(id,60,0.85,120);
                let mut l=[0.;512]; let mut r=[0.;512];
                exec.process_block(&plan,&assets,&mut cursor,&mut l,&mut r,&mut RealtimeMeterFrame::default());
                assert_eq!(l.iter().any(|v|v.abs()>1e-6),offline||open);
            }
        }
    }

    #[test]
    fn native_retrigger_steal_pedal_and_clear_stay_off_the_heap() {
        use NativeSynthPreset::*;
        let mut synth = PolySynth::new(96_000.);
        let mut l = [0.; 256];
        let mut r = l;
        crate::rt_test_alloc::without_heap(|| {
            for preset in [
                AcousticPiano,
                FeltPiano,
                ElectricPiano,
                WarmPad,
                PluckBass,
                UprightBass,
                DrumKit,
                SoftJazzKit,
                AcousticGuitar,
                BluesGuitar,
                HammondOrgan,
                JazzBrass,
                SoloCello,
                SoloViolin,
                OrchestralStrings,
                ConcertFlute,
            ] {
                synth.update_config(&NativeSynthConfig::from_preset(preset));
                synth.control_change_on(1, 64, 72);
                for key in 0..128 {
                    synth.note_on(21 + key % 88, 0.82);
                    if key % 3 == 0 {
                        synth.note_off(21 + key % 88);
                    }
                }
                synth.pitch_bend(1, 13792);
                synth.render(&mut l, &mut r);
                synth.note_on(60, 0.82);
                synth.release_all_notes();
                synth.render(&mut l, &mut r);
                synth.reset();
            }
        });
        assert!(l.iter().chain(&r).all(|x| x.is_finite()));
    }

    #[test]
    fn audition_note_sounds_while_stopped_and_returns_to_silence() {
        let mut state = ProjectState::new("Audition Test");
        state.master.dsp_chain.clear();
        let track_id = TrackId::new();
        state.tracks.push(Track {
            id: track_id,
            input: None,
            name: "Keys".into(),
            color: "#10b981".into(),
            color_mode: None,
            kind: TrackKind::Instrument,
            source: SoundSource::NativeSynth(NativeSynthConfig::from_preset(
                NativeSynthPreset::ElectricPiano,
            )),
            profile_id: None,
            mixer: humhum_schema::MixerChannel::default(),
            sends: Vec::new(),
            dsp_chain: Vec::new(),
            clips: Vec::new(),
        });

        let plan = compile(&state, 1, &HashMap::new()).expect("compile");
        let assets = AudioAssetSnapshot::default();
        let mut exec = AudioGraphExecutor::prepare(&plan, None, false).unwrap();
        let mut cursor = TransportCursor {
            is_playing: false,
            sample_pos: 12_345,
            loop_enabled: false,
            loop_range_override: None,
            is_recording: false,
        };
        let mut out_l = [0.0_f32; MAX_BLOCK_SIZE];
        let mut out_r = [0.0_f32; MAX_BLOCK_SIZE];
        let mut meter = RealtimeMeterFrame::default();

        // 1. Stopped without audition -> pure silence.
        exec.process_block(&plan, &assets, &mut cursor, &mut out_l, &mut out_r, &mut meter);
        assert!(out_l.iter().all(|&s| s == 0.0));
        assert!(out_r.iter().all(|&s| s == 0.0));
        assert_eq!(cursor.sample_pos, 12_345);

        // 2. Trigger audition note -> finite non-silent audio without advancing playhead.
        exec.trigger_audition_note(track_id, 60, 0.85, 120);
        assert!(exec.has_active_audition());

        let mut max_abs = 0.0_f32;
        for _ in 0..8 {
            exec.process_block(&plan, &assets, &mut cursor, &mut out_l, &mut out_r, &mut meter);
            for &s in out_l.iter().chain(out_r.iter()) {
                assert!(s.is_finite());
                max_abs = max_abs.max(s.abs());
            }
            assert_eq!(cursor.sample_pos, 12_345);
        }
        assert!(max_abs > 1e-3, "expected audible audition output, got {max_abs}");

        // 3. Process through 120ms duration + 2s tail -> returns to silence.
        let total_blocks = ((48_000 * 3) / MAX_BLOCK_SIZE) + 2;
        for _ in 0..total_blocks {
            exec.process_block(&plan, &assets, &mut cursor, &mut out_l, &mut out_r, &mut meter);
        }
        assert!(!exec.has_active_audition());
        exec.process_block(&plan, &assets, &mut cursor, &mut out_l, &mut out_r, &mut meter);
        assert!(out_l.iter().all(|&s| s == 0.0));
        assert!(out_r.iter().all(|&s| s == 0.0));
    }

    #[test]
    fn delayed_vst3_automation_resets_at_the_sample_where_audio_loops() {
        use humhum_schema::automation::AutomationInterpolation::Hold;
        let mut plan = compile(&ProjectState::new("Looped automation"), 1, &HashMap::new()).unwrap();
        let instance = PluginInstanceId::new();
        plan.vst3_automation.insert(instance, vec![(17, humhum_compiler::AutomationCurve {
            points: vec![(0, 0.2, Hold), (1000, 0.8, Hold)],
        })]);
        let source_time = |offset| if offset < 4 { 1000 + offset as u64 } else { (offset - 4) as u64 };
        let mut events = [ShmParamEvent::default(); SHM_MAX_PARAM_EVENTS + 1];
        let packed = pack_parameter_events(&mut events, &plan, instance, 1000, 8, Some(&source_time),None);
        assert_eq!(
            packed.iter().map(|event| (event.param_id, event.sample_offset, event.value)).collect::<Vec<_>>(),
            [(17, 0, 0.8), (17, 3, 0.8), (17, 4, 0.2)]
        );
    }

    #[test]
    fn live_param_overrides_are_allocation_free_and_respect_muted_tracks() {
        use humhum_compiler::compile;
        use humhum_schema::{
            Articulation, Clip, ClipContent, CompressorParams, DspKind, DspSlot, EqParams,
            LimiterParams, NativeSynthConfig, NativeSynthPreset, NoteId, ProjectState, ReverbParams,
            SemanticNote, SoundSource, SymbolicClip, Track, TrackKind,
        };

        let track_id = TrackId::new();
        let muted_id = TrackId::new();
        let eq_id = DspNodeId::new();
        let comp_id = DspNodeId::new();
        let rev_id = DspNodeId::new();
        let lim_id = DspNodeId::new();

        let make_track = |id, mute, dsp_chain| Track {
            id,
            input: None,
            name: "Synth".into(),
            color: "#10b981".into(),
            color_mode: None,
            kind: TrackKind::Instrument,
            source: SoundSource::NativeSynth(NativeSynthConfig::from_preset(
                NativeSynthPreset::ElectricPiano,
            )),
            profile_id: None,
            mixer: humhum_schema::MixerChannel {
                volume_db: -6.0,
                pan: 0.0,
                mute,
                solo: false,
                output_target: humhum_schema::OutputTarget::Master,
            },
            sends: Vec::new(),
            dsp_chain,
            clips: vec![Clip {
                id: humhum_schema::ClipId::new(),
                name: "Note".into(),
                start_beat: 0.0,
                duration_beats: 4.0,
                muted: false,
                content: ClipContent::Symbolic(SymbolicClip {
                    drummer: None,
                    midi_events: Vec::new(),
                    vocal: None,
                    notes: vec![SemanticNote {
                        id: NoteId::new(),
                        channel: 1,
                        pitch: 60,
                        start_beat: 0.0,
                        duration_beats: 4.0,
                        velocity: 0.9,
                        articulation: Articulation::Normal,
                        humanize_offset_ms: 0.0,
                        performance: None,
                    }],
                    expression_lanes: Vec::new(),
                }),
            }],
        };

        let mut project = ProjectState::new("Live param RT test");
        project.master.volume_db = 0.0;
        project.master.dsp_chain = vec![DspSlot {
            id: lim_id,
            enabled: true,
            kind: DspKind::Limiter(LimiterParams::default()),
        }];
        project.tracks = vec![
            make_track(
                track_id,
                false,
                vec![
                    DspSlot { id: eq_id, enabled: true, kind: DspKind::ParametricEq(EqParams::default()) },
                    DspSlot { id: comp_id, enabled: true, kind: DspKind::Compressor(CompressorParams::default()) },
                    DspSlot { id: rev_id, enabled: true, kind: DspKind::Reverb(ReverbParams::default()) },
                ],
            ),
            make_track(muted_id, true, Vec::new()),
        ];

        let plan = compile(&project, 1, &HashMap::new()).unwrap();
        let assets = AudioAssetSnapshot::default();
        let mut exec = AudioGraphExecutor::prepare(&plan, None, false).unwrap();
        let mut cursor = TransportCursor {
            is_playing: true,
            sample_pos: 0,
            loop_enabled: false,
            loop_range_override: None,
            is_recording: false,
        };
        let mut out_l = [0.0_f32; MAX_BLOCK_SIZE];
        let mut out_r = [0.0_f32; MAX_BLOCK_SIZE];
        let mut meter = RealtimeMeterFrame::default();

        // Warm up once before entering zero-alloc RT assertion.
        exec.process_block(&plan, &assets, &mut cursor, &mut out_l, &mut out_r, &mut meter);

        crate::rt_test_alloc::without_heap(|| {
            let mut eq = EqParams::default();
            eq.bands[1].gain_db = 6.0;
            exec.apply_live_param(LiveParamCommand::SetTrackVolume { track_id, volume_db: 0.0 });
            exec.apply_live_param(LiveParamCommand::SetTrackPan { track_id, pan: -1.0 });
            exec.apply_live_param(LiveParamCommand::SetMasterVolume { volume_db: -3.0 });
            exec.apply_live_param(LiveParamCommand::SetEq { node_id: eq_id, params: eq });
            exec.apply_live_param(LiveParamCommand::SetCompressor {
                node_id: comp_id,
                params: CompressorParams { threshold_db: -24.0, ..Default::default() },
            });
            exec.apply_live_param(LiveParamCommand::SetLimiter {
                node_id: lim_id,
                ceiling_db: -2.0,
                release_ms: 100.0,
            });
            exec.apply_live_param(LiveParamCommand::SetReverb {
                node_id: rev_id,
                params: ReverbParams { wet: 0.5, ..Default::default() },
            });
            // Non-finite values must be ignored safely without panic/NaN.
            exec.apply_live_param(LiveParamCommand::SetTrackVolume { track_id, volume_db: f32::NAN });
            exec.apply_live_param(LiveParamCommand::SetMasterVolume { volume_db: f32::INFINITY });

            for _ in 0..8 {
                exec.process_block(&plan, &assets, &mut cursor, &mut out_l, &mut out_r, &mut meter);
            }
        });

        assert!(out_l.iter().chain(out_r.iter()).all(|s| s.is_finite()));
        let peak_l = out_l.iter().map(|s| s.abs()).fold(0.0_f32, f32::max);
        let peak_r = out_r.iter().map(|s| s.abs()).fold(0.0_f32, f32::max);
        assert!(peak_l > 0.01, "expected left channel audio, got {peak_l}");
        assert!(peak_l > peak_r * 2.0, "expected hard-left pan, got L={peak_l} R={peak_r}");

        // Verify muted track stays completely silent even with a +6 dB live override.
        project.tracks.remove(0);
        let muted_plan = compile(&project, 2, &HashMap::new()).unwrap();
        let mut muted_exec = AudioGraphExecutor::prepare(&muted_plan, None, false).unwrap();
        let mut muted_cursor = TransportCursor { is_playing: true, ..Default::default() };
        crate::rt_test_alloc::without_heap(|| {
            muted_exec.apply_live_param(LiveParamCommand::SetTrackVolume { track_id: muted_id, volume_db: 6.0 });
            for _ in 0..4 {
                muted_exec.process_block(&muted_plan, &assets, &mut muted_cursor, &mut out_l, &mut out_r, &mut meter);
            }
        });
        assert!(out_l.iter().chain(out_r.iter()).all(|&s| s == 0.0));
    }

    #[test]
    fn playback_auto_stops_at_project_end_mid_block_without_heap_and_continues_when_recording_or_offline() {
        let mut state = ProjectState::new("Auto Stop Test");
        state.master.dsp_chain.clear();
        state.global.project_end_beat = Some(1.0);
        let plan = compile(&state, 1, &HashMap::new()).unwrap();
        let assets = AudioAssetSnapshot::default();
        let end = plan.playback_end_samples;
        assert!(end > 64);

        // 1. Live non-recording playback stops cleanly mid-block at playback_end_samples under without_heap.
        let mut exec = AudioGraphExecutor::prepare(&plan, None, false).unwrap();
        exec.set_metronome(true);
        let mut cursor = TransportCursor {
            is_playing: true,
            sample_pos: end - 37,
            ..Default::default()
        };
        let mut out_l = [0.5_f32; 128];
        let mut out_r = [0.5_f32; 128];
        let mut meter = RealtimeMeterFrame::default();
        crate::rt_test_alloc::without_heap(|| {
            exec.process_block(&plan, &assets, &mut cursor, &mut out_l, &mut out_r, &mut meter);
        });
        assert!(!cursor.is_playing);
        assert!(!meter.transport.is_playing);
        assert_eq!(cursor.sample_pos, end);
        assert!(out_l[37..].iter().all(|&s| s == 0.0));
        assert!(out_r[37..].iter().all(|&s| s == 0.0));

        // Calling again when already at end stays stopped and silent.
        out_l.fill(0.25);
        out_r.fill(0.25);
        exec.process_block(&plan, &assets, &mut cursor, &mut out_l, &mut out_r, &mut meter);
        assert!(!cursor.is_playing);
        assert_eq!(cursor.sample_pos, end);
        assert!(out_l.iter().chain(out_r.iter()).all(|&s| s == 0.0));

        // 2. Recording continues past playback_end_samples.
        let mut rec_cursor = TransportCursor {
            is_playing: true,
            is_recording: true,
            sample_pos: end - 37,
            ..Default::default()
        };
        exec.process_block(&plan, &assets, &mut rec_cursor, &mut out_l, &mut out_r, &mut meter);
        assert!(rec_cursor.is_playing);
        assert_eq!(rec_cursor.sample_pos, end - 37 + 128);

        // 3. Offline executor continues past playback_end_samples (for PDC tail).
        let mut offline = AudioGraphExecutor::prepare(&plan, None, true).unwrap();
        let mut off_cursor = TransportCursor {
            is_playing: true,
            sample_pos: end - 37,
            ..Default::default()
        };
        offline.process_block(&plan, &assets, &mut off_cursor, &mut out_l, &mut out_r, &mut meter);
        assert!(off_cursor.is_playing);
        assert_eq!(off_cursor.sample_pos, end - 37 + 128);
    }
}
