use crate::StateError;
use humhum_schema::{
    ClipContent, ProjectState,
    automation::{AutomationInterpolation, AutomationPoint},
    media::{CrossingNotes, InsertBars},
};

use humhum_schema::numeric::{automation, beat_sum};

fn shift_lane(
    points: &mut Vec<AutomationPoint>,
    at: f64,
    amount: f64,
    target: humhum_schema::automation::AutomationTarget,
) -> Result<(), StateError> {
    let index = points.partition_point(|p| p.beat < at);
    let anchor = if index > 0 && index < points.len() {
        let (a, b) = (points[index - 1], points[index]);
        let fraction = ((at - a.beat) / (b.beat - a.beat)) as f32;
        (a.interpolation == AutomationInterpolation::Linear).then_some(AutomationPoint {
            beat: at,
            value: a.value + fraction * (b.value - a.value),
            interpolation: AutomationInterpolation::Hold,
        })
    } else {
        None
    };
    for p in &mut points[index..] {
        p.beat = beat_sum(p.beat, amount);
    }
    if let Some(mut anchor) = anchor {
        anchor.value = automation(target, anchor.value).map_err(StateError::Validation)?;
        // Preserve both slopes instead of stretching the ramp over the inserted bars.
        if points[index].beat > beat_sum(at, amount) {
            points.insert(
                index,
                AutomationPoint {
                    beat: beat_sum(at, amount),
                    interpolation: AutomationInterpolation::Linear,
                    ..anchor
                },
            );
        }
        points.insert(index, anchor);
    }
    Ok(())
}

