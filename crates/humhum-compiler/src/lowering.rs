use crate::plan::{CompiledAudioClip, RawMidiKind, SampleMidiEvent, TrackMidiSchedule};
use crate::tempo::CompiledTempoMap;
use humhum_schema::{
    Articulation, ArticulationRule, ClipContent, ExpressionKind, InstrumentProfile, ProjectState,
    SemanticNote, TrackId, default_profile,
};
use std::collections::HashMap;

const EXPRESSION_STEP_SAMPLES: u64 = 64;

struct PlayedNote<'a> {
    note: &'a SemanticNote,
    on: u64,
    off: u64,
    velocity: f32,
    rule: Option<&'a ArticulationRule>,
    articulation: Articulation,
}

fn ms_to_samples(ms: f32, sample_rate: f64) -> u64 {
    (f64::from(ms) * sample_rate / 1000.0).round() as u64
}

fn prepare_notes<'a>(
    notes: &'a [(f64, SemanticNote)],
    tempo: &CompiledTempoMap,
    profile: &'a InstrumentProfile,
    sample_rate: f64,
) -> Vec<PlayedNote<'a>> {
    let mut ordered: Vec<_> = notes
        .iter()
        .map(|(_, note)| {
            let offset = (f64::from(note.humanize_offset_ms) / 1000.0 * sample_rate).round() as i64;
            let on = tempo
                .beat_to_sample(note.start_beat)
                .saturating_add_signed(offset);
            (note, on, offset)
        })
        .collect();
    ordered.sort_by_key(|(_, on, _)| *on);
    let normal = profile.articulations.get(&Articulation::Normal);
    let default = profile.articulations.get(&profile.default_articulation);
    let mut played: Vec<PlayedNote<'a>> = Vec::with_capacity(ordered.len());
    let mut previous = HashMap::new();
    for (note, on, offset) in ordered {
        let candidate = profile.articulations.get(&note.articulation).or(default);
        let transition = candidate.and_then(|rule| rule.transition);
        let source = transition.and_then(|transition| {
            let performance = note.performance.as_ref()?;
            let index: usize = *previous.get(&performance.transition_from?)?;
            let source = &played[index];
            let interval = source.note.pitch.abs_diff(note.pitch);
            let valid_direction = match note.articulation {
                Articulation::HammerOn => source.note.pitch < note.pitch,
                Articulation::PullOff => source.note.pitch > note.pitch,
                _ => interval != 0,
            };
            let source_string = source.note.performance.as_ref().and_then(|p| p.string);
            let different_strings = source_string
                .zip(performance.string)
                .is_some_and(|(a, b)| a != b);
            (source.on < on
                && valid_direction
                && transition
                    .max_interval_semitones
                    .is_none_or(|max| interval <= max)
                && !(transition.same_string && different_strings))
                .then_some((index, transition))
        });
        let (rule, articulation) = if transition.is_some() && source.is_none() {
            (normal, Articulation::Normal)
        } else {
            (candidate, note.articulation)
        };
        let gate = rule.map_or(1.0, |r| r.gate_scale.max(0.05));
        let end = note.start_beat + note.duration_beats * f64::from(gate);
        let off = tempo
            .beat_to_sample(end)
            .saturating_add_signed(offset)
            .max(on.saturating_add(1));
        let mut velocity = note.velocity * rule.map_or(1.0, |r| r.velocity_scale);
        if let Some((index, transition)) = source {
            let overlap = ms_to_samples(transition.overlap_ms, sample_rate).max(1);
            let predecessor = &mut played[index];
            predecessor.off = predecessor.off.max(on.saturating_add(overlap).min(off));
            if let Some(ratio) = transition.softer_than_source {
                velocity = velocity.min(predecessor.velocity * ratio);
            }
        }
        previous.insert(note.id, played.len());
        played.push(PlayedNote {
            note,
            on,
            off,
            velocity: velocity.clamp(0.01, 1.0),
            articulation,
            rule,
        });
    }
    played
}

