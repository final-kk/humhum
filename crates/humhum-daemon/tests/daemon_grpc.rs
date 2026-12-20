mod support;
use humhum_api::HumhumClient;
use humhum_daemon::{DaemonConfig, start_server, start_server_with_progress};
use humhum_schema::agent::{PhraseAudition, PhraseNote};
use humhum_schema::history::{
    CompareProjectVersionsArgs, CreateCheckpointArgs, HistoryOperation, HistoryTarget,
    ListProjectHistoryArgs, MoveBranchHeadArgs, ProjectHistory,
};
use humhum_schema::project_load::ProjectLoadStage;
use humhum_schema::{
    BranchCommand, Command, NativeSynthConfig, NativeSynthPreset, SoundSource, TrackId, TrackKind, TransportCommand,
};
use tokio_stream::StreamExt;

#[tokio::test]
async fn project_load_reports_real_work_and_preserves_the_active_project_on_failure() {
    let directory = tempfile::tempdir().unwrap();
    let handle = start_server(DaemonConfig {
        preset:humhum_daemon::ProjectPreset::Demo,
        addr: "127.0.0.1:0".into(),
        headless: true,
        config_dir:Some(support::isolated(directory.path().join("config"))),
        ..Default::default()
    }).await.unwrap();
    let mut client = HumhumClient::connect(&handle.bound_addr.to_string()).await.unwrap();
    client.execute_command(&Command::SetProjectMeta { name: "Saved project".into() }).await.unwrap();
    let path = directory.path().join("progress");
    client.save_project(humhum_schema::SaveProjectArgs{file_path:Some(path.display().to_string()),..Default::default()}).await.unwrap();
    client.execute_command(&Command::SetProjectMeta { name: "Active project".into() }).await.unwrap();
    let before = client.get_project_state().await.unwrap();

    let mut failed_progress = Vec::new();
    let failure = client.load_project_with_progress(directory.path().join("missing").to_str().unwrap(), |update| {
        failed_progress.push(update);
    }).await;
    assert!(failure.is_err());
    assert!(matches!(failed_progress[0].stage, ProjectLoadStage::ReadingProject));
    assert_eq!(client.get_project_state().await.unwrap().project_version, before.project_version);

    let mut events = Vec::new();
    let opened = client.load_project_with_progress(path.to_str().unwrap(), |update| events.push(update)).await.unwrap();
    assert_eq!(opened.state.name, "Saved project");
    assert!(matches!(events[0].stage, ProjectLoadStage::ReadingProject));
    assert!(events.windows(2).all(|pair| pair[0].elapsed_ms <= pair[1].elapsed_ms));
    assert!(events.iter().any(|update| matches!(update.stage, ProjectLoadStage::RestoringHistory { completed: 2, total: 2 })));
    assert!(events.iter().any(|update| matches!(update.stage, ProjectLoadStage::PreparingPlugins { completed: 0, total: 0, .. })));
    let stages = events.iter().rev().take(3).map(|update| &update.stage).collect::<Vec<_>>();
    assert!(matches!(stages.as_slice(), [ProjectLoadStage::ActivatingProject, ProjectLoadStage::PreparingMedia, ProjectLoadStage::CompilingPlayback]));
    assert_eq!(client.get_project_state().await.unwrap().project_version, opened.project_version);
    handle.shutdown().await;
}

