mod support;
use humhum_api::HumhumClient;
use humhum_daemon::{DaemonConfig, start_server};
use humhum_schema::{
    BeatRange, ClipContent, Command, freeze::FreezeOperation, media::ImportMediaArgs,
};
use std::path::Path;

fn copy_bundle(source: &Path, destination: &Path) {
    std::fs::create_dir(destination).unwrap();
    for entry in std::fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        let target = destination.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_bundle(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

#[cfg(windows)]
#[tokio::test]
async fn frozen_vst3_sidechain_and_aux_play_through_restarted_daemon_without_plugin() {
    use humhum_schema::freeze::FreezePort;
    use humhum_schema::media::{ExportAudioArgs, ExportFormat};
    use humhum_schema::routing::{AudioRoute, EditAudioRoute};
    use humhum_schema::{
        DspKind, DspNodeId, DspSlot, PluginInstanceId, SoundSource, TrackId, TrackKind,
        TransportCommand, Vst3PluginConfig,
    };
    let temp = tempfile::tempdir().unwrap();
    let config = || DaemonConfig {
        addr: "127.0.0.1:0".into(),
        headless: true,
        config_dir:Some(support::isolated(temp.path().join("config"))),
        ..Default::default()
    };
    let fixture=Path::new(env!("CARGO_MANIFEST_DIR")).join("../../workers/vst3-juce-worker/build/HumHumBusProbe_artefacts/Release/VST3/HumHum Bus Probe.vst3");
    let plugin_path = temp.path().join("HumHum Bus Probe.vst3");
    copy_bundle(&fixture, &plugin_path);
    let daemon = start_server(config()).await.unwrap();
    let mut client = HumhumClient::connect(&daemon.bound_addr.to_string())
        .await
        .unwrap();
    let descriptor = client.scan_vst3_plugins(vec![plugin_path.display().to_string()]).await.unwrap().remove(0);
    client
        .new_project("Portable multibus".into(),None)
        .await
        .unwrap();
    let mut sources = vec![];
    for (name, amplitude) in [("main", 0.125_f32), ("key", -0.0625)] {
        let path = temp.path().join(format!("{name}.wav"));
        let mut w = hound::WavWriter::create(
            &path,
            hound::WavSpec {
                channels: 1,
                sample_rate: 48000,
                bits_per_sample: 32,
                sample_format: hound::SampleFormat::Float,
            },
        )
        .unwrap();
        for _ in 0..48_000 {
            w.write_sample(amplitude).unwrap();
        }
        w.finalize().unwrap();
        sources.push(path.to_string_lossy().into_owned());
    }
    let imported = client
        .import_media(&ImportMediaArgs { generated: None, scope: Default::default(),
            paths: sources,
            start_beat: 0.,
            target_track_id: None,
        })
        .await
        .unwrap();
    let main = imported.state.tracks[0].id;
    let key = imported.state.tracks[1].id;
    let bus = TrackId::new();
    let instance = PluginInstanceId::new();
    client
        .execute_command(&Command::Batch {
            commands: vec![
                Command::AddTrack {
                    track_id: bus,
                    name: "Return".into(),
                    color: None,
                    kind: TrackKind::Bus,
                    source: SoundSource::None,
                    profile_id: None,
                },
                Command::UpdateTrackMixer {track_id:main, mixer:humhum_schema::MixerChannel {volume_db:0.0,..Default::default()}},
                Command::UpdateTrackMixer {track_id:bus, mixer:humhum_schema::MixerChannel {volume_db:0.0,..Default::default()}},
                Command::InsertDspSlot {
                    track_id: main,
                    index: None,
                    slot: DspSlot {
                        id: DspNodeId::new(),
                        enabled: true,
                        kind: DspKind::ExternalVst3(Vst3PluginConfig {
                            instance_id: instance,
                            plugin_id: descriptor.plugin_id,
                            installation_id: descriptor.installation_id.unwrap(),
                            plugin_path: String::new(),
                            class_id: descriptor.class_id,
                            plugin_name: descriptor.name,
                            vendor: descriptor.vendor,
                            is_instrument: false,
                            reported_latency_samples: 0,
                            state_blob: None,
                            instrument_selection: None,
                        }),
                    },
                },
                Command::EditAudioRoute(EditAudioRoute {
                    route: AudioRoute::PluginOutput {
                        instance_id: instance,
                        bus_index: 1,
                        target_bus: bus,
                    },
                    enabled: true,
                }),
                Command::EditAudioRoute(EditAudioRoute {
                    route: AudioRoute::Sidechain {
                        source_track: key,
                        instance_id: instance,
                        bus_index: 1,
                        pre_fader: true,
                        gain_db: 0.,
                    },
                    enabled: true,
                }),
            ],
        })
        .await
        .unwrap();
    let detail = client.query_project(&humhum_schema::query::ProjectQuery::GetTrack(
        humhum_schema::query::GetTrackArgs { track_id: key, include_monitor_path: true, page: Default::default() }
    )).await.unwrap();
    let stages = detail["monitor_path"]["stages"].as_array().unwrap();
    let insert = stages.iter().find(|stage| stage["plugin"] == instance.to_string()).unwrap();
    assert_eq!(insert["kind"], "vst3_effect");
    assert_eq!(insert["plugin_stats"]["reported_latency_samples"], 0);
    assert!(insert["latency_samples"].as_u64().unwrap() > 0);
    assert!(insert["inputs"].as_array().unwrap().iter().any(|edge| edge["input_bus"] == 1));
    assert!(stages.iter().any(|stage| stage["kind"] == "master"));
    let export = |name: &str| ExportAudioArgs {
        path: name.into(),
        format: ExportFormat::Wav32Float,
        sample_rate: 48000,
        target_lufs: None,
        stems: true,
        range: Some(BeatRange {
            start_beat: 0.,
            end_beat: 1.,
        }),
    };
    let bundle=std::path::PathBuf::from(client.get_workspace().await.unwrap().active.unwrap().root);
    let baseline = client.export_audio(&export("before.wav")).await.unwrap();
    let aux = FreezePort {
        bus_index: 1,
        instance_id: Some(instance),
    };
    let partial = client
        .freeze_track(&FreezeOperation::Freeze {
            track_id: main,
            outputs: Some(vec![aux]),
        })
        .await
        .unwrap();
    assert_eq!(partial["ports"].as_array().unwrap().len(), 1);
    client
        .freeze_track(&FreezeOperation::Freeze {
            track_id: main,
            outputs: Some(vec![FreezePort {
                bus_index: 0,
                instance_id: None,
            }]),
        })
        .await
        .unwrap();
    let dir = temp.path().join("portable");
    client.save_project(humhum_schema::SaveProjectArgs{file_path:Some(dir.display().to_string()),..Default::default()}).await.unwrap();
    client.load_project(dir.to_str().unwrap()).await.unwrap();
    drop(client);
    daemon.shutdown().await;
    std::fs::rename(&plugin_path, temp.path().join("fixture-offline")).unwrap();
    let daemon = start_server(config()).await.unwrap();
    let mut client = HumhumClient::connect(&daemon.bound_addr.to_string())
        .await
        .unwrap();
    assert!(client.get_workspace().await.unwrap().active.is_none());
    let current = client.load_project(dir.to_str().unwrap()).await.unwrap();
    assert_eq!(current.state.name, "Portable multibus");
    assert_eq!(current.state.frozen_outputs.len(), 2);
    let after = client.export_audio(&export("after.wav")).await.unwrap();
    for (id, signal) in [(main, -0.0625_f32), (bus, 0.125)] {
        let stem = |paths: &[String]| {
            paths
                .iter()
                .find(|path| {
                    Path::new(path)
                        .file_stem()
                        .is_some_and(|name| name.to_string_lossy().contains(&id.to_string()))
                })
                .unwrap()
                .clone()
        };
        let a = humhum_audio::assets::load_audio_stereo(&bundle.join(stem(&baseline.stems)), None)
            .unwrap();
        let b =
            humhum_audio::assets::load_audio_stereo(&dir.join(stem(&after.stems)), None).unwrap();
        assert!(a.left.iter().any(|v| (v - signal).abs() < 1e-5),"port {id} expected {signal}, got {:?}", a.left.get(1000));
        assert!(a.left==b.left,"port {id} changed after freezing, first difference {:?}",a.left.iter().zip(&b.left).position(|(a,b)|a!=b));
    }
    let mut meters = client.subscribe_telemetry().await.unwrap();
    client
        .control_transport(&TransportCommand::Play)
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(4), async {
        loop {
            let frame = meters.message().await.unwrap().unwrap();
            if frame.is_playing
                && [main, bus].into_iter().all(|id| {
                    frame
                        .tracks
                        .iter()
                        .any(|t| t.track_id == id.to_string() && t.peak_l > 0.02)
                })
            {
                break;
            }
        }
    })
    .await
    .unwrap();
    client
        .control_transport(&TransportCommand::Stop)
        .await
        .unwrap();
    assert!(
        client
            .freeze_track(&FreezeOperation::Thaw {
                track_id: main,
                outputs: None
            })
            .await
            .is_err()
    );
    assert_eq!(
        client.get_project_state().await.unwrap().project_version,
        current.project_version
    );
    daemon.shutdown().await;
}

#[tokio::test]
async fn freeze_refresh_thaw_and_portable_reopen_preserve_mix_and_history() {
    let temp = tempfile::tempdir().unwrap();
    let daemon = start_server(DaemonConfig {
        addr: "127.0.0.1:0".into(),
        headless: true,
        config_dir:Some(support::isolated(temp.path().join("config"))),
        ..Default::default()
    })
    .await
    .unwrap();
    let mut client = HumhumClient::connect(&daemon.bound_addr.to_string())
        .await
        .unwrap();
    client.new_project("Freeze".into(),None).await.unwrap();
    let original = temp.path().join("source.wav");
    let mut file = hound::WavWriter::create(
        &original,
        hound::WavSpec {
            channels: 1,
            sample_rate: 48_000,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        },
    )
    .unwrap();
    for i in 0..12_000 {
        file.write_sample((i as f32 * 0.12).sin() * 0.1).unwrap();
    }
    file.finalize().unwrap();
    let project = client
        .import_media(&ImportMediaArgs { generated: None, scope: Default::default(),
            paths: vec![original.to_string_lossy().into_owned()],
            start_beat: 0.0,
            target_track_id: None,
        })
        .await
        .unwrap();
    let track = &project.state.tracks[0];
    let range = Some(BeatRange {
        start_beat: 0.,
        end_beat: 0.5,
    });
    let before = temp.path().join("before.wav");
    let after = temp.path().join("after.wav");
    client
        .render_scratch(range, Some(before.to_str().unwrap()), None, &[])
        .await
        .unwrap();
    let freeze = FreezeOperation::Freeze {
        track_id: track.id,
        outputs: Some(vec![humhum_schema::freeze::FreezePort {
            bus_index: 0,
            instance_id: None,
        }]),
    };
    client.freeze_track(&freeze).await.unwrap();
    client
        .render_scratch(range, Some(after.to_str().unwrap()), None, &[])
        .await
        .unwrap();
    let a = humhum_audio::assets::load_audio_stereo(&before, None).unwrap();
    let b = humhum_audio::assets::load_audio_stereo(&after, None).unwrap();
    assert_eq!(a.left, b.left);
    assert!(a.left.iter().any(|v| v.abs() > 0.05));
    let mut mix = track.mixer.clone();
    mix.volume_db = -8.;
    let mixed = client
        .execute_command(&Command::UpdateTrackMixer {
            track_id: track.id,
            mixer: mix,
        })
        .await
        .unwrap();
    assert!(!mixed.state.frozen_outputs[0].stale);
    let muted = client
        .execute_command(&Command::SetClipMuted {
            track_id: track.id,
            clip_id: track.clips[0].id,
            muted: true,
        })
        .await
        .unwrap();
    assert!(muted.state.frozen_outputs[0].stale);
    let dir = temp.path().join("old");
    client.save_project(humhum_schema::SaveProjectArgs{file_path:Some(dir.display().to_string()),..Default::default()}).await.unwrap();
    let bound = client.get_project_state().await.unwrap();
    let head = bound.project_version.as_ref().unwrap().head_commit.as_str();
    let frozen = &bound.state.frozen_outputs[0];
    assert!(matches!(&frozen.clip.content, ClipContent::Audio(a)
        if Path::new(&a.file_path).is_relative() && dir.join(&a.file_path).is_file()));
    let portable_audio = temp.path().join("portable-before.wav");
    client.render_scratch(range, Some(portable_audio.to_str().unwrap()), None, &[]).await.unwrap();
    let expected = humhum_audio::assets::load_audio_stereo(&portable_audio, None).unwrap();
    assert!(expected.left.iter().any(|sample| sample.abs() > 0.01));
    let copied = temp.path().join("copy");
    copy_bundle(&dir, &copied);
    let copy_daemon = start_server(DaemonConfig {
        addr: "127.0.0.1:0".into(),
        headless: true,
        config_dir: Some(temp.path().join("copy-config")),
        project_path: Some(copied.clone()),
        ..Default::default()
    }).await.unwrap();
    let mut copy_client = HumhumClient::connect(&copy_daemon.bound_addr.to_string()).await.unwrap();
    let copy_state = copy_client.get_project_state().await.unwrap();
    assert_eq!(copy_state.project_version.unwrap().head_commit, head);
    assert!(matches!(&copy_state.state.frozen_outputs[0].clip.content, ClipContent::Audio(a)
        if Path::new(&a.file_path).is_relative() && copied.join(&a.file_path).is_file()));
    let from_copy = temp.path().join("from-copy.wav");
    copy_client.render_scratch(range, Some(from_copy.to_str().unwrap()), None, &[]).await.unwrap();
    assert!(std::fs::read(from_copy).unwrap() == std::fs::read(&portable_audio).unwrap());
    drop(copy_client);
    copy_daemon.shutdown().await;
    // A streaming reader on a child WAV pins its ancestor on Windows. Save As must
    // release this bundle immediately while the same daemon keeps the new bundle active.
    let active = temp.path().join("active");
    client.save_project(humhum_schema::SaveProjectArgs{file_path:Some(active.display().to_string()),..Default::default()}).await.unwrap();
    let moved = temp.path().join("moved");
    std::fs::rename(dir, &moved).unwrap();
    std::fs::rename(&original, temp.path().join("unavailable-original.wav")).unwrap();
    let reopened = client.load_project(moved.to_str().unwrap()).await.unwrap();
    assert_eq!(reopened.project_version.unwrap().head_commit, head);
    assert!(
        matches!(&reopened.state.frozen_outputs[0].clip.content, ClipContent::Audio(a) if Path::new(&a.file_path).is_relative() && moved.join(&a.file_path).is_file())
    );
    let from_moved = temp.path().join("portable-after.wav");
    client.render_scratch(range, Some(from_moved.to_str().unwrap()), None, &[]).await.unwrap();
    let moved_audio = humhum_audio::assets::load_audio_stereo(&from_moved, None).unwrap();
    assert_eq!(moved_audio.left, expected.left);
    assert_eq!(moved_audio.right, expected.right);
    client.freeze_track(&freeze).await.unwrap();
    client
        .render_scratch(range, Some(after.to_str().unwrap()), None, &[])
        .await
        .unwrap();
    assert!(
        humhum_audio::assets::load_audio_stereo(&after, None)
            .unwrap()
            .left
            .iter()
            .all(|v| v.abs() < 1e-6)
    );
    client
        .freeze_track(&FreezeOperation::Thaw {
            track_id: track.id,
            outputs: None,
        })
        .await
        .unwrap();
    assert!(
        client
            .get_project_state()
            .await
            .unwrap()
            .state
            .frozen_outputs
            .is_empty()
    );
    assert_eq!(client.undo().await.unwrap().state.frozen_outputs.len(), 1);
    daemon.shutdown().await;
}
