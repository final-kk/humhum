mod support;
use humhum_api::HumhumClient;
use humhum_audio::assets::load_audio_stereo;
use humhum_daemon::{DaemonConfig, start_server};

#[tokio::test]
async fn edits_source_frames_crossfades_and_multitrack_ranges_and_relinks_by_reference() {
    use humhum_schema::media::{AudioEventChanges, AudioMediaReport, CrossfadeEvents, EditAudioEvent,
        EditTimelineRange, InspectAudioMedia, RangeAction, RelinkAudioMedia};
    use humhum_schema::ClipId;
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source.wav");
    let mut file = hound::WavWriter::create(&source, hound::WavSpec {
        channels: 1, sample_rate: 48_000, bits_per_sample: 32, sample_format: hound::SampleFormat::Float,
    }).unwrap();
    for index in 0..48_000 { file.write_sample((index % 41) as f32 / 80.0 - 0.25).unwrap(); }
    file.finalize().unwrap();
    let daemon = start_server(DaemonConfig { addr: "127.0.0.1:0".into(), headless: true,
        config_dir:Some(support::isolated(temp.path().join("config"))), ..Default::default() }).await.unwrap();
    let mut client = HumhumClient::connect(&daemon.bound_addr.to_string()).await.unwrap();
    client.new_project("Audio editing".into(),None).await.unwrap();
    let path = source.to_string_lossy().into_owned();
    client.import_media(&ImportMediaArgs { generated: None, scope: Default::default(), paths: vec![path.clone(), path.clone()], start_beat: 0., target_track_id: None }).await.unwrap();
    let original = client.get_project_state().await.unwrap().state;
    let track = &original.tracks[0];
    let first = track.clips[0].id;
    let second = ClipId::new();
    let AudioMediaReport::Fingerprint { bytes, sha256, .. } = client.inspect_audio_media(
        &InspectAudioMedia::Fingerprint { clip_id: first }).await.unwrap() else { panic!("fingerprint") };
    use sha2::Digest;
    let expected = std::fs::read(&path).unwrap();
    assert_eq!(bytes, expected.len() as u64);
    assert_eq!(sha256, format!("{:x}", sha2::Sha256::digest(expected)));
    let inspect = InspectAudioMedia::Waveform { clip_id:first, start_frame: 20, frame_count: Some(3), bins: 3 };
    let AudioMediaReport::Waveform { extrema, .. } = client.inspect_audio_media(&inspect).await.unwrap() else { panic!("expected waveform") };
    assert_eq!(extrema.len(), 3);
    for (i, pair) in extrema.iter().enumerate() { let value = (20+i) as f32 / 80.0 - 0.25; assert_eq!(*pair,[value,value]); }
    client.execute_command(&Command::SplitClip { track_id: track.id, clip_id: first, right_clip_id: second, split_beat: 1.0 }).await.unwrap();
    client.execute_command(&Command::EditAudioEvent(EditAudioEvent { track_id: track.id, clip_id: second,
        changes: AudioEventChanges { left_beat: Some(0.75), source_start_sec: Some(0.05), gain_db: Some(-3.0), ..Default::default() } })).await.unwrap();
    let faded = client.execute_command(&Command::CrossfadeEvents(CrossfadeEvents { track_id: track.id, left_clip_id: first, right_clip_id: second })).await.unwrap().state;
    let ClipContent::Audio(left) = &faded.tracks[0].clips[0].content else { panic!() };
    let ClipContent::Audio(right) = &faded.tracks[0].clips[1].content else { panic!() };
    assert_eq!((left.fade_out_ms, right.fade_in_ms), (125.0, 125.0));
    assert_eq!((right.gain_db, right.trim_start_sec), (-3.0, 0.05));
    let copied = client.execute_command(&Command::EditTimelineRange { operation_id: ClipId::new(), edit: EditTimelineRange {
        track_ids: faded.tracks.iter().map(|t| t.id).collect(), range: BeatRange { start_beat: 0.1, end_beat: 0.5 },
        operation: RangeAction::CopyTo { destination_beat: 4.0 },
    }}).await.unwrap().state;
    for t in &copied.tracks {
        let event = t.clips.iter().find(|c| c.start_beat == 4.0).unwrap();
        assert!((event.duration_beats - 0.4).abs() < 1e-9);
    }
    assert_eq!(client.undo().await.unwrap().state.tracks, faded.tracks);
    let list = InspectAudioMedia::List {cursor:0,limit:32};
    let AudioMediaReport::List { sources, .. } = client.inspect_audio_media(&list).await.unwrap() else { panic!() };
    let staged = sources.iter().find(|item| item.references.iter().any(|r| r.clip_id == first)).unwrap();
    assert_eq!(staged.references.len(), 2);
    let project=std::path::PathBuf::from(client.get_workspace().await.unwrap().active.unwrap().root);
    assert!(staged.source_path.starts_with("media/"));
    std::fs::rename(project.join(&staged.source_path), temp.path().join("detached.wav")).unwrap();
    let AudioMediaReport::List { sources, .. } = client.inspect_audio_media(&list).await.unwrap() else { panic!() };
    assert!(sources.iter().any(|s| s.error.is_some()));
    let relinked = client.execute_command(&Command::RelinkAudioMedia(RelinkAudioMedia {
        track_id: track.id, clip_id: first, replacement_path: path.clone(),
    })).await.unwrap().state;
    assert!(relinked.tracks[0].clips.iter().all(|c| matches!(&c.content, ClipContent::Audio(a) if a.file_path.starts_with("media/") && std::fs::read(project.join(&a.file_path)).unwrap()==std::fs::read(&path).unwrap())));
}
use humhum_schema::agent::{ProposalOperation, ProposalResult, SavedProposal};
use humhum_schema::command::ProjectEditGroup;
use humhum_schema::{BeatRange, ClipContent, Command, media::{ExportAudioArgs, ExportFormat, ImportMediaArgs}};