pub(crate) fn insert_bars(
    state: &mut ProjectState,
    edit: InsertBars,
) -> Result<String, StateError> {
    let map =
        humhum_music::timeline::InsertionMap::new(&state.global.time_signatures, &edit.inserts)
            .map_err(StateError::Validation)?;
    let mut moved = std::collections::HashSet::new();
    let mut expanded = std::collections::HashSet::new();
    let mut lanes = std::collections::HashSet::new();
    for &(at, amount) in map.cuts().iter().rev() {
        let shift = |t: &mut f64| {
            if *t >= at {
                *t = beat_sum(*t, amount);
            }
        };
        let interval = |start: &mut f64, duration: &mut f64, extend: bool| {
            if *start >= at {
                *start = beat_sum(*start, amount);
            } else if beat_sum(*start, *duration) > at
                || (extend && beat_sum(*start, *duration) == at)
            {
                *duration = beat_sum(*duration, amount);
            }
        };
        let mut local_cuts = Vec::new();
        let remap =
            |notes: &mut [humhum_schema::SemanticNote], local: f64| -> Result<(), StateError> {
                for note in notes {
                    if note.start_beat < local && beat_sum(note.start_beat,note.duration_beats) > local {
                        match edit.crossing {
                            CrossingNotes::Preserve => (),
                            CrossingNotes::Sustain => note.duration_beats = beat_sum(note.duration_beats,amount),
                            CrossingNotes::Reject => {
                                return Err(StateError::Validation(format!(
                                    "Note {} crosses beat {at}",
                                    note.id
                                )));
                            }
                        }
                    }
                    if note.start_beat >= local {
                        note.start_beat = beat_sum(note.start_beat,amount);
                    }
                }
                Ok(())
            };
        for clip in state.all_clips_mut() {
            if clip.start_beat >= at {
                clip.start_beat = beat_sum(clip.start_beat, amount);
                moved.insert(clip.id);
                continue;
            }
            let local = beat_sum(at, -clip.start_beat);
            if local > clip.duration_beats {
                continue;
            }
            let on_end = local == clip.duration_beats;
            let ClipContent::Symbolic(data) = &mut clip.content else {
                if on_end {
                    continue;
                }
                return Err(StateError::Validation(format!(
                    "Split audio clip '{}' at beat {at} before inserting bars",
                    clip.name
                )));
            };
            if on_end && !(edit.extend_vocals && data.vocal.is_some()) {
                continue;
            }
            if data.drummer.is_some() {
                return Err(StateError::Validation(format!(
                    "Split drum recipe '{}' before inserting bars",
                    clip.name
                )));
            }
            expanded.insert(clip.id);
            clip.duration_beats = beat_sum(clip.duration_beats, amount);
            if on_end {
                continue;
            }
            let offset = |t: &mut f64| {
                if *t >= local {
                    *t = beat_sum(*t, amount);
                }
            };
            remap(&mut data.notes, local)?;
            local_cuts.push((clip.id, local));
            for e in &mut data.midi_events {
                offset(&mut e.beat);
            }
            for lane in &mut data.expression_lanes {
                for p in &mut lane.points {
                    offset(&mut p.beat);
                }
            }
            if let Some(v) = &mut data.vocal {
                for r in &mut v.tuning.regions {
                    offset(&mut r.start_beat);
                    offset(&mut r.end_beat);
                    for p in &mut r.points {
                        offset(&mut p.beat);
                    }
                }
                for curve in v.curves.values_mut() {
                    for p in curve {
                        offset(&mut p.beat);
                    }
                }
            }
        }
        // A timeline cut is independent of layer state, including disabled edits
        // and the base used to distinguish later manual work from regeneration.
        if let Some(config) = state.global.composition.as_mut() {
            for (clip, local) in local_cuts {
                if let Some(phrase) = config.phrases.get_mut(&clip) {
                    remap(&mut phrase.base, local)?;
                    for layer in &mut phrase.layers {
                        remap(&mut layer.before, local)?;
                        remap(&mut layer.after, local)?;
                    }
                }
            }
        }
        for (i, lane) in state.automation.iter_mut().enumerate() {
            if lane.points.last().is_some_and(|p| p.beat >= at) {
                shift_lane(&mut lane.points, at, amount, lane.target)?;
                lanes.insert(i);
            }
        }
        for group in &mut state.take_groups {
            for part in &mut group.comp {
                let range = &mut part.selection.range;
                if range.start_beat >= at {
                    range.start_beat = beat_sum(range.start_beat, amount);
                    range.end_beat = beat_sum(range.end_beat, amount);
                }
            }
        }
        let g = &mut state.global;
        for s in &mut g.sections {
            interval(
                &mut s.start_beat,
                &mut s.duration_beats,
                edit.extend_sections,
            );
        }
        for c in &mut g.chord_track {
            interval(&mut c.start_beat, &mut c.duration_beats, false);
        }
        for p in g.tempo_map.iter_mut().skip(1) {
            shift(&mut p.beat);
        }
        for p in g.time_signatures.iter_mut().skip(1) {
            shift(&mut p.beat);
        }
        if let Some(r) = &mut g.loop_region {
            if r.end_beat > at {
                r.end_beat = beat_sum(r.end_beat, amount);
            }
            shift(&mut r.start_beat);
        }
        if let Some(end) = &mut g.project_end_beat {
            shift(end);
        }
    }
    let count: u64 = edit.inserts.iter().map(|x| u64::from(x.count)).sum();
    Ok(format!(
        "Inserted {count} bars at {} positions; shifted {} clips, extended {} clips, remapped {} automation lanes",
        edit.inserts.len(),
        moved.len(),
        expanded.len(),
        lanes.len()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ProjectStore;
    use humhum_schema::{
        BeatRange, Command, SectionId, SectionMarker, TempoPoint, TimeSignaturePoint,
        automation::{AutomationLane, AutomationTarget},
        media::BarInsertion,
        project::{MidiChannelEvent, MidiChannelMessage},
    };

    fn insert_at(bars: &[u32]) -> Command {
        Command::InsertBars(InsertBars {
            inserts: bars
                .iter()
                .map(|&at| BarInsertion { at, count: 4 })
                .collect(),
            crossing: CrossingNotes::Preserve,
            extend_sections: true,
            extend_vocals: true,
        })
    }

    #[test]
    fn four_cadences_remap_original_bars_as_one_undoable_edit() {
        let mut state = ProjectState::new("88 to 104");
        let g = &mut state.global;
        g.project_end_beat = Some(352.);
        g.loop_region = Some(BeatRange {
            start_beat: 272.,
            end_beat: 352.,
        });
        g.tempo_map.push(TempoPoint {
            beat: 144.,
            bpm: 103.,
        });
        g.sections = [
            0., 16., 48., 80., 128., 144., 176., 192., 240., 272., 320., 352.,
        ]
        .windows(2)
        .map(|b| SectionMarker {
            id: SectionId::new(),
            name: format!("S{}", b[0]),
            start_beat: b[0],
            duration_beats: b[1] - b[0],
            color: "#123456".into(),
        })
        .collect();
        let mut track = crate::create_demo_project().tracks.remove(0);
        track.sends.clear();
        track.mixer = Default::default();
        state.tracks.push(track);
        state.automation.push(AutomationLane {
            track_id: Some(state.tracks[0].id),
            target: AutomationTarget::Volume,
            points: [(0., 0.), (128., -1.), (336., -4.)]
                .map(|(beat, value)| AutomationPoint {
                    beat,
                    value,
                    interpolation: AutomationInterpolation::Linear,
                })
                .to_vec(),
        });
        let mut store = ProjectStore::new(state.clone());
        let next = store
            .apply_command(insert_at(&[61, 33, 81, 37]))
            .unwrap()
            .state;
        assert_eq!(
            next.global
                .sections
                .iter()
                .map(|s| s.start_beat)
                .collect::<Vec<_>>(),
            [0., 16., 48., 80., 144., 176., 208., 224., 288., 320., 384.]
        );
        assert_eq!(next.global.sections[3].duration_beats, 64.);
        assert_eq!(next.global.sections[4].duration_beats, 32.);
        assert_eq!(next.global.project_end_beat, Some(416.));
        assert_eq!(next.global.tempo_map[1].beat, 176.);
        assert_eq!(next.global.loop_region.unwrap().start_beat, 320.);
        assert_eq!(next.automation[0].points.last().unwrap().beat, 400.);
        assert_eq!(
            next.automation[0].points[1].interpolation,
            AutomationInterpolation::Hold
        );
        assert_eq!(*store.undo().unwrap().state, state);
    }

    #[test]
    fn crossing_audio_needs_an_explicit_split_but_a_whole_event_moves() {
        let mut p = crate::create_demo_project();
        let c = &mut p.tracks[0].clips[0];
        c.content = ClipContent::Audio(humhum_schema::project::AudioClip {
            generation: None,
            warp: None,
            file_path: "media/sample.wav".into(),
            trim_start_sec: 0.1,
            gain_db: 0.,
            fade_in_ms: 0.,
            fade_out_ms: 0.,
            source_window: None,
        });
        c.start_beat = 0.;
        c.duration_beats = 8.;
        let Command::InsertBars(edit) = insert_at(&[2]) else {
            panic!()
        };
        assert!(
            insert_bars(&mut p.clone(), edit.clone())
                .unwrap_err()
                .to_string()
                .contains("Split audio")
        );
        p.tracks[0].clips[0].start_beat = 4.;
        let event = p.tracks[0].clips[0].content.clone();
        insert_bars(&mut p, edit).unwrap();
        assert_eq!(p.tracks[0].clips[0].start_beat, 20.);
        assert_eq!(p.tracks[0].clips[0].content, event);
    }
    #[test]
    fn local_events_and_notes_crossing_a_meter_change() {
        let mut state = crate::create_demo_project();
        state.global.time_signatures.push(TimeSignaturePoint {
            beat: 8.,
            numerator: 3,
            denominator: 4,
        });
        let clip = &mut state.tracks[0].clips[0];
        clip.start_beat = 4.;
        clip.duration_beats = 12.;
        let ClipContent::Symbolic(data) = &mut clip.content else {
            panic!()
        };
        data.notes.truncate(2);
        data.notes[0].start_beat = 3.;
        data.notes[0].duration_beats = 2.;
        data.notes[1].start_beat = 7.;
        data.midi_events.push(MidiChannelEvent {
            beat: 6.,
            channel: 1,
            message: MidiChannelMessage::ControlChange { cc: 64, value: 0 },
        });
        data.midi_events.push(MidiChannelEvent {
            beat: 7.,
            channel: 1,
            message: MidiChannelMessage::PitchBend { value: 8192 },
        });
        let Command::InsertBars(mut edit) = insert_at(&[3, 4]) else {
            panic!()
        };
        edit.crossing = CrossingNotes::Reject;
        let mut store = ProjectStore::new(state.clone());
        assert!(
            store
                .apply_command(Command::InsertBars(edit.clone()))
                .is_err()
        );
        assert_eq!(*store.current_state(), state);
        edit.crossing = CrossingNotes::Sustain;
        insert_bars(&mut state, edit).unwrap();
        let clip = &state.tracks[0].clips[0];
        assert_eq!(clip.duration_beats, 40.);
        let ClipContent::Symbolic(data) = &clip.content else {
            panic!()
        };
        assert_eq!(data.notes[0].duration_beats, 18.);
        assert_eq!(data.notes[1].start_beat, 35.);
        // The release precedes the second cut at local beat 7, so only 4 x 4 beats move it.
        assert!(data.midi_events.iter().any(|e| e.beat == 22.
            && matches!(
                e.message,
                MidiChannelMessage::ControlChange { cc: 64, value: 0 }
            )));
        assert_eq!(data.midi_events.last().unwrap().beat, 35.);
        assert_eq!(state.global.time_signatures[1].beat, 24.);
    }
}
