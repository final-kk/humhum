mod support;
use humhum_api::HumhumClient;
use humhum_daemon::{DaemonConfig, start_server};
use humhum_schema::{
    AudioClip, BeatRange, Clip, ClipContent, ClipId, Command, SoundSource, TrackId, TrackKind,
    device::{AudioInput, RecordCommand, SetTrackInputArgs, TrackInput},
    history::HistoryTarget,
    query::{GetTrackArgs, ProjectQuery},
    takes::*,
};

#[tokio::test]
async fn auditions_original_comp_and_history_without_moving_head_and_reopens_routes() {
    let root = tempfile::tempdir().unwrap();
    let daemon = start_server(DaemonConfig {
        addr: "127.0.0.1:0".into(),
        headless: true,
        config_dir:Some(support::isolated(root.path().join("config"))),
        ..Default::default()
    })
    .await
    .unwrap();
    let mut client = HumhumClient::connect(&daemon.bound_addr.to_string())
        .await
        .unwrap();
    client.new_project("Takes".into(),None).await.unwrap();
    let make = |label: &str, frequency: f32| {
        let path = root.path().join(format!("{label}.wav"));
        let mut wav = hound::WavWriter::create(
            &path,
            hound::WavSpec {
                channels: 1,
                sample_rate: 48_000,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )
        .unwrap();
        for i in 0..48_000 {
            wav.write_sample(
                (8000. * (std::f32::consts::TAU * frequency * i as f32 / 48_000.).sin()) as i16,
            )
            .unwrap();
        }
        wav.finalize().unwrap();
        Clip {
            id: ClipId::new(),
            name: label.into(),
            start_beat: 0.,
            duration_beats: 2.,
            muted: false,
            content: ClipContent::Audio(AudioClip {
                generation: None,
                warp: None,
                file_path: path.to_string_lossy().into_owned(),
                trim_start_sec: 0.,
                gain_db: 0.,
                fade_in_ms: 0.,
                fade_out_ms: 0.,
                source_window: None,
            }),
        }
    };
    let (track_id, group_id) = (TrackId::new(), ClipId::new());
    let bus_id = TrackId::new();
    let first = make("first", 220.);
    let first_id = first.id;
    let other = make("other", 660.);
    let other_id = other.id;
    let range = BeatRange {
        start_beat: 0.,
        end_beat: 1.,
    };
    let route = TrackInput::Audio {
        channels: AudioInput::Mono { channel: 2 },
    };
    client
        .execute_command(&Command::Batch {
            commands: vec![
                Command::AddTrack {
                    track_id,
                    name: "Input 2".into(),
                    kind: TrackKind::Audio,
                    color: None,
                    source: SoundSource::AudioPlayer,
                    profile_id: None,
                },
                Command::AddTrack {
                    track_id: bus_id,
                    name: "Recorded takes".into(),
                    kind: TrackKind::Bus,
                    color: None,
                    source: SoundSource::None,
                    profile_id: None,
                },
                Command::UpdateTrackMixer {
                    track_id,
                    mixer: humhum_schema::MixerChannel {
                        output_target: humhum_schema::OutputTarget::Bus { bus_id },
                        ..Default::default()
                    },
                },
                Command::SetTrackInput(SetTrackInputArgs {
                    track_id,
                    input: Some(route),
                }),
                Command::AddRecordedTakes {
                    group: TakeGroup {
                        id: group_id,
                        track_id,
                        comp: vec![CompSegment {
                            clip_id: ClipId::new(),
                            children: vec![],
                            selection: TakeSelection {
                                take_id: first.id,
                                range,
                                crossfade_ms: 0.,
                            },
                        }],
                        takes: vec![first, other],
                    },
                },
            ],
        })
        .await
        .unwrap();
    let lane_waveforms = client
        .get_clip_waveforms(vec![first_id.to_string(), other_id.to_string()], 48)
        .await
        .unwrap();
    assert_eq!(lane_waveforms.clips.len(), 2);
    assert!(lane_waveforms.clips.iter().all(|clip| {
        clip.peaks.len() == 48 && clip.peaks.iter().any(|peak| *peak > 0.05)
    }));
    client
        .freeze_track(&humhum_schema::freeze::FreezeOperation::Freeze {
            track_id: bus_id,
            outputs: None,
        })
        .await
        .unwrap();
    let before = client
        .get_project_state()
        .await
        .unwrap()
        .project_version
        .unwrap()
        .head_commit;
    let checked = |source| RangeAudition {
        range,
        source,
        include_audio: true,
    };
    let (receipt, initial) = client
        .audition_range(&checked(AuditionSource::Comp {
            group_id,
            solo: true,
        }))
        .await
        .unwrap();
    assert_eq!(receipt["commit_hash"], before);
    let (_, compare) = client
        .audition_range(&checked(AuditionSource::Take {
            group_id,
            take_id: other_id,
            solo: true,
        }))
        .await
        .unwrap();
    let mut wav = hound::WavReader::new(std::io::Cursor::new(&compare)).unwrap();
    assert_eq!(wav.spec().sample_rate, 24_000);
    assert_eq!(wav.duration(), 12_000);
    assert!(
        wav.samples::<i16>()
            .any(|x| x.unwrap().unsigned_abs() > 100)
    );
    assert_ne!(initial, compare);
    assert!(
        client
            .audition_range(&RangeAudition {
                range: BeatRange {
                    start_beat: 0.,
                    end_beat: 100.
                },
                source: AuditionSource::Mix,
                include_audio: true
            })
            .await
            .is_err()
    );
    assert_eq!(
        client
            .get_project_state()
            .await
            .unwrap()
            .project_version
            .unwrap()
            .head_commit,
        before
    );
    client
        .execute_command(&Command::EditTakeComp {
            operation_id: ClipId::new(),
            edit: EditTakeComp {
                group_id,
                edit: CompEdit::Select {
                    selection: TakeSelection {
                        take_id: other_id,
                        range,
                        crossfade_ms: 0.,
                    },
                },
            },
        })
        .await
        .unwrap();
    let (_, picked) = client
        .audition_range(&checked(AuditionSource::Comp {
            group_id,
            solo: true,
        }))
        .await
        .unwrap();
    assert_eq!(picked, compare);
    let (_, history) = client
        .audition_range(&checked(AuditionSource::History {
            target: HistoryTarget::Commit { hash: before },
        }))
        .await
        .unwrap();
    assert_eq!(history, initial);
    let playing = client.get_project_state().await.unwrap().state.tracks[0].clips[0].id;
    client
        .execute_command(&Command::SplitClip {
            track_id,
            clip_id: playing,
            right_clip_id: ClipId::new(),
            split_beat: 0.375,
        })
        .await
        .unwrap();
    let split_bundle = root.path().join("Split");
    client.save_project(humhum_schema::SaveProjectArgs{file_path:Some(split_bundle.display().to_string()),..Default::default()}).await.unwrap();
    client.load_project(split_bundle.to_str().unwrap()).await.unwrap();
    let (_, split_preview) = client
        .audition_range(&checked(AuditionSource::Comp {
            group_id,
            solo: true,
        }))
        .await
        .unwrap();
    assert_eq!(split_preview, compare);
    client
        .execute_command(&Command::EditTakeComp {
            operation_id: ClipId::new(),
            edit: EditTakeComp {
                group_id,
                edit: CompEdit::Select {
                    selection: TakeSelection {
                        take_id: first_id,
                        range,
                        crossfade_ms: 0.,
                    },
                },
            },
        })
        .await
        .unwrap();
    let (_, after_reselect) = client
        .audition_range(&checked(AuditionSource::Mix))
        .await
        .unwrap();
    assert_eq!(
        after_reselect, initial,
        "old split children must not remain audible in the mix"
    );
    let bundle = root.path().join("Takes");
    client.save_project(humhum_schema::SaveProjectArgs{file_path:Some(bundle.display().to_string()),..Default::default()}).await.unwrap();
    client.new_project("Scratch".into(),None).await.unwrap();
    client.load_project(bundle.to_str().unwrap()).await.unwrap();
    let detail = client
        .query_project(&ProjectQuery::GetTrack(GetTrackArgs {
            include_monitor_path: true,
            track_id,
            page: Default::default(),
        }))
        .await
        .unwrap();
    assert_eq!(detail["input"], serde_json::to_value(route).unwrap());
    assert_eq!(detail["take_groups"][0]["take_count"], 2);
    let main_head = client.get_project_state().await.unwrap().project_version.unwrap().head_commit;
    client.manage_branch(&humhum_schema::BranchCommand::Create {
        name: "Comp alternative".into(), from: None, switch_to: true,
    }).await.unwrap();
    client.execute_command(&Command::SetProjectMeta { name: "Comp alternate mix".into() }).await.unwrap();
    let copy = root.path().join("SavedAs");
    let editing = client.get_project_state().await.unwrap();
    let target = checked(AuditionSource::Take { group_id, take_id: other_id, solo: true });
    let expected_audio = client.audition_range(&target).await.unwrap().1;
    let invalid = root.path().join("not-a-directory");
    std::fs::write(&invalid, b"occupied").unwrap();
    assert!(client.save_project(humhum_schema::SaveProjectArgs{file_path:Some(invalid.display().to_string()),..Default::default()}).await.is_err());
    assert_eq!(client.get_project_state().await.unwrap().project_version, editing.project_version);
    let take = editing.state.all_clips().find(|clip| clip.id == other_id).unwrap();
    let ClipContent::Audio(audio) = &take.content else { panic!("expected an audio take") };
    assert!(std::path::Path::new(&audio.file_path).is_relative());
    let original = &bundle.join(&audio.file_path);
    let hidden = root.path().join("temporarily-missing.wav");
    std::fs::rename(original, &hidden).unwrap();
    assert!(client.save_project(humhum_schema::SaveProjectArgs{file_path:Some(copy.display().to_string()),..Default::default()}).await.is_err());
    assert!(!copy.exists(), "a failed initial Save As must not publish a partial package");
    assert_eq!(client.get_project_state().await.unwrap().project_version, editing.project_version);
    std::fs::rename(hidden, original).unwrap();
    client.save_project(humhum_schema::SaveProjectArgs{file_path:Some(copy.display().to_string()),..Default::default()}).await.unwrap();
    std::fs::rename(&bundle, root.path().join("MovedOriginal")).unwrap();
    let active = client.get_project_state().await.unwrap();
    let mut expected=editing.project_version.clone().unwrap();
    let activated=active.project_version.as_ref().unwrap();
    assert_ne!(activated.session_id,expected.session_id);
    expected.session_id.clone_from(&activated.session_id);
    assert_eq!(activated,&expected);
    assert_eq!(active.branches, editing.branches);
    assert_eq!(active.can_undo, editing.can_undo);
    assert_eq!(active.can_redo, editing.can_redo);
    let destination = copy.canonicalize().unwrap();
    {
        let core = daemon.shared.core.lock().unwrap();
        assert_eq!(core.store.active_branch(), "Comp alternative");
        assert!(!core.current_plan.audio_clips.is_empty());
        assert!(core.current_plan.audio_clips.iter().all(|clip| std::path::Path::new(&clip.file_path).canonicalize().unwrap().starts_with(&destination)));
    }
    for event in active.state.all_clips() {
        if let ClipContent::Audio(audio) = &event.content {
            assert!(std::path::Path::new(&audio.file_path).is_relative() && destination.join(&audio.file_path).is_file());
        }
    }
    assert_eq!(client.audition_range(&target).await.unwrap().1, expected_audio);
    assert_eq!(client.get_clip_waveforms(vec![other_id.to_string()], 48).await.unwrap().clips.len(), 1);
    client.undo().await.unwrap();
    assert_eq!(client.redo().await.unwrap().project_version.unwrap().head_commit,
        editing.project_version.as_ref().unwrap().head_commit);
    assert_eq!(client.audition_range(&target).await.unwrap().1, expected_audio);
    let main = client.manage_branch(&humhum_schema::BranchCommand::Switch { name: "main".into() }).await.unwrap();
    assert_eq!(main.project_version.unwrap().head_commit, main_head);
    assert_eq!(client.audition_range(&target).await.unwrap().1, expected_audio);
    let calibration = client
        .control_recording(&RecordCommand::SetCalibration {
            offset_samples: 128,
        })
        .await
        .unwrap();
    assert_eq!(calibration.recording_offset_samples, 128);
    daemon.shutdown().await;
}
