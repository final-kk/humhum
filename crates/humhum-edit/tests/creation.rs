use humhum_edit::creation::{arrange_drums, arrangements, drum_notes};
use humhum_schema::{creation::*, *};
use humhum_state::ProjectStore;

fn context() -> ProjectState {
    let mut p = ProjectState::new("创作验收");
    p.global.time_signatures = vec![
        TimeSignaturePoint {
            beat: 0.,
            numerator: 4,
            denominator: 4,
        },
        TimeSignaturePoint {
            beat: 20.,
            numerator: 6,
            denominator: 8,
        },
    ];
    for (beat, length, name) in [(0., 20., "主歌"), (20., 6., "副歌")] {
        p.global.sections.push(SectionMarker {
            id: SectionId::new(),
            name: name.into(),
            color: "#ffffff".into(),
            start_beat: beat,
            duration_beats: length,
        });
    }
    for (beat, root, bass) in [(16., 0, 0), (20., 7, 11)] {
        p.global.chord_track.push(ChordEvent {
            id: ChordEventId::new(),
            start_beat: beat,
            duration_beats: 4.,
            root_pitch_class: root,
            quality: ChordQuality::Dom7,
            bass_pitch_class: Some(bass),
            label: "".into(),
        });
    }
    p
}
#[test]
fn three_candidates_stay_in_range_respect_harmony_and_commit_in_one_step() {
    let p = context();
    let baseline = p.clone();
    let request = ArrangementRequest {
        range: BeatRange {
            start_beat: 16.,
            end_beat: 26.,
        },
        parts: vec![
            ArrangementPart::Piano,
            ArrangementPart::Bass,
            ArrangementPart::Drums,
        ],
        seed: 42,
    };
    let candidates = arrangements(&p, &request).unwrap();
    assert_eq!(p, baseline);
    assert_eq!(candidates.len(), 3);
    let mut rhythms = Vec::new();
    for candidate in candidates {
        let mut s = ProjectStore::new(p.clone());
        s.apply_command(candidate.command).unwrap();
        let state = s.current_state();
        let mut rhythm = Vec::new();
        for t in &state.tracks {
            let c = &t.clips[0];
            assert_eq!((c.start_beat, c.duration_beats), (16., 10.));
            let ClipContent::Symbolic(clip) = &c.content else {
                panic!()
            };
            assert!(
                clip.notes
                    .iter()
                    .all(|n| n.start_beat >= 0. && n.start_beat + n.duration_beats <= 10. + 1e-8)
            );
            if t.name == "贝斯" {
                assert!(
                    clip.notes
                        .iter()
                        .any(|n| n.pitch == 47 && n.start_beat >= 4.)
                );
            }
            if t.name == "钢琴" {
                assert_eq!(t.source, SoundSource::NativeSynth(NativeSynthConfig::default()));
                rhythm.extend(
                    clip.notes
                        .iter()
                        .map(|n| ((n.start_beat * 960.).round() as u32, n.pitch)),
                );
            }
        }
        assert!(!rhythm.is_empty() && !rhythms.contains(&rhythm));
        rhythms.push(rhythm);
        let clip = &state.tracks[0].clips[0];
        let ClipContent::Symbolic(notes) = &clip.content else {
            panic!()
        };
        let mut edited = notes.notes[0].clone();
        edited.pitch += 1;
        s.apply_command(Command::UpsertNotes {
            track_id: state.tracks[0].id,
            clip_id: clip.id,
            notes: vec![edited],
        })
        .unwrap();
        s.undo().unwrap();
        assert_eq!(*s.current_state(), *state);
        s.undo().unwrap();
        assert_eq!(*s.current_state(), baseline);
    }
}
#[test]
fn drummer_fills_section_boundary_and_preserves_locked_notes_and_ranges() {
    let p = context();
    let range = BeatRange {
        start_beat: 16.,
        end_beat: 26.,
    };
    let mut settings = DrumSettings {
        seed: 14,
        density: 0.8,
        intensity: 0.8,
        swing: 0.1,
        fills: true,
    };
    let notes = drum_notes(&p.global, range, settings).unwrap();
    assert!(
        notes
            .iter()
            .any(|n| n.pitch == 47 && (3.0..4.).contains(&n.start_beat))
    );
    assert!(notes.iter().any(|n| n.pitch == 49 && n.start_beat == 4.));
    let mut store = ProjectStore::new(p);
    let candidate = arrangements(
        &store.current_state(),
        &ArrangementRequest {
            range,
            parts: vec![ArrangementPart::Drums],
            seed: 7,
        },
    )
    .unwrap()
    .remove(0);
    let track_id = candidate.first_track;
    let clip_id = candidate.first_clip;
    store.apply_command(candidate.command).unwrap();
    settings.seed = 42;
    let recipe = DrumRecipe {
        settings,
        locked_ranges: vec![BeatRange {
            start_beat: 1.,
            end_beat: 3.,
        }],
        locked_pitches: vec![38],
    };
    let original = store.current_state();
    let collect = |p: &ProjectState| {
        let ClipContent::Symbolic(c) = &p.tracks[0].clips[0].content else {
            panic!()
        };
        c.notes
            .iter()
            .filter(|n| recipe.protects(n.pitch, n.start_beat))
            .cloned()
            .collect::<Vec<_>>()
    };
    let protected = collect(&original);
    assert!(!protected.is_empty());
    let cmd = arrange_drums(&original, track_id, clip_id, range, recipe.clone()).unwrap();
    store.apply_command(cmd).unwrap();
    let new = store.current_state();
    assert_eq!(collect(&new), protected);
    let ClipContent::Symbolic(c) = &new.tracks[0].clips[0].content else {
        panic!()
    };
    assert_eq!(c.drummer.as_ref(), Some(&recipe));
    store.undo().unwrap();
    assert_eq!(*store.current_state(), *original);
}