fn push_keyswitch(events: &mut Vec<SampleMidiEvent>, channel: u8, note: u8, on: u64, off: u64) {
    for (sample_offset, on) in [(on, true), (off, false)] {
        events.push(SampleMidiEvent {
            channel,
            sample_offset,
            kind: RawMidiKind::Keyswitch { note, on },
        });
    }
}

fn event_priority(kind: RawMidiKind) -> u8 {
    match kind {
        // Apply same-tick damper changes before releasing keys.
        RawMidiKind::ControlChange { cc: 64, .. } => 0,
        RawMidiKind::NoteOff { .. } => 1,
        RawMidiKind::Keyswitch { .. } => 1,
        RawMidiKind::ControlChange { .. } | RawMidiKind::PitchBend { .. } |
        RawMidiKind::PolyPressure { .. } | RawMidiKind::ProgramChange { .. } | RawMidiKind::ChannelPressure { .. } => 2,
        // Stable sorting must keep each hint immediately adjacent to its own
        // note, including chords with different articulations on one channel.
        RawMidiKind::SynthVoiceHint { .. } | RawMidiKind::NoteOn { .. } => 3,
    }
}

pub fn lower_midi_schedules(
    state: &ProjectState,
    tempo_map: &CompiledTempoMap,
    profiles: &HashMap<String, InstrumentProfile>,
    resolved_notes: &HashMap<TrackId, Vec<(f64, SemanticNote)>>,
) -> Vec<TrackMidiSchedule> {
    let fallback = default_profile();
    let unmapped = InstrumentProfile {
        id: humhum_schema::vst3_adapter::UNMAPPED_VST3_PROFILE_ID.into(),
        name: "Unmapped VST3 MIDI".into(),
        default_articulation: Default::default(),
        articulations: Default::default(),
        expression_cc_map: Default::default(),
    };
    let sr = f64::from(state.global.sample_rate);
    let pre_roll_samples = (0.001 * sr).round() as u64; // 1 ms keyswitch pre-roll

    let mut schedules = Vec::with_capacity(state.tracks.len());

    for track in &state.tracks {
        let profile = match track.profile_id.as_deref() {
            Some(humhum_schema::vst3_adapter::UNMAPPED_VST3_PROFILE_ID) => &unmapped,
            Some(id) => profiles.get(id).unwrap_or(&fallback),
            None => &fallback,
        };

        let mut events: Vec<SampleMidiEvent> = Vec::new();

        if let Some(notes) = resolved_notes.get(&track.id) {
            let mut switch_intervals: Vec<(u8, u8, u64, u64)> = Vec::new();
            for PlayedNote {
                note,
                articulation,
                on,
                off,
                velocity,
                rule,
            } in prepare_notes(notes, tempo_map, profile, sr)
            {
                if let Some(r) = rule {
                    let lead = r
                        .keyswitch_timing
                        .map_or(pre_roll_samples, |t| ms_to_samples(t.lead_ms, sr));
                    let switch_on = on.saturating_sub(lead);
                    if let Some(key) = r.keyswitch_note {
                        if let Some(timing) = r.keyswitch_timing {
                            switch_intervals.push((
                                note.channel, key,
                                switch_on,
                                on.saturating_add(ms_to_samples(timing.hold_ms, sr)),
                            ));
                        } else {
                            push_keyswitch(&mut events, note.channel, key, switch_on, on);
                        }
                    }
                    for &(cc, value) in &r.cc_overrides {
                        events.push(SampleMidiEvent {
                            channel: note.channel,
                            sample_offset: switch_on,
                            kind: RawMidiKind::ControlChange { cc, value },
                        });
                    }
                }

                events.push(SampleMidiEvent {
                    channel: note.channel,
                    sample_offset: on,
                    kind: RawMidiKind::SynthVoiceHint {
                        id: note.id,
                        articulation,
                        string: note.performance.as_ref().and_then(|p| p.string),
                        fret: note.performance.as_ref().and_then(|p| p.fret),
                        transition_from: note.performance.as_ref().and_then(|p| p.transition_from),
                        attack_scale: rule.map_or(1.0, |r| r.attack_scale.max(0.05)),
                        brightness_offset: rule.map_or(0.0, |r| r.brightness_offset),
                    },
                });
                events.push(SampleMidiEvent {
                    channel: note.channel,
                    sample_offset: on,
                    kind: RawMidiKind::NoteOn {
                        pitch: note.pitch,
                        velocity,
                    },
                });
                events.push(SampleMidiEvent {
                    channel: note.channel,
                    sample_offset: off,
                    kind: RawMidiKind::NoteOff { pitch: note.pitch },
                });
            }
            switch_intervals.sort_unstable();
            let mut intervals = switch_intervals.into_iter().peekable();
            while let Some((channel, key, on, mut off)) = intervals.next() {
                // Releasing an overlapping instance of a held switch would cut the modifier early.
                while let Some((_, _, _, end)) =
                    intervals.next_if(|&(ch, next, start, _)| ch == channel && next == key && start <= off)
                {
                    off = off.max(end);
                }
                push_keyswitch(&mut events, channel, key, on, off);
            }
        }

        // Lower expression lanes to sample-accurate CC or PitchBend events at 64-sample intervals.
        for clip in &track.clips {
            if !clip.muted
                && let ClipContent::Symbolic(sym) = &clip.content
            {
                for event in &sym.midi_events {
                    use humhum_schema::project::MidiChannelMessage;
                    if event.beat > clip.duration_beats { continue; }
                    let kind = match event.message {
                        MidiChannelMessage::ControlChange { cc, value } => RawMidiKind::ControlChange { cc, value },
                        MidiChannelMessage::PitchBend { value } => RawMidiKind::PitchBend { value },
                        MidiChannelMessage::PolyPressure { key, value } => RawMidiKind::PolyPressure { key, value },
                        MidiChannelMessage::ProgramChange { program } => RawMidiKind::ProgramChange { program },
                        MidiChannelMessage::ChannelPressure { value } => RawMidiKind::ChannelPressure { value },
                    };
                    events.push(SampleMidiEvent {
                        channel: event.channel,
                        sample_offset: tempo_map.beat_to_sample(clip.start_beat + event.beat),
                        kind,
                    });
                }
                for lane in &sym.expression_lanes {
                    if lane.points.is_empty() {
                        continue;
                    }
                    let start_sample = tempo_map.beat_to_sample(clip.start_beat);
                    let end_sample =
                        tempo_map.beat_to_sample(clip.start_beat + clip.duration_beats);

                    if lane.kind == ExpressionKind::PitchBend {
                        let mut last_pb_val: Option<u16> = None;
                        let mut s = start_sample;
                        while s <= end_sample {
                            let rel_beat = tempo_map.sample_to_beat(s) - clip.start_beat;
                            let val =
                                sample_expression_lane(&lane.points, rel_beat).clamp(0.0, 1.0);
                            let pb_val = if (val - 0.5).abs() < 1e-4 {
                                8192
                            } else {
                                (val * 16_383.0).round() as u16
                            };
                            if last_pb_val != Some(pb_val) {
                                events.push(SampleMidiEvent {
                                    channel: 1,
                                    sample_offset: s,
                                    kind: RawMidiKind::PitchBend { value: pb_val },
                                });
                                last_pb_val = Some(pb_val);
                            }
                            s = s.saturating_add(EXPRESSION_STEP_SAMPLES);
                        }
                        continue;
                    }

                    let cc = profile.expression_cc_map.get(&lane.kind).copied().or_else(|| {
                        (lane.kind == ExpressionKind::Expression
                            && matches!(track.source, humhum_schema::SoundSource::NativeSynth(_)))
                            .then_some(2)
                    });
                    let Some(cc) = cc else {
                        continue;
                    };
                    let mut last_cc_val: Option<u8> = None;
                    let mut s = start_sample;
                    while s <= end_sample {
                        let rel_beat = tempo_map.sample_to_beat(s) - clip.start_beat;
                        let val = sample_expression_lane(&lane.points, rel_beat);
                        let cc_val = (val.clamp(0.0, 1.0) * 127.0).round() as u8;
                        if last_cc_val != Some(cc_val) {
                            events.push(SampleMidiEvent {
                                channel: 1,
                                sample_offset: s,
                                kind: RawMidiKind::ControlChange { cc, value: cc_val },
                            });
                            last_cc_val = Some(cc_val);
                        }
                        s = s.saturating_add(EXPRESSION_STEP_SAMPLES);
                    }
                }
            }
        }

        events.sort_by(|a, b| {
            a.sample_offset
                .cmp(&b.sample_offset)
                .then_with(|| event_priority(a.kind).cmp(&event_priority(b.kind)))
        });

        schedules.push(TrackMidiSchedule {
            track_id: track.id,
            events,
        });
    }

    schedules
}

