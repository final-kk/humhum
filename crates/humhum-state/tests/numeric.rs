use humhum_schema::*;
use humhum_state::{ProjectStore, store::stage_edit};

fn tempo(bpm: f64) -> Command {
    Command::SetTempo {
        tempo_map: vec![TempoPoint { beat: 0., bpm }],
    }
}

#[test]
fn numeric_writes_agree_across_preview_staging_and_commit() {
    let mut store = ProjectStore::new(ProjectState::new("numbers"));
    let mut staged = (*store.current_state()).clone();
    stage_edit(&mut staged, &mut tempo(119.80099999)).unwrap();
    let (preview, _) = store.preview_command(tempo(119.80099999)).unwrap();
    let edit = store.apply_command(tempo(119.80099999)).unwrap();
    assert_eq!(preview.global.tempo_map[0].bpm, 119.8);
    assert_eq!(staged, preview);
    assert_eq!(*edit.state, preview);
    let noop = store.apply_command(tempo(119.9 - 0.1)).unwrap();
    assert!(noop.diffs.is_empty());
    assert_eq!(noop.revision, edit.revision);
    assert!(
        store
            .preview_command(tempo(119.9 - 0.1))
            .unwrap()
            .1
            .is_empty()
    );
    assert_eq!(store.undo().unwrap().state.global.tempo_map[0].bpm, 120.);
}

#[test]
fn invalid_before_truncation_and_collapsed_intervals_are_atomic() {
    let mut store = ProjectStore::new(ProjectState::new("numbers"));
    let original = store.current_state();
    for bad in [
        tempo(300.0001),
        tempo(f64::NAN),
        tempo(f64::INFINITY),
        Command::SetLoopRegion {
            loop_region: Some(BeatRange {
                start_beat: 0.1,
                end_beat: 0.1000000001,
            }),
        },
        Command::SetTempo {
            tempo_map: vec![
                TempoPoint {
                    beat: 0.,
                    bpm: 120.,
                },
                TempoPoint {
                    beat: 1e-11,
                    bpm: 100.,
                },
            ],
        },
        Command::SetTimeSignature {
            time_signatures: vec![TimeSignaturePoint {
                beat: 1.,
                numerator: 4,
                denominator: 4,
            }],
        },
    ] {
        assert!(
            store
                .apply_command(Command::Batch {
                    commands: vec![tempo(90.), bad]
                })
                .is_err()
        );
        assert_eq!(store.current_state(), original);
        assert!(!store.can_undo());
    }
}

#[test]
fn imported_precision_survives_other_edits_and_tempo_table_echo() {
    let mut store = ProjectStore::new(ProjectState::new("source"));
    let exact = 60_000_000. / 857143.;
    store
        .apply_command(Command::ImportMidiTempo {
            events: vec![project::MidiTempoEvent {
                beat: 0.,
                micros_per_quarter: 857143,
            }],
        })
        .unwrap();
    let mut points = store.current_state().global.tempo_map.clone();
    points.push(TempoPoint {
        beat: 2.1234567891,
        bpm: 123.45678,
    });
    let edit = store
        .apply_command(Command::SetTempo { tempo_map: points })
        .unwrap();
    assert_eq!(edit.state.global.tempo_map[0].bpm, exact);
    assert_eq!(
        edit.state.global.tempo_map[1],
        TempoPoint {
            beat: 2.123456789,
            bpm: 123.456
        }
    );
}

#[test]
fn edit_wire_only_repairs_integer_noise_and_validates_before_narrowing() {
    use numeric::EditInput;
    use serde_json::json;
    let key = |pitch| json!({"type":"set_key_signature","key_signature":{"root_pitch_class":pitch,"mode":"major"}});
    assert!(serde_json::from_value::<EditInput<Command>>(key(7.000000000000001)).is_ok());
    assert!(serde_json::from_value::<EditInput<Command>>(key(7.1)).is_err());
    for pan in [1.00000001, 1.5, -1.000001] {
        let v = json!({"type":"set_track_pan","track_id":TrackId::new(),"pan":pan});
        assert!(serde_json::from_value::<EditInput<LiveParamCommand>>(v).is_err());
    }
    let mut input = json!({"notes":[[60.00000000000001,0,1,99.0]],"program":{"parameters":{"pitch":60.00000000000001}}});
    numeric::edit_wire(&mut input).unwrap();
    let mut test = json!({"pan":0.33333399999,"volume_db":-6.78999999999,
        "lane":{"target":{"type":"pan"},"points":[{"beat":0,"value":-0.12345699999}]},
        "events":[{"type":"control_change","cc":12.0,"value":45.00000000000001},{"type":"program_change","program":100.0}],
        "action":"replace_cc","points":[[1.0,63.00000000000001]]});
    numeric::edit_wire(&mut test).unwrap();
    assert_eq!(test["pan"], 0.333333);
    assert_eq!(test["volume_db"], -6.789);
    assert_eq!(test["lane"]["points"][0]["value"], -0.123456);
    assert_eq!(test["events"][0]["value"], 45);
    assert_eq!(test["events"][1]["program"], 100);
    assert_eq!(test["points"][0][1], 63);
    assert!(numeric::edit_wire(&mut json!({"ratio":20.00000001})).is_err());
    assert!(
        numeric::edit_wire(
            &mut json!({"target":{"type":"pan"},"points":[{"beat":0,"value":1.00000001}]})
        )
        .is_err()
    );
    assert_eq!(input["notes"], json!([[60, 0, 1, 99]]));
    assert_eq!(input["program"]["parameters"]["pitch"], 60.00000000000001);
}

