mod support;
use humhum_api::HumhumClient;
use humhum_daemon::{DaemonConfig, start_server};
use humhum_schema::{
    ClipContent,
    media::{ExportMidiArgs, ImportMediaArgs},
    project::MidiChannelMessage,
};
use midly::{
    Format, Header, MetaMessage, MidiMessage, PitchBend, Smf, Timing, TrackEvent, TrackEventKind,
};

#[tokio::test]
async fn smf_preserves_controllers_pitch_channel_and_conductor_across_save_and_export() {
    let root = tempfile::tempdir().unwrap();
    let daemon = start_server(DaemonConfig {
        addr: "127.0.0.1:0".into(),
        headless: true,
        config_dir:Some(support::isolated(root.path().join("settings"))),
        ..Default::default()
    })
    .await
    .unwrap();
    let mut client = HumhumClient::connect(&daemon.bound_addr.to_string())
        .await
        .unwrap();
    client.new_project("MIDI".into(),None).await.unwrap();
    let source = root.path().join("input.mid");
    let evt = |delta: u32, kind| TrackEvent {
        delta: delta.into(),
        kind,
    };
    let midi = |message| TrackEventKind::Midi {
        channel: 4.into(),
        message,
    };
    let cc = |cc: u8, value: u8| {
        midi(MidiMessage::Controller {
            controller: cc.into(),
            value: value.into(),
        })
    };
    Smf {
        header: Header::new(Format::Parallel, Timing::Metrical(480.into())),
        tracks: vec![
            vec![
                evt(0, TrackEventKind::Meta(MetaMessage::Tempo(500000.into()))),
                evt(
                    0,
                    TrackEventKind::Meta(MetaMessage::TimeSignature(4, 2, 24, 8)),
                ),
                evt(960, TrackEventKind::Meta(MetaMessage::Tempo(857143.into()))),
                evt(
                    0,
                    TrackEventKind::Meta(MetaMessage::TimeSignature(3, 3, 24, 8)),
                ),
                evt(0, TrackEventKind::Meta(MetaMessage::EndOfTrack)),
            ],
            vec![
                evt(
                    0,
                    midi(MidiMessage::NoteOn {
                        key: 60.into(),
                        vel: 95.into(),
                    }),
                ),
                evt(0, cc(1, 74)),
                evt(240, cc(64, 127)),
                evt(0, cc(11, 107)),
                evt(
                    240,
                    midi(MidiMessage::NoteOff {
                        key: 60.into(),
                        vel: 0.into(),
                    }),
                ),
                evt(
                    480,
                    midi(MidiMessage::PitchBend {
                        bend: PitchBend(12345.into()),
                    }),
                ),
                evt(240, cc(64, 0)),
                evt(
                    0,
                    midi(MidiMessage::Aftertouch {
                        key: 60.into(),
                        vel: 74.into(),
                    }),
                ),
                evt(0, midi(MidiMessage::ProgramChange { program: 12.into() })),
                evt(0, midi(MidiMessage::ChannelAftertouch { vel: 81.into() })),
                evt(0, TrackEventKind::Meta(MetaMessage::EndOfTrack)),
            ],
        ],
    }
    .save(&source)
    .unwrap();
    let import = |p: &std::path::Path| ImportMediaArgs { generated: None, scope: Default::default(),
        paths: vec![p.to_string_lossy().into_owned()],
        start_beat: 0.,
        target_track_id: None,
    };
    let reply = client.import_media(&import(&source)).await.unwrap();
    assert!(reply.warnings.iter().any(|s| s.contains("programs [12]")));
    let initial = reply.state;
    use humhum_schema::{NativeSynthConfig, NativeSynthPreset, SoundSource};
    let piano = |preset| SoundSource::NativeSynth(NativeSynthConfig::from_preset(preset));
    assert_eq!(initial.tracks[0].source, piano(NativeSynthPreset::AcousticPiano));
    assert_eq!(initial.global.tempo_map[1].bpm, 60_000_000. / 857143.);
    assert_eq!(initial.global.imported_midi_tempo[1].micros_per_quarter, 857143);
    let ClipContent::Symbolic(symbolic) = &initial.tracks[0].clips[0].content else {
        panic!("expected MIDI")
    };
    assert_eq!(
        (symbolic.notes[0].channel, symbolic.notes[0].duration_beats),
        (5, 1.)
    );
    assert_eq!(symbolic.midi_events.len(), 8);
    assert_eq!(
        (
            symbolic.midi_events[1].channel,
            symbolic.midi_events[1].beat,
            symbolic.midi_events[1].message
        ),
        (
            5,
            0.5,
            MidiChannelMessage::ControlChange { cc: 64, value: 127 }
        )
    );
    let bundle = root.path().join("edit");
    client
        .save_project(humhum_schema::SaveProjectArgs{file_path:Some(bundle.display().to_string()),..Default::default()})
        .await
        .unwrap();
    let reopened = client
        .load_project(&bundle.to_string_lossy())
        .await
        .unwrap()
        .state;
    assert_eq!(
        initial.tracks[0].clips[0].content,
        reopened.tracks[0].clips[0].content
    );
    assert_eq!(reopened.global.imported_midi_tempo, initial.global.imported_midi_tempo);
    let mut edited = initial.global.tempo_map.clone();
    edited[1].bpm = 69.;
    let edited = client.execute_command(&humhum_schema::Command::SetTempo { tempo_map: edited }).await.unwrap();
    assert_eq!(edited.state.global.imported_midi_tempo, initial.global.imported_midi_tempo);
    assert_eq!(edited.state.global.tempo_map[1].bpm, 69.);
    client.undo().await.unwrap();
    let render = |name: &str| humhum_schema::media::ExportAudioArgs {
        path: name.into(),
        format: humhum_schema::media::ExportFormat::Wav32Float,
        sample_rate: 48_000,
        target_lufs: None,
        stems: false,
        range: Some(humhum_schema::BeatRange {
            start_beat: 0.,
            end_beat: 2.5,
        }),
    };
    let pedal_path = client
        .export_audio(&render("pedal.wav"))
        .await
        .unwrap()
        .path;
    client
        .execute_command(&humhum_schema::Command::EditMidiEvents(
            humhum_schema::edits::EditMidiEvents {
                track_id: initial.tracks[0].id,
                clip_id: initial.tracks[0].clips[0].id,
                edit: humhum_schema::edits::MidiEventEdit::ReplaceAll {
                    events: symbolic
                        .midi_events
                        .iter()
                        .copied()
                        .filter(|e| {
                            !matches!(e.message, MidiChannelMessage::ControlChange { cc: 64, .. })
                        })
                        .collect(),
                },
            },
        ))
        .await
        .unwrap();
    let dry_path = client.export_audio(&render("dry.wav")).await.unwrap().path;
    let bundle=std::path::PathBuf::from(client.get_workspace().await.unwrap().active.unwrap().root);
    let tail = |path: &str| {
        let pcm =
            humhum_audio::assets::load_audio_stereo(&bundle.join(path), None).unwrap();
        pcm.left[36_000..44_000]
            .iter()
            .map(|sample| f64::from(*sample).powi(2))
            .sum::<f64>()
    };
    assert!(
        tail(&pedal_path) > 2. * tail(&dry_path),
        "CC64 should sustain the imported note after key-up"
    );
    client.undo().await.unwrap();
    let exported = client
        .export_midi(&ExportMidiArgs {
            path: "output.mid".into(),
        })
        .await
        .unwrap();
    assert_eq!(
        (exported.tracks, exported.notes, exported.channel_events),
        (1, 1, 8)
    );
    let output=bundle.join(&exported.path);
    client.new_project("Reimport".into(),None).await.unwrap();
    let result = client.import_media(&import(&output)).await.unwrap().state;
    assert_eq!(result.global.tempo_map, initial.global.tempo_map);
    assert_eq!(
        result.global.time_signatures,
        initial.global.time_signatures
    );
    let ClipContent::Symbolic(after) = &result.tracks[0].clips[0].content else {
        panic!("expected MIDI")
    };
    assert_eq!(after.midi_events, symbolic.midi_events);
    let mut expected_note = symbolic.notes[0].clone();
    expected_note.id = after.notes[0].id;
    assert_eq!(after.notes, [expected_note]);

    let felt = piano(NativeSynthPreset::FeltPiano);
    let switched = client.execute_command(&humhum_schema::Command::SetTrackSource {
        track_id: result.tracks[0].id, source: felt.clone(),
    }).await.unwrap();
    assert_eq!(switched.state.tracks[0].clips, result.tracks[0].clips);
    let felt_root = root.path().join("felt");
    client.save_project(humhum_schema::SaveProjectArgs {
        file_path: Some(felt_root.display().to_string()), ..Default::default()
    }).await.unwrap();
    let restored = client.load_project(&felt_root.to_string_lossy()).await.unwrap();
    assert_eq!(restored.state.tracks[0].source, felt);
    let export = client.export_audio(&render("felt.wav")).await.unwrap();
    let soft = humhum_audio::assets::load_audio_stereo(&felt_root.join(export.path), None).unwrap();
    let grand = humhum_audio::assets::load_audio_stereo(&bundle.join(pedal_path), None).unwrap();
    assert_eq!(soft.len(), grand.len());
    assert!(soft.left.iter().any(|x| x.abs() > 0.01));
    assert!(soft.left.iter().zip(&grand.left).any(|(a, b)| (a - b).abs() > 0.01));
    daemon.shutdown().await;
}
