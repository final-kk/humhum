use humhum_audio::OfflineBounceEngine;
use humhum_schema::{
    ClipContent, ClipId, Command, NoteId, ProjectState, SemanticNote, TrackId, composition::*,
};
use humhum_state::{ProjectStore, create_demo_project};

fn notes(p: &ProjectState, index: usize) -> &[SemanticNote] {
    let ClipContent::Symbolic(ref s) = p.tracks[index].clips[0].content else {
        panic!()
    };
    &s.notes
}

fn fixture(model: CompositionModel) -> ProjectStore {
    let mut p = create_demo_project();
    p.constraints.clear();
    let mut track = p.tracks.remove(0);
    track.sends.clear();
    track.dsp_chain.clear();
    track.mixer = Default::default();
    let ClipContent::Symbolic(ref mut s) = track.clips[0].content else {
        panic!()
    };
    s.notes.truncate(1);
    s.notes[0].pitch = 60;
    s.notes[0].start_beat = 0.;
    s.notes[0].duration_beats = 1.;
    let mut alt = track.clone();
    alt.id = TrackId::new();
    alt.clips[0].id = ClipId::new();
    alt.clips[0].muted = true;
    let ClipContent::Symbolic(ref mut a) = alt.clips[0].content else {
        panic!()
    };
    a.notes[0].id = NoteId::new();
    a.notes[0].pitch = 64;
    p.tracks = vec![track, alt];
    let mut store = ProjectStore::new(p);
    store
        .apply_command(Command::StartComposition {
            model,
            intent: IntentStrategy::Context,
        })
        .unwrap();
    store
}

fn action(p: &ProjectState, index: usize, operation: Operation) -> Command {
    let track = &p.tracks[index];
    Command::EditComposition(Box::new(EditComposition {
        track_id: track.id,
        clip_id: track.clips[0].id,
        operation,
    }))
}

fn manual(p: &ProjectState, pitch: u8, velocity: f32) -> Command {
    let mut n = notes(p, 0)[0].clone();
    n.velocity = velocity;
    n.pitch = pitch;
    Command::ReplaceNotes {
        track_id: p.tracks[0].id,
        clip_id: p.tracks[0].clips[0].id,
        notes: vec![n],
    }
}

fn render(p: &ProjectState) -> Vec<f32> {
    let plan = humhum_compiler::compile(p, 1, &Default::default()).unwrap();
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("excerpt.wav");
    let wav = OfflineBounceEngine::render_and_analyze(
        &plan,
        Some(humhum_schema::BeatRange {
            start_beat: 0.,
            end_beat: 2.,
        }),
        Some(&path),
    )
    .unwrap();
    assert!(wav.telemetry.integrated_lufs.is_finite());
    let wav = humhum_audio::assets::load_audio_stereo(&path, None).unwrap();
    assert!(wav.left.iter().any(|s| s.abs() > 0.001));
    wav.left.to_vec()
}

