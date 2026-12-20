mod support;
use humhum_api::HumhumClient;
use humhum_daemon::{DaemonConfig, start_server};
use humhum_schema::{
    BeatRange, ClipContent, ClipId, Command, TrackId,
    agent::{ProposalOperation, ProposalResult},
    precision::*,
};
use humhum_state::precision::{select, variant};
use serde_json::json;
use std::path::PathBuf;

#[tokio::test]
async fn bar36_immutable_previews_partial_adoption_reopen_and_undo() {
    let root = tempfile::tempdir().unwrap();
    let app = std::env::var_os("HUMHUM_VOCAL_ACCEPTANCE_APP").map(PathBuf::from);
    let real = app.is_some();
    let settings = support::isolated(root.path().join("settings"));
    if real {
        let file = settings.join("paths.json");
        let mut paths: humhum_schema::ResourcePaths =
            serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        paths
            .diffsinger_search_paths
            .push(std::env::var("HUMHUM_TEST_VOICEBANKS").unwrap());
        std::fs::write(file, serde_json::to_vec(&paths).unwrap()).unwrap();
    }
    let daemon = start_server(DaemonConfig {
        addr: "127.0.0.1:0".into(),
        headless: true,
        config_dir: Some(settings),
        app_root: app,
        ..Default::default()
    })
    .await
    .unwrap();
    let mut c = HumhumClient::connect(&daemon.bound_addr.to_string())
        .await
        .unwrap();
    let path = root.path().join("bar36");
    c.new_project("bar36".into(), Some(path.display().to_string()))
        .await
        .unwrap();
    let voice = if real {
        let (list, _) = c
            .vocal_operation(&humhum_schema::vocal::VocalAction::ListVoices)
            .await
            .unwrap();
        list["voices"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["voice"]["voice_id"] == "qixuan")
            .expect("installed qixuan")["voice"]
            .clone()
    } else {
        json!({"backend":"diffsinger","voice_id":"qixuan","language":"zh"})
    };
    let track_id = TrackId::new();
    let clip_id = ClipId::new();
    let initial=c.execute_command(&serde_json::from_value(json!({
        "type":"submit_vocal_score",
        "destination":{"type":"new_track","track_id":track_id,"track_name":"主唱","voice":voice,
            "clip_id":clip_id,"clip_name":"第二次","start_beat":140.0,"duration_beats":4.0},
        "notes":(0..4).map(|i|json!({"note_key":format!("n{i}"),"pitch":60+i,"start_beat":i,"duration_beats":0.8,"velocity":0.75})).collect::<Vec<_>>(),
        "lyrics":{"type":"text","text":"再答一句"}
    })).unwrap()).await.unwrap();
    let version = initial.project_version.unwrap();
    let range = BeatRange {
        start_beat: 140.,
        end_beat: 144.,
    };
    let mut r = NoteRegion {
        track_id,
        clip_id,
        range,
        note_ids: vec![],
        fields: vec![NoteField::Pitch],
    };
    select(&initial.state, &mut r).unwrap();
    let mut scope = EditScope {
        editable: Some(r.clone()),
        locked: vec![],
    };
    let scope_op =
        |v: humhum_api::pb::ProjectVersion, update, previous| ProposalOperation::EditScope {
            version: v.into(),
            update,
            previous,
        };
    c.proposal_operation(&scope_op(
        version.clone(),
        Some(scope.clone()),
        Some(EditScope::default()),
    ))
    .await
    .unwrap();
    let patch = |patches| Command::PatchNotes {
        track_id,
        clip_id,
        patches,
    };
    let mut variants = vec![];
    let mut wave = None;
    for steps in [0, 2, 3, -2] {
        let cmd = if steps == 0 {
            None
        } else {
            let changes = variant(
                &initial.state,
                &r,
                &AuditionVariant {
                    mix: vec![],
                    name: steps.to_string(),
                    pitches: None,
                    transform: Some(Variation::Transpose { semitones: steps }),
                },
            )
            .unwrap();
            variants.push(changes.clone());
            Some(patch(changes))
        };
        if real {
            let wav = root.path().join(format!("{steps}.wav"));
            let report = c
                .render_proposal_excerpt(
                    version.clone(),
                    cmd.as_ref(),
                    range,
                    wav.to_str().unwrap(),
                )
                .await
                .unwrap();
            assert!(report.telemetry.integrated_lufs > -80.);
            let pcm = humhum_audio::assets::load_audio_stereo(&wav, None).unwrap();
            if let Some(ref other) = wave {
                assert_ne!(other, &pcm.left);
            }
            wave = Some(pcm.left);
        }
    }
    assert_eq!(
        c.get_project_state().await.unwrap().project_version,
        Some(version.clone())
    );
    let mut bad = variants[0][0].clone();
    bad.velocity = Some(0.4);
    assert!(c.execute_command(&patch(vec![bad])).await.is_err());
    let mut lock = r.clone();
    lock.note_ids.truncate(2);
    lock.fields = vec![
        NoteField::Pitch,
        NoteField::Timing,
        NoteField::Velocity,
        NoteField::Performance,
        NoteField::Channel,
    ];
    let adopt = ProposalOperation::AdoptNotes {
        base: version.clone().into(),
        version: version.clone().into(),
        previous: scope.clone(),
        selection: NoteRegion {
            fields: vec![NoteField::Pitch],
            ..lock.clone()
        },
        patches: variants[0][..2].to_vec(),
        lock: true,
    };
    let ProposalResult::Adopted {
        version: committed,
        warnings,
    } = c.proposal_operation(&adopt).await.unwrap()
    else {
        panic!()
    };
    assert!(warnings.is_empty());
    assert!(c.proposal_operation(&adopt).await.is_err());
    let first = c.get_project_state().await.unwrap();
    let first_version = first.project_version.unwrap();
    assert_eq!(first_version, committed.into());
    scope.locked.push(lock);
    assert!(
        c.execute_command(&patch(variants[1].clone()))
            .await
            .is_err()
    );
    assert!(
        c.execute_command_at(
            &patch(variants[1][2..].to_vec()),
            Some(version.clone()),
            "stale"
        )
        .await
        .is_err()
    );
    let remaining = NoteRegion {
        note_ids: r.note_ids[2..].to_vec(),
        ..r
    };
    let mut options = vec![];
    for steps in [3, -2] {
        let changes = variant(
            &first.state,
            &remaining,
            &AuditionVariant {
                name: format!("back {steps}"),
                mix: vec![],
                pitches: None,
                transform: Some(Variation::Transpose { semitones: steps }),
            },
        )
        .unwrap();
        if real {
            let wav = root.path().join(format!("back-{steps}.wav"));
            let result = c
                .render_proposal_excerpt(
                    first_version.clone(),
                    Some(&patch(changes.clone())),
                    range,
                    wav.to_str().unwrap(),
                )
                .await
                .unwrap();
            assert!(result.telemetry.integrated_lufs > -80.);
        }
        options.push(changes);
    }
    assert_ne!(options[0], options[1]);
    assert_eq!(c.get_project_state().await.unwrap().state, first.state);
    let ProposalResult::Adopted { warnings, .. } = c
        .proposal_operation(&ProposalOperation::AdoptNotes {
            base: first_version.clone().into(),
            version: first_version.into(),
            previous: scope.clone(),
            selection: remaining,
            patches: options.remove(0),
            lock: false,
        })
        .await
        .unwrap()
    else {
        panic!()
    };
    assert!(warnings.is_empty());
    let last = c.get_project_state().await.unwrap();
    let ClipContent::Symbolic(s) = &last.state.tracks[0].clips[0].content else {
        panic!()
    };
    let ClipContent::Symbolic(original) = &initial.state.tracks[0].clips[0].content else {
        panic!()
    };
    assert_eq!(s.vocal, original.vocal);
    assert_eq!(
        s.notes.iter().map(|n| n.pitch).collect::<Vec<_>>(),
        [62, 63, 65, 66]
    );
    c.flush_project_saves().await.unwrap();
    c.close_project().await.unwrap();
    let reopened = c.load_project(path.to_str().unwrap()).await.unwrap();
    assert_eq!(
        reopened.project_version.as_ref().unwrap().head_commit,
        last.project_version.unwrap().head_commit
    );
    assert_eq!(reopened.state, last.state);
    let op = scope_op(reopened.project_version.unwrap(), None, None);
    let ProposalResult::EditScope { scope: loaded } = c.proposal_operation(&op).await.unwrap()
    else {
        panic!()
    };
    assert_eq!(loaded, scope);
    assert!(
        c.execute_command(&patch(variants[2].clone()))
            .await
            .is_err()
    );
    c.desktop_undo().await.unwrap();
    assert_eq!(c.get_project_state().await.unwrap().state, first.state);
    if real {
        check_handoff(&mut c).await
    }
    daemon.shutdown().await;
}