#[test]
fn controls_agree_and_invalid_steps_are_not_hidden_by_later_steps() {
    let mut store = ProjectStore::with_demo();
    let project = store.current_state();
    let track = &project.tracks[0];
    let mut mixer = track.mixer.clone();
    mixer.pan = 0.3333334;
    mixer.volume_db = -6.78999;
    let mut live = LiveParamCommand::SetTrackPan {
        track_id: track.id,
        pan: mixer.pan,
    };
    numeric::live(&mut live).unwrap();
    let cmd = Command::UpdateTrackMixer {
        track_id: track.id,
        mixer: mixer.clone(),
    };
    let next = store.apply_command(cmd.clone()).unwrap();
    assert_eq!(next.state.tracks[0].mixer.volume_db, -6.789);
    assert_eq!(next.state.tracks[0].mixer.pan, 0.333333);
    assert_eq!(
        live,
        LiveParamCommand::SetTrackPan {
            track_id: track.id,
            pan: next.state.tracks[0].mixer.pan
        }
    );
    let head = store.head_commit().to_owned();
    mixer.pan = 1.00001;
    assert!(
        store
            .apply_command(Command::Batch {
                commands: vec![
                    Command::UpdateTrackMixer {
                        track_id: track.id,
                        mixer
                    },
                    cmd
                ]
            })
            .is_err()
    );
    assert_eq!(head, store.head_commit());
    let plugin = automation::AutomationTarget::Vst3Parameter {
        instance_id: PluginInstanceId::new(),
        param_id: 0,
    };
    assert_eq!(numeric::automation(plugin, 1. / 3.).unwrap(), 1. / 3.);
    assert!(numeric::automation(plugin, 1.0001).is_err());
    let mut comp = CompressorParams {
        ratio: 2.66669,
        threshold_db: -20.9879,
        ..Default::default()
    };
    let mut cmd = LiveParamCommand::SetCompressor {
        node_id: DspNodeId::new(),
        params: comp,
    };
    numeric::live(&mut cmd).unwrap();
    let mut kind = DspKind::Compressor(comp);
    numeric::dsp(&mut Default::default(), &mut kind, None).unwrap();
    let LiveParamCommand::SetCompressor { params, .. } = cmd else {
        panic!()
    };
    assert_eq!(kind, DspKind::Compressor(params));
    assert_eq!(params.ratio, 2.6666);
    comp.ratio = 20.0001;
    assert!(
        numeric::dsp(
            &mut Default::default(),
            &mut DspKind::Compressor(comp),
            None
        )
        .is_err()
    );
}

#[test]
fn source_clip_survives_batch_rebase_reload_and_undo() {
    let mut store = ProjectStore::with_demo();
    let project = store.current_state();
    let track = &project.tracks[0];
    let mut c = track.clips[0].clone();
    c.id = ClipId::new();
    c.start_beat = 1. / 3.;
    let ClipContent::Symbolic(sym) = &mut c.content else {
        panic!()
    };
    for n in &mut sym.notes {
        n.id = NoteId::new();
    }
    sym.notes[0].duration_beats = 1. / 7.;
    let add = Command::AddClip {
        track_id: track.id,
        clip: c.clone(),
    };
    let base = store.apply_media_capture(add).unwrap().state;
    let cmd = Command::Batch {
        commands: vec![
            tempo(120.123987),
            Command::UpdateMasterBus {
                volume_db: Some(-6.78999),
                dsp_chain: None,
            },
        ],
    };
    store
        .apply_command(Command::SetProjectMeta { name: "new".into() })
        .unwrap();
    let (preview, _) = store.preview_rebased_command(&base, cmd.clone()).unwrap();
    let mut staged = (*store.current_state()).clone();
    let mut planned = cmd.clone();
    let stats = stage_edit(&mut staged, &mut planned).unwrap();
    assert_eq!(stats.tempo, Some((120.123987, 120.123)));
    assert_eq!(stats.truncated, 2);
    assert_eq!(staged, preview);
    assert_eq!(*store.apply_command(planned).unwrap().state, preview);
    let head = store.head_commit().to_owned();
    assert!(store.apply_command(cmd).unwrap().diffs.is_empty());
    assert_eq!(head, store.head_commit());
    let temp = tempfile::tempdir().unwrap();
    store.save_to_dir(temp.path()).unwrap();
    let mut loaded = ProjectStore::load_from_dir(temp.path()).unwrap();
    assert_eq!(loaded.head_commit(), head);
    assert_eq!(*loaded.current_state(), preview);
    assert_eq!(loaded.current_state().tracks[0].clips.last(), Some(&c));
    assert_eq!(
        loaded.undo().unwrap().state.tracks[0].clips.last(),
        Some(&c)
    );
    assert_eq!(*loaded.redo().unwrap().state, preview);
}