#[tokio::test]
async fn imports_audio_moves_the_bundle_and_exports_real_formats() {
    let temporary = tempfile::tempdir().unwrap();
    let config = temporary.path().join("settings");
    let daemon = start_server(DaemonConfig {
        addr: "127.0.0.1:0".into(), headless: true, config_dir:Some(support::isolated(config)),
        ..Default::default()
    }).await.unwrap();
    let mut client = HumhumClient::connect(&daemon.bound_addr.to_string()).await.unwrap();
    let empty = client.new_project("Media fixture".into(),None).await.unwrap();
    assert!(empty.state.tracks.is_empty());
    let source = temporary.path().join("source.wav");
    let mut writer = hound::WavWriter::create(&source, hound::WavSpec {
        channels: 1, sample_rate: 48_000, bits_per_sample: 24, sample_format: hound::SampleFormat::Int,
    }).unwrap();
    for index in 0..36_000 {
        let wave = (index as f32 * std::f32::consts::TAU * 440. / 48_000.).sin();
        writer.write_sample((wave * 1_400_000.) as i32).unwrap();
    }
    writer.finalize().unwrap();
    let imported = client.import_media(&ImportMediaArgs { generated: None, scope: Default::default(),
        paths: vec![source.to_string_lossy().into_owned()], start_beat: 0., target_track_id: None,
    }).await.unwrap();
    let track = &imported.state.tracks[0];
    let clip = &track.clips[0];
    assert!((clip.duration_beats - 1.5).abs() < 0.0001);
    let clip_id = clip.id;
    let waveform = client.get_clip_waveforms(vec![clip_id.to_string()], 64).await.unwrap();
    assert_eq!(waveform.clips[0].clip_id, clip_id.to_string());
    assert_eq!(waveform.clips[0].peaks.len(), 64);
    assert!(waveform.clips[0].peaks.iter().all(|peak| *peak > 0.15 && *peak < 0.18));
    client.execute_command(&Command::SplitClip {
        track_id: track.id, clip_id, split_beat: 0.75, right_clip_id: humhum_schema::ClipId::new(),
    }).await.unwrap();
    let bundle = temporary.path().join("mix");
    client.save_project(humhum_schema::SaveProjectArgs{file_path:Some(bundle.display().to_string()),..Default::default()}).await.unwrap();
    assert_eq!(std::fs::read_dir(bundle.join("media")).unwrap().count(), 1);
    let former = temporary.path().join("moved");
    std::fs::rename(bundle, &former).unwrap();
    let restored = client.load_project(&former.to_string_lossy()).await.unwrap();
    for clip in &restored.state.tracks[0].clips {
        let ClipContent::Audio(audio) = &clip.content else { panic!("expected imported audio") };
        assert!(audio.file_path.starts_with("history/assets/") && former.join(&audio.file_path).is_file());
    }

    let archived = std::fs::read_dir(former.join("history/assets")).unwrap().next().unwrap().unwrap().path();
    let backup = temporary.path().join("archived.wav");
    std::fs::rename(&archived, &backup).unwrap();
    let query = humhum_schema::media::InspectAudioMedia::MissingInPackage { package_path: former.to_string_lossy().into_owned() };
    let humhum_schema::media::AudioMediaReport::MissingInPackage { assets } = client.inspect_audio_media(&query).await.unwrap() else { panic!() };
    assert_eq!(assets.len(), 1);
    let wrong = temporary.path().join("different.wav");
    hound::WavWriter::create(&wrong, hound::WavSpec { channels:1, sample_rate:48000, bits_per_sample:16, sample_format:hound::SampleFormat::Int }).unwrap().finalize().unwrap();
    let mut recovery = humhum_schema::media::RecoverAudioAsset { package_path: former.to_string_lossy().into_owned(),
        relative_path: assets[0].relative_path.clone(), replacement_path: wrong.to_string_lossy().into_owned() };
    assert!(client.recover_audio_asset(&recovery).await.is_err());
    assert!(!archived.exists());
    recovery.replacement_path = backup.to_string_lossy().into_owned();
    client.recover_audio_asset(&recovery).await.unwrap();
    assert_eq!(std::fs::read(archived).unwrap(), std::fs::read(&backup).unwrap());

    let range = BeatRange { start_beat: 0.25, end_beat: 0.5 };
    let expected = restored.project_version.clone().unwrap();
    let audio_a = humhum_paths::ensure_directory(&former, "agent").unwrap().join("proposal-a.wav");
    let audio_b = former.join("agent/proposal-b.wav");
    let mute = Command::SetClipMuted { track_id: track.id, clip_id, muted: true };
    let tempo = Command::SetTempo { tempo_map: vec![humhum_schema::TempoPoint { beat: 0., bpm: 60. }] };
    let edits = vec![mute.clone(), tempo];
    let candidate = Command::Batch { commands: edits.clone() };
    let baseline = client.render_proposal_excerpt(expected.clone(), None, range, audio_a.to_str().unwrap()).await.unwrap();
    let aligned = client.render_proposal_excerpt(expected.clone(), Some(&mute), range, audio_b.to_str().unwrap()).await.unwrap();
    assert!(!baseline.excerpt_tempo_changed && !aligned.excerpt_tempo_changed);
    assert_eq!(baseline.telemetry.duration_sec, aligned.telemetry.duration_sec);
    let equal_length = Command::SetTempo { tempo_map: vec![
        humhum_schema::TempoPoint { beat: 0., bpm: 80. },
        humhum_schema::TempoPoint { beat: 0.375, bpm: 240. },
    ] };
    let shifted = client.render_proposal_excerpt(expected.clone(), Some(&equal_length), range, audio_b.to_str().unwrap()).await.unwrap();
    assert!(shifted.excerpt_tempo_changed);
    assert_eq!(shifted.telemetry.duration_sec, baseline.telemetry.duration_sec);
    let changed = client.render_proposal_excerpt(expected.clone(), Some(&candidate), range, audio_b.to_str().unwrap()).await.unwrap();
    assert!(changed.excerpt_tempo_changed);
    let a = load_audio_stereo(&audio_a, None).unwrap();
    let b = load_audio_stereo(&audio_b, None).unwrap();
    assert_eq!((a.len(), b.len()), (6000, 12_000));
    assert!(a.left.iter().any(|sample| sample.abs() > 0.08));
    assert!(b.left.iter().all(|sample| sample.abs() < 0.0001));
    let current = client.get_project_state().await.unwrap();
    assert_eq!(current.project_version, Some(expected.clone()));
    assert_eq!(current.state.global.tempo_map[0].bpm, 120.);
    assert!(!current.state.tracks[0].clips.iter().find(|clip| clip.id == clip_id).unwrap().muted);
    let proposal_id = uuid::Uuid::new_v4();
    let saved = client.proposal_operation(&ProposalOperation::Save {
        proposal: SavedProposal {
            id: proposal_id, summary: "Mute and slow down a take".into(), base: expected.clone().into(), range,
            groups: vec![
                ProjectEditGroup { summary: "Mute the first clip and halve the tempo".into(), commands: edits },
                ProjectEditGroup { summary: "Rename project".into(), commands: vec![Command::SetProjectMeta { name: "Proposed name".into() }] },
            ],
            selection: vec![0], a_lufs: -18.0, b_lufs: -70.0, seconds: 0.125,
            independent_candidate_seconds: Some(changed.telemetry.duration_sec),
        },
        a_path: "agent/proposal-a.wav".into(), b_path: "agent/proposal-b.wav".into(),
    }).await.unwrap();
    assert!(matches!(saved, ProposalResult::Saved { id } if id == proposal_id));
    client.execute_command(&Command::SetProjectMeta { name: "Renamed".into() }).await.unwrap();
    let stale = client.render_proposal_excerpt(expected.clone(), Some(&candidate), range, audio_b.to_str().unwrap()).await;
    assert!(stale.is_err());
    client.save_project(humhum_schema::SaveProjectArgs{file_path:Some(former.display().to_string()),..Default::default()}).await.unwrap();
    client.load_project(&former.to_string_lossy()).await.unwrap();
    let listed = client.proposal_operation(&ProposalOperation::List).await.unwrap();
    assert!(matches!(listed, ProposalResult::List { proposals } if proposals.len() == 1 && proposals[0].id == proposal_id
        && proposals[0].independent_candidate_seconds == Some(0.25)));
    let audio = client.proposal_operation(&ProposalOperation::Audio { id: proposal_id, candidate: false }).await.unwrap();
    assert!(matches!(audio, ProposalResult::Audio { path } if load_audio_stereo(&former.join(&path), None).unwrap().left == a.left));
    let refresh = |selection| ProposalOperation::Prepare { id: proposal_id, target_branch: None, selection };
    assert!(client.proposal_operation(&refresh(vec![0, 1])).await.is_err());
    let prepared = client.proposal_operation(&refresh(vec![0])).await.unwrap();
    let ProposalResult::Prepared { version, command, .. } = prepared else { panic!("expected an applicable proposal") };
    let refreshed = client.render_proposal_excerpt(version.clone().into(), Some(&command), range, audio_b.to_str().unwrap()).await.unwrap();
    assert!(refreshed.excerpt_tempo_changed);
    assert_eq!(refreshed.telemetry.duration_sec, 0.25);
    let committed = client.execute_command_at(&command, Some(version.into()), "saved-proposal").await.unwrap();
    assert_eq!(committed.state.name, "Renamed");
    assert_eq!(committed.state.global.tempo_map[0].bpm, 60.);
    assert!(committed.state.tracks[0].clips.iter().find(|clip| clip.id == clip_id).unwrap().muted);
    client.proposal_operation(&ProposalOperation::Complete { id: proposal_id, version: committed.project_version.unwrap().into() }).await.unwrap();
    assert!(matches!(client.proposal_operation(&ProposalOperation::List).await.unwrap(), ProposalResult::List { proposals } if proposals.is_empty()));
    let undone = client.undo().await.unwrap();
    assert_eq!(undone.state.name, "Renamed");
    assert_eq!(undone.state.global.tempo_map[0].bpm, 120.);
    assert!(!undone.state.tracks[0].clips.iter().find(|clip| clip.id == clip_id).unwrap().muted);
    // Even the same commit in a reopened project is a different instance.
    assert!(client.render_candidate_excerpt(expected, None, range, audio_b.to_str().unwrap()).await.is_err());
    let pinned = undone.project_version.clone().unwrap();
    let muted = client.execute_command(&mute).await.unwrap();
    let after = client.render_candidate_excerpt(pinned.clone(), None, range, audio_b.to_str().unwrap()).await.unwrap();
    assert_eq!(after.version.as_ref(), Some(&pinned));
    assert_eq!(load_audio_stereo(&audio_b, None).unwrap().left, a.left);
    client.render_candidate_excerpt(pinned.clone(), Some(&mute), range, audio_b.to_str().unwrap()).await.unwrap();
    assert!(load_audio_stereo(&audio_b, None).unwrap().left.iter().all(|s| s.abs() < 0.0001));
    assert_eq!(client.get_project_state().await.unwrap().project_version, muted.project_version);
    let mut wrong_branch = pinned;
    wrong_branch.branch.push_str("-other");
    assert!(client.render_candidate_excerpt(wrong_branch, None, range, audio_b.to_str().unwrap()).await.is_err());
    client.undo().await.unwrap();

    for (name, format, rate) in [
        ("mix24.wav", ExportFormat::Wav24, 44_100),
        ("mix32.wav", ExportFormat::Wav32Float, 48_000),
        ("mixflac.flac", ExportFormat::Flac, 96_000),
    ] {
        let bundle=std::path::PathBuf::from(client.get_workspace().await.unwrap().active.unwrap().root);
        let export = client.export_audio(&ExportAudioArgs {
            path: name.into(), format, sample_rate: rate,
            target_lufs: Some(-14.), stems: true, range: Some(BeatRange { start_beat: 0., end_beat: 1.5 }),
        }).await.unwrap();
        let path=bundle.join(&export.path);
        assert!(export.path.starts_with("exports/"));
        assert!(bundle.join(&export.stems[0]).starts_with(path.with_extension("stems")));
        let pcm = load_audio_stereo(&path, None).unwrap();
        assert_eq!(pcm.sample_rate, rate);
        assert_eq!(export.stems.len(), 1);
        let stem = load_audio_stereo(&bundle.join(&export.stems[0]), None).unwrap();
        assert_eq!(pcm.len(), stem.len());
        assert!(pcm.left.iter().any(|sample| sample.abs() > 0.1));
        assert!(export.telemetry.true_peak_dbtp <= -0.9);
    }
    daemon.shutdown().await;
}