#[tokio::test]
async fn adoption_preserves_later_edits_and_checks_both_versions_and_note_identity() {
    let root = tempfile::tempdir().unwrap();
    let daemon = start_server(DaemonConfig {
        addr: "127.0.0.1:0".into(),
        headless: true,
        preset: humhum_daemon::ProjectPreset::Demo,
        config_dir: Some(support::isolated(root.path().join("settings"))),
        ..Default::default()
    })
    .await
    .unwrap();
    let mut client = HumhumClient::connect(&daemon.bound_addr.to_string())
        .await
        .unwrap();
    let initial = client.get_project_state().await.unwrap();
    let base: humhum_schema::ProjectVersion = initial.project_version.unwrap().into();
    let keys = &initial.state.tracks[0];
    let mut selection = NoteRegion {
        track_id: keys.id,
        clip_id: keys.clips[0].id,
        range: BeatRange { start_beat: 0., end_beat: 4. },
        note_ids: vec![],
        fields: vec![NoteField::Pitch],
    };
    select(&initial.state, &mut selection).unwrap();
    selection.note_ids.truncate(2);
    let patches = variant(
        &initial.state,
        &selection,
        &AuditionVariant {
            name: "B".into(),
            transform: Some(Variation::Transpose { semitones: 2 }),
            pitches: None,
            mix: vec![],
        },
    )
    .unwrap();
    let adopt = |base, version| ProposalOperation::AdoptNotes {
        base,
        version,
        selection: selection.clone(),
        previous: EditScope::default(),
        patches: patches.clone(),
        lock: false,
    };

    let mut mixer = initial.state.tracks[3].mixer.clone();
    mixer.volume_db = -17.;
    let edited = client.execute_command(&Command::UpdateTrackMixer {
        track_id: initial.state.tracks[3].id,
        mixer,
    }).await.unwrap();
    let current: humhum_schema::ProjectVersion = edited.project_version.unwrap().into();
    assert!(client.proposal_operation(&adopt(base.clone(), base.clone())).await.is_err());
    for wrong_base in [
        humhum_schema::ProjectVersion { branch: "other".into(), ..base.clone() },
        humhum_schema::ProjectVersion { session_id: "another".into(), ..base.clone() },
        humhum_schema::ProjectVersion { head_commit: "unknown".into(), ..base.clone() },
    ] {
        assert!(client.proposal_operation(&adopt(wrong_base, current.clone())).await.is_err());
    }
    let ProposalResult::Adopted { version, warnings } = client
        .proposal_operation(&adopt(base.clone(), current.clone()))
        .await
        .unwrap() else { panic!() };
    assert!(warnings.is_empty());
    assert_eq!(version.sequence, current.sequence + 1);
    let applied = client.get_project_state().await.unwrap();
    assert_eq!(applied.state.tracks[3], edited.state.tracks[3]);
    let ClipContent::Symbolic(clip) = &applied.state.tracks[0].clips[0].content else { panic!() };
    for patch in &patches {
        let note = clip.notes.iter().find(|note| note.id == patch.note_id).unwrap();
        assert_eq!(Some(note.pitch), patch.pitch);
    }
    client.desktop_undo().await.unwrap();
    assert_eq!(client.get_project_state().await.unwrap().state, edited.state);

    let mut change = patches[0].clone();
    change.pitch = Some(97);
    let conflict = client.execute_command(&Command::PatchNotes {
        track_id: selection.track_id,
        clip_id: selection.clip_id,
        patches: vec![change],
    }).await.unwrap();
    assert!(client.proposal_operation(&adopt(base.clone(), conflict.project_version.unwrap().into()))
        .await.is_err());
    assert_eq!(client.get_project_state().await.unwrap().state, conflict.state);

    let missing = client.execute_command(&Command::DeleteNotes {
        track_id: selection.track_id,
        clip_id: selection.clip_id,
        note_ids: vec![selection.note_ids[0]],
    }).await.unwrap();
    assert!(client.proposal_operation(&adopt(base, missing.project_version.unwrap().into()))
        .await.is_err());
    assert_eq!(client.get_project_state().await.unwrap().state, missing.state);
    daemon.shutdown().await;
}