#[test]
fn every_model_previews_commits_plays_reopens_and_undoes_without_reexecuting_code() {
    use CompositionModel::*;
    for model in [Score, Linked, Procedural, Layered, Merge] {
        let mut store = fixture(model);
        let original = store.current_state();
        let src = original.tracks[1].clips[0].id;
        let op = |operation| action(&original, 0, operation);
        let cmd = match model {
            Score => op(Operation::Transform {
                transpose: 4,
                shift_beats: 0.,
                velocity_delta: 0,
                note_ids: vec![],
            }),
            Linked => op(Operation::Bind {
                links: vec![Link::Phrase {
                    source_clip_id: src,
                    transpose: 0,
                    fields: vec![FollowField::Pitch],
                }],
            }),
            Procedural => {
                let mut events = notes(&original, 0).to_vec();
                events[0].pitch = 64;
                Command::RealizeProgram(Box::new(Realization {
                    track_id: original.tracks[0].id,
                    clip_id: original.tracks[0].clips[0].id,
                    notes: events,
                    program: Program {
                        source: "return inputs[0].notes".into(),
                        seed: 42,
                        revision: 1,
                        inputs: vec![src],
                        parameters: Default::default(),
                        input_hash: "a".repeat(64),
                    },
                    replace_manual: true,
                }))
            }
            Layered | Merge => {
                store
                    .apply_command(op(Operation::Capture { origin: None }))
                    .unwrap();
                store.apply_command(manual(&original, 60, 0.5)).unwrap();
                if model == Layered {
                    store
                        .apply_command(op(Operation::RecordLayer {
                            name: "human".into(),
                            relative: false,
                        }))
                        .unwrap();
                }
                op(Operation::Rebase {
                    ascending_voices: false,
                    match_fragments: false,
                    source_clip_id: src,
                    resolution: Resolution::Report,
                })
            }
        };
        let before = store.current_state();
        let (preview, _) = store.preview_command(cmd.clone()).unwrap();
        assert_eq!(store.current_state(), before);
        let after = store.apply_command(cmd).unwrap().state;
        assert_eq!(preview, *after);
        let note = &notes(&after, 0)[0];
        assert_eq!(note.pitch, 64, "{model:?}");
        if matches!(model, Layered | Merge) {
            assert_eq!(note.velocity, 0.5);
        }
        assert_eq!(note.id, notes(&before, 0)[0].id);
        let heard = render(&after);
        assert!(render(&before)[..48000] != heard[..48000]);
        let root = tempfile::tempdir().unwrap();
        store.save_to_dir(root.path()).unwrap();
        let mut opened = ProjectStore::load_from_dir(root.path()).unwrap();
        assert_eq!(opened.current_state(), after);
        assert!(render(&opened.current_state()) == heard, "{model:?}");
        assert_eq!(opened.undo().unwrap().state, before);
        assert_eq!(opened.redo().unwrap().state, after);
    }
}

#[test]
fn linked_propagation_is_atomic_and_manual_overrides_require_detaching() {
    let mut s = fixture(CompositionModel::Linked);
    let a = s.current_state();
    let bind = |i: usize, source: usize| {
        action(
            &a,
            i,
            Operation::Bind {
                links: vec![Link::Phrase {
                    source_clip_id: a.tracks[source].clips[0].id,
                    transpose: 0,
                    fields: vec![FollowField::Pitch],
                }],
            },
        )
    };
    s.apply_command(bind(0, 1)).unwrap();
    let b = s.current_state();
    assert!(s.apply_command(bind(1, 0)).is_err());
    assert!(s.apply_command(manual(&b, 63, 0.65)).is_err());
    assert_eq!(s.current_state(), b);
    let mut proposal = notes(&a, 1).to_vec();
    proposal[0].pitch = 69;
    let after = s
        .apply_command(Command::ReplaceNotes {
            track_id: a.tracks[1].id,
            clip_id: a.tracks[1].clips[0].id,
            notes: proposal,
        })
        .unwrap()
        .state;
    assert_eq!(notes(&after, 0)[0].pitch, 69);
    assert_eq!(s.undo().unwrap().state, b);
}

#[test]
fn merge_conflicts_have_two_non_destructive_previews() {
    let mut s = fixture(CompositionModel::Merge);
    let a = s.current_state();
    s.apply_command(action(&a, 0, Operation::Capture { origin: None }))
        .unwrap();
    s.apply_command(manual(&a, 62, 0.5)).unwrap();
    let from = s.current_state();
    let op = |resolution| {
        action(
            &a,
            0,
            Operation::Rebase {
                ascending_voices: false,
                match_fragments: false,
                source_clip_id: a.tracks[1].clips[0].id,
                resolution,
            },
        )
    };
    assert!(s.apply_command(op(Resolution::Report)).is_err());
    for (choice, expected) in [(Resolution::Manual, 62), (Resolution::Generated, 64)] {
        let (candidate, _) = s.preview_command(op(choice)).unwrap();
        assert_eq!(notes(&candidate, 0)[0].pitch, expected);
        assert_eq!(notes(&candidate, 0)[0].velocity, 0.5);
    }
    assert_eq!(s.current_state(), from);
}

