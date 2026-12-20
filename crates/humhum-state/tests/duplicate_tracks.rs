use humhum_schema::{
    automation::{AutomationLane, AutomationTarget},
    duplicate::{Contents, CopyLabel, DuplicateTracks, Placement},
    routing::AudioRoute,
    *,
};
use humhum_state::{ProjectStore, create_demo_project};

fn duplicate(ids: Vec<TrackId>, placement: Placement, copies: u8, contents: Contents) -> Command {
    Command::DuplicateTracks {
        operation_id: TrackId::new(),
        edit: DuplicateTracks {
            track_ids: ids,
            placement,
            copies,
            contents,
            label: CopyLabel::Copy,
        },
    }
}

#[test]
fn order_independent_ids_replay_and_one_undo() {
    let p = create_demo_project();
    let ids: Vec<_> = p.tracks.iter().map(|t| t.id).collect();
    let mut store = ProjectStore::new(p.clone());
    let cmd = duplicate(
        vec![ids[2], ids[0]],
        Placement::Group,
        2,
        Contents::default(),
    );
    store.apply_command(cmd.clone()).unwrap();
    let after = store.current_state();
    assert_eq!(after.tracks.len(), 8);
    assert_eq!(after.tracks[7].id, ids[3]);
    for (dst, src) in [(3, 0), (4, 2), (5, 0), (6, 2)] {
        let a = &after.tracks[dst];
        let b = &after.tracks[src];
        assert!(a.name.starts_with(&b.name));
        assert_ne!(a.id, b.id);
        let (x, y) = (&a.clips[0], &b.clips[0]);
        assert_ne!(x.id, y.id);
        assert_eq!(x.start_beat, y.start_beat);
        let (ClipContent::Symbolic(x), ClipContent::Symbolic(y)) = (&x.content, &y.content) else {
            panic!()
        };
        assert_ne!(x.notes[0].id, y.notes[0].id);
        assert_eq!(x.notes[0].velocity, y.notes[0].velocity);
    }
    assert_ne!(after.tracks[3].name, after.tracks[5].name);
    store.undo().unwrap();
    assert_eq!(*store.current_state(), p);
    store.redo().unwrap();
    assert_eq!(store.current_state(), after);
    let mut replay = ProjectStore::new(p);
    replay.apply_command(cmd).unwrap();
    assert_eq!(replay.current_state(), after);
}

#[test]
fn each_empty_and_end_with_invalid_selection_rollback() {
    let p = create_demo_project();
    let (a, b) = (p.tracks[0].id, p.tracks[2].id);
    let mut store = ProjectStore::new(p.clone());
    for (ids, count) in [
        (vec![], 1),
        (vec![a, a], 1),
        (vec![a, TrackId::new()], 1),
        (vec![a], 0),
        (vec![a], 33),
    ] {
        assert!(
            store
                .apply_command(duplicate(ids, Placement::Each, count, Contents::default()))
                .is_err()
        );
        assert_eq!(*store.current_state(), p);
    }
    store
        .apply_command(duplicate(
            vec![a, b],
            Placement::Each,
            1,
            Contents {
                clips: false,
                automation: false,
                ..Contents::default()
            },
        ))
        .unwrap();
    let after = store.current_state();
    for (dst, src) in [(1, 0), (4, 3)] {
        assert!(after.tracks[dst].clips.is_empty());
        assert_eq!(after.tracks[dst].source, after.tracks[src].source);
    }
    store
        .apply_command(duplicate(
            vec![a],
            Placement::End,
            1,
            Contents {
                effects: false,
                mixer: false,
                ..Contents::default()
            },
        ))
        .unwrap();
    let end = store.current_state();
    assert!(end.tracks[6].dsp_chain.is_empty());
    assert_eq!(end.tracks[6].mixer, MixerChannel::default());
}