#[tokio::test]
async fn startup_and_switch_publish_track_issues_without_aborting_the_project() {
    use humhum_schema::{AudioClip, Clip, ClipContent, ClipId, PluginInstanceId, Vst3PluginConfig};
    use humhum_schema::startup::StartupProgress;

    let directory = tempfile::tempdir().unwrap();
    let project_path = directory.path().join("partial");
    let healthy_path = directory.path().join("healthy");
    let mut project = humhum_state::create_demo_project();
    project.name = "Project with unavailable tracks".into();
    let plugin_track = project.tracks[0].id;
    let media_track = project.tracks[1].id;
    project.tracks[0].source = SoundSource::ExternalVst3(Vst3PluginConfig {
        instance_id: PluginInstanceId::new(),
        plugin_id: "fixture:no-library".into(),
        installation_id:String::new(),plugin_path: String::new(),
        class_id: Some("00000000000000000000000000000001".into()),
        plugin_name: "Unavailable instrument".into(),
        vendor: String::new(),
        is_instrument: true,
        reported_latency_samples: 0,
        state_blob: None,
        instrument_selection: None,
    });
    let media = directory.path().join("fixture.wav");
    let mut wav = hound::WavWriter::create(&media, hound::WavSpec {
        channels: 1, sample_rate: 48_000, bits_per_sample: 16, sample_format: hound::SampleFormat::Int,
    }).unwrap();
    wav.write_sample(100_i16).unwrap();
    wav.finalize().unwrap();
    project.tracks[1].clips.push(Clip {
        id: ClipId::new(),
        name: "Unavailable recording".into(),
        start_beat: 0.0,
        duration_beats: 1.0,
        muted: false,
        content: ClipContent::Audio(AudioClip {
            generation: None,
            file_path: media.to_string_lossy().into_owned(),
            trim_start_sec: 0.0,
            gain_db: 0.0,
            fade_in_ms: 0.0,
            fade_out_ms: 0.0,
            source_window: None,
            warp: None,
        }),
    });
    humhum_state::ProjectStore::new(project).save_to_dir(&project_path).unwrap();
    let mut archived = std::fs::read_dir(project_path.join("history").join("assets")).unwrap();
    std::fs::remove_file(archived.next().unwrap().unwrap().path()).unwrap();
    assert!(archived.next().is_none());
    humhum_state::ProjectStore::with_demo().save_to_dir(&healthy_path).unwrap();

    let config_dir = directory.path().join("config");
    humhum_daemon::config_store::ConfigStore::load(humhum_paths::AppPaths::resolve(Some(&config_dir),None).unwrap()).unwrap()
        .set_last_project_path(healthy_path.to_str().unwrap()).unwrap();
    let progress = std::sync::Mutex::new(Vec::new());
    let daemon = start_server_with_progress(DaemonConfig {
        addr: "127.0.0.1:0".into(),
        headless: true,
        config_dir:Some(support::isolated(config_dir)),
        project_path: Some(project_path.clone()),
        ..Default::default()
    }, Some(&|update: StartupProgress| progress.lock().unwrap().push(update))).await.unwrap();
    let progress = progress.into_inner().unwrap();
    assert!(matches!(progress[0].progress.stage, ProjectLoadStage::ReadingProject));
    assert!(progress.iter().any(|update| matches!(update.progress.stage,
        ProjectLoadStage::PreparingPlugins { completed: 1, total: 1, .. })));
    assert!(matches!(progress.last().unwrap().progress.stage, ProjectLoadStage::ActivatingProject));
    assert_eq!(progress.last().unwrap().project.as_deref(), Some("Project with unavailable tracks"));

    let mut client = HumhumClient::connect(&daemon.bound_addr.to_string()).await.unwrap();
    let opened = client.get_project_state().await.unwrap();
    let issues = opened.track_issues;
    assert_eq!(opened.state.tracks.len(), 4);
    assert_eq!(issues.len(), 2);
    assert!(issues.iter().any(|issue| issue.track_id == Some(plugin_track)
        && issue.code == "vst3_load_failed" && issue.label == "Unavailable instrument" && !issue.message.is_empty()));
    assert!(issues.iter().any(|issue| issue.track_id == Some(media_track)
        && issue.code == "audio_clip_load_failed" && !issue.message.is_empty()));

    let mut events = client.subscribe_state().await.unwrap();
    let edit = client.execute_command(&Command::SetProjectMeta { name: "Editable".into() }).await.unwrap();
    assert_eq!(edit.track_issues, issues);
    let event = events.message().await.unwrap().unwrap();
    assert_eq!(humhum_api::client::decode_track_issues(&event.track_issues_json).unwrap(), issues);
    assert!(client.load_project(healthy_path.to_str().unwrap()).await.unwrap().track_issues.is_empty());
    let switched = client.load_project(project_path.to_str().unwrap()).await.unwrap();
    assert_eq!(switched.state.name, "Project with unavailable tracks");
    assert_eq!(switched.track_issues, issues);
    daemon.shutdown().await;
}