#[test]
fn relative_layer_survives_rebase_and_refuses_unrecorded_overwrite() {
    let mut s = fixture(CompositionModel::Layered);
    let a = s.current_state();
    let apply = |op| action(&a, 0, op);
    s.apply_command(apply(Operation::Capture { origin: None }))
        .unwrap();
    s.apply_command(manual(&a, 62, 0.5)).unwrap();
    let op = apply(Operation::Rebase {
        ascending_voices: false,
        match_fragments: false,
        source_clip_id: a.tracks[1].clips[0].id,
        resolution: Resolution::Report,
    });
    assert!(s.apply_command(op.clone()).is_err());
    s.apply_command(apply(Operation::RecordLayer {
        name: "bend".into(),
        relative: true,
    }))
    .unwrap();
    let after = s.apply_command(op).unwrap().state;
    assert_eq!(notes(&after, 0)[0].pitch, 66);
    let off = s
        .apply_command(apply(Operation::SetLayer {
            name: "bend".into(),
            enabled: Some(false),
            index: None,
        }))
        .unwrap()
        .state;
    assert_eq!(notes(&off, 0)[0].pitch, 64);
}

fn replace_in(s: &mut ProjectStore, index: usize, events: Vec<SemanticNote>) {
    let p = s.current_state();
    s.apply_command(Command::ReplaceNotes {
        track_id: p.tracks[index].id,
        clip_id: p.tracks[index].clips[0].id,
        notes: events,
    })
    .unwrap();
}
#[test]
fn explicit_split_alignment_carries_manual_velocity_without_inventing_a_chord_pairing() {
    let mut s = fixture(CompositionModel::Merge);
    let a = s.current_state();
    s.apply_command(action(&a, 0, Operation::Capture { origin: None }))
        .unwrap();
    s.apply_command(manual(&a, 60, 0.4)).unwrap();
    let mut first = notes(&a, 1)[0].clone();
    first.duration_beats = 0.5;
    let mut second = first.clone();
    second.id = NoteId::new();
    second.start_beat = 0.5;
    replace_in(&mut s, 1, vec![first, second]);
    let result = s
        .apply_command(action(
            &a,
            0,
            Operation::Rebase {
                source_clip_id: a.tracks[1].clips[0].id,
                ascending_voices: false,
                match_fragments: true,
                resolution: Resolution::Report,
            },
        ))
        .unwrap()
        .state;
    assert_eq!(notes(&result, 0).len(), 2);
    assert!(
        notes(&result, 0)
            .iter()
            .all(|n| n.pitch == 64 && n.velocity == 0.4)
    );
}

#[test]
fn chord_revoicing_requires_a_declared_order_and_refuses_ambiguous_unisons() {
    let mut s = fixture(CompositionModel::Merge);
    let p = s.current_state();
    for i in 0..2 {
        let n = notes(&p, i)[0].clone();
        let mut high = n.clone();
        high.id = NoteId::new();
        high.pitch += 7;
        replace_in(&mut s, i, vec![n, high]);
    }
    s.apply_command(action(&p, 0, Operation::Capture { origin: None }))
        .unwrap();
    let op = |ascending_voices| {
        action(
            &p,
            0,
            Operation::Rebase {
                source_clip_id: p.tracks[1].clips[0].id,
                ascending_voices,
                match_fragments: false,
                resolution: Resolution::Report,
            },
        )
    };
    assert!(s.preview_command(op(false)).is_err());
    let (v, _) = s.preview_command(op(true)).unwrap();
    assert_eq!(notes(&v, 0)[0].id, notes(&p, 0)[0].id);
    assert_eq!(notes(&v, 0)[0].pitch, 64);
    let mut unison = notes(&s.current_state(), 1).to_vec();
    unison[1].pitch = 64;
    replace_in(&mut s, 1, unison);
    assert!(s.preview_command(op(true)).is_err());
}

#[test]
fn changing_sort_order_does_not_move_velocity_links_to_another_voice() {
    let mut s = fixture(CompositionModel::Linked);
    let p = s.current_state();
    for i in 0..2 {
        let mut n = notes(&p, i)[0].clone();
        n.velocity = 0.4;
        let mut high = n.clone();
        high.id = NoteId::new();
        high.pitch += 7;
        high.velocity = 0.8;
        replace_in(&mut s, i, vec![n, high]);
    }
    s.apply_command(action(
        &p,
        0,
        Operation::Bind {
            links: vec![Link::Phrase {
                source_clip_id: p.tracks[1].clips[0].id,
                fields: vec![FollowField::Velocity],
                transpose: 0,
            }],
        },
    ))
    .unwrap();
    let mut source = notes(&s.current_state(), 1).to_vec();
    source[0].pitch = 80;
    source[0].velocity = 0.45;
    source.swap(0, 1);
    replace_in(&mut s, 1, source);
    assert_eq!(notes(&s.current_state(), 0)[0].velocity, 0.45);
}

