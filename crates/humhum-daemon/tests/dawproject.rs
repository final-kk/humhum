mod support;
use humhum_api::HumhumClient;
use humhum_daemon::{DaemonConfig, start_server};
use humhum_schema::automation::{AutomationInterpolation, AutomationTarget};
use humhum_schema::dawproject::DawProjectOperation;
use humhum_schema::{ClipContent, Command, DspKind, OutputTarget, TrackColorMode};
use std::fs::File;
use std::io::{Cursor, Read, Write};
use std::path::Path;
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

const FOREIGN_PROJECT: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<Project version="1.0">
  <Application name="Interchange test" version="1"/>
  <Transport>
    <Tempo id="tempo" unit="bpm" value="120"/>
    <TimeSignature id="meter" denominator="4" numerator="4"/>
  </Transport>
  <Structure>
    <Track id="music" color="#38bdf8" name="Phrase &amp; notes" contentType="notes">
      <Channel id="music_channel" destination="return_channel" role="regular">
        <Mute value="false"/>
        <Pan id="pan" unit="normalized" value="0.25"/>
        <Volume id="volume" unit="linear" value="0.5"/>
      </Channel>
    </Track>
    <Track id="recording" name="Audio" contentType="audio">
      <Channel id="recording_channel" destination="master" role="regular">
        <Devices>
          <Vst3Plugin id="effect" deviceID="PLUGIN_CLASS" deviceName="Surge XT Effects" deviceRole="audioFX">
            <Parameters><RealParameter id="wet" parameterID="PLUGIN_PARAM" min="0" max="1" unit="normalized" value="0.27"/></Parameters>
            <Enabled value="true"/>
            <State path="plugins/state.vstpreset"/>
          </Vst3Plugin>
        </Devices>
        <Sends><Send destination="return_channel" type="pre"><Volume id="send_level" unit="linear" value="0.5"/></Send></Sends>
      </Channel>
    </Track>
    <Track id="return" name="Return" contentType="audio">
      <Channel id="return_channel" destination="master" role="effect"/>
    </Track>
    <Track id="main" name="Master" contentType="audio">
      <Channel id="master" role="master"/>
    </Track>
  </Structure>
  <Arrangement>
    <Lanes timeUnit="beats">
      <Lanes track="music">
        <Clips><Clip name="Pitched loop" time="2" duration="4" playStart="1" loopStart="1" loopEnd="3">
          <Notes><Note time="0.25" duration="0.25" channel="0" key="62" vel="0.5"/>
            <Note time="1.5" duration="0.5" channel="0" key="65" vel="0.75"/></Notes>
        </Clip></Clips>
        <Points unit="normalized"><Target parameter="pan"/><RealPoint time="2" value="0.25" interpolation="hold"/><RealPoint time="5" value="0.75"/></Points>
        <Points unit="linear"><Target parameter="volume"/><RealPoint time="2" value="0.5" interpolation="hold"/><RealPoint time="5" value="1"/></Points>
      </Lanes>
      <Lanes track="recording">
        <Clips timeUnit="seconds">
          <Clip name="Trim" time="0.25" duration="0.5" playStart="0.125" fadeTimeUnit="seconds" fadeInTime="0.025" fadeOutTime="0.05" contentTimeUnit="seconds">
            <Clips timeUnit="seconds"><Clip time="0" duration="1" contentTimeUnit="seconds">
              <Audio channels="1" duration="1" sampleRate="48000"><File path="audio/fixture.wav"/></Audio>
            </Clip></Clips>
          </Clip>
          <Clip name="External clip" time="2" duration="1" contentTimeUnit="seconds">
            <Audio channels="1" duration="1" sampleRate="48000"><File path="../external.wav" external="true"/></Audio>
          </Clip>
        </Clips>
        <Points timeUnit="seconds" unit="normalized"><Target parameter="wet"/><RealPoint time="0.375" value="0.27" interpolation="hold"/><RealPoint time="0.5" value="0.75"/></Points>
        <Points unit="linear"><Target parameter="send_level"/><RealPoint time="1" value="0.5"/></Points>
      </Lanes>
    </Lanes>
    <TempoAutomation timeUnit="beats" unit="bpm"><Target parameter="tempo"/><RealPoint time="0" value="120" interpolation="hold"/><RealPoint time="4" value="90" interpolation="hold"/></TempoAutomation>
    <TimeSignatureAutomation timeUnit="beats"><Target parameter="meter"/><TimeSignaturePoint time="6" denominator="8" numerator="7"/></TimeSignatureAutomation>
  </Arrangement>