#[tokio::test]
async fn playing_edits_send_state_patches_to_desktop_and_preserve_canonical_state_and_chunks() {
    use humhum_schema::{
        Clip, ClipContent, DspKind, DspNodeId, DspSlot, EqParams, LiveParamCommand,
        PluginInstanceId, StatePatch, SymbolicClip, TempoPoint, Vst3PluginConfig,
    };

    let config = tempfile::tempdir().unwrap();
    let project_dir = config.path().join("heavy");
    let eq_slot_id = DspNodeId::new();
    let vst3_slot_id = DspNodeId::new();
    let blobs = humhum_state::BlobStore::new();
    let canonical_blob = blobs
        .put(b"canonical-vst3-blob-0123456789".to_vec())
        .unwrap();

    let mut seeded = humhum_state::ProjectStore::with_demo().current_state().as_ref().clone();
    seeded.tracks[0].dsp_chain.insert(0, DspSlot {
        id: eq_slot_id,
        enabled: true,
        kind: DspKind::ParametricEq(EqParams::default()),
    });
    seeded.tracks[0].dsp_chain.insert(1, DspSlot {
        id: vst3_slot_id,
        enabled: true,
        kind: DspKind::ExternalVst3(Vst3PluginConfig {
            instance_id: PluginInstanceId::new(),
            plugin_id: "test-fx".into(),
            installation_id:String::new(),plugin_path: String::new(),
            class_id: Some("00000000000000000000000000000001".into()),
            plugin_name: "TestSynth".into(),
            vendor: "TestVendor".into(),
            is_instrument: false,
            state_blob: Some(canonical_blob.clone()),
            reported_latency_samples: 0,
            instrument_selection: None,
        }),
    });
    humhum_state::ProjectStore::with_blobs(seeded, blobs)
        .save_to_dir(&project_dir)
        .unwrap();

    let handle = start_server(DaemonConfig {
        addr: "127.0.0.1:0".into(),
        headless: true,
        config_dir:Some(support::isolated(config.path().to_path_buf())),
        ..Default::default()
    }).await.unwrap();
    let mut client = HumhumClient::connect(&handle.bound_addr.to_string()).await.unwrap();
    let loaded_ui = client.desktop_load_project(project_dir.to_str().unwrap()).await.unwrap();
    assert!(!loaded_ui.track_issues.is_empty());

    let full_state = client.get_project_state().await.unwrap();
    let ui_state = client.get_desktop_project_state().await.unwrap();
    assert_eq!(ui_state.revision, full_state.revision);
    let track = &ui_state.state.tracks[0];
    let ui_vst3 = match &track.dsp_chain[1].kind {
        DspKind::ExternalVst3(cfg) => cfg,
        other => panic!("expected vst3 slot, got {other:?}"),
    };
    assert_eq!(ui_vst3.state_blob.as_deref(), Some(canonical_blob.as_str()));

    let mut desktop = client.subscribe_desktop_state().await.unwrap();
    let mut legacy = client.subscribe_state().await.unwrap();
    client.control_transport(&TransportCommand::Play).await.unwrap();

    // 1. LiveParamCommand preview while playing: zero revision/sequence change.
    let before_live = client.get_agent_status().await.unwrap().version.unwrap();
    client.set_live_param(&LiveParamCommand::SetTrackVolume {
        track_id: track.id,
        volume_db: -11.0,
    }).await.unwrap();
    let after_live = client.get_agent_status().await.unwrap().version.unwrap();
    assert_eq!(before_live, after_live);

    // 2. Desktop track mixer commit emits TrackMixer patch, empty state_json, and clears live override.
    let mut mixer = track.mixer.clone();
    mixer.volume_db = -8.5;
    mixer.pan = 0.3;
    let command = Command::UpdateTrackMixer { track_id: track.id, mixer: mixer.clone() };
    let reply = client.execute_desktop_command(&command, ui_state.project_version).await.unwrap();
    assert!(reply.can_undo);
    assert!(matches!(reply.patch, StatePatch::TrackMixer { track_id, mixer: ref patched }
        if track_id == track.id && patched.volume_db == mixer.volume_db && patched.pan == mixer.pan));

    let event = desktop.message().await.unwrap().unwrap();
    assert!(event.state_json.is_empty());
    assert_eq!(event.project_version, reply.project_version);
    assert!(matches!(serde_json::from_str::<StatePatch>(&event.state_patch_json).unwrap(),
        StatePatch::TrackMixer { track_id, .. } if track_id == track.id));
    let event = legacy.message().await.unwrap().unwrap();
    assert!(event.state_patch_json.is_empty());
    let snapshot: humhum_schema::ProjectState = serde_json::from_str(&event.state_json).unwrap();
    assert_eq!(snapshot.tracks[0].mixer, mixer);

    // 3. Desktop native EQ DSP commit uses fast plan path and emits TrackDsp patch.
    let mut updated_eq = EqParams::default();
    updated_eq.bands[0].gain_db = 4.5;
    let dsp_reply = client.execute_desktop_command(
        &Command::UpdateDspSlot {
            track_id: track.id,
            slot: DspSlot {
                id: eq_slot_id,
                enabled: true,
                kind: DspKind::ParametricEq(updated_eq),
            },
        },
        reply.project_version,
    ).await.unwrap();
    assert!(matches!(dsp_reply.patch, StatePatch::TrackDsp { track_id, .. } if track_id == track.id));
    let _ = desktop.message().await.unwrap().unwrap();
    let _ = legacy.message().await.unwrap().unwrap();

    // 4. Desktop UI bypass toggle preserves state_blob in canonical state.
    let mut bypassed_vst3_slot = ui_state.state.tracks[0].dsp_chain[1].clone();
    bypassed_vst3_slot.enabled = false;
    let bypass_reply = client.execute_desktop_command(
        &Command::UpdateDspSlot { track_id: track.id, slot: bypassed_vst3_slot },
        dsp_reply.project_version,
    ).await.unwrap();
    let StatePatch::TrackDsp { dsp_chain, .. } = &bypass_reply.patch else {
        panic!("expected TrackDsp patch, got {:?}", bypass_reply.patch);
    };
    let DspKind::ExternalVst3(patched_cfg) = &dsp_chain[1].kind else { panic!("expected vst3") };
    assert_eq!(patched_cfg.state_blob.as_deref(), Some(canonical_blob.as_str()));
    let _ = desktop.message().await.unwrap().unwrap();
    let _ = legacy.message().await.unwrap().unwrap();

    let canonical_after = client.get_project_state().await.unwrap();
    let DspKind::ExternalVst3(canonical_cfg) = &canonical_after.state.tracks[0].dsp_chain[1].kind else { panic!("expected vst3") };
    assert_eq!(canonical_cfg.state_blob.as_deref(), Some(canonical_blob.as_str()));
    assert!(!canonical_after.state.tracks[0].dsp_chain[1].enabled);

    // 5. Master, clip upsert, and global edits emit their respective domain patches.
    let master_reply = client.execute_desktop_command(
        &Command::UpdateMasterBus { volume_db: Some(-2.0), dsp_chain: None },
        bypass_reply.project_version,
    ).await.unwrap();
    assert!(matches!(master_reply.patch, StatePatch::MasterBus { ref master } if master.volume_db == -2.0));
    let _ = desktop.message().await.unwrap().unwrap();
    let _ = legacy.message().await.unwrap().unwrap();

    let clip_reply = client.execute_desktop_command(
        &Command::AddClip {
            track_id: track.id,
            clip: Clip {
                id: humhum_schema::ClipId::new(),
                name: "Lead".into(),
                start_beat: 0.0,
                duration_beats: 4.0,
                muted: false,
                content: ClipContent::Symbolic(SymbolicClip::default()),
            },
        },
        master_reply.project_version,
    ).await.unwrap();
    assert!(matches!(clip_reply.patch, StatePatch::ClipUpsert { track_id, .. } if track_id == track.id));
    let _ = desktop.message().await.unwrap().unwrap();
    let _ = legacy.message().await.unwrap().unwrap();

    let tempo_reply = client.execute_desktop_command(
        &Command::SetTempo { tempo_map: vec![TempoPoint { beat: 0.0, bpm: 128.0 }] },
        clip_reply.project_version,
    ).await.unwrap();
    assert!(matches!(tempo_reply.patch, StatePatch::Global { ref global } if global.tempo_map[0].bpm == 128.0));

    let undo_reply = client.desktop_undo().await.unwrap();
    assert!(matches!(undo_reply.patch, StatePatch::FullSnapshot { .. }));
    assert!(undo_reply.can_redo);

    // Constraints live alongside global, so a Global patch leaves detached editors stale.
    let constraint = ui_state.state.constraints[0].clone();
    let constraint_id = constraint.id();
    let removed = client.execute_desktop_command(
        &Command::DeleteConstraint { constraint_id },
        undo_reply.project_version,
    ).await.unwrap();
    assert!(matches!(removed.patch, StatePatch::FullSnapshot { state }
        if state.constraints.iter().all(|item| item.id() != constraint_id)));
    let restored = client.execute_desktop_command(
        &Command::UpsertConstraint { constraint },
        removed.project_version,
    ).await.unwrap();
    assert!(matches!(restored.patch, StatePatch::FullSnapshot { state }
        if state.constraints.iter().any(|item| item.id() == constraint_id)));
    handle.shutdown().await;
}

