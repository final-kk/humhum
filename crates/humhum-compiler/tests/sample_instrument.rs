use humhum_compiler::{CompiledNodeKind, compile};
use humhum_schema::{creation::*, *};
use humhum_state::ProjectStore;
use std::collections::HashMap;
#[test]
fn mapped_instrument_has_a_playable_graph_source_and_midi_schedule() {
    let mut store = ProjectStore::new(ProjectState::new("sampler"));
    let track_id = TrackId::new();
    let zones = vec![SampleZone {
        id: ClipId::new(),
        file_path: "a.wav".into(),
        root: 60,
        low: 48,
        high: 72,
        min_velocity: 1,
        max_velocity: 127,
        start_frame: 0,
        end_frame: None,
        mode: SampleMode::Gate,
    }];
    let note = SemanticNote {
        id: NoteId::new(),
        channel: 1,
        pitch: 62,
        start_beat: 0.,
        duration_beats: 1.,
        velocity: 0.8,
        articulation: Articulation::Normal,
        humanize_offset_ms: 0.,
        performance: None,
    };
    store
        .apply_command(Command::Batch {
            commands: vec![
                Command::AddTrack {
                    track_id,
                    name: "glass".into(),
                    kind: TrackKind::Instrument,
                    color: None,
                    profile_id: None,
                    source: SoundSource::Sampler(SampleInstrument { zones }),
                },
                Command::AddClip {
                    track_id,
                    clip: Clip {
                        id: ClipId::new(),
                        name: "phrase".into(),
                        start_beat: 0.,
                        duration_beats: 2.,
                        muted: false,
                        content: ClipContent::Symbolic(SymbolicClip {
                            notes: vec![note],
                            ..Default::default()
                        }),
                    },
                },
            ],
        })
        .unwrap();
    let plan = compile(&store.current_state(), 0, &HashMap::new()).unwrap();
    assert!(
        plan.nodes
            .iter()
            .any(|n| matches!(n.kind,CompiledNodeKind::Sampler {track_id:id,..} if id==track_id))
    );
    let events = &plan
        .track_schedules
        .iter()
        .find(|s| s.track_id == track_id)
        .unwrap()
        .events;
    let notes: Vec<_> = events
        .iter()
        .filter(|e| {
            matches!(
                e.kind,
                humhum_compiler::RawMidiKind::NoteOn { .. }
                    | humhum_compiler::RawMidiKind::NoteOff { .. }
            )
        })
        .collect();
    assert_eq!(notes.len(), 2);
    assert!(
        matches!(notes[0].kind,humhum_compiler::RawMidiKind::NoteOn{pitch:62,velocity} if velocity==0.8)
    );
    assert!(matches!(
        notes[1].kind,
        humhum_compiler::RawMidiKind::NoteOff { pitch: 62 }
    ));
    assert!(notes[1].sample_offset > notes[0].sample_offset);
}
