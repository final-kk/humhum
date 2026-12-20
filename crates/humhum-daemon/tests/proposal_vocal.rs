mod support;
use humhum_api::HumhumClient;
use humhum_daemon::{DaemonConfig, start_server};
use humhum_schema::agent::{ProposalOperation, ProposalResult, SavedProposal};
use humhum_schema::command::{NotePatch, ProjectEditGroup};
use humhum_schema::vocal::{VocalAction, VocalEdit, VocalEdits};
use humhum_schema::{
    BeatRange, Clip, ClipContent, ClipId, Command, NativeSynthConfig, NoteId, SemanticNote,
    SoundSource, SymbolicClip, TrackId, TrackKind,
};
use serde_json::json;
use std::path::PathBuf;

#[tokio::test]
#[ignore = "requires a local DiffSinger voicebank and the packaged vocal renderer"]
async fn auditions_an_edited_sung_phrase_and_saves_an_aligned_pair() {
    let app = PathBuf::from(
        std::env::var_os("HUMHUM_VOCAL_ACCEPTANCE_APP").expect("packaged vocal renderer directory"),
    );
    let destination = PathBuf::from(
        std::env::var_os("HUMHUM_VOCAL_ACCEPTANCE_OUTPUT").expect("fixture output directory"),
    );
    let temporary = tempfile::tempdir().unwrap();
    let config_dir = support::isolated(temporary.path().join("settings"));
    // The isolated app has no installed voices. Only expose the requested test bank directory.
    let voicebanks = std::env::var("HUMHUM_VOCAL_ACCEPTANCE_VOICEBANKS")
        .expect("explicit directory containing the qixuan bank and vocoder");
    assert!(std::path::Path::new(&voicebanks).is_absolute());
    let file = config_dir.join("paths.json");
    let mut paths: humhum_schema::ResourcePaths =
        serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    paths.diffsinger_search_paths = vec![voicebanks];
    paths.include_default_diffsinger_paths = false;
    std::fs::write(file, serde_json::to_vec(&paths).unwrap()).unwrap();
    let daemon = start_server(DaemonConfig {
        addr: "127.0.0.1:0".into(),
        headless: true,
        config_dir: Some(config_dir),
        app_root: Some(app),
        ..Default::default()
    })
    .await
    .unwrap();
    let mut client = HumhumClient::connect(&daemon.bound_addr.to_string())
        .await
        .unwrap();
    let (voices, _) = client
        .vocal_operation(&VocalAction::ListVoices)
        .await
        .unwrap();
    let voice = voices["voices"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["voice"]["voice_id"] == "qixuan")
        .expect("installed qixuan voicebank");
    let bundle = destination.join("Vocal-AB");
    client
        .new_project("歌声 AB 验收".into(), Some(bundle.display().to_string()))
        .await
        .unwrap();
    let track_id = TrackId::new();
    let clip_id = ClipId::new();
    let command = serde_json::from_value(json!({
        "type":"submit_vocal_score",
        "destination": {
            "type":"new_track","track_id":track_id,"track_name":"歌声",
            "voice":voice["voice"],"clip_id":clip_id,"clip_name":"你好","start_beat":1.0,"duration_beats":4.0
        },
        "notes":[
            {"note_key":"first","pitch":64,"start_beat":0.0,"duration_beats":1.25,"velocity":0.8},
            {"note_key":"second","pitch":67,"start_beat":1.25,"duration_beats":1.5,"velocity":0.8}
        ],
        "lyrics":{"type":"text","text":"你好"}
    })).unwrap();
    let piano_track = TrackId::new();
    let piano_clip = ClipId::new();
    let piano_note = NoteId::new();
    let state = client
        .execute_command(&Command::Batch {
            commands: vec![
                command,
                Command::AddTrack {
                    track_id: piano_track,
                    name: "钢琴".into(),
                    color: None,
                    kind: TrackKind::Instrument,
                    source: SoundSource::NativeSynth(NativeSynthConfig::default()),
                    profile_id: None,
                },
                Command::AddClip {
                    track_id: piano_track,
                    clip: Clip {
                        id: piano_clip,
                        name: "伴奏".into(),
                        start_beat: 1.0,
                        duration_beats: 4.0,
                        muted: false,
                        content: ClipContent::Symbolic(SymbolicClip {
                            drummer: None,
                            midi_events: Vec::new(),
                            notes: vec![SemanticNote {
                                channel: 1,
                                id: piano_note,
                                pitch: 48,
                                start_beat: 0.0,
                                duration_beats: 2.5,
                                velocity: 0.55,
                                articulation: Default::default(),
                                humanize_offset_ms: 0.0,
                                performance: None,
                            }],
                            ..Default::default()
                        }),
                    },
                },
            ],
        })
        .await
        .unwrap();
    let version = state.project_version.unwrap();
    client.save_project(Default::default()).await.unwrap();
    let ClipContent::Symbolic(phrase) = &state.state.tracks[0].clips[0].content else {
        panic!("expected a vocal phrase")
    };
    let mut syllable = phrase.vocal.as_ref().unwrap().syllables[1].clone();
    assert_eq!(syllable.text, "好");
    syllable.pronunciation = Some("你".into());
    let vocal_edit = Command::ApplyVocalEdits(VocalEdits {
        track_id,
        clip_id,
        edits: vec![VocalEdit::SetSyllable { syllable }],
    });
    let piano_edit = |velocity| Command::PatchNotes {
        track_id: piano_track,
        clip_id: piano_clip,
        patches: vec![NotePatch {
            note_id: piano_note,
            channel: None,
            pitch: None,
            start_beat: None,
            duration_beats: None,
            velocity: Some(velocity),
        }],
    };
    let edited = Command::Batch {
        commands: vec![vocal_edit.clone(), piano_edit(0.85)],
    };
    let range = BeatRange {
        start_beat: 0.75,
        end_beat: 4.0,
    };
    let a = humhum_paths::ensure_directory(&bundle, "agent")
        .unwrap()
        .join("before.wav");
    let b = bundle.join("agent/after.wav");
    let baseline = client
        .render_proposal_excerpt(version.clone(), None, range, a.to_str().unwrap())
        .await
        .unwrap();
    let candidate = client
        .render_proposal_excerpt(version.clone(), Some(&edited), range, b.to_str().unwrap())
        .await
        .unwrap();
    let a_pcm = humhum_audio::assets::load_audio_stereo(&a, None).unwrap();
    let b_pcm = humhum_audio::assets::load_audio_stereo(&b, None).unwrap();
    assert_eq!(a_pcm.len(), b_pcm.len());
    assert_eq!(a_pcm.sample_rate, b_pcm.sample_rate);
    assert!(a_pcm.left.iter().any(|sample| sample.abs() > 0.01));
    assert!(b_pcm.left.iter().any(|sample| sample.abs() > 0.01));
    assert!(
        a_pcm
            .left
            .iter()
            .zip(&b_pcm.left)
            .any(|(a, b)| (a - b).abs() > 0.01)
    );
    let after = client.get_project_state().await.unwrap();
    assert_eq!(after.project_version.as_ref(), Some(&version));
    assert_eq!(after.state, state.state);
    let id = uuid::Uuid::new_v4();
    client
        .proposal_operation(&ProposalOperation::Save {
            proposal: SavedProposal {
                id,
                summary: "歌声咬字与伴奏力度".into(),
                base: version.into(),
                range,
                groups: vec![
                    ProjectEditGroup {
                        summary: "调整「好」的发音".into(),
                        commands: vec![vocal_edit],
                    },
                    ProjectEditGroup {
                        summary: "提高伴奏音符力度".into(),
                        commands: vec![piano_edit(0.85)],
                    },
                ],
                selection: vec![0, 1],
                a_lufs: baseline.telemetry.integrated_lufs,
                b_lufs: candidate.telemetry.integrated_lufs,
                seconds: baseline.telemetry.duration_sec,
                independent_candidate_seconds: None,
            },
            a_path: "agent/before.wav".into(),
            b_path: "agent/after.wav".into(),
        })
        .await
        .unwrap();

    let manually_edited = client.execute_command(&piano_edit(0.65)).await.unwrap();
    client.save_project(Default::default()).await.unwrap();
    client.load_project(bundle.to_str().unwrap()).await.unwrap();
    let listed = client
        .proposal_operation(&ProposalOperation::List)
        .await
        .unwrap();
    assert!(
        matches!(listed, ProposalResult::List { proposals } if proposals.iter().any(|proposal| proposal.id == id))
    );
    let prepare = |selection| ProposalOperation::Prepare {
        id,
        selection,
        target_branch: None,
    };
    assert!(
        client
            .proposal_operation(&prepare(vec![0, 1]))
            .await
            .is_err()
    );
    let selected = client.proposal_operation(&prepare(vec![0])).await.unwrap();
    let ProposalResult::Prepared {
        version,
        command,
        range,
    } = selected
    else {
        panic!("expected the disjoint vocal group to remain applicable")
    };
    let refreshed_a = temporary.path().join("refreshed-before.wav");
    let refreshed_b = temporary.path().join("refreshed-after.wav");
    client
        .render_proposal_excerpt(
            version.clone().into(),
            None,
            range,
            refreshed_a.to_str().unwrap(),
        )
        .await
        .unwrap();
    client
        .render_proposal_excerpt(
            version.clone().into(),
            Some(&command),
            range,
            refreshed_b.to_str().unwrap(),
        )
        .await
        .unwrap();
    let refreshed_a = humhum_audio::assets::load_audio_stereo(&refreshed_a, None).unwrap();
    let refreshed_b = humhum_audio::assets::load_audio_stereo(&refreshed_b, None).unwrap();
    assert_eq!(refreshed_a.len(), a_pcm.len());
    assert_eq!(refreshed_b.len(), a_pcm.len());
    assert!(
        refreshed_a
            .left
            .iter()
            .zip(&refreshed_b.left)
            .any(|(a, b)| (a - b).abs() > 0.01)
    );
    let committed = client
        .execute_command_at(&command, Some(version.into()), "saved-proposal")
        .await
        .unwrap();
    assert_eq!(committed.state.tracks[1], manually_edited.state.tracks[1]);
    let ClipContent::Symbolic(phrase) = &committed.state.tracks[0].clips[0].content else {
        panic!("expected a vocal phrase after adoption")
    };
    let syllable = &phrase.vocal.as_ref().unwrap().syllables[1];
    assert_eq!(syllable.text, "好");
    assert_eq!(syllable.pronunciation.as_deref(), Some("你"));
    client
        .proposal_operation(&ProposalOperation::Complete {
            id,
            version: committed.project_version.unwrap().into(),
        })
        .await
        .unwrap();
    let undone = client.undo().await.unwrap();
    assert_eq!(undone.state, manually_edited.state);
    println!(
        "{} aligned frames in {} at {} Hz",
        a_pcm.len(),
        bundle.display(),
        a_pcm.sample_rate
    );
    daemon.shutdown().await;
}