#[test]
fn editable_projection_matches_constraint_performance_and_keeps_original_untouched() {
    use humhum_schema::{
        ChordEvent, ChordEventId, ChordQuality, ConstraintId, CrossTrackConstraint,
    };
    let mut p = (*fixture(CompositionModel::Score).current_state()).clone();
    let t = &mut p.tracks[0];
    let track_id = t.id;
    p.global.chord_track = vec![ChordEvent {
        id: ChordEventId::new(),
        label: "A".into(),
        root_pitch_class: 9,
        quality: ChordQuality::Major,
        bass_pitch_class: None,
        start_beat: 0.,
        duration_beats: 4.,
    }];
    p.constraints = vec![CrossTrackConstraint::BassFollowChordRoot {
        id: ConstraintId::new(),
        track_id,
        octave: 2,
        rhythm_step_beats: 1.,
    }];
    for blank in [false, true] {
        if blank {
            p.tracks[0].clips.clear();
        }
        let reference = humhum_music::diff::performance(&p);
        let out = humhum_music::diff::editable(&p);
        assert_eq!(humhum_music::diff::performance(&out), reference);
        assert!(out.constraints.is_empty());
        assert!(!p.constraints.is_empty());
        assert_eq!(notes(&out, 0)[0].pitch % 12, 9);
        if !blank {
            assert_eq!(notes(&p, 0)[0].pitch, 60);
        }
    }
}

#[test]
fn insert_moves_layer_history_before_toggling_a_manual_edit() {
    use humhum_schema::media::{BarInsertion, CrossingNotes, InsertBars};
    let mut p = fixture(CompositionModel::Layered)
        .current_state()
        .as_ref()
        .clone();
    let c = &mut p.tracks[0].clips[0];
    c.start_beat = 0.;
    c.duration_beats = 8.;
    let ClipContent::Symbolic(data) = &mut c.content else {
        panic!()
    };
    data.notes[0].start_beat = 5.;
    let mut s = ProjectStore::new(p.clone());
    s.apply_command(action(&p, 0, Operation::Capture { origin: None }))
        .unwrap();
    s.apply_command(manual(&p, 64, 0.4)).unwrap();
    s.apply_command(action(
        &p,
        0,
        Operation::RecordLayer {
            name: "accent".into(),
            relative: false,
        },
    ))
    .unwrap();
    s.apply_command(Command::InsertBars(InsertBars {
        inserts: vec![BarInsertion { at: 2, count: 1 }],
        crossing: CrossingNotes::Preserve,
        extend_sections: false,
        extend_vocals: false,
    }))
    .unwrap();
    for enabled in [false, true] {
        let q = s
            .apply_command(action(
                &p,
                0,
                Operation::SetLayer {
                    name: "accent".into(),
                    enabled: Some(enabled),
                    index: None,
                },
            ))
            .unwrap()
            .state;
        let n = &notes(&q, 0)[0];
        assert_eq!((n.start_beat, n.pitch), (9., if enabled { 64 } else { 60 }));
    }
}

#[test]
fn split_resolution_only_overrides_conflicting_fields() {
    let mut s = fixture(CompositionModel::Merge);
    let a = s.current_state();
    s.apply_command(action(&a, 0, Operation::Capture { origin: None }))
        .unwrap();
    let mut n = notes(&a, 0)[0].clone();
    n.start_beat = 0.03;
    n.velocity = 0.41;
    replace_in(&mut s, 0, vec![n]);
    let mut first = notes(&a, 1)[0].clone();
    first.duration_beats = 0.5;
    let mut second = first.clone();
    second.id = NoteId::new();
    second.start_beat = 0.5;
    replace_in(&mut s, 1, vec![first, second]);
    let cmd = |resolution| {
        action(
            &a,
            0,
            Operation::Rebase {
                source_clip_id: a.tracks[1].clips[0].id,
                ascending_voices: false,
                match_fragments: true,
                resolution,
            },
        )
    };
    assert!(s.apply_command(cmd(Resolution::Report)).is_err());
    let q = s.apply_command(cmd(Resolution::Manual)).unwrap().state;
    assert_eq!(notes(&q, 0).len(), 1);
    assert_eq!(notes(&q, 0)[0].duration_beats, 1.);
    s.undo().unwrap();
    let q = s.apply_command(cmd(Resolution::Generated)).unwrap().state;
    assert_eq!(notes(&q, 0).len(), 2);
    assert!(
        notes(&q, 0)
            .iter()
            .all(|n| n.velocity == 0.41 && n.pitch == 64)
    );
}