fn sample_expression_lane(points: &[humhum_schema::ExpressionPoint], rel_beat: f64) -> f32 {
    if points.is_empty() {
        return 0.5;
    }
    if rel_beat <= points[0].beat {
        return points[0].value;
    }
    let last = &points[points.len() - 1];
    if rel_beat >= last.beat {
        return last.value;
    }
    for win in points.windows(2) {
        let a = &win[0];
        let b = &win[1];
        if rel_beat >= a.beat && rel_beat <= b.beat {
            let span = (b.beat - a.beat).max(1e-9);
            let t = ((rel_beat - a.beat) / span) as f32;
            return a.value + (b.value - a.value) * t;
        }
    }
    last.value
}

fn compile_warp(w:&humhum_schema::creation::AudioWarp, path:&str, start:f64, tempo:&CompiledTempoMap) -> (crate::plan::CompiledWarp,u64) {
    let origin=start-w.offset_beats;
    let seconds=|beat:f64| if beat<0. {beat*60./tempo.segments[0].bpm} else {tempo.beat_to_seconds(beat)};
    let absolute_frame=|beat:f64| (seconds(beat)*f64::from(tempo.sample_rate)).round() as i64;
    let target=|beat:f64| absolute_frame(origin+beat).saturating_sub(absolute_frame(origin)).max(0) as u64;
    let mut points=Vec::new();
    for pair in w.anchors.windows(2) {
        let (a,b)=(pair[0],pair[1]);
        points.push((a.frame,target(a.beat)));
        for segment in &tempo.segments {
            let beat=segment.start_beat-origin;
            if beat>a.beat && beat<b.beat {
                let frame=(a.frame as f64 + (beat-a.beat)/(b.beat-a.beat)*(b.frame as f64-a.frame as f64)).round() as u64;
                points.push((frame,target(beat)));
            }
        }
    }
    if let Some(a)=w.anchors.last(){points.push((a.frame,target(a.beat)));}
    let key=format!("warp-v1/{}/{}/{}/{points:?}/{path}",tempo.sample_rate,w.source_rate,w.semitones.to_bits());
    (crate::plan::CompiledWarp{key,semitones:w.semitones,source_rate:w.source_rate,points},target(w.offset_beats))
}