#[tokio::test]
async fn project_vocal_status_is_version_bound_and_empty_project_does_not_wait() {
    use humhum_schema::vocal::VocalStatusArgs;
    let tmp = tempfile::tempdir().unwrap();
    let daemon = start_server(DaemonConfig {
        addr: "127.0.0.1:0".into(),
        headless: true,
        config_dir: Some(support::isolated(tmp.path().join("settings"))),
        ..Default::default()
    })
    .await
    .unwrap();
    let mut client = HumhumClient::connect(&daemon.bound_addr.to_string())
        .await
        .unwrap();
    client.new_project("synthesis".into(), None).await.unwrap();
    let action = |seconds| VocalAction::Status {
        args: VocalStatusArgs {
            wait_seconds: Some(seconds),
        },
    };
    let (v, _) = client.vocal_operation(&action(30)).await.unwrap();
    assert_eq!(v["complete"], true);
    assert_eq!(v["clips"], json!([]));
    assert!(v["version"]["revision"].is_number());
    assert!(client.vocal_operation(&action(31)).await.is_err());
}

#[tokio::test]
#[ignore = "requires lang bank and local vocal worker"]
async fn preview_tuning_before_adoption() {
    use humhum_schema::vocal::*;
    let app = PathBuf::from(
        std::env::var_os("HUMHUM_VOCAL_ACCEPTANCE_APP").expect("packaged vocal renderer directory"),
    );
    let destination = PathBuf::from(
        std::env::var_os("HUMHUM_VOCAL_ACCEPTANCE_OUTPUT").expect("fixture output directory"),
    );
    let temporary = tempfile::tempdir().unwrap();
    let config_dir = support::isolated(temporary.path().join("settings"));
    // The isolated app has no installed voices. Only expose the requested test bank directory.
    let voicebanks = std::env::var("HUMHUM_VOCAL_ACCEPTANCE_VOICEBANKS")
        .expect("explicit directory containing the lang bank and vocoder");
    assert!(std::path::Path::new(&voicebanks).is_absolute());
    let file = config_dir.join("paths.json");
    let mut paths: humhum_schema::ResourcePaths =
        serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    paths.diffsinger_search_paths = vec![voicebanks];
    paths.include_default_diffsinger_paths = false;
    std::fs::write(file, serde_json::to_vec(&paths).unwrap()).unwrap();
    let daemon = start_server(DaemonConfig {
        addr: "127.0.0.1:0".into(),
        headless: true,
        config_dir: Some(config_dir),
        app_root: Some(app),
        ..Default::default()
    })
    .await
    .unwrap();
    let mut client = HumhumClient::connect(&daemon.bound_addr.to_string())
        .await
        .unwrap();
    let (voices, _) = client
        .vocal_operation(&VocalAction::ListVoices)
        .await
        .unwrap();
    let voice = voices["voices"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["voice"]["voice_id"] == "lang")
        .expect("installed lang voicebank");
    let bundle = destination.join("Vocal-Tuning");
    client
        .new_project("歌声 AB 验收".into(), Some(bundle.display().to_string()))
        .await
        .unwrap();
    let track_id = TrackId::new();
    let clip_id = ClipId::new();
    let command = serde_json::from_value(json!({
        "type":"submit_vocal_score",
        "destination": {
            "type":"new_track","track_id":track_id,"track_name":"歌声",
            "voice":voice["voice"],"clip_id":clip_id,"clip_name":"你好","start_beat":1.0,"duration_beats":4.0
        },
        "notes":[
            {"note_key":"first","pitch":64,"start_beat":0.0,"duration_beats":0.85,"velocity":0.8},
            {"note_key":"second","pitch":67,"start_beat":1.25,"duration_beats":1.5,"velocity":0.8}
        ],
        "lyrics":{"type":"text","text":"你好"}
    })).unwrap();

    let version = client
        .execute_command(&command)
        .await
        .unwrap()
        .project_version
        .unwrap();
    let id = vocal_note_id(clip_id, "first");
    let last = vocal_note_id(clip_id, "second");
    let initial = client
        .execute_command(&Command::ApplyVocalEdits(VocalEdits {
            track_id,
            clip_id,
            edits: vec![
                VocalEdit::SetBreath {
                    note_id: id,
                    duration_ms: 100,
                },
                VocalEdit::SetSetup {
                    setup: VocalSetup {
                        speaker: Some("soft".into()),
                        ..Default::default()
                    },
                },
                VocalEdit::Paint {
                    region: VocalRegion {
                        parameter: VocalParameter::PitchCents,
                        mode: CurveMode::Absolute,
                        start_beat: 0.,
                        end_beat: 0.75,
                        points: vec![VocalPoint {
                            beat: 0.,
                            value: 6400.,
                        }],
                        fade_ms: 0,
                        fade_trim_beats: None,
                    },
                },
            ],
        }))
        .await
        .unwrap()
        .project_version
        .unwrap();
    assert_ne!(version, initial);
    let (mut reply, _) = client
        .vocal_operation(&VocalAction::Render { track_id, clip_id })
        .await
        .unwrap();
    for _ in 0..240 {
        if reply["render_summary"]["pending"] == 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        reply = client
            .vocal_operation(&VocalAction::Inspect { track_id, clip_id })
            .await
            .unwrap()
            .0;
    }
    assert_eq!(reply["render_summary"]["ready"], 1, "{}", reply["phrases"]);
    let phrase_id = reply["phrases"][0]["phrase_id"]
        .as_str()
        .unwrap()
        .to_string();
    let (trace, _) = client
        .vocal_operation(&VocalAction::Traces {
            track_id,
            clip_id,
            query: TraceQuery {
                phrase_id: phrase_id.clone(),
                parameter: Some(VocalParameter::PitchCents),
                max_points: Some(16),
                start_seconds: Some(0.),
                end_seconds: Some(0.3),
            },
        })
        .await
        .unwrap();
    let target = trace["traces"]["target"]["pitch_cents"].as_array().unwrap();
    assert_eq!(target.len(), 16);
    assert!(target.iter().all(|v| v.as_f64() == Some(6400.)));
    let take = VocalTake {
        end_note_id: last,
        scope: TakeScope::Both,
        seed: 3,
    };
    let audition = |candidate| VocalAction::ReadAudio {
        track_id,
        clip_id,
        phrase_id: phrase_id.clone(),
        candidate,
        offset_seconds: None,
        duration_seconds: None,
    };
    let (_, original) = client.vocal_operation(&audition(None)).await.unwrap();
    let (check, preview) = client
        .vocal_operation(&audition(Some(VocalCandidate {
            note_id: last,
            take: Some(take.clone()),
        })))
        .await
        .unwrap();
    assert_ne!(preview, original);
    assert_eq!(check["version"], reply["version"]);
    client
        .execute_command(&Command::ApplyVocalEdits(VocalEdits {
            track_id,
            clip_id,
            edits: vec![VocalEdit::SetTake {
                note_id: last,
                take: Some(take),
            }],
        }))
        .await
        .unwrap();
    let (after, _) = client
        .vocal_operation(&VocalAction::Inspect { track_id, clip_id })
        .await
        .unwrap();
    let (_, adopted) = client
        .vocal_operation(&VocalAction::ReadAudio {
            track_id,
            clip_id,
            phrase_id: after["phrases"][0]["phrase_id"].as_str().unwrap().into(),
            candidate: None,
            offset_seconds: None,
            duration_seconds: None,
        })
        .await
        .unwrap();
    assert_eq!(preview.len(), adopted.len());
    assert!(preview == adopted);
}
