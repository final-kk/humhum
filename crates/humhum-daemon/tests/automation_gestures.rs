mod support;
use humhum_api::HumhumClient;
use humhum_daemon::{DaemonConfig, start_server};
use humhum_schema::{
    Command, SoundSource, TrackId, TrackKind, TransportCommand,
    automation::{AutomationGesture as Gesture, AutomationMode, AutomationTarget},
};

#[tokio::test]
async fn automation_transport_commits_once_and_cancel_leaves_no_history() {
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
    client.new_project("Automation".into(),None).await.unwrap();
    let track = TrackId::new();
    client
        .execute_command(&Command::AddTrack {
            track_id: track,
            name: "Channel".into(),
            color: None,
            kind: TrackKind::Audio,
            source: SoundSource::AudioPlayer,
            profile_id: None,
        })
        .await
        .unwrap();
    let source=temp.path().join("constant.wav");
    let mut wav=hound::WavWriter::create(&source,hound::WavSpec{channels:1,sample_rate:48000,bits_per_sample:32,sample_format:hound::SampleFormat::Float}).unwrap();
    for _ in 0..480_000 {wav.write_sample(0.125_f32).unwrap();}
    wav.finalize().unwrap();
    client.import_media(&humhum_schema::media::ImportMediaArgs { generated: None, scope: Default::default(),paths:vec![source.to_string_lossy().into_owned()],target_track_id:Some(track),start_beat:0.}).await.unwrap();
    let mut meters=client.subscribe_telemetry().await.unwrap();
    let baseline = client
        .get_project_state()
        .await
        .unwrap()
        .project_version
        .unwrap();
    let arm = Gesture::Arm {
        mode: AutomationMode::Latch,
        track_id: Some(track),
        target: AutomationTarget::Volume,
        initial_value: 0.,
    };
    let pass = client.automation_gesture(&arm).await.unwrap();
    let id = pass["pass_id"].as_str().unwrap().parse().unwrap();
    client
        .control_transport(&TransportCommand::Play)
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(90)).await;
    client
        .automation_gesture(&Gesture::Touch {
            pass_id: id,
            value: -11.,
        })
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(55)).await;
    client
        .automation_gesture(&Gesture::Move {
            pass_id: id,
            value: -18.,
        })
        .await
        .unwrap();
    let latch = client
        .automation_gesture(&Gesture::Release { pass_id: id })
        .await
        .unwrap();
    assert_eq!(latch["writing"], true);
    tokio::time::timeout(std::time::Duration::from_secs(3),async {
        loop {
            let frame=meters.message().await.unwrap().unwrap();
            let expected=0.125*10.0_f32.powf(-18.0/20.);
            if frame.is_playing && frame.tracks.iter().any(|t|t.track_id==track.to_string() && (t.peak_l-expected).abs()<1e-4) {break;}
        }
    }).await.unwrap();
    assert_eq!(
        client.get_project_state().await.unwrap().project_version,
        Some(baseline.clone())
    );
    tokio::time::sleep(std::time::Duration::from_millis(70)).await;
    client
        .control_transport(&TransportCommand::Stop)
        .await
        .unwrap();
    let saved = client.get_project_state().await.unwrap();
    assert_eq!(
        saved.project_version.unwrap().revision,
        baseline.revision + 1
    );
    let lane = &saved.state.automation[0];
    assert!(lane.points.iter().any(|p| p.value == -18.));
    assert_eq!(lane.points.last().unwrap().value, 0.);
    assert!(client.undo().await.unwrap().state.automation.is_empty());
    let version = client.get_project_state().await.unwrap().project_version;
    let pass = client.automation_gesture(&arm).await.unwrap();
    client
        .automation_gesture(&Gesture::Cancel {
            pass_id: pass["pass_id"].as_str().unwrap().parse().unwrap(),
        })
        .await
        .unwrap();
    assert_eq!(
        client.get_project_state().await.unwrap().project_version,
        version
    );
    daemon.shutdown().await;
}