#[test]
fn timing_noise_neither_reorders_unrelated_notes_nor_invalidates_frozen_signal() {
    let mut state = humhum_state::create_demo_project();
    let t = &mut state.tracks[0];
    let clip = &mut t.clips[0];
    let ClipContent::Symbolic(s) = &mut clip.content else {
        panic!()
    };
    s.notes.reverse();
    s.notes[0].start_beat = 0.3;
    let track_id = t.id;
    let cmd = Command::PatchNotes {
        track_id,
        clip_id: clip.id,
        patches: vec![command::NotePatch {
            note_id: s.notes[0].id,
            start_beat: Some(0.1 + 0.2),
            duration_beats: None,
            channel: None,
            velocity: None,
            pitch: None,
        }],
    };
    let mut store = ProjectStore::new(state.clone());
    let head = store.head_commit().to_owned();
    let edit = store.apply_command(cmd).unwrap();
    assert!(edit.diffs.is_empty());
    assert!(!humhum_state::frozen_signal_changed(
        &state,
        &edit.state,
        track_id
    ));
    assert_eq!(store.head_commit(), head);
    assert!(!store.can_undo());
}

#[test]
fn split_does_not_create_a_phantom_tail_at_a_decimal_boundary() {
    let mut state = humhum_state::create_demo_project();
    let t = &mut state.tracks[0];
    let c = &mut t.clips[0];
    c.start_beat = 0.;
    let ClipContent::Symbolic(s) = &mut c.content else {
        panic!()
    };
    s.notes.truncate(1);
    s.notes[0].start_beat = 0.1;
    s.notes[0].duration_beats = 0.2;
    let right_clip_id = ClipId::new();
    let command = Command::SplitClip {
        track_id: t.id,
        clip_id: c.id,
        split_beat: 0.1 + 0.2,
        right_clip_id,
    };
    let mut store = ProjectStore::new(state);
    let result = store.apply_command(command).unwrap();
    let right = result.state.tracks[0]
        .clips
        .iter()
        .find(|c| c.id == right_clip_id)
        .unwrap();
    assert_eq!(right.start_beat, 0.3);
    let ClipContent::Symbolic(s) = &right.content else {
        panic!()
    };
    assert!(s.notes.is_empty());
}

#[test]
fn single_and_batch_produce_the_same_curve_and_reject_collisions() {
    use automation::*;
    let store = ProjectStore::with_demo();
    let lane = |end| Command::SetAutomationLane {
        lane: AutomationLane {
            track_id: Some(store.current_state().tracks[0].id),
            target: AutomationTarget::Pan,
            points: [0.1 + 0.2, end]
                .map(|beat| AutomationPoint {
                    beat,
                    value: -0.3333334,
                    interpolation: AutomationInterpolation::Linear,
                })
                .to_vec(),
        },
    };
    let (single, _) = store.preview_command(lane(1.2345678999)).unwrap();
    let (batch, _) = store
        .preview_command(Command::Batch {
            commands: vec![lane(1.2345678999)],
        })
        .unwrap();
    assert_eq!(single, batch);
    let curve = single
        .automation
        .iter()
        .find(|l| l.track_id == Some(single.tracks[0].id) && l.target == AutomationTarget::Pan)
        .unwrap();
    assert_eq!(curve.points[0].beat, 0.3);
    assert_eq!(curve.points[1].beat, 1.234567899);
    assert_eq!(curve.points[1].value, -0.333333);
    assert!(store.preview_command(lane(0.30000000001)).is_err());
}

#[test]
fn large_patch_preserves_source_timing_and_untouched_clips() {
    let mut state = humhum_state::create_demo_project();
    let t = &mut state.tracks[0];
    let c = &mut t.clips[0];
    let ClipContent::Symbolic(s) = &mut c.content else {
        panic!()
    };
    let seed = s.notes[0].clone();
    s.notes = (0..20_000)
        .map(|i| SemanticNote {
            id: NoteId::new(),
            start_beat: f64::from(i) / 7001.,
            duration_beats: 1. / 7001.,
            ..seed.clone()
        })
        .collect();
    let cmd = Command::PatchNotes {
        track_id: t.id,
        clip_id: c.id,
        patches: s
            .notes
            .iter()
            .map(|n| command::NotePatch {
                note_id: n.id,
                velocity: Some(0.3333334),
                pitch: None,
                channel: None,
                start_beat: None,
                duration_beats: None,
            })
            .collect(),
    };
    let mut staged = state.clone();
    let ClipContent::Symbolic(s) = &mut state.tracks[0].clips[0].content else {
        panic!()
    };
    for n in &mut s.notes {
        n.velocity = 0.333333;
    }
    let mut edit = cmd.clone();
    let stats = stage_edit(&mut staged, &mut edit).unwrap();
    assert_eq!(stats.truncated, 20_000);
    assert_eq!(staged, state);
    let mut repeat = cmd;
    stage_edit(&mut staged, &mut repeat).unwrap();
    assert_eq!(staged, state);
}