#[tokio::test]
async fn daemon_grpc_end_to_end_and_state_stream() {
    let config = tempfile::tempdir().unwrap();
    let handle = start_server(DaemonConfig {
        preset:humhum_daemon::ProjectPreset::Demo,
        addr: "127.0.0.1:0".to_string(),
        headless: true,
        config_dir:Some(support::isolated(config.path().to_path_buf())),
        ..Default::default()
    })
    .await
    .expect("start headless daemon");

    let addr = handle.bound_addr.to_string();
    let mut client = HumhumClient::connect(&addr).await.expect("connect client");

    let info = client.get_daemon_info().await.expect("daemon info");
    assert!(info.headless);
    assert_eq!(info.sample_rate, 48_000);

    let initial = client.get_project_state().await.expect("initial state");
    assert_eq!(initial.state.tracks.len(), 4);
    assert_eq!(initial.active_branch, "main");

    let transport_before = client.get_agent_status().await.unwrap();
    let mut telemetry = client.subscribe_telemetry().await.unwrap();
    let enabled = client.control_transport(&TransportCommand::SetMetronome { enabled: true }).await.unwrap();
    assert!(enabled.metronome_enabled);
    let metronome_status = client.get_agent_status().await.unwrap();
    assert!(metronome_status.metronome_enabled);
    assert!(metronome_status.transport_generation > transport_before.transport_generation);
    assert_eq!(metronome_status.version, transport_before.version);
    client.control_transport(&TransportCommand::TestTone { duration_ms: 500 }).await.unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        while let Some(frame) = telemetry.next().await {
            let frame = frame.unwrap();
            if frame.metronome_enabled && frame.master_peak_l > 0.03 {
                assert!(!frame.is_playing);
                assert_eq!(frame.playhead_beat, 0.0);
                return;
            }
        }
        panic!("no paused test tone received");
    }).await.unwrap();

    let mut state_stream = client.subscribe_state().await.expect("subscribe state");
    let base_version = initial.project_version.expect("initial project version");
    let preview_id = uuid::Uuid::new_v4();
    let audition = PhraseAudition::Start {
        id: preview_id, track_id: initial.state.tracks[0].id, start_beat: Some(0.0), duration_beats: 2.0,
        notes: vec![PhraseNote { pitch: 67, velocity: 0.8, start_beat: 0.0, duration_beats: 1.0 }],
    };
    assert!(client.control_phrase_audition(&audition).await.is_err());
    let mut audition_client = client.clone().with_command_guard(base_version.clone(), "phrase-preview".into());
    assert_eq!(audition_client.control_phrase_audition(&audition).await.unwrap(), 1572);
    let during = client.get_agent_status().await.unwrap();
    assert!(!during.playing);
    assert_eq!(during.beat, 0.0);
    assert_eq!(during.version.as_ref(), Some(&base_version));
    assert_eq!(client.control_phrase_audition(&PhraseAudition::Stop { id: preview_id }).await.unwrap(), 0);

    let mut bound = client.clone().with_project_binding(base_version.clone(), "ordinary-agent-write".into());
    let rename = Command::SetProjectMeta { name: "Reviewed title".into() };
    let preview = client.preview_command(&rename, base_version.clone()).await.expect("preview rename");
    assert_eq!(preview.project_version.as_ref(), Some(&base_version));
    assert_eq!(preview.diffs.len(), 1);
    let after_preview = client.get_project_state().await.expect("preview state");
    assert_eq!(after_preview.state.name, initial.state.name);
    assert_eq!(after_preview.project_version.as_ref(), Some(&base_version));

    let new_track_id = TrackId::new();
    let reply = client
        .execute_command(&Command::AddTrack {
            track_id: new_track_id,
            name: "Counter Melody".into(),
            color: None,
            kind: TrackKind::Instrument,
            source: SoundSource::NativeSynth(NativeSynthConfig::from_preset(
                NativeSynthPreset::ElectricPiano,
            )),
            profile_id: Some("native_keys".into()),
        })
        .await
        .expect("execute add track");
    assert_eq!(reply.state.tracks.len(), 5);
    assert!(audition_client.control_phrase_audition(&audition).await.unwrap_err().to_string().contains("project version changed"));

    let ev = tokio::time::timeout(std::time::Duration::from_secs(2), state_stream.next())
        .await
        .expect("stream timeout")
        .expect("stream item")
        .expect("stream ok");
    assert_eq!(ev.revision, reply.revision);
    let changed_version = ev.project_version.expect("state event version");
    assert!(changed_version.sequence > base_version.sequence);
    assert!(client.execute_command_at(&rename, Some(base_version), "stale")
        .await.unwrap_err().to_string().contains("project version changed"));
    let latest = bound.get_project_state().await.expect("bound read observes the current revision");
    assert_eq!(latest.revision, changed_version.revision);
    assert!(latest.state.tracks.iter().any(|track| track.id == new_track_id));
    let reviewed = client.execute_command_at(&rename, Some(changed_version.clone()), "reviewed")
        .await.expect("commit fresh preview");
    assert_eq!(reviewed.state.name, "Reviewed title");
    let updated = state_stream.next().await.expect("agent state event").expect("state event ok");
    assert_eq!(updated.call_id, "reviewed");
    assert!(client.execute_command_at(&rename, Some(changed_version), "reviewed")
        .await.is_err());

    let ordinary = bound.execute_command(&Command::SetProjectMeta { name: "Ordinary edit".into() })
        .await.expect("write should not require the original revision");
    let committed = ordinary.project_version.expect("commit version from the write");
    assert_eq!(committed.revision, ordinary.revision);
    let ordinary_event = state_stream.next().await.unwrap().unwrap();
    assert_eq!(ordinary_event.call_id, "ordinary-agent-write");
    assert_eq!(ordinary_event.project_version, Some(committed));

    let br_reply = client
        .manage_branch(&BranchCommand::Create {
            name: "exp-1".into(),
            from: None,
            switch_to: true,
        })
        .await
        .expect("create branch");
    assert_eq!(br_reply.active_branch, "exp-1");
    assert_eq!(br_reply.branches.len(), 2);
    assert!(bound.get_project_state().await.unwrap_err().to_string().contains("project or branch changed"));
    assert!(bound.execute_command(&rename).await.unwrap_err().to_string().contains("project or branch changed"));

    let bounce = client
        .render_and_analyze(None, None)
        .await
        .expect("render and analyze");
    assert!(bounce.telemetry.integrated_lufs > -45.0);
    assert_eq!(bounce.telemetry.spectrum_bands.len(), 64);
    assert_eq!(bounce.version, br_reply.project_version);

    let render_dir = tempfile::tempdir().unwrap();
    let master = render_dir.path().join("master.wav");
    let stems = render_dir.path().join("stems");
    std::fs::create_dir(&stems).unwrap();
    let target = initial.state.tracks[0].id;
    let preview = client.render_scratch(
        Some(humhum_schema::BeatRange { start_beat: 0.0, end_beat: 16.0 }),
        master.to_str(), stems.to_str(), &[target],
    ).await.expect("render master with only the requested stem");
    assert_eq!(preview.version, br_reply.project_version);
    let reader = hound::WavReader::open(&master).unwrap();
    assert_eq!(reader.spec().channels, 2);
    assert!(reader.into_samples::<i32>().any(|sample| sample.is_ok_and(|sample| sample != 0)));
    let files = std::fs::read_dir(&stems).unwrap().map(|entry| entry.unwrap().file_name()).collect::<Vec<_>>();
    assert_eq!(files, [std::ffi::OsString::from(format!("{target}.wav"))]);
    let stem = hound::WavReader::open(stems.join(format!("{target}.wav"))).unwrap();
    assert_eq!(stem.spec().channels, 2);

    handle.shutdown().await;
}