pub fn lower_audio_clips(
    state: &ProjectState,
    tempo_map: &CompiledTempoMap,
) -> Vec<CompiledAudioClip> {
    let sr = f64::from(state.global.sample_rate);
    let mut clips = Vec::new();
    for port in &state.frozen_outputs {
        if let ClipContent::Audio(audio) = &port.clip.content {
            clips.push(CompiledAudioClip { warp:None, track_id:port.playback_id(), file_path:audio.file_path.clone(), start_sample:0,
                end_sample:(port.frames as f64 * sr / f64::from(port.sample_rate)).round() as u64,
                trim_start_samples:0, fade_in_elapsed_samples:0, fade_out_remaining_samples:0,
                gain_linear:1., fade_in_samples:0, fade_out_samples:0 });
        }
    }
    for track in &state.tracks {
        if state.fully_frozen(track) { continue; }
        for clip in &track.clips {
            if !clip.muted
                && let ClipContent::Audio(ac) = &clip.content
            {
                let start_sample = tempo_map.beat_to_sample(clip.start_beat);
                let end_sample = tempo_map.beat_to_sample(clip.start_beat + clip.duration_beats);
                // A cut uses the difference of the two grid boundaries. Rounding its
                // duration separately can duplicate or skip a sample at a fractional beat.
                let (trim_start_samples, fade_in_elapsed_samples, fade_out_remaining_samples) =
                    if let Some(window) = ac.source_window {
                        let start = tempo_map.beat_to_seconds(clip.start_beat);
                        let end = tempo_map.beat_to_seconds(clip.start_beat + clip.duration_beats);
                        let leading = ((start * sr).round() - ((start - window.leading_sec) * sr).round()) as u64;
                        let elapsed = window.fade_in_elapsed_sec.map_or(leading, |seconds|
                            ((start * sr).round() - ((start - seconds) * sr).round()) as u64);
                        let trailing = (((end + window.trailing_sec) * sr).round() - (end * sr).round()) as u64;
                        let trim = (window.original_trim_sec * sr).round() as u64;
                        (trim.saturating_add(leading), elapsed, trailing)
                    } else {
                        ((ac.trim_start_sec.max(0.0) * sr).round() as u64, 0, 0)
                    };
                let gain_linear = 10.0_f32.powf(ac.gain_db / 20.0);
                let fade_in_samples =
                    ((f64::from(ac.fade_in_ms.max(0.0)) / 1000.0) * sr).round() as u64;
                let fade_out_samples =
                    ((f64::from(ac.fade_out_ms.max(0.0)) / 1000.0) * sr).round() as u64;
                let prepared=ac.warp.as_ref().map(|w|compile_warp(w,&ac.file_path,clip.start_beat,tempo_map));
                let trim_start_samples=prepared.as_ref().map_or(trim_start_samples,|(_,trim)|*trim);
                clips.push(CompiledAudioClip {
                    warp:prepared.map(|(warp,_)|warp),
                    track_id: track.id,
                    file_path: ac.file_path.clone(),
                    start_sample,
                    end_sample,
                    trim_start_samples,
                    fade_in_elapsed_samples,
                    fade_out_remaining_samples,
                    gain_linear,
                    fade_in_samples,
                    fade_out_samples,
                });
            }
        }
    }
    clips
}

