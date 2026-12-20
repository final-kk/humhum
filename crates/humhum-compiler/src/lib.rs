use humhum_music::constraints;
pub mod error;
pub mod graph_pdc;
pub mod lowering;
pub mod plan;
pub mod tempo;

pub use error::CompileError;
pub use plan::{
    AutomationCurve, BufferEdge, CompiledAudioClip, CompiledNode, CompiledNodeKind, CompiledPlan,
    CompiledTrackMeta, InsertedPdcDelay, PdcNodeDelay, PdcReport, RawMidiKind, SampleMidiEvent,
    TrackMidiSchedule, Vst3CompileContext,
};
pub use tempo::{CompiledTempoMap, CompiledTempoSegment};

use humhum_schema::{InstrumentProfile, ProjectState, TimeSignaturePoint};
use std::collections::HashMap;

/// Rounds the content end up to a bar boundary and leaves room for the audio tail.
pub fn auto_playback_end_beat(time_signatures: &[TimeSignaturePoint], content_end_beat: f64) -> f64 {
    let mut ordered: Vec<TimeSignaturePoint> = time_signatures
        .iter()
        .copied()
        .filter(|ts| ts.beat.is_finite() && ts.numerator > 0 && ts.denominator > 0)
        .map(|mut ts| {
            ts.beat = ts.beat.max(0.0);
            ts
        })
        .collect();
    ordered.sort_by(|a, b| a.beat.total_cmp(&b.beat));

    let mut segments: Vec<(f64, f64)> = Vec::with_capacity(ordered.len() + 1);
    segments.push((0.0, 4.0));
    for ts in ordered {
        let bar_len = f64::from(ts.numerator) * 4.0 / f64::from(ts.denominator);
        if let Some(last) = segments.last_mut()
            && (last.0 - ts.beat).abs() <= 1e-7
        {
            last.1 = bar_len;
        } else {
            segments.push((ts.beat, bar_len));
        }
    }

    let target = content_end_beat.max(0.0);
    let &(seg_beat, bar_len) = segments
        .iter()
        .rfind(|&&(beat, _)| beat <= target + 1e-7)
        .unwrap_or(&(0.0, 4.0));

    if target <= 1e-7 {
        return seg_beat + ((32.0 - seg_beat).max(bar_len) / bar_len).ceil() * bar_len;
    }

    let bar_end =
        seg_beat + ((target - seg_beat) / bar_len - 1e-7).ceil().max(0.0) * bar_len;
    let tail_bars = (8.0 / bar_len).ceil().max(2.0);
    bar_end + tail_bars * bar_len
}

/// Pure deterministic semantic compiler: `ProjectState` + `InstrumentProfiles` -> `CompiledPlan`.
/// Depends on zero audio hardware or wall-clock time.
pub fn compile(
    state: &ProjectState,
    revision: u64,
    profiles: &HashMap<String, InstrumentProfile>,
) -> Result<CompiledPlan, CompileError> {
    compile_with_vst3(state, revision, profiles, None)
}

/// Deterministic semantic compiler with live VST3 worker slot & latency bindings.
pub fn compile_with_vst3(
    state: &ProjectState,
    revision: u64,
    profiles: &HashMap<String, InstrumentProfile>,
    vst3_ctx: Option<&Vst3CompileContext>,
) -> Result<CompiledPlan, CompileError> {
    compile_with_options(state, revision, profiles, vst3_ctx, true)
}