#[tokio::test]
async fn checkpoint_and_fork_survive_reopen_and_audition() {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("versioned");
    let config = temp.path().join("config");
    let start = DaemonConfig {
        preset:humhum_daemon::ProjectPreset::Demo,
        addr: "127.0.0.1:0".into(), headless: true, config_dir:Some(support::isolated(config)),
        ..Default::default()
    };
    let daemon = start_server(start.clone()).await.unwrap();
    let mut client = HumhumClient::connect(&daemon.bound_addr.to_string()).await.unwrap();
    let initial = client.get_project_state().await.unwrap().project_version.unwrap();
    let pinned = client.execute_command(&Command::SetProjectMeta { name: "Pinned mix".into() }).await
        .unwrap().project_version.unwrap();
    let target = HistoryTarget::Checkpoint { name: "Before edits".into() };
    let checkpoint = client.project_history(&HistoryOperation::Checkpoint { args: CreateCheckpointArgs { persist: false,
        name: "Before edits".into(), description: Some("Take to preserve".into()), target: None,
    } }, None).await.unwrap();
    assert_eq!(checkpoint["checkpoint"]["commit"], pinned.head_commit);
    assert_eq!(client.get_agent_status().await.unwrap().version.unwrap(), pinned);

    assert_eq!(client.undo().await.unwrap().project_version.unwrap().head_commit, initial.head_commit);
    let child = client.execute_command(&Command::SetProjectMeta { name: "Alternate mix".into() }).await.unwrap();
    assert!(!child.can_redo);
    let child = child.project_version.unwrap();

    let args = MoveBranchHeadArgs { target: target.clone() };
    let preview = client.project_history(&HistoryOperation::InspectMove { args: args.clone() }, None)
        .await.unwrap();
    assert_eq!(preview["movement"]["relation"], "diverged");
    assert_eq!(preview["movement"]["from"], child.head_commit);
    client.manage_branch(&BranchCommand::Create {
        name: "alternate".into(), from: None, switch_to: false,
    }).await.unwrap();
    let moved = client.project_history(&HistoryOperation::Move { args: args.clone() }, Some(child.clone())).await;
    assert!(moved.unwrap_err().to_string().contains("project version changed"));
    client.save_project(humhum_schema::SaveProjectArgs{file_path:Some(project.display().to_string()),..Default::default()}).await.unwrap();
    daemon.shutdown().await;

    let daemon = start_server(DaemonConfig { project_path: Some(project), ..start }).await.unwrap();
    let mut client = HumhumClient::connect(&daemon.bound_addr.to_string()).await.unwrap();
    let reopened = client.get_project_state().await.unwrap().project_version.unwrap();
    assert_ne!(reopened.session_id, child.session_id);
    assert_eq!(reopened.head_commit, child.head_commit);
    let first: ProjectHistory = serde_json::from_value(client.project_history(&HistoryOperation::List {
        args: ListProjectHistoryArgs { view: Default::default(), branch: Some("main".into()), limit: Some(1), cursor: None },
    }, None).await.unwrap()).unwrap();
    assert_eq!(first.commits[0].hash, child.head_commit);
    assert_eq!(first.commits[0].parents, std::slice::from_ref(&initial.head_commit));
    assert_eq!(first.checkpoints[0].commit, pinned.head_commit);
    assert_eq!(first.branches.len(), 2);
    let second: ProjectHistory = serde_json::from_value(client.project_history(&HistoryOperation::List {
        args: ListProjectHistoryArgs { view: Default::default(), branch: Some("main".into()), cursor: first.next_cursor, limit: Some(1) },
    }, None).await.unwrap()).unwrap();
    assert_eq!(second.commits[0].hash, pinned.head_commit);
    assert_eq!(second.commits[0].parents, [initial.head_commit]);
    let diff = client.project_history(&HistoryOperation::Compare { args: CompareProjectVersionsArgs {
        from: target.clone(), to: None,
    } }, None).await.unwrap();
    assert_eq!(diff["changed_project_fields"], serde_json::json!(["name"]));

    let wav = temp.path().join("pinned.wav");
    let rendered = client.render_history_excerpt(&target,
        humhum_schema::BeatRange { start_beat: 0.0, end_beat: 4.0 }, wav.to_str().unwrap()).await.unwrap();
    assert_eq!(rendered.commit_hash.as_ref(), Some(&pinned.head_commit));
    assert!(rendered.telemetry.integrated_lufs > -60.0);
    assert!(hound::WavReader::open(&wav).unwrap().duration() > 0);
    assert_eq!(client.get_agent_status().await.unwrap().version.unwrap(), reopened);

    let moved = client.project_history(&HistoryOperation::Move { args }, Some(reopened)).await.unwrap();
    assert_eq!(moved["committed_version"]["head_commit"], pinned.head_commit);
    assert_eq!(moved["active_branch"], "main");
    assert_eq!(client.get_project_state().await.unwrap().state.name, "Pinned mix");
    assert_eq!(client.undo().await.unwrap().project_version.unwrap().head_commit, child.head_commit);
    assert_eq!(client.redo().await.unwrap().project_version.unwrap().head_commit, pinned.head_commit);
    daemon.shutdown().await;
}