#[cfg(test)]
mod tests {
    use super::*;
    use humhum_schema::{Articulation, NoteId};

    #[test]
    fn simultaneous_notes_keep_their_own_hints() {
        let state = humhum_state::create_demo_project();
        let tempo =
            CompiledTempoMap::build(state.global.sample_rate, &state.global.tempo_map).unwrap();
        let notes = [Articulation::Staccato, Articulation::Legato]
            .into_iter()
            .enumerate()
            .map(|(i, articulation)| {
                (
                    0.,
                    SemanticNote {
                        id: NoteId::new(),
                        channel: 1,
                        pitch: 60 + i as u8,
                        start_beat: 0.,
                        duration_beats: 1.,
                        velocity: 0.7,
                        articulation,
                        humanize_offset_ms: 0.,
                        performance: None,
                    },
                )
            })
            .collect();
        let tracks = lower_midi_schedules(
            &state,
            &tempo,
            &HashMap::new(),
            &HashMap::from([(state.tracks[0].id, notes)]),
        );
        let pairs: Vec<_> = tracks[0]
            .events
            .windows(2)
            .filter_map(|w| match (w[0].kind, w[1].kind) {
                (
                    RawMidiKind::SynthVoiceHint { attack_scale, .. },
                    RawMidiKind::NoteOn { pitch, .. },
                ) => Some((pitch, attack_scale)),
                _ => None,
            })
            .collect();
        assert_eq!(pairs, [(60, 0.65), (61, 1.25)]);
    }