pub fn compile_with_options(
    state: &ProjectState,
    revision: u64,
    profiles: &HashMap<String, InstrumentProfile>,
    vst3_ctx: Option<&Vst3CompileContext>,
    pdc_enabled: bool,
) -> Result<CompiledPlan, CompileError> {
    let tempo_map = CompiledTempoMap::build(state.global.sample_rate, &state.global.tempo_map)?;

    let mut total_beats = state
        .global
        .loop_region
        .map_or(16.0_f64, |r| r.end_beat);
    for track in &state.tracks {
        for clip in &track.clips {
            total_beats = total_beats.max(clip.start_beat + clip.duration_beats);
        }
    }

    let resolved_notes = constraints::resolve_track_notes(state);
    let track_schedules = lowering::lower_midi_schedules(state, &tempo_map, profiles, &resolved_notes);
    let audio_clips = lowering::lower_audio_clips(state, &tempo_map);
    let built = graph_pdc::build_audio_dag_with_pdc(state, &tempo_map, vst3_ctx, pdc_enabled)?;
    let mut vst3_automation = HashMap::<_, Vec<_>>::new();
    for lane in &state.automation {
        if let humhum_schema::automation::AutomationTarget::Vst3Parameter { instance_id, param_id } = lane.target
            && let Some(steps) = vst3_ctx.and_then(|context| context.automation_parameters.get(&instance_id))
                .and_then(|parameters| parameters.get(&param_id))
        {
            vst3_automation.entry(instance_id).or_default().push((param_id, AutomationCurve::compile(&lane.points, &tempo_map, *steps)));
        }
    }
    for lanes in vst3_automation.values_mut() { lanes.sort_unstable_by_key(|lane| lane.0); }

    let mut total_samples = tempo_map.beat_to_sample(total_beats).max(1);
    if let Some(end) = audio_clips.iter().map(|c|c.end_sample).max().filter(|end|*end>total_samples) {
        total_samples=end;
        total_beats=tempo_map.sample_to_beat(end);
    }
    let mut content_end_beat = state
        .global
        .loop_region
        .map_or(0.0_f64, |r| r.end_beat);
    for track in &state.tracks {
        for clip in &track.clips {
            content_end_beat = content_end_beat.max(clip.start_beat + clip.duration_beats);
        }
    }
    for clip in &audio_clips {
        content_end_beat = content_end_beat.max(tempo_map.sample_to_beat(clip.end_sample));
    }
    for section in &state.global.sections {
        content_end_beat = content_end_beat.max(section.start_beat + section.duration_beats);
    }
    for chord in &state.global.chord_track {
        content_end_beat = content_end_beat.max(chord.start_beat + chord.duration_beats);
    }
    let playback_end_beats = state
        .global
        .project_end_beat
        .unwrap_or_else(|| auto_playback_end_beat(&state.global.time_signatures, content_end_beat));
    let playback_end_samples = tempo_map.beat_to_sample(playback_end_beats).max(1);

    let loop_range_samples = state.global.loop_region.map(|r| {
        (
            tempo_map.beat_to_sample(r.start_beat),
            tempo_map.beat_to_sample(r.end_beat),
        )
    });

    Ok(CompiledPlan {
        revision,
        sample_rate: state.global.sample_rate,
        time_signatures: state.global.time_signatures.clone(),
        total_samples,
        total_beats,
        playback_end_beats,
        playback_end_samples,
        loop_range_samples,
        tempo_map,
        buffer_count: built.buffer_count,
        nodes: built.nodes,
        master_output_buffer_idx: built.master_output_buffer_idx,
        track_schedules,
        audio_clips,
        track_metas: built.track_metas,
        pdc_report: built.pdc_report,
        plugin_output_buffers: built.plugin_output_buffers,
        cue_outputs: built.cue_outputs,
        vst3_buses: vst3_ctx.map(|ctx| ctx.buses.clone()).unwrap_or_default(),
        vst3_automation,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use humhum_schema::{
        Articulation, Clip, ClipContent, ClipId, ConstraintId, CrossTrackConstraint, DspKind,
        DspNodeId, DspSlot, ExpressionKind, ExpressionLane, ExpressionPoint, LimiterParams,
        NativeSynthConfig, NativeSynthPreset, NoteId, PluginInstanceId, SemanticNote, SoundSource,
        SymbolicClip, TempoPoint, Track, TrackId, TrackKind, Vst3PluginConfig,
    };

    #[test]
    fn fader_only_plans_match_full_recompilation() {
        let profiles = HashMap::new();
        let mut state = humhum_state::create_demo_project();
        state.tracks[0].mixer.mute = true;
        let before = compile(&state, 1, &profiles).unwrap();
        for track in &mut state.tracks[..2] {
            track.mixer.pan = -0.4;
            track.mixer.volume_db = -12.0;
        }
        state.master.volume_db = -3.0;
        let mut fast = before;
        for track in &state.tracks[..2] {
            assert!(fast.update_track_fader(track.id, &track.mixer));
        }
        assert!(fast.update_master_fader(state.master.volume_db));
        fast.revision = 2;
        assert_eq!(fast, compile(&state, 2, &profiles).unwrap());
    }

    #[test]
    fn frozen_outputs_replace_sources_before_mix_and_keep_native_port_ids() {
        use humhum_schema::{AudioClip, routing::AudioRoute, freeze::FrozenOutput};
        let mut state = ProjectState::new("freeze");
        let mut instrument = humhum_state::create_demo_project().tracks.remove(0);
        let mut bus = instrument.clone();
        bus.id = TrackId::new();
        bus.kind = TrackKind::Bus;
        bus.source = SoundSource::None;
        bus.clips.clear();
        bus.dsp_chain.clear();
        let id = PluginInstanceId::new();
        instrument.source = SoundSource::ExternalVst3(Vst3PluginConfig {
            instance_id:id, plugin_id:"missing".into(), installation_id:"fixture".into(),plugin_path:String::new(), class_id:None,
            plugin_name:"Offline instrument".into(), vendor:String::new(), is_instrument:true,
            reported_latency_samples:128, state_blob:None, instrument_selection:None,
        });
        state.audio_routes.push(AudioRoute::PluginOutput { instance_id:id, bus_index:3, target_bus:bus.id });
        for index in [0,3] {
            state.frozen_outputs.push(FrozenOutput { track_id:instrument.id, instance_id:Some(id), bus_index:index,
                stale:false, frames:48_000, sample_rate:48_000, clip:Clip { id:ClipId::new(), name:"Frozen".into(), muted:false,
                    start_beat:0.0, duration_beats:2.0, content:ClipContent::Audio(AudioClip {
                        generation: None,
                        warp: None,
                        file_path:format!("port{index}.wav"), trim_start_sec:0., gain_db:0., fade_in_ms:0., fade_out_ms:0., source_window:None,
                    }) } });
        }
        state.tracks = vec![instrument,bus];
        let plan = compile_with_vst3(&state, 1, &HashMap::new(), Some(&Vst3CompileContext::default())).unwrap();
        assert!(plan.nodes.iter().all(|n| !matches!(n.kind, CompiledNodeKind::Vst3Instrument { .. })));
        assert_eq!(plan.audio_clips.len(), 2);
        assert_eq!(plan.track_metas.len(), 2);
        assert_eq!(plan.track_metas[0].aux_outputs[0].0, 3);
        let bus_input = plan.nodes.iter().find(|n| n.track_id == Some(state.tracks[1].id) && matches!(n.kind, CompiledNodeKind::MixBus)).unwrap();
        assert!(bus_input.inputs.iter().any(|edge| edge.source_buffer_idx == plan.track_metas[0].aux_outputs[0].1));
    }

    #[test]
    fn compiled_automation_holds_endpoints_and_interpolates() {
        use humhum_schema::automation::AutomationInterpolation::Linear;
        let curve = AutomationCurve { points: vec![(100, -12.0, Linear), (200, 0.0, Linear)] };
        assert_eq!(curve.value_at(0, -30.0), -12.0);
        assert_eq!(curve.value_at(150, -30.0), -6.0);
        assert_eq!(curve.value_at(500, -30.0), 0.0);
    }

    #[test]
    fn vst3_automation_lowering_emits_distinct_offsets_and_handles_tempo_and_hold() {
        use humhum_schema::automation::{AutomationInterpolation::{Hold, Linear}, AutomationPoint};
        let tempo = CompiledTempoMap::build(48_000, &[
            TempoPoint { beat: 0.0, bpm: 120.0 }, TempoPoint { beat: 1.0, bpm: 60.0 },
        ]).unwrap();
        let curve = AutomationCurve::compile(&[
            AutomationPoint { beat: 0.0, value: 0.0, interpolation: Linear },
            AutomationPoint { beat: 2.0, value: 1.0, interpolation: Hold },
            AutomationPoint { beat: 2.001, value: 0.0, interpolation: Linear },
        ], &tempo, 0);
        assert_eq!(curve.value_at(24_000, 0.0), 0.5);
        assert_eq!(curve.value_at(48_000, 0.0), 0.75);
        let events = |start, frames| {
            let mut points = Vec::new();
            assert!(curve.block_points(start, frames, |offset, value| { points.push((offset, value)); true }));
            points
        };
        let transition = events(72_000, 128);
        assert_eq!(transition, [(0, 1.0), (47, 1.0), (48, 0.0)]);
        assert_eq!(events(75_000, 128), [(0, 0.0)]);
        let around_tempo = events(23_960, 128);
        assert_eq!(around_tempo[1], (40, 0.5));
        assert_eq!(around_tempo.last().unwrap().0, 127);
    }

    #[test]
    fn tempo_map_multi_segment_roundtrip() {
        let map = CompiledTempoMap::build(
            48_000,
            &[
                TempoPoint { beat: 0.0, bpm: 120.0 },
                TempoPoint { beat: 4.0, bpm: 60.0 },
            ],
        )
        .unwrap();
        // First 4 beats at 120 BPM = 2.0 sec; next 2 beats at 60 BPM = 2.0 sec -> 4.0 sec total
        assert!((map.beat_to_seconds(6.0) - 4.0).abs() < 1e-9);
        assert!((map.seconds_to_beat(4.0) - 6.0).abs() < 1e-9);
        let samp = map.beat_to_sample(6.0);
        assert_eq!(samp, 192_000);
        assert!((map.sample_to_beat(samp) - 6.0).abs() < 1e-6);
    }

    #[test]
    fn generated_bass_has_stable_unique_ids_across_recompilation_and_transposition() {
        let mut state = humhum_state::create_demo_project();
        state.tracks[2].clips.clear();
        let ids = |state: &ProjectState| {
            constraints::resolve_track_notes(state)[&state.tracks[2].id]
                .iter().map(|(_, note)| note.id).collect::<Vec<_>>()
        };
        let first = ids(&state);
        assert!(!first.is_empty());
        assert_eq!(first.len(), first.iter().collect::<std::collections::HashSet<_>>().len());
        assert_eq!(first, ids(&state));
        state.global.chord_track[0].root_pitch_class = 2;
        assert_eq!(first, ids(&state));
    }

    #[test]
    fn trims_symbolic_notes_to_clip_and_omits_muted_clips() {
        let mut state = ProjectState::new("Clip bounds");
        state.tracks.push(Track {
            id: TrackId::new(),
            input: None,
            name: "Keys".into(),
            color: "#10b981".into(),
            color_mode: None,
            kind: TrackKind::Instrument,
            source: SoundSource::NativeSynth(NativeSynthConfig::default()),
            profile_id: None,
            mixer: Default::default(),
            sends: vec![],
            dsp_chain: vec![],
            clips: vec![Clip {
                id: ClipId::new(),
                name: "Long note".into(),
                start_beat: 0.0,
                duration_beats: 1.0,
                muted: false,
                content: ClipContent::Symbolic(SymbolicClip {
                    drummer: None,
                    midi_events: Vec::new(),
                    vocal: None,
                    notes: vec![SemanticNote {
                        channel: 1,
                        id: NoteId::new(),
                        pitch: 60,
                        start_beat: 0.0,
                        duration_beats: 8.0,
                        velocity: 0.8,
                        articulation: Articulation::Normal,
                        humanize_offset_ms: 0.0,
                        performance: None,
                    }],
                    expression_lanes: vec![],
                }),
            }],
        });
        let resolved = constraints::resolve_track_notes(&state);
        assert_eq!(resolved[&state.tracks[0].id][0].1.duration_beats, 1.0);
        state.tracks[0].clips[0].muted = true;
        let plan = compile(&state, 1, &HashMap::new()).unwrap();
        assert!(plan.track_schedules[0].events.is_empty());
    }

    #[test]
    fn profile_toml_deserializes_and_lowers_keyswitch_and_gate() {
        let toml_str = include_str!("../../../resources/profiles/native_keys.toml");
        let profile: InstrumentProfile = toml::from_str(toml_str).unwrap();
        assert_eq!(profile.id, "native_keys");

        let mut profiles = HashMap::new();
        profiles.insert(profile.id.clone(), profile);

        let mut state = ProjectState::new("Articulation Lowering");
        let track_id = TrackId::new();
        state.tracks.push(Track {
            id: track_id,
            input: None,
            name: "Keys".into(),
            color: "#10b981".into(),
            color_mode: None,
            kind: TrackKind::Instrument,
            source: SoundSource::NativeSynth(NativeSynthConfig::default()),
            profile_id: Some("native_keys".into()),
            mixer: Default::default(),
            sends: Vec::new(),
            dsp_chain: Vec::new(),
            clips: vec![Clip {
                id: ClipId::new(),
                name: "Stacc".into(),
                start_beat: 1.0,
                duration_beats: 4.0,
                muted: false,
                content: ClipContent::Symbolic(SymbolicClip {
                    drummer: None,
                    midi_events: Vec::new(),
                    vocal: None,
                    notes: vec![SemanticNote {
                        channel: 1,
                        id: NoteId::new(),
                        pitch: 64,
                        start_beat: 0.0,
                        duration_beats: 1.0,
                        velocity: 0.8,
                        articulation: Articulation::Staccato,
                        humanize_offset_ms: 0.0,
                        performance: None,
                    }],
                    expression_lanes: Vec::new(),
                }),
            }],
        });

        let plan = compile(&state, 1, &profiles).unwrap();
        let events = &plan.track_schedules[0].events;
        assert!(events.iter().any(|e| matches!(
            e.kind,
            RawMidiKind::Keyswitch { note: 25, on: true }
        )));
        let on_sample = events
            .iter()
            .find_map(|e| match e.kind {
                RawMidiKind::NoteOn { pitch: 64, .. } => Some(e.sample_offset),
                _ => None,
            })
            .unwrap();
        let off_sample = events
            .iter()
            .find_map(|e| match e.kind {
                RawMidiKind::NoteOff { pitch: 64 } => Some(e.sample_offset),
                _ => None,
            })
            .unwrap();
        // Staccato gate_scale = 0.40 -> 0.4 beats at 120 BPM = 0.2s = 9600 samples
        assert_eq!(off_sample - on_sample, 9_600);
    }

    #[test]
    fn pdc_inserts_exact_compensation_for_parallel_limiter_branch() {
        let mut state = ProjectState::new("PDC Test");
        state.master.dsp_chain.clear();

        let track_a = TrackId::new();
        let track_b = TrackId::new();
        state.tracks.push(Track {
            id: track_a,
            input: None,
            name: "Track A (Limiter 64)".into(),
            color: "#10b981".into(),
            color_mode: None,
            kind: TrackKind::Instrument,
            source: SoundSource::NativeSynth(NativeSynthConfig::from_preset(
                NativeSynthPreset::ElectricPiano,
            )),
            profile_id: None,
            mixer: Default::default(),
            sends: Vec::new(),
            dsp_chain: vec![DspSlot {
                id: DspNodeId::new(),
                enabled: true,
                kind: DspKind::Limiter(LimiterParams {
                    ceiling_db: -1.0,
                    release_ms: 50.0,
                    lookahead_samples: 64,
                }),
            }],
            clips: Vec::new(),
        });
        state.tracks.push(Track {
            id: track_b,
            input: None,
            name: "Track B (Zero Latency)".into(),
            color: "#3b82f6".into(),
            color_mode: None,
            kind: TrackKind::Instrument,
            source: SoundSource::NativeSynth(NativeSynthConfig::from_preset(
                NativeSynthPreset::PluckBass,
            )),
            profile_id: None,
            mixer: Default::default(),
            sends: Vec::new(),
            dsp_chain: Vec::new(),
            clips: Vec::new(),
        });

        let plan = compile(&state, 1, &HashMap::new()).unwrap();
        assert_eq!(plan.pdc_report.total_latency_samples, 64);
        assert_eq!(plan.pdc_report.inserted_delay_nodes.len(), 1);
        assert_eq!(plan.pdc_report.inserted_delay_nodes[0].delay_samples, 64);
        let recompiled = compile(&state, 2, &HashMap::new()).unwrap();
        assert_eq!(plan.pdc_report, recompiled.pdc_report);
    }

    #[test]
    fn demo_project_compiles_deterministically() {
        let demo = humhum_state::create_demo_project();
        let p1 = compile(&demo, 1, &HashMap::new()).unwrap();
        let p2 = compile(&demo, 1, &HashMap::new()).unwrap();
        assert_eq!(p1, p2);
        assert_eq!(p1.pdc_report.total_latency_samples, 64);
    }

    #[test]
    fn register_avoidance_separates_colliding_pitches() {
        let mut state = ProjectState::new("Register Avoidance");
        let melody_id = TrackId::new();
        let pad_id = TrackId::new();
        state.tracks.push(Track {
            id: melody_id,
            input: None,
            name: "Melody".into(),
            color: "#10b981".into(),
            color_mode: None,
            kind: TrackKind::Instrument,
            source: SoundSource::NativeSynth(NativeSynthConfig::default()),
            profile_id: None,
            mixer: Default::default(),
            sends: Vec::new(),
            dsp_chain: Vec::new(),
            clips: vec![Clip {
                id: ClipId::new(),
                name: "Mel".into(),
                start_beat: 0.0,
                duration_beats: 4.0,
                muted: false,
                content: ClipContent::Symbolic(SymbolicClip {
                    drummer: None,
                    midi_events: Vec::new(),
                    vocal: None,
                    notes: vec![SemanticNote {
                        channel: 1,
                        id: NoteId::new(),
                        pitch: 64,
                        start_beat: 0.0,
                        duration_beats: 2.0,
                        velocity: 0.8,
                        articulation: Articulation::Normal,
                        humanize_offset_ms: 0.0,
                        performance: None,
                    }],
                    expression_lanes: Vec::new(),
                }),
            }],
        });
        state.tracks.push(Track {
            id: pad_id,
            input: None,
            name: "Pad".into(),
            color: "#6366f1".into(),
            color_mode: None,
            kind: TrackKind::Instrument,
            source: SoundSource::NativeSynth(NativeSynthConfig::default()),
            profile_id: None,
            mixer: Default::default(),
            sends: Vec::new(),
            dsp_chain: Vec::new(),
            clips: vec![Clip {
                id: ClipId::new(),
                name: "Pad".into(),
                start_beat: 0.0,
                duration_beats: 4.0,
                muted: false,
                content: ClipContent::Symbolic(SymbolicClip {
                    drummer: None,
                    midi_events: Vec::new(),
                    vocal: None,
                    notes: vec![SemanticNote {
                        channel: 1,
                        id: NoteId::new(),
                        pitch: 64,
                        start_beat: 0.0,
                        duration_beats: 2.0,
                        velocity: 0.6,
                        articulation: Articulation::Legato,
                        humanize_offset_ms: 0.0,
                        performance: None,
                    }],
                    expression_lanes: Vec::new(),
                }),
            }],
        });
        state.constraints.push(CrossTrackConstraint::RegisterAvoidance {
            id: ConstraintId::new(),
            target_track_id: pad_id,
            reference_track_id: melody_id,
            min_semitone_gap: 7,
        });

        let plan = compile(&state, 1, &HashMap::new()).unwrap();
        let pad_sched = plan
            .track_schedules
            .iter()
            .find(|s| s.track_id == pad_id)
            .unwrap();
        let shifted_pitch = pad_sched
            .events
            .iter()
            .find_map(|e| match e.kind {
                RawMidiKind::NoteOn { pitch, .. } => Some(pitch),
                _ => None,
            })
            .unwrap();
        assert!((i16::from(shifted_pitch) - 64).abs() >= 7);
    }

    #[test]
    fn vst3_instrument_and_effect_pdc_compensation() {
        let mut state = ProjectState::new("VST3 PDC Test");
        state.master.dsp_chain.clear();

        let inst_id = PluginInstanceId::new();
        let fx_id = PluginInstanceId::new();
        let track_vst = TrackId::new();
        let track_dry = TrackId::new();

        state.tracks.push(Track {
            id: track_vst,
            input: None,
            name: "VST Track".into(),
            color: "#10b981".into(),
            color_mode: None,
            kind: TrackKind::Instrument,
            source: SoundSource::ExternalVst3(Vst3PluginConfig {
                instance_id: inst_id,
                plugin_id: "test-inst".into(),
                class_id: None,
                installation_id:"fixture".into(),plugin_path:String::new(),
                plugin_name: "TestInst".into(),
                vendor: "Test".into(),
                is_instrument: true,
                reported_latency_samples: 0,
                state_blob: None,
                instrument_selection: None,
            }),
            profile_id: None,
            mixer: Default::default(),
            sends: Vec::new(),
            dsp_chain: vec![DspSlot {
                id: DspNodeId::new(),
                enabled: true,
                kind: DspKind::ExternalVst3(Vst3PluginConfig {
                    instance_id: fx_id,
                    plugin_id: "test-eq".into(),
                    class_id: None,
                    installation_id:"fixture".into(),plugin_path:String::new(),
                    plugin_name: "TestEQ".into(),
                    vendor: "Test".into(),
                    is_instrument: false,
                    reported_latency_samples: 64,
                    state_blob: None,
                    instrument_selection: None,
                }),
            }],
            clips: Vec::new(),
        });
        state.tracks.push(Track {
            id: track_dry,
            input: None,
            name: "Dry Track".into(),
            color: "#3b82f6".into(),
            color_mode: None,
            kind: TrackKind::Instrument,
            source: SoundSource::NativeSynth(NativeSynthConfig::default()),
            profile_id: None,
            mixer: Default::default(),
            sends: Vec::new(),
            dsp_chain: Vec::new(),
            clips: Vec::new(),
        });

        let mut ctx = Vst3CompileContext::default();
        ctx.slots.insert(inst_id, (0, 128));
        ctx.slots.insert(fx_id, (1, 256));

        let plan = compile_with_vst3(&state, 1, &HashMap::new(), Some(&ctx)).unwrap();
        assert_eq!(plan.pdc_report.total_latency_samples, 384);
        assert_eq!(plan.pdc_report.inserted_delay_nodes.len(), 1);
        assert_eq!(plan.pdc_report.inserted_delay_nodes[0].delay_samples, 384);
        assert!(plan.nodes.iter().any(|n| matches!(
            n.kind,
            CompiledNodeKind::Vst3Instrument {
                slot_idx: Some(0),
                latency_samples: 128,
                ..
            }
        )));
        assert!(plan.nodes.iter().any(|n| matches!(
            n.kind,
            CompiledNodeKind::Vst3Effect {
                slot_idx: Some(1),
                latency_samples: 256,
                ..
            }
        )));

        ctx.skipped.extend([inst_id, fx_id]);
        let skipped = compile_with_vst3(&state, 1, &HashMap::new(), Some(&ctx)).unwrap();
        assert_eq!(skipped.pdc_report.total_latency_samples, 0);
        assert!(!skipped.nodes.iter().any(|node| matches!(node.kind,
            CompiledNodeKind::Vst3Instrument { .. } | CompiledNodeKind::Vst3Effect { .. })));
        assert_eq!(state.tracks[0].dsp_chain.len(), 1);
    }

    #[test]
    fn independent_cue_and_sidechain_are_compiled_on_their_native_buses() {
        use humhum_schema::routing::{AudioRoute, Vst3Bus, Vst3Buses};
        let mut state = humhum_state::create_demo_project();
        let source = state.tracks[0].id;
        let instrument = state.tracks[1].id;
        let mut target = state.tracks[0].clone();
        target.id = TrackId::new(); target.kind = TrackKind::Bus; target.source = SoundSource::None;
        target.clips.clear(); target.dsp_chain.clear(); target.sends.clear();
        let bus = target.id; state.tracks.push(target);
        let instance = PluginInstanceId::new();
        state.tracks[1].source = SoundSource::ExternalVst3(Vst3PluginConfig {
            instance_id: instance, plugin_id: "fixture".into(), class_id: None, installation_id:"fixture".into(),plugin_path:String::new(),
            plugin_name: "fixture".into(), vendor: "test".into(), is_instrument: true, reported_latency_samples: 0,
            state_blob: None, instrument_selection: None,
        });
        state.audio_routes = vec![
            AudioRoute::Sidechain { source_track: source, instance_id: instance, bus_index: 1, pre_fader: true, gain_db: -6.0 },
            AudioRoute::PluginOutput { instance_id: instance, bus_index: 2, target_bus: bus },
            AudioRoute::Cue { source_track: source, output_pair: 2, pre_fader: true, gain_db: 0.0 },
        ];
        let mut ctx = Vst3CompileContext::default();
        ctx.slots.insert(instance, (0, 12));
        let port = |index| Vst3Bus { index, name: "fixture".into(), channels: 2, enabled: true };
        ctx.buses.insert(instance, Vst3Buses { inputs: vec![port(1)], outputs: vec![port(2)] });
        let plan = compile_with_vst3(&state, 1, &HashMap::new(), Some(&ctx)).unwrap();
        let plugin = plan.nodes.iter().find(|n| matches!(n.kind, CompiledNodeKind::Vst3Instrument{..})).unwrap();
        let meta = plan.track_metas.iter().find(|t| t.track_id == instrument).unwrap();
        assert_eq!(meta.aux_outputs[0], plan.plugin_output_buffers[&instance][0]);
        assert_eq!(meta.aux_outputs[0].0, 2);
        assert!(plugin.inputs.iter().any(|edge| edge.input_bus == 1));
        assert_ne!(plan.cue_outputs[0].1, plan.master_output_buffer_idx);
        assert_eq!(plan.cue_outputs[0].0, 2);
        assert_eq!(plan, compile_with_vst3(&state, 1, &HashMap::new(), Some(&ctx)).unwrap());
        ctx.buses.get_mut(&instance).unwrap().outputs[0].enabled = false;
        assert!(compile_with_vst3(&state, 1, &HashMap::new(), Some(&ctx)).is_err());

        // While hydrating or dormant (`deferred`), the plugin keeps its persisted latency placeholder
        // without failing compilation before live bus descriptors are queried.
        let mut deferred_ctx = Vst3CompileContext::default();
        deferred_ctx.deferred.insert(instance);
        let deferred_plan =
            compile_with_vst3(&state, 1, &HashMap::new(), Some(&deferred_ctx)).unwrap();
        assert!(deferred_plan.nodes.iter().any(|n| matches!(
            n.kind,
            CompiledNodeKind::Vst3Instrument {
                instance_id: id,
                slot_idx: None,
                ..
            } if id == instance
        )));
    }

    #[test]
    fn controller_events_keep_exact_tick_and_channel() {
        use humhum_schema::project::{MidiChannelEvent, MidiChannelMessage};
        let mut state = humhum_state::create_demo_project();
        let track = &mut state.tracks[0];
        let clip = &mut track.clips[0];
        clip.start_beat = 2.;
        let ClipContent::Symbolic(clip) = &mut clip.content else { panic!("demo MIDI") };
        clip.midi_events.push(MidiChannelEvent {
            beat: 0.25, channel: 7, message: MidiChannelMessage::ControlChange { cc: 64, value: 127 },
        });
        for message in [MidiChannelMessage::PolyPressure { key: 62, value: 70 }, MidiChannelMessage::ProgramChange { program: 21 },
            MidiChannelMessage::ChannelPressure { value: 54 }] {
            clip.midi_events.push(MidiChannelEvent { beat: 0.25, channel: 7, message });
        }
        let plan = compile(&state, 1, &HashMap::new()).unwrap();
        let at = plan.tempo_map.beat_to_sample(2.25);
        for kind in [RawMidiKind::PolyPressure { key: 62, value: 70 }, RawMidiKind::ProgramChange { program: 21 },
            RawMidiKind::ChannelPressure { value: 54 }] {
            assert!(plan.track_schedules[0].events.iter().any(|e| e.channel==7 && e.sample_offset==at && e.kind==kind));
        }
        assert!(plan.track_schedules[0].events.iter().any(|event|
            event.sample_offset == at && event.channel == 7 &&
            event.kind == RawMidiKind::ControlChange { cc: 64, value: 127 }));
    }

    #[test]
    fn pitch_bend_expression_lowers_to_14bit_center_and_extremes() {
        let mut state = ProjectState::new("PitchBend Test");
        let track_id = TrackId::new();
        state.tracks.push(Track {
            id: track_id,
            input: None,
            name: "Lead".into(),
            color: "#10b981".into(),
            color_mode: None,
            kind: TrackKind::Instrument,
            source: SoundSource::NativeSynth(NativeSynthConfig::default()),
            profile_id: None,
            mixer: Default::default(),
            sends: Vec::new(),
            dsp_chain: Vec::new(),
            clips: vec![Clip {
                id: ClipId::new(),
                name: "Bend".into(),
                start_beat: 0.0,
                duration_beats: 2.0,
                muted: false,
                content: ClipContent::Symbolic(SymbolicClip {
                    drummer: None,
                    midi_events: Vec::new(),
                    vocal: None,
                    notes: Vec::new(),
                    expression_lanes: vec![ExpressionLane {
                        kind: ExpressionKind::PitchBend,
                        points: vec![
                            ExpressionPoint {
                                beat: 0.0,
                                value: 0.5,
                            },
                            ExpressionPoint {
                                beat: 1.0,
                                value: 1.0,
                            },
                            ExpressionPoint {
                                beat: 2.0,
                                value: 0.0,
                            },
                        ],
                    }],
                }),
            }],
        });

        let plan = compile(&state, 1, &HashMap::new()).unwrap();
        let bends: Vec<u16> = plan.track_schedules[0]
            .events
            .iter()
            .filter_map(|e| match e.kind {
                RawMidiKind::PitchBend { value } => Some(value),
                _ => None,
            })
            .collect();
        assert!(bends.contains(&8192));
        assert!(bends.contains(&16383));
        assert!(bends.contains(&0));
    }

    #[test]
    fn playback_end_adds_meter_aligned_tail_or_uses_explicit_project_end_without_altering_total_samples() {
        // 1. Empty 4/4 project -> 32 beats (8 bars)
        let empty = ProjectState::new("Empty");
        let empty_plan = compile(&empty, 1, &HashMap::new()).unwrap();
        assert_eq!(empty_plan.playback_end_beats, 32.0);
        assert_eq!(empty_plan.total_beats, 16.0);

        // 2. Empty 2/4 project -> 32 beats (16 bars)
        let mut empty_2_4 = ProjectState::new("Empty 2/4");
        empty_2_4.global.time_signatures = vec![TimeSignaturePoint { beat: 0.0, numerator: 2, denominator: 4 }];
        let plan_2_4 = compile(&empty_2_4, 1, &HashMap::new()).unwrap();
        assert_eq!(plan_2_4.playback_end_beats, 32.0);

        // 3. 4/4 project with content ending at beat 17 -> rounds to bar end 20 + 8 = 28, total_beats unchanged
        let mut four_four = ProjectState::new("4/4 Content");
        four_four.tracks.push(Track {
            id: TrackId::new(),
            input: None,
            name: "Keys".into(),
            color: "#10b981".into(),
            color_mode: None,
            kind: TrackKind::Instrument,
            source: SoundSource::NativeSynth(NativeSynthConfig::default()),
            profile_id: None,
            mixer: Default::default(),
            sends: Vec::new(),
            dsp_chain: Vec::new(),
            clips: vec![Clip {
                id: ClipId::new(),
                name: "Part".into(),
                start_beat: 0.0,
                duration_beats: 17.0,
                muted: false,
                content: ClipContent::Symbolic(SymbolicClip {
                    drummer: None,
                    midi_events: Vec::new(),
                    vocal: None,
                    notes: Vec::new(),
                    expression_lanes: Vec::new(),
                }),
            }],
        });
        let p4 = compile(&four_four, 1, &HashMap::new()).unwrap();
        assert_eq!(p4.total_beats, 17.0);
        assert_eq!(p4.playback_end_beats, 28.0);
        assert_eq!(p4.playback_end_samples, p4.tempo_map.beat_to_sample(28.0));

        // 4. 2/4 project with content ending at beat 17 -> rounds to 18 + 4*2 = 26
        four_four.global.time_signatures = vec![TimeSignaturePoint { beat: 0.0, numerator: 2, denominator: 4 }];
        let p2 = compile(&four_four, 1, &HashMap::new()).unwrap();
        assert_eq!(p2.total_beats, 17.0);
        assert_eq!(p2.playback_end_beats, 26.0);

        // 5. Explicit project_end_beat overrides auto calculation while leaving total_samples unchanged
        four_four.global.project_end_beat = Some(48.0);
        let p_explicit = compile(&four_four, 1, &HashMap::new()).unwrap();
        assert_eq!(p_explicit.total_beats, 17.0);
        assert_eq!(p_explicit.total_samples, p4.total_samples);
        assert_eq!(p_explicit.playback_end_beats, 48.0);
        assert_eq!(p_explicit.playback_end_samples, p_explicit.tempo_map.beat_to_sample(48.0));
    }
}