async fn check_handoff(c: &mut HumhumClient) {
    use humhum_schema::query::ProjectReceiptAction;
    let before = c.get_project_state().await.unwrap();
    let package = c
        .project_receipt(&ProjectReceiptAction::Handoff { dry: true })
        .await
        .unwrap();
    let path = PathBuf::from(c.get_workspace().await.unwrap().active.unwrap().root).join(package["directory"].as_str().unwrap());
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(path.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest["version"], json!(before.project_version));
    let audio = hound::WavReader::open(path.join("reference.wav")).unwrap();
    assert!(audio.duration() > 0);
    assert_eq!(manifest["frames"], audio.duration());
    assert!(manifest["tail_frames"].as_u64().unwrap() > 0);
    assert!(manifest["last_50ms_peak"].as_f64().unwrap().is_finite());
    for folder in ["reference.stems", "dry.stems"] {
        for entry in std::fs::read_dir(path.join(folder)).unwrap() {
            let stem = hound::WavReader::open(entry.unwrap().path()).unwrap();
            assert_eq!(audio.duration(), stem.duration());
            assert_eq!(audio.spec(), stem.spec());
        }
    }
    let data = std::fs::read(path.join("arrangement.mid")).unwrap();
    let midi = midly::Smf::parse(&data).unwrap();
    assert!(midi.tracks.len() > 1);
    let count=midi.tracks.iter().flatten().filter(|e|matches!(e.kind,midly::TrackEventKind::Midi{message:midly::MidiMessage::NoteOn{vel,..},..} if vel.as_int()!=0)).count();
    assert_eq!(manifest["midi"]["notes"], count);
    assert_eq!(
        manifest["tracks"].as_array().unwrap().len(),
        before.state.tracks.len()
    );
    assert_eq!(
        midi.tracks[0]
            .iter()
            .filter(|e| matches!(
                e.kind,
                midly::TrackEventKind::Meta(midly::MetaMessage::Tempo(_))
            ))
            .count(),
        before.state.global.tempo_map.len()
    );
    assert_eq!(
        midi.tracks[0]
            .iter()
            .filter(|e| matches!(
                e.kind,
                midly::TrackEventKind::Meta(midly::MetaMessage::TimeSignature(..))
            ))
            .count(),
        before.state.global.time_signatures.len()
    );
    assert!(midi.tracks[0].iter().any(|e| matches!(
        e.kind,
        midly::TrackEventKind::Meta(midly::MetaMessage::Tempo(_))
    )));
    assert!(midi.tracks[0].iter().any(|e| matches!(
        e.kind,
        midly::TrackEventKind::Meta(midly::MetaMessage::TimeSignature(..))
    )));
    assert!(
        path.join("arrangement.dawproject")
            .metadata()
            .unwrap()
            .len()
            > 100
    );
    assert_eq!(
        c.get_project_state().await.unwrap().project_version,
        before.project_version
    );
}