    #[test]
    fn linked_technique_extends_only_the_source_note_and_holds_its_modifier() {
        use humhum_schema::{
            ArticulationRule, KeyswitchTiming, NotePerformance, NoteTransitionRule,
        };

        let mut project = humhum_state::create_demo_project();
        let track = &mut project.tracks[0];
        let mut profile = default_profile();
        profile.articulations.insert(
            Articulation::HammerOn,
            ArticulationRule {
                keyswitch_note: Some(35),
                keyswitch_timing: Some(KeyswitchTiming {
                    lead_ms: 15.0,
                    hold_ms: 30.0,
                }),
                transition: Some(NoteTransitionRule {
                    overlap_ms: 25.0,
                    same_string: true,
                    max_interval_semitones: Some(3),
                    softer_than_source: Some(0.5),
                }),
                ..ArticulationRule::default()
            },
        );
        track.profile_id = Some(profile.id.clone());
        let track_id = track.id;
        let tempo =
            CompiledTempoMap::build(project.global.sample_rate, &project.global.tempo_map).unwrap();
        let source_id = NoteId::new();
        let note = |id, pitch, start_beat, articulation, performance| SemanticNote {
            channel: 1,
            id,
            pitch,
            start_beat,
            duration_beats: 0.25,
            velocity: 0.8,
            articulation,
            humanize_offset_ms: 0.0,
            performance,
        };
        let start = tempo.beat_to_sample(2.0);
        let ms = |value: u64| value * u64::from(project.global.sample_rate) / 1000;
        let notes = HashMap::from([(
            track_id,
            vec![
                (1.0, note(source_id, 60, 1.0, Articulation::Normal, None)),
                (
                    1.0,
                    note(NoteId::new(), 48, 1.0, Articulation::Normal, None),
                ),
                (
                    2.0,
                    note(
                        NoteId::new(),
                        62,
                        2.0,
                        Articulation::HammerOn,
                        Some(NotePerformance {
                            transition_from: Some(source_id),
                            ..Default::default()
                        }),
                    ),
                ),
            ],
        )]);
        let schedules = lower_midi_schedules(
            &project,
            &tempo,
            &HashMap::from([(profile.id.clone(), profile)]),
            &notes,
        );
        let events = &schedules[0].events;
        for (at, kind) in [
            (
                start - ms(15),
                RawMidiKind::Keyswitch { note: 35, on: true },
            ),
            (
                start + ms(30),
                RawMidiKind::Keyswitch {
                    note: 35,
                    on: false,
                },
            ),
            (start + ms(25), RawMidiKind::NoteOff { pitch: 60 }),
            (
                tempo.beat_to_sample(1.25),
                RawMidiKind::NoteOff { pitch: 48 },
            ),
            (
                start,
                RawMidiKind::NoteOn {
                    pitch: 62,
                    velocity: 0.4,
                },
            ),
        ] {
            assert!(
                events
                    .iter()
                    .any(|event| event.sample_offset == at && event.kind == kind),
                "{at}: {kind:?}"
            );
        }
    }

    #[test]
    fn unmapped_adapter_profile_does_not_emit_guessed_controller_events() {
        let mut project = humhum_state::create_demo_project();
        let track = &mut project.tracks[0];
        track.profile_id = Some(humhum_schema::vst3_adapter::UNMAPPED_VST3_PROFILE_ID.into());
        let track_id = track.id;
        let tempo =
            CompiledTempoMap::build(project.global.sample_rate, &project.global.tempo_map).unwrap();
        let notes = HashMap::from([(
            track_id,
            vec![(
                0.0,
                SemanticNote {
                    channel: 1,
                    id: NoteId::new(),
                    pitch: 60,
                    start_beat: 0.0,
                    duration_beats: 1.0,
                    velocity: 0.75,
                    articulation: Articulation::Legato,
                    humanize_offset_ms: 0.0,
                    performance: None,
                },
            )],
        )]);
        let schedules = lower_midi_schedules(&project, &tempo, &HashMap::new(), &notes);
        let events = &schedules
            .iter()
            .find(|entry| entry.track_id == track_id)
            .unwrap()
            .events;
        assert!(events.iter().any(|event| matches!(event.kind, RawMidiKind::NoteOn { pitch: 60, velocity } if velocity == 0.75)));
        assert!(events.iter().all(|event| !matches!(
            event.kind,
            RawMidiKind::Keyswitch { .. } | RawMidiKind::ControlChange { .. }
        )));
    }
}