#[test]
fn voicing_preserves_register_order_and_inversion_across_refreshes() {
    use humhum_schema::{ChordEvent, ChordEventId, ChordQuality};
    let mut p = fixture(CompositionModel::Linked)
        .current_state()
        .as_ref()
        .clone();
    let c = &mut p.tracks[0].clips[0];
    let ClipContent::Symbolic(data) = &mut c.content else {
        panic!()
    };
    data.notes = [60, 64, 67]
        .into_iter()
        .map(|pitch| SemanticNote {
            id: NoteId::new(),
            pitch,
            ..data.notes[0].clone()
        })
        .collect();
    p.global.chord_track = vec![ChordEvent {
        id: ChordEventId::new(),
        start_beat: 0.,
        duration_beats: 32.,
        root_pitch_class: 4,
        quality: ChordQuality::Aug,
        bass_pitch_class: None,
        label: "E+".into(),
    }];
    for (inversion, expected) in [(0, [64, 68, 72]), (1, [56, 60, 64])] {
        let mut s = ProjectStore::new(p.clone());
        let bind = Operation::Bind {
            links: vec![Link::Voicing {
                inversion,
                note_ids: vec![],
            }],
        };
        let state = s.apply_command(action(&p, 0, bind)).unwrap().state;
        assert_eq!(
            notes(&state, 0).iter().map(|n| n.pitch).collect::<Vec<_>>(),
            expected
        );
        let mut replay = state.as_ref().clone();
        replay.global.chord_track[0].root_pitch_class = 9;
        replay.global.chord_track[0].quality = ChordQuality::Major;
        let mut trial = ProjectStore::new(replay);
        let q = trial
            .apply_command(action(&p, 0, Operation::Refresh))
            .unwrap()
            .state;
        let actual = notes(&q, 0).iter().map(|n| n.pitch).collect::<Vec<_>>();
        assert_eq!(
            actual,
            if inversion == 0 {
                [57, 61, 64]
            } else {
                [61, 64, 69]
            }
        );
    }
}

// R01–03/H10 exercise the stateful part separately from model interpretation.
#[test]
fn hierarchy_dialogue_survives_thirty_steps_and_rejects_invalid_batches() {
    use CompositionModel::*;
    for model in [Score, Linked, Procedural, Layered, Merge] {
        let mut store = fixture(model);
        let origin = store.current_state();
        let note = notes(&origin, 0)[0].id;
        let track_id = origin.tracks[0].id;
        let clip = &origin.tracks[0].clips[0];
        let clip_id = clip.id;
        let mut completed = 0;
        let root = tempfile::tempdir().unwrap();
        for cycle in 1..=3u8 {
            let shifts = |start_beat| Command::MoveResizeClip {
                track_id,
                clip_id,
                start_beat,
                duration_beats: clip.duration_beats,
            };
            let change = |id, pitch| {
                let mut n = notes(&origin, 0)[0].clone();
                n.id = id;
                n.pitch = pitch;
                Command::ReplaceNotes {
                    track_id,
                    clip_id,
                    notes: vec![n],
                }
            };
            let batch = |second| Command::Batch {
                commands: vec![shifts(8.), second],
            };
            let section = humhum_schema::SectionMarker {
                id: humhum_schema::SectionId::new(),
                name: format!("C{cycle}"),
                start_beat: 128. + 16. * f64::from(cycle),
                duration_beats: 16.,
                color: "#225588".into(),
            };
            store
                .apply_command(Command::UpsertSection {
                    section: section.clone(),
                })
                .unwrap();
            store.apply_command(shifts(1.)).unwrap();
            let checkpoint = store.apply_command(change(note, 60 + cycle)).unwrap().state;
            for invalid in [
                change(note, 200),
                Command::DeleteSection {
                    section_id: humhum_schema::SectionId::new(),
                },
            ] {
                let rev = store.revision();
                assert!(store.apply_command(batch(invalid)).is_err());
                assert_eq!(store.revision(), rev);
                assert_eq!(store.current_state(), checkpoint);
            }
            let corrected = store
                .apply_command(manual(&checkpoint, 60 + cycle, 0.42))
                .unwrap()
                .state;
            store.save_to_dir(root.path()).unwrap();
            store = ProjectStore::load_from_dir(root.path()).unwrap();
            assert_eq!(store.undo().unwrap().state, checkpoint);
            assert_eq!(store.redo().unwrap().state, corrected);
            store.apply_command(shifts(0.)).unwrap();
            let final_state = store
                .apply_command(Command::DeleteSection {
                    section_id: section.id,
                })
                .unwrap()
                .state;
            assert_eq!(notes(&final_state, 0)[0].id, note);
            assert_eq!(notes(&final_state, 0)[0].pitch, 60 + cycle);
            assert_eq!(notes(&final_state, 1), notes(&origin, 1));
            completed += 10;
        }
        assert_eq!(completed, 30);
    }
}