#[tokio::test]
async fn desktop_progressive_and_lazy_dormant_vst3_open_and_wake_lifecycle() {
    use humhum_schema::{
        Articulation, Clip, ClipContent, ClipId, MixerChannel, NoteId, PluginInstanceId,
        SemanticNote, SoundSource, SymbolicClip, TrackId, TrackKind, Vst3PluginConfig,
    };

    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/test-assets/vst3/Surge XT.vst3");
    if !fixture.exists() {
        return;
    }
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
    let plugins = client.scan_vst3_plugins(vec![fixture.canonicalize().unwrap().display().to_string()]).await.unwrap();
    let plugin = plugins
        .iter()
        .find(|p| p.is_instrument)
        .expect("Surge XT instrument descriptor");

    let make_vst3 = || Vst3PluginConfig {
        instance_id: PluginInstanceId::new(),
        plugin_id: plugin.plugin_id.clone(),
        installation_id: plugin.installation_id.clone().unwrap(),
        plugin_path: String::new(),
        class_id: plugin.class_id.clone(),
        plugin_name: plugin.name.clone(),
        vendor: plugin.vendor.clone(),
        is_instrument: true,
        state_blob: None,
        reported_latency_samples: 0,
        instrument_selection: None,
    };
    let make_note_clip = |name: &str| Clip {
        id: ClipId::new(),
        name: name.into(),
        start_beat: 0.0,
        duration_beats: 4.0,
        muted: false,
        content: ClipContent::Symbolic(SymbolicClip {
            notes: vec![SemanticNote {
                id: NoteId::new(),
                channel: 1,
                pitch: 60,
                start_beat: 0.0,
                duration_beats: 1.0,
                velocity: 0.8,
                articulation: Articulation::Normal,
                humanize_offset_ms: 0.0,
                performance: None,
            }],
            ..Default::default()
        }),
    };

    let active_track_id = TrackId::new();
    let muted_track_id = TrackId::new();
    let mut muted_mixer = MixerChannel {
        mute: true,
        ..Default::default()
    };
    let mut store = humhum_state::ProjectStore::new(humhum_schema::ProjectState::new(
        "Progressive & Dormant Fixture",
    ));
    store
        .apply_command(Command::Batch {
            commands: vec![
                Command::AddTrack {
                    track_id: active_track_id,
                    name: "Active Synth".into(),
                    color: None,
                    kind: TrackKind::Instrument,
                    source: SoundSource::ExternalVst3(make_vst3()),
                    profile_id: None,
                },
                Command::AddClip {
                    track_id: active_track_id,
                    clip: make_note_clip("Active Clip"),
                },
                Command::AddTrack {
                    track_id: muted_track_id,
                    name: "Muted Synth".into(),
                    color: None,
                    kind: TrackKind::Instrument,
                    source: SoundSource::ExternalVst3(make_vst3()),
                    profile_id: None,
                },
                Command::AddClip {
                    track_id: muted_track_id,
                    clip: make_note_clip("Muted Clip"),
                },
                Command::UpdateTrackMixer {
                    track_id: muted_track_id,
                    mixer: muted_mixer.clone(),
                },
            ],
        })
        .unwrap();

    let project_dir = temp.path().join("progressive");
    store.save_to_dir(&project_dir).unwrap();

    let opened = client
        .desktop_load_project(project_dir.to_str().unwrap())
        .await
        .unwrap();
    let initial_version = opened.project_version.clone().unwrap();

    // Muted track starts dormant immediately; active track starts loading (or already finished).
    assert!(opened.track_issues.iter().any(|issue| {
        issue.track_id == Some(muted_track_id) && issue.code == "vst3_dormant"
    }));
    assert!(opened.track_issues.iter().all(|issue| {
        issue.track_id != Some(active_track_id) || issue.code == "vst3_loading"
    }));

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        let snap = client.get_desktop_project_state().await.unwrap();
        let active_done = !snap
            .track_issues
            .iter()
            .any(|i| i.track_id == Some(active_track_id));
        if active_done {
            // Background hydration must not bump event_sequence or wake the dormant track.
            assert_eq!(snap.project_version.as_ref(), Some(&initial_version));
            assert!(snap.track_issues.iter().any(|issue| {
                issue.track_id == Some(muted_track_id) && issue.code == "vst3_dormant"
            }));
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "active track never finished progressive hydration: {:?}",
            snap.track_issues
        );
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    }

    // Unmuting the dormant track automatically wakes its plugin.
    muted_mixer.mute = false;
    client
        .execute_desktop_command(
            &Command::UpdateTrackMixer {
                track_id: muted_track_id,
                mixer: muted_mixer,
            },
            Some(initial_version),
        )
        .await
        .unwrap();

    let wake_deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        let snap = client.get_desktop_project_state().await.unwrap();
        if snap.track_issues.is_empty() {
            break;
        }
        assert!(
            std::time::Instant::now() < wake_deadline,
            "unmuted dormant track never finished waking: {:?}",
            snap.track_issues
        );
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    }

    daemon.shutdown().await;
}