</Project>
"##;

fn fixture(path: &Path, preset: &[u8], class: &str, param: u32) {
    let mut wav = Cursor::new(Vec::new());
    let mut writer = hound::WavWriter::new(
        &mut wav,
        hound::WavSpec {
            channels: 1,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )
    .unwrap();
    for frame in 0..48_000 {
        let sample = (f32::sin(frame as f32 * 2.0 * std::f32::consts::PI * 220.0 / 48_000.0)
            * 8000.0) as i16;
        writer.write_sample(sample).unwrap();
    }
    writer.finalize().unwrap();
    let mut zip = ZipWriter::new(File::create(path).unwrap());
    let project = FOREIGN_PROJECT
        .replace("PLUGIN_CLASS", class)
        .replace("PLUGIN_PARAM", &(param as i32).to_string());
    for (name, bytes) in [
        ("project.xml", project.as_bytes()),
        (
            "metadata.xml",
            b"<MetaData><Title>A &amp; B</Title><Artist>Import test</Artist></MetaData>",
        ),
        ("audio/fixture.wav", wav.get_ref().as_slice()),
        ("plugins/state.vstpreset", preset),
    ] {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap();
}

#[tokio::test]
async fn preflight_rejects_a_missing_embedded_audio_file() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("missing-audio.dawproject");
    let mut archive = ZipWriter::new(File::create(&source).unwrap());
    archive
        .start_file("project.xml", SimpleFileOptions::default())
        .unwrap();
    archive.write_all(FOREIGN_PROJECT.as_bytes()).unwrap();
    archive.finish().unwrap();

    let daemon = start_server(DaemonConfig {
        addr: "127.0.0.1:0".into(),
        headless: true,
        config_dir:Some(support::isolated(temp.path().join("settings"))),
        ..Default::default()
    })
    .await
    .unwrap();
    let mut client = HumhumClient::connect(&daemon.bound_addr.to_string())
        .await
        .unwrap();
    let initial = client
        .new_project("Keep this project".into(),None)
        .await
        .unwrap();
    let error = client
        .daw_project_operation(
            &DawProjectOperation::Preflight { scope: Default::default(),
                source_path: source.to_string_lossy().into_owned(),
            },
            initial.project_version.clone(),
        )
        .await
        .expect_err("preflight must reject missing embedded audio")
        .to_string();
    assert!(
        error.contains("Trim") && error.contains("audio/fixture.wav"),
        "{error}"
    );
    assert_eq!(
        client.get_project_state().await.unwrap().project_version,
        initial.project_version
    );
    daemon.shutdown().await;
}

#[tokio::test]
async fn import_preview_roundtrip_and_reconnect_a_real_preset() {
    let temp = tempfile::tempdir().unwrap();
    let plugin_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/test-assets/vst3/Surge XT Effects.vst3");
    let worker = humhum_worker_ipc::Vst3WorkerProcess::spawn(48_000).unwrap();
    let plugin = worker
        .scan_plugins(vec![plugin_path.to_string_lossy().into_owned()])
        .unwrap()
        .remove(0);
    let class = plugin.class_id.clone().unwrap();
    worker
        .load_plugin_with_class_id(
            0,
            plugin.path,
            Some(plugin.plugin_id),
            Some(class.clone()),
            false,
        )
        .unwrap();
    let parameter = worker
        .list_parameters(0)
        .unwrap()
        .into_iter()
        .find(|param| param.is_automatable && param.param_id.is_some() && param.step_count == 0)
        .unwrap();
    let param_id = parameter.param_id.unwrap();
    worker.set_parameter(0, parameter.index, 0.27).unwrap();
    let preset_path = temp.path().join("preset.bin");
    worker.get_vst3_preset_to_file(0, &preset_path).unwrap();
    let preset_bytes = std::fs::read(&preset_path).unwrap();
    let expected_blob = humhum_state::hash_blob(&preset_bytes);

    let source = temp.path().join("foreign.dawproject");
    fixture(&source, &preset_bytes, &class, param_id);
    let config_dir = temp.path().join("config");
    std::fs::create_dir(&config_dir).unwrap();
    humhum_paths::write_json(&config_dir.join("paths.json"),&humhum_schema::ResourcePaths{
        include_default_vst3_paths:false,..Default::default()
    }).unwrap();
    let daemon = start_server(DaemonConfig {
        addr: "127.0.0.1:0".into(),
        headless: true,
        config_dir:Some(support::isolated(config_dir)),
        ..Default::default()
    })
    .await
    .unwrap();
    let mut client = HumhumClient::connect(&daemon.bound_addr.to_string())
        .await
        .unwrap();
    let initial = client.new_project("Current".into(),None).await.unwrap();
    let scan = DawProjectOperation::Preflight { scope: Default::default(),
        source_path: source.to_string_lossy().into_owned(),
    };
    let preview = client
        .daw_project_operation(&scan, initial.project_version.clone())
        .await
        .unwrap();
    assert_eq!(preview.report.name, "A & B");
    assert_eq!(
        (
            preview.report.tracks,
            preview.report.clips,
            preview.report.automation_lanes
        ),
        (3, 2, 4)
    );
    assert!(
        preview
            .report
            .issues
            .iter()
            .any(|item| item.feature == "vst3_installation")
    );
    assert!(
        preview
            .report
            .issues
            .iter()
            .any(|item| item.feature == "external_media")
    );
    assert_eq!(
        client.get_project_state().await.unwrap().project_version,
        initial.project_version
    );
    client
        .execute_command(&Command::SetProjectMeta {
            name: "Changed after preview".into(),
        })
        .await
        .unwrap();
    let destination = temp.path().join("imported");
    let confirm = |id| DawProjectOperation::ConfirmImport {
        preparation_id: id,
        destination_path: destination.to_string_lossy().into_owned(),
    };
    assert!(
        client
            .daw_project_operation(&confirm(preview.preparation_id.unwrap()), None)
            .await
            .is_err()
    );
    assert!(!destination.exists());
    let preview = client.daw_project_operation(&scan, None).await.unwrap();
    std::fs::create_dir(&destination).unwrap();
    assert!(
        client
            .daw_project_operation(&confirm(preview.preparation_id.unwrap()), None)
            .await
            .is_err()
    );
    std::fs::remove_dir(&destination).unwrap();
    // Confirmation uses the reviewed snapshot even when the incoming file has since been moved.
    std::fs::remove_file(source).unwrap();
    client
        .daw_project_operation(&confirm(preview.preparation_id.unwrap()), None)
        .await
        .unwrap();
    let project = client.get_project_state().await.unwrap().state;
    let music = &project.tracks[0];
    let audio = &project.tracks[1];
    let bus = &project.tracks[2];
    assert_eq!(music.color, "#38bdf8");
    assert_eq!(music.color_mode, Some(TrackColorMode::Manual));
    assert_eq!(audio.color_mode, Some(TrackColorMode::Instrument));
    assert_eq!(bus.color_mode, Some(TrackColorMode::Instrument));
    assert_ne!(audio.color, bus.color);
    assert_eq!(
        music.mixer.output_target,
        OutputTarget::Bus { bus_id: bus.id }
    );
    assert_eq!(music.mixer.pan, -0.5);
    assert!(audio.sends[0].pre_fader);
    assert_eq!(audio.sends[0].target_bus, bus.id);
    assert_eq!(project.global.tempo_map[1].bpm, 90.0);
    assert_eq!(project.global.time_signatures[1].numerator, 7);
    let ClipContent::Symbolic(symbolic) = &music.clips[0].content else {
        panic!("expected note clip")
    };
    assert_eq!(
        symbolic
            .notes
            .iter()
            .map(|note| (note.pitch, note.start_beat))
            .collect::<Vec<_>>(),
        [(65, 0.5), (65, 2.5)]
    );
    let ClipContent::Audio(clip) = &audio.clips[0].content else {
        panic!("expected audio clip")
    };
    assert_eq!(audio.clips[0].start_beat, 0.5);
    assert_eq!(audio.clips[0].name, "Trim");
    assert_eq!(clip.trim_start_sec, 0.125);
    assert_eq!((clip.fade_in_ms, clip.fade_out_ms), (25.0, 50.0));
    assert!(
        destination.join(&clip.file_path)
            .canonicalize()
            .unwrap()
            .starts_with(destination.canonicalize().unwrap())
    );
    let DspKind::ExternalVst3(config) = &audio.dsp_chain[0].kind else {
        panic!("expected preserved VST3")
    };
    assert!(config.installation_id.is_empty());
    assert_eq!(config.state_blob.as_deref(), Some(expected_blob.as_str()));
    let lane = project.automation.iter().find(|lane| matches!(lane.target, AutomationTarget::Vst3Parameter { param_id: id, .. } if id == param_id)).unwrap();
    assert_eq!(lane.points[0].beat, 0.75);
    assert_eq!(lane.points[0].interpolation, AutomationInterpolation::Hold);

    let receipt = client
        .daw_project_operation(
            &DawProjectOperation::Export {
                destination_path: "exported.dawproject".into(),
            },
            None,
        )
        .await
        .unwrap();
    assert!(
        receipt.report.issues.is_empty(),
        "{:?}",
        receipt.report.issues
    );
    let export=std::path::PathBuf::from(client.get_workspace().await.unwrap().active.unwrap().root).join(receipt.destination_path.unwrap());
    let mut zip = ZipArchive::new(File::open(&export).unwrap()).unwrap();
    let mut xml = String::new();
    zip.by_name("project.xml")
        .unwrap()
        .read_to_string(&mut xml)
        .unwrap();
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let device = doc
        .descendants()
        .find(|node| node.has_tag_name("Vst3Plugin"))
        .unwrap();
    assert!(
        device
            .attribute("deviceID")
            .unwrap()
            .eq_ignore_ascii_case(&class)
    );
    let entry = device
        .children()
        .find(|node| node.has_tag_name("State"))
        .unwrap()
        .attribute("path")
        .unwrap();
    let mut stored_preset = Vec::new();
    zip.by_name(entry)
        .unwrap()
        .read_to_end(&mut stored_preset)
        .unwrap();
    assert_eq!(stored_preset, preset_bytes);
    drop(zip);

    if let Some(output) = std::env::var_os("HUMHUM_DAWPROJECT_TEST_EXPORT") {
        std::fs::copy(&export, output).unwrap();
    }

    let exported = client
        .daw_project_operation(
            &DawProjectOperation::Preflight { scope: Default::default(),
                source_path: export.to_string_lossy().into_owned(),
            },
            None,
        )
        .await
        .unwrap();
    let roundtrip = temp.path().join("roundtrip");
    client
        .daw_project_operation(
            &DawProjectOperation::ConfirmImport {
                preparation_id: exported.preparation_id.unwrap(),
                destination_path: roundtrip.to_string_lossy().into_owned(),
            },
            None,
        )
        .await
        .unwrap();
    let roundtripped = client.get_project_state().await.unwrap().state;
    let lanes = &roundtripped.automation;
    assert_eq!(
        lanes
            .iter()
            .map(|lane| lane.points.clone())
            .collect::<Vec<_>>(),
        project
            .automation
            .iter()
            .map(|lane| lane.points.clone())
            .collect::<Vec<_>>()
    );
    let DspKind::ExternalVst3(config) = &roundtripped.tracks[1].dsp_chain[0].kind else {
        panic!("expected preserved VST3")
    };
    let installed = client
        .scan_vst3_plugins(vec![plugin_path.to_string_lossy().into_owned()])
        .await
        .unwrap()
        .into_iter()
        .find(|plugin| {
            plugin
                .class_id
                .as_deref()
                .is_some_and(|id| id.eq_ignore_ascii_case(&class))
        })
        .unwrap();
    client
        .daw_project_operation(
            &DawProjectOperation::ReconnectVst3 {
                instance_id: config.instance_id,
                installation_id: installed.installation_id.unwrap(),
            },
            None,
        )
        .await
        .unwrap();
    let observed = client
        .query_vst3_parameters(config.instance_id, Some(param_id))
        .await
        .unwrap();
    assert!((observed[0].value - 0.27).abs() < 0.001);

    use humhum_schema::history::{CreateCheckpointArgs, HistoryOperation, HistoryTarget, MoveBranchHeadArgs};
    let before_parameter = client.get_project_state().await.unwrap().project_version.unwrap();
    let receipt = client.set_vst3_parameter_by_id(config.instance_id, param_id, 0.42).await.unwrap();
    assert_eq!(receipt.observed_parameter.as_ref().unwrap().param_id,Some(param_id));
    let commit = receipt.committed_version.unwrap().head_commit;
    assert_ne!(commit, before_parameter.head_commit);
    let pin = client.project_history(&HistoryOperation::Checkpoint { args: CreateCheckpointArgs { persist: false,
        name: "parameter".into(), description: None, target: None,
    } }, None).await.unwrap();
    assert_eq!(pin["checkpoint"]["commit"], commit);
    let undone = client.undo().await.unwrap().project_version.unwrap();
    assert_eq!(undone.head_commit, before_parameter.head_commit);
    let read = client.query_vst3_parameters(config.instance_id, Some(param_id)).await.unwrap();
    assert!((read[0].value - 0.27).abs() < 0.001);
    client.project_history(&HistoryOperation::Move { args: MoveBranchHeadArgs {
        target: HistoryTarget::Checkpoint { name: "parameter".into() },
    } }, Some(undone)).await.unwrap();
    let saved = temp.path().join("parameter");
    client.save_project(humhum_schema::SaveProjectArgs{file_path:Some(saved.display().to_string()),..Default::default()}).await.unwrap();
    client.save_project(Default::default()).await.unwrap();
    let persisted = client.load_project(saved.to_str().unwrap()).await.unwrap();
    assert_eq!(persisted.project_version.unwrap().head_commit, commit);
    let read = client.query_vst3_parameters(config.instance_id, Some(param_id)).await.unwrap();
    assert!((read[0].value - 0.42).abs() < 0.001);
    let bound=client
        .daw_project_operation(
            &DawProjectOperation::Export {
                destination_path: "bound.dawproject".into(),
            },
            None,
        )
        .await
        .unwrap();
    let bound_source=saved.join(bound.destination_path.unwrap()).display().to_string();
    let installed_preview = client
        .daw_project_operation(
            &DawProjectOperation::Preflight { scope: Default::default(),
                source_path: bound_source,
            },
            None,
        )
        .await
        .unwrap();
    assert!(!installed_preview.report.issues.iter().any(|item| matches!(
        item.feature.as_str(),
        "vst3_installation" | "vst3_restore" | "vst3_state"
    )));
    client
        .daw_project_operation(
            &DawProjectOperation::ConfirmImport {
                preparation_id: installed_preview.preparation_id.unwrap(),
                destination_path: temp
                    .path()
                    .join("with-installation")
                    .to_string_lossy()
                    .into_owned(),
            },
            None,
        )
        .await
        .unwrap();
    let reopened = client.get_project_state().await.unwrap();
    let DspKind::ExternalVst3(bound) = &reopened.state.tracks[1].dsp_chain[0].kind else {
        panic!("expected bound VST3")
    };
    assert!(!bound.installation_id.is_empty());
    let readback = client
        .query_vst3_parameters(bound.instance_id, Some(param_id))
        .await
        .unwrap();
    assert!((readback[0].value - 0.42).abs() < 0.001);
    daemon.shutdown().await;
}