#[tokio::test]
async fn handoff_demo_keeps_version_and_alignment() {
    let root = tempfile::tempdir().unwrap();
    let daemon = start_server(DaemonConfig {
        addr: "127.0.0.1:0".into(),
        headless: true,
        preset: humhum_daemon::ProjectPreset::Demo,
        config_dir: Some(support::isolated(root.path().join("settings"))),
        ..Default::default()
    })
    .await
    .unwrap();
    let mut client = HumhumClient::connect(&daemon.bound_addr.to_string())
        .await
        .unwrap();
    use humhum_schema::{SendRoute, SoundSource, TempoPoint, TimeSignaturePoint, TrackKind};
    let demo = client.get_project_state().await.unwrap().state;
    let bus = TrackId::new();
    let mut commands = vec![
        Command::SetTempo {
            tempo_map: vec![
                TempoPoint { beat: 0., bpm: 96. },
                TempoPoint {
                    beat: 8.,
                    bpm: 102.,
                },
            ],
        },
        Command::SetTimeSignature {
            time_signatures: vec![
                TimeSignaturePoint {
                    beat: 0.,
                    numerator: 4,
                    denominator: 4,
                },
                TimeSignaturePoint {
                    beat: 8.,
                    numerator: 3,
                    denominator: 4,
                },
            ],
        },
        Command::AddTrack {
            track_id: bus,
            name: "Room".into(),
            kind: TrackKind::Bus,
            source: SoundSource::None,
            color: None,
            profile_id: None,
        },
    ];
    for t in &demo.tracks[..2] {
        commands.push(Command::SetTrackSends {
            track_id: t.id,
            sends: vec![SendRoute {
                target_bus: bus,
                gain_db: -12.,
                pre_fader: false,
            }],
        });
    }
    client
        .execute_command(&Command::Batch { commands })
        .await
        .unwrap();
    check_handoff(&mut client).await;
    daemon.shutdown().await;
}