#[tokio::test]
async fn temporary_monitoring_is_scoped_to_playback_and_session() {
    let config = tempfile::tempdir().unwrap();
    let handle = start_server(DaemonConfig {
        preset: humhum_daemon::ProjectPreset::Demo,
        addr: "127.0.0.1:0".to_string(),
        headless: true,
        config_dir: Some(support::isolated(config.path().to_path_buf())),
        ..Default::default()
    }).await.unwrap();
    let mut client = HumhumClient::connect(&handle.bound_addr.to_string()).await.unwrap();
    let initial = client.get_project_state().await.unwrap();
    let session_id = initial.project_version.as_ref().unwrap().session_id.parse().unwrap();
    let gate = |session_id, track_id| humhum_schema::command::TransportCommand::SetMonitor {
        session_id, track_id, mute: track_id.is_some(), solo: false,
    };
    let track = Some(initial.state.tracks[0].id);
    client.control_transport(&gate(session_id,track)).await.unwrap();
    let after = client.get_project_state().await.unwrap();
    assert_eq!(initial.project_version, after.project_version);
    assert_eq!(initial.state, after.state);
    assert!(client.control_transport(&gate(uuid::Uuid::new_v4(),track)).await.is_err());
    client.control_transport(&gate(session_id,None)).await.unwrap();
    handle.shutdown().await;
}