#[test]
fn reverse_edit_keeps_both_explanations_available_and_rejects_stale_programs() {
    let mut s = fixture(CompositionModel::Procedural);
    let p = s.current_state();
    let target = &p.tracks[0];
    let clip_id = target.clips[0].id;
    let run = |revision: u32, delta: u8, replace_manual: bool| {
        let mut events = notes(&p, 0).to_vec();
        events[0].pitch += delta;
        let mut second = events[0].clone();
        second.id = notes(&p, 1)[0].id;
        second.start_beat = 1.;
        events.push(second);
        Command::RealizeProgram(Box::new(Realization{
            clip_id,track_id:target.id,notes:events,replace_manual,
            program:Program{source:"return [0,1].map(i=>({key:String(i),start:i,duration:1,pitch:60+parameters.delta,velocity:80}))".into(),
                inputs:vec![],parameters:[("delta".into(),f64::from(delta))].into(),input_hash:"0".repeat(64),seed:5,revision}
        }))
    };
    s.apply_command(run(1, 0, true)).unwrap();
    let initial = s.current_state();
    let mut local = notes(&initial, 0).to_vec();
    local[0].pitch = 62;
    replace_in(&mut s, 0, local);
    let human = s.current_state();
    assert_eq!(notes(&human, 0)[1].pitch, 60);
    assert!(s.apply_command(run(2, 2, false)).is_err());
    assert!(s.apply_command(run(1, 2, true)).is_err());
    let global = run(2, 2, true);
    let (proposal, _) = s.preview_command(global.clone()).unwrap();
    assert_eq!(notes(&proposal, 0)[1].pitch, 62);
    assert_eq!(s.current_state(), human);
    s.apply_command(global).unwrap();
    assert_eq!(s.undo().unwrap().state, human);
}

#[test]
fn density_does_not_expand_the_scope_of_an_edit() {
    for copies in [0, 48] {
        let mut p = fixture(CompositionModel::Score)
            .current_state()
            .as_ref()
            .clone();
        for _ in 0..copies {
            let mut track = p.tracks[0].clone();
            track.id = TrackId::new();
            let clip = &mut track.clips[0];
            clip.id = ClipId::new();
            let ClipContent::Symbolic(data) = &mut clip.content else {
                panic!()
            };
            data.notes = (0..64)
                .map(|i| SemanticNote {
                    id: NoteId::new(),
                    start_beat: f64::from(i) * 0.125,
                    duration_beats: 0.1,
                    ..data.notes[0].clone()
                })
                .collect();
            clip.duration_beats = 8.;
            p.tracks.push(track);
        }
        let mut s = ProjectStore::new(p.clone());
        let t = std::time::Instant::now();
        let q = s
            .apply_command(action(
                &p,
                0,
                Operation::Transform {
                    transpose: 2,
                    velocity_delta: 0,
                    shift_beats: 0.,
                    note_ids: vec![notes(&p, 0)[0].id],
                },
            ))
            .unwrap()
            .state;
        eprintln!("H13 {copies} extra tracks, edit {:?}", t.elapsed());
        assert_eq!(p.tracks[1..], q.tracks[1..]);
        use humhum_music::diff::{PerformanceDiff, compare, performance};
        assert_eq!(
            compare(&performance(&p), &performance(&q)),
            PerformanceDiff {
                pitches: 1,
                ..Default::default()
            }
        );
    }
}