#[tokio::test]
async fn change_kit_retain_notes_and_remeasure_bass_at_same_position() {
    use humhum_schema::{NativeSynthConfig, NativeSynthPreset, SoundSource};
    let root = tempfile::tempdir().unwrap();
    let daemon = start_server(DaemonConfig {
        addr: "127.0.0.1:0".into(),
        headless: true,
        preset: humhum_daemon::ProjectPreset::Demo,
        config_dir: Some(support::isolated(root.path().join("settings"))),
        ..Default::default()
    })
    .await
    .unwrap();
    let mut c = HumhumClient::connect(&daemon.bound_addr.to_string())
        .await
        .unwrap();
    let initial = c.get_project_state().await.unwrap().state;
    let drums = &initial.tracks[3];
    let mut kit = NativeSynthConfig::from_preset(NativeSynthPreset::DrumKit);
    kit.brightness = 0.28;
    let kit = SoundSource::NativeSynth(kit);
    assert_ne!(drums.source, kit);
    let switched = c
        .execute_command(&Command::SetTrackSource {
            track_id: drums.id,
            source: kit.clone(),
        })
        .await
        .unwrap();
    assert_eq!(switched.state.tracks[3].source, kit);
    assert_eq!(switched.state.tracks[3].clips, drums.clips);
    for i in [3, 2] {
        let t = &switched.state.tracks[i];
        let mut mixer = t.mixer.clone();
        mixer.solo = true;
        let mut level = vec![];
        for (k, gain) in [0., -6.].into_iter().enumerate() {
            mixer.volume_db = t.mixer.volume_db + gain;
            let cmd = Command::UpdateTrackMixer {
                track_id: t.id,
                mixer: mixer.clone(),
            };
            let path = root.path().join(format!("solo{i}-{k}.wav"));
            let result = c
                .render_proposal_excerpt(
                    switched.project_version.clone().unwrap(),
                    Some(&cmd),
                    BeatRange {
                        start_beat: 8.,
                        end_beat: 16.,
                    },
                    path.to_str().unwrap(),
                )
                .await
                .unwrap();
            let loudness = result.telemetry.integrated_lufs;
            assert!(loudness > -69.);
            level.push(loudness);
        }
        assert!(level[0] - level[1] > 4., "{level:?}");
    }
    assert_eq!(c.get_project_state().await.unwrap().state, switched.state);
    daemon.shutdown().await;
}