#[test]
fn plugin_routes_and_automation_stay_inside_each_group() {
    let mut p = create_demo_project();
    let bus = p.tracks[2].id;
    let src = p.tracks[0].id;
    p.tracks[2].kind = TrackKind::Bus;
    p.tracks[2].source = SoundSource::None;
    p.tracks[2].clips.clear();
    p.tracks[0].mixer.output_target = OutputTarget::Bus { bus_id: bus };
    p.tracks[0].mixer.solo = true;
    p.tracks[0].sends = vec![SendRoute {
        target_bus: bus,
        gain_db: -6.,
        pre_fader: false,
    }];
    let instance_id = PluginInstanceId::new();
    let cfg = Vst3PluginConfig {
        instance_id,
        plugin_id: "p".into(),
        installation_id: "i".into(),
        plugin_path: String::new(),
        class_id: None,
        plugin_name: "Test".into(),
        vendor: String::new(),
        is_instrument: true,
        reported_latency_samples: 0,
        state_blob: Some("a".repeat(64)),
        instrument_selection: None,
    };
    p.tracks[0].source = SoundSource::ExternalVst3(cfg.clone());
    p.audio_routes = vec![
        AudioRoute::PluginOutput {
            instance_id,
            bus_index: 1,
            target_bus: bus,
        },
        AudioRoute::Sidechain {
            source_track: p.tracks[1].id,
            instance_id,
            bus_index: 1,
            gain_db: 0.,
            pre_fader: true,
        },
    ];
    p.automation = vec![
        AutomationLane {
            track_id: Some(src),
            target: AutomationTarget::Vst3Parameter {
                instance_id,
                param_id: 3,
            },
            points: vec![],
        },
        AutomationLane {
            track_id: Some(src),
            target: AutomationTarget::ReverbSend { bus_id: bus },
            points: vec![],
        },
    ];
    let mut store = ProjectStore::new(p.clone());
    store
        .apply_command(duplicate(
            vec![src, bus],
            Placement::End,
            2,
            Contents::default(),
        ))
        .unwrap();
    let after = store.current_state();
    for i in [4, 6] {
        let t = &after.tracks[i];
        let b = after.tracks[i + 1].id;
        assert!(!t.mixer.solo);
        assert_eq!(t.sends[0].target_bus, b);
        assert_eq!(t.mixer.output_target, OutputTarget::Bus { bus_id: b });
        let SoundSource::ExternalVst3(c) = &t.source else {
            panic!()
        };
        assert_ne!(c.instance_id, instance_id);
        assert_eq!(c.state_blob, cfg.state_blob);
        assert!(after.audio_routes.contains(&AudioRoute::PluginOutput {
            instance_id: c.instance_id,
            bus_index: 1,
            target_bus: b
        }));
        assert!(after.audio_routes.contains(&AudioRoute::Sidechain {
            source_track: p.tracks[1].id,
            instance_id: c.instance_id,
            bus_index: 1,
            gain_db: 0.,
            pre_fader: true
        }));
        for target in [
            AutomationTarget::Vst3Parameter {
                instance_id: c.instance_id,
                param_id: 3,
            },
            AutomationTarget::ReverbSend { bus_id: b },
        ] {
            assert!(
                after
                    .automation
                    .iter()
                    .any(|l| l.track_id == Some(t.id) && l.target == target)
            );
        }
    }
    store
        .apply_command(duplicate(vec![src], Placement::End, 1, Contents::default()))
        .unwrap();
    assert_eq!(store.current_state().tracks[8].sends[0].target_bus, bus);
}

#[test]
fn recorded_takes_keep_independent_comp_ownership_and_media_references() {
    use humhum_schema::takes::{CompSegment, TakeGroup, TakeSelection};
    let mut store = ProjectStore::new(ProjectState::new("Audio"));
    let track_id = TrackId::new();
    store
        .apply_command(Command::AddTrack {
            track_id,
            name: "Room".into(),
            color: None,
            kind: TrackKind::Audio,
            source: SoundSource::AudioPlayer,
            profile_id: None,
        })
        .unwrap();
    let take_id = ClipId::new();
    let clip_id = ClipId::new();
    let take = Clip {
        id: take_id,
        name: "Take".into(),
        start_beat: 0.,
        duration_beats: 4.,
        muted: false,
        content: ClipContent::Audio(AudioClip {
            generation: None,
            warp: None,
            file_path: "room.wav".into(),
            trim_start_sec: 0.,
            gain_db: 0.,
            fade_in_ms: 0.,
            fade_out_ms: 0.,
            source_window: None,
        }),
    };
    let group = TakeGroup {
        id: ClipId::new(),
        track_id,
        takes: vec![take],
        comp: vec![CompSegment {
            clip_id,
            children: vec![],
            selection: TakeSelection {
                take_id,
                range: BeatRange {
                    start_beat: 0.,
                    end_beat: 4.,
                },
                crossfade_ms: 0.,
            },
        }],
    };
    store
        .apply_command(Command::AddRecordedTakes { group })
        .unwrap();
    store
        .apply_command(Command::SplitClip {
            track_id,
            clip_id,
            right_clip_id: ClipId::new(),
            split_beat: 2.,
        })
        .unwrap();
    store
        .apply_command(duplicate(
            vec![track_id],
            Placement::Each,
            1,
            Contents {
                takes: true,
                ..Default::default()
            },
        ))
        .unwrap();
    let state = store.current_state();
    let copied = &state.take_groups[1];
    assert_ne!(copied.id, state.take_groups[0].id);
    assert_ne!(copied.takes[0].id, take_id);
    assert_eq!(
        copied.takes[0].content,
        state.take_groups[0].takes[0].content
    );
    assert_eq!(copied.track_id, state.tracks[1].id);
    assert_eq!(copied.comp[0].selection.take_id, copied.takes[0].id);
    assert!(
        state.tracks[1]
            .clips
            .iter()
            .all(|c| copied.comp[0].owns(c.id))
    );
    assert!(
        state.tracks[0]
            .clips
            .iter()
            .all(|c| !copied.comp[0].owns(c.id))
    );
    store
        .apply_command(duplicate(
            vec![track_id],
            Placement::End,
            1,
            Contents::default(),
        ))
        .unwrap();
    assert_eq!(store.current_state().take_groups.len(), 2);
    assert_eq!(store.current_state().tracks[2].clips.len(), 2);
}