#[tokio::test]
async fn vst3_automation_reaches_live_parameters_and_survives_reopen_and_offline_render() {
    use humhum_schema::automation::{AutomationInterpolation::Hold, AutomationLane, AutomationPoint, AutomationTarget};
    use humhum_schema::{DspKind, DspNodeId, DspSlot, PluginInstanceId, TrackId, TrackKind, SoundSource, TransportCommand, Vst3PluginConfig};
    let scratch = tempfile::tempdir().unwrap();
    let daemon = start_server(DaemonConfig {
        addr: "127.0.0.1:0".into(), headless: true, config_dir:Some(support::isolated(scratch.path().join("settings"))),
        ..Default::default()
    }).await.unwrap();
    let mut client = HumhumClient::connect(&daemon.bound_addr.to_string()).await.unwrap();
    client.new_project("Automation fixture".into(),None).await.unwrap();
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/test-assets/vst3/Surge XT Effects.vst3");
    let plugins = client.scan_vst3_plugins(vec![fixture.canonicalize().unwrap().display().to_string()]).await.unwrap();
    let plugin = plugins.iter().find(|plugin| plugin.name == "Surge XT Effects").unwrap();
    let track_id = TrackId::new();
    let instance_id = PluginInstanceId::new();
    client.execute_command(&Command::Batch { commands: vec![
        Command::AddTrack { track_id, name: "Effect".into(), color: None, kind: TrackKind::Audio, source: SoundSource::AudioPlayer, profile_id: None },
        Command::InsertDspSlot { track_id, index: None, slot: DspSlot { id: DspNodeId::new(), enabled: true,
            kind: DspKind::ExternalVst3(Vst3PluginConfig {
                instance_id, plugin_id: plugin.plugin_id.clone(), installation_id: plugin.installation_id.clone().unwrap(), plugin_path: String::new(), class_id: plugin.class_id.clone(),
                plugin_name: plugin.name.clone(), vendor: plugin.vendor.clone(), is_instrument: false, reported_latency_samples: 0,
                state_blob: None, instrument_selection: None,
            }),
        }},
    ] }).await.unwrap();
    let id = client.list_vst3_parameters(instance_id).await.unwrap().into_iter()
        .find(|param| param.name == "Output Mix").unwrap().param_id.unwrap();
    // A real worker must restore the stored state into an independent insert.
    client.set_vst3_parameter_by_id(instance_id, id, 0.35).await.unwrap();
    let duplicate = client.execute_command(&Command::DuplicateTracks {
        operation_id: TrackId::new(),
        edit: humhum_schema::duplicate::DuplicateTracks {
            track_ids: vec![track_id],
            placement: humhum_schema::duplicate::Placement::Each,
            copies: 1, contents: Default::default(), label: Default::default(),
        },
    }).await.unwrap();
    let original = &duplicate.state.tracks[0].dsp_chain[0];
    let copied = &duplicate.state.tracks[1].dsp_chain[0];
    assert_ne!(original.id, copied.id);
    let (DspKind::ExternalVst3(a), DspKind::ExternalVst3(b)) = (&original.kind, &copied.kind) else { panic!() };
    assert_ne!(a.instance_id, b.instance_id);
    assert!(a.state_blob.is_some());
    assert_eq!(a.state_blob, b.state_blob);
    let read = client.query_vst3_parameters(b.instance_id, Some(id)).await.unwrap();
    assert!((read[0].value - 0.35).abs() < 0.005);
    client.set_vst3_parameter_by_id(b.instance_id, id, 0.6).await.unwrap();
    let source = client.query_vst3_parameters(instance_id, Some(id)).await.unwrap();
    assert!((source[0].value - 0.35).abs() < 0.005);
    client.undo().await.unwrap();
    assert_eq!(client.undo().await.unwrap().state.tracks.len(), 1);

    let lane = AutomationLane {
        track_id: Some(track_id), target: AutomationTarget::Vst3Parameter { instance_id, param_id: id },
        points: vec![AutomationPoint { beat: 0.0, value: 0.15, interpolation: Hold },
            AutomationPoint { beat: 1.0, value: 0.8, interpolation: Hold }],
    };
    client.execute_command(&Command::SetAutomationLane { lane: lane.clone() }).await.unwrap();
    let project = scratch.path().join("automation");
    client.save_project(humhum_schema::SaveProjectArgs{file_path:Some(project.display().to_string()),..Default::default()}).await.unwrap();
    let reopened = client.load_project(&project.to_string_lossy()).await.unwrap();
    assert_eq!(reopened.state.automation, [lane]);
    client.control_transport(&TransportCommand::Seek { beat: 2.0 }).await.unwrap();
    client.control_transport(&TransportCommand::Play).await.unwrap();
    let cutoff = std::time::Instant::now() + std::time::Duration::from_secs(2);
    loop {
        let live = client.query_vst3_parameters(instance_id, Some(id)).await.unwrap();
        if live.first().is_some_and(|param| (param.value - 0.8).abs() < 0.005) { break; }
        assert!(std::time::Instant::now() < cutoff, "VST3 control never observed the curve value: {live:?}");
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    client.control_transport(&TransportCommand::Stop).await.unwrap();
    let range = BeatRange { start_beat: 0.9, end_beat: 1.1 };
    let bounce = client.render_and_analyze(Some(range), None).await.unwrap();
    assert!((bounce.telemetry.duration_sec - 0.1).abs() < 0.01);
    daemon.shutdown().await;
}

#[tokio::test]
async fn generated_audio_replacement_preserves_identity_and_undo_restores_provenance(){
    use humhum_schema::{agent_config::Protocol,media::GeneratedMedia,project::AudioGeneration,ClipContent};
    use sha2::{Digest,Sha256};
    let temp=tempfile::tempdir().unwrap();
    let daemon=start_server(DaemonConfig {addr:"127.0.0.1:0".into(),headless:true,
        config_dir:Some(support::isolated(temp.path().join("config"))),..Default::default()}).await.unwrap();
    let mut client=HumhumClient::connect(&daemon.bound_addr.to_string()).await.unwrap();
    client.new_project("Generated".into(),None).await.unwrap();
    let root=std::path::PathBuf::from(client.get_workspace().await.unwrap().active.unwrap().root);
    let mut target=None;
    let mut replace=None;
    let provider_id=uuid::Uuid::new_v4();
    for turn in 1..=2{
        let id=uuid::Uuid::new_v4();
        let relative=format!("agent/audio/{id}/audio.wav");
        let source=root.join(&relative);
        std::fs::create_dir_all(source.parent().unwrap()).unwrap();
        let mut file=hound::WavWriter::create(&source,hound::WavSpec{channels:1,sample_rate:48000,
            bits_per_sample:16,sample_format:hound::SampleFormat::Int}).unwrap();
        for _ in 0..48000 {file.write_sample(100_i16*turn).unwrap();}
        file.finalize().unwrap();
        let generation=AudioGeneration{artifact_id:id,provider_id,model:"test".into(),protocol:Protocol::Lyria,generated_at_unix:1,
            source_sha256:format!("{:x}",Sha256::digest(std::fs::read(source).unwrap())),
            continuation_id:Some(turn.to_string()),parent_continuation_id:replace.map(|_:humhum_schema::ClipId|"1".into())};
        let v=client.get_project_state().await.unwrap().project_version.unwrap();
        let mut bound=client.clone().with_command_guard(v,format!("generated-{id}"));
        let args=ImportMediaArgs{generated:Some(GeneratedMedia{generation:generation.clone(),replace_clip_id:replace}),
            scope:Default::default(),paths:vec![relative],start_beat:2.0,target_track_id:target};
        let mut bad=args.clone();
        bad.generated.as_mut().unwrap().generation.source_sha256.clear();
        assert!(bound.import_media(&bad).await.is_err());
        let result=bound.import_media(&args).await.unwrap();
        let track=&result.state.tracks[0];
        let clip=&track.clips[0];
        assert_eq!(track.clips.len(),1);
        assert_eq!(clip.start_beat,2.);
        assert_eq!(*replace.get_or_insert(clip.id),clip.id);
        assert_eq!(*target.get_or_insert(track.id),track.id);
        let ClipContent::Audio(audio)=&clip.content else{panic!()};
        assert_eq!(audio.generation.as_ref(),Some(&generation));
        assert!(bound.import_media(&args).await.is_err());
    }
    let undo=client.undo().await.unwrap();
    let ClipContent::Audio(audio)=&undo.state.tracks[0].clips[0].content else{panic!()};
    assert_eq!(audio.generation.as_ref().unwrap().continuation_id.as_deref(),Some("1"));
    daemon.shutdown().await;
}
