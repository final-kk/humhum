#![cfg(windows)]

#[path="../../../crates/humhum-daemon/tests/support/mod.rs"]
mod support;
use humhum_api::HumhumClient;
use humhum_daemon::{DaemonConfig, start_server};
use humhum_mcp::run_mcp_io;
use humhum_schema::vst3_adapter::CallVst3AdapterCapabilityArgs;
use humhum_schema::{
    ResourcePaths, BranchCommand, Command, PluginInstanceId, SoundSource, TrackKind,
    Vst3PluginConfig, Vst3PluginDescriptor,
};
use humhum_worker_ipc::Vst3WorkerProcess;
use serde_json::{Value, json};
use std::{fs, path::Path};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream};

struct Mcp {
    writer: DuplexStream,
    reader: BufReader<DuplexStream>,
    next_id: u64,
}

impl Mcp {
    async fn call(&mut self, name: &str, arguments: Value) -> Result<Value, String> {
        self.next_id += 1;
        let request = json!({
            "jsonrpc": "2.0", "id": self.next_id, "method": "tools/call",
            "params": {"name": name, "arguments": arguments}
        });
        self.writer
            .write_all(format!("{request}\n").as_bytes())
            .await
            .unwrap();
        self.writer.flush().await.unwrap();
        let mut line = String::new();
        self.reader.read_line(&mut line).await.unwrap();
        let response: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(response["id"], self.next_id);
        let result = &response["result"];
        let text = result["content"][0]["text"].as_str().unwrap();
        if result["isError"] == true {
            return Err(text.into());
        }
        Ok(serde_json::from_str(text).unwrap())
    }
}

#[tokio::test]
async fn dexed_adapter_mcp_roundtrip_and_failed_state_rollback() {
    let vault = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/test-assets/vst3/Dexed.vst3")
        .canonicalize()
        .expect("Dexed test vault");
    let root = tempfile::tempdir().unwrap();
    let package = root.path().join("adapter").join("Example adapter");
    fs::create_dir_all(&package).unwrap();
    fs::copy(
        env!("CARGO_BIN_EXE_humhum-vst3-adapter-example"),
        package.join("adapter.exe"),
    )
    .unwrap();

    let worker = Vst3WorkerProcess::spawn(48_000).unwrap();
    let found = worker
        .scan_plugins(vec![vault.display().to_string()])
        .unwrap()
        .remove(0);
    let cid = found.class_id.clone().unwrap();
    worker
        .load_plugin_with_class_id(0, found.path.clone(), None, Some(cid.clone()), true)
        .unwrap();
    let default_bin = package.join("default.bin");
    worker.get_state_chunk_to_file(0, &default_bin).unwrap();
    let state = fs::read(&default_bin).unwrap();
    worker.set_parameter(0, 0, 0.21).unwrap();
    let alternate_bin = package.join("alternate.bin");
    worker.get_state_chunk_to_file(0, &alternate_bin).unwrap();
    let alternate = fs::read(&alternate_bin).unwrap();
    assert_ne!(state, alternate);
    fs::write(package.join("bad.bin"), b"corrupt VST3 state").unwrap();
    drop(worker);

    fs::write(
        package.join("manifest.json"),
        serde_json::to_vec(&json!({
            "manifest_version":1, "id":"example.dexed",
            "match":{"format":"vst3","class_id":cid,"version":"^99.0.0"},
            "runtime":{"kind":"process","entrypoint":"adapter.exe","protocol_version":1},
             "capabilities":{"provides":["instrument.list@1","instrument.load@1","example.dexed/state.apply_alternate@1"]}
        }))
        .unwrap(),
    )
    .unwrap();

    let config = root.path().join("config");
    fs::create_dir_all(&config).unwrap();
    let settings = ResourcePaths {
        vst3_search_paths: vec![vault.display().to_string()],
        include_default_vst3_paths: false,
        ..Default::default()
    };
    fs::write(
        config.join("paths.json"),
        serde_json::to_vec(&settings).unwrap(),
    )
    .unwrap();
    let daemon = start_server(DaemonConfig {
        preset:humhum_daemon::ProjectPreset::Demo,
        addr: "127.0.0.1:0".into(),
        headless: true,
        config_dir:Some(support::isolated(config.clone())),
        app_root: Some(root.path().into()),
        ..Default::default()
    })
    .await
    .unwrap();
    let mut api = HumhumClient::connect(&daemon.bound_addr.to_string())
        .await
        .unwrap();
    let first = api.get_project_state().await.unwrap();
    let track_id = first
        .state
        .tracks
        .iter()
        .find(|track| track.kind == TrackKind::Instrument)
        .unwrap()
        .id;

    let (writer, server_in) = tokio::io::duplex(64 * 1024);
    let (server_out, reader) = tokio::io::duplex(64 * 1024);
    let mcp_task = tokio::spawn(run_mcp_io(
        BufReader::new(server_in),
        server_out,
        daemon.bound_addr.to_string(),
    ));
    let mut mcp = Mcp {
        writer,
        reader: BufReader::new(reader),
        next_id: 0,
    };
    let scanned = mcp.call("scan_vst3_plugins", json!({})).await.unwrap();
    assert_eq!(scanned["instruments"], 2, "{scanned}");
    let plugins = mcp
        .call(
            "list_vst3_plugins",
            json!({"query":"Dexed","type":"instrument"}),
        )
        .await
        .unwrap();
    let plugin = &plugins["plugins"][0];
    assert!(plugin["id"].as_str().unwrap().starts_with("p_"));
    assert!(plugin.get("path").is_none());
    let installation = json!({"type":"installation","plugin_id":plugin["id"]});
    fs::write(package.join("stall-initialize"), []).unwrap();
    let hit = mcp
        .call(
            "search_instruments",
            json!({"plugin":plugin["id"],"query":"Dexed Default"}),
        )
        .await
        .unwrap();
    assert_eq!(hit["instruments"][0]["name"], "Dexed Default");
    assert!(
        hit["instruments"][0]["id"]
            .as_str()
            .unwrap()
            .starts_with("i_")
    );
    assert!(hit["instruments"][0].get("installation_id").is_none());
    let installed = api
        .list_vst3_plugins()
        .await
        .unwrap()
        .into_iter()
        .find(|p| p.catalog_id() == plugin["id"])
        .unwrap();
    let refresh = api
        .start_vst3_scan(
            vec![],
            false,
            vec![installed.installation_id.clone().unwrap()],
        )
        .await
        .unwrap();
    let mut progress = api.cancel_vst3_scan(refresh.id, None).await.unwrap();
    for _ in 0..100 {
        if progress.status.is_finished() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        progress = api.get_vst3_scan(progress.id).await.unwrap();
    }
    assert_eq!(
        progress.status,
        humhum_schema::vst3::Vst3ScanStatus::Cancelled
    );
    let timed_out = mcp
        .call("list_adapter_capabilities", json!({"target":installation}))
        .await
        .unwrap();
    assert!(timed_out["capabilities"].as_array().unwrap().is_empty());
    assert!(
        timed_out["diagnostics"][0]["message"]
            .as_str()
            .unwrap()
            .contains("timed out in initialize")
    );
    fs::remove_file(package.join("stall-initialize")).unwrap();
    let mut refresh = api
        .start_vst3_scan(vec![], false, vec![installed.installation_id.unwrap()])
        .await
        .unwrap();
    for _ in 0..300 {
        if refresh.status.is_finished() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        refresh = api.get_vst3_scan(refresh.id).await.unwrap();
    }
    assert_eq!(
        refresh.status,
        humhum_schema::vst3::Vst3ScanStatus::Complete
    );
    assert_eq!(refresh.indexed, 1);
    assert!(refresh.items.is_empty(), "{refresh:?}");
    let after = mcp
        .call(
            "search_instruments",
            json!({"plugin":plugin["id"],"query":"Dexed Default"}),
        )
        .await
        .unwrap();
    assert_eq!(hit, after);
    let capabilities = mcp
        .call("list_adapter_capabilities", json!({"target":installation,"include_schema":true}))
        .await
        .unwrap();
    assert_eq!(capabilities["capabilities"][0]["id"], "instrument.list@1");
    let description = mcp
        .call(
            "describe_adapter_capability",
            json!({"target":installation,"capability_id":"instrument.list@1"}),
        )
        .await
        .unwrap();
    assert_eq!(capabilities["capabilities"][0]["input_schema"],description["input_schema"]);
    assert_eq!(capabilities["capabilities"][0]["output_schema"],description["output_schema"]);
    assert_eq!(capabilities["capabilities"][0]["input_schema"], description["input_schema"]);
    assert_eq!(capabilities["capabilities"][0]["output_schema"], description["output_schema"]);
    assert_eq!(
        description["output_schema"]["properties"]["items"]["items"]["required"][0],
        "instrument_id"
    );
    let listed = mcp
        .call(
            "call_adapter_capability",
            json!({
                "target":installation,"capability_id":"instrument.list@1","arguments":{}
            }),
        )
        .await
        .unwrap();
    assert!(
        mcp.call(
            "call_adapter_capability",
            json!({
                "target":installation,"capability_id":"instrument.list@1","arguments":{"wrong":true}
            })
        )
        .await
        .unwrap_err()
        .contains("validation")
    );

    let target = json!({"type":"track","track_id":track_id,"plugin_id":plugin["id"]});
    let args = |index: usize| {
        json!({
            "target":target,"capability_id":"instrument.load@1",
            "arguments":{"instrument_id":listed["result"]["items"][index]["instrument_id"]}
        })
    };
    let invalid = mcp
        .call("call_adapter_capability", args(1))
        .await
        .unwrap_err();
    assert!(
        invalid.contains("rejected or could not decode"),
        "{invalid}"
    );
    assert_eq!(
        api.get_project_state().await.unwrap().revision,
        first.revision
    );
    let valid = mcp.call("call_adapter_capability", args(0)).await.unwrap();
    let loaded = api.get_project_state().await.unwrap();
    assert_eq!(valid["revision"], loaded.revision);
    assert!(loaded.revision > first.revision);
    let loaded_track = loaded
        .state
        .tracks
        .iter()
        .find(|track| track.id == track_id)
        .unwrap();
    let SoundSource::ExternalVst3(cfg) = &loaded_track.source else {
        panic!("missing Dexed sound source");
    };
    assert_eq!(cfg.class_id.as_deref(), Some(cid.as_str()));
    assert_eq!(valid["instance_id"], cfg.instance_id.to_string());
    assert_eq!(
        loaded_track.clips,
        first
            .state
            .tracks
            .iter()
            .find(|track| track.id == track_id)
            .unwrap()
            .clips
    );
    let analysis = mcp.call("render_and_analyze", json!({})).await.unwrap();
    let metrics = analysis["telemetry"]["track_metrics"].as_array().unwrap();
    let selected = metrics
        .iter()
        .find(|metrics| metrics["track_id"] == track_id.to_string())
        .unwrap();
    assert!(
        selected["peak_dbfs"]
            .as_f64()
            .is_some_and(|peak| peak.is_finite() && peak > -60.0),
        "{selected}"
    );
    assert!(api.undo().await.unwrap().can_redo);
    assert!(api.redo().await.unwrap().can_undo);

    let edited = mcp
        .call(
            "call_adapter_capability",
            json!({
                "target":{"type":"instance","instance_id":cfg.instance_id},
                "capability_id":"example.dexed/state.apply_alternate@1","arguments":{}
            }),
        )
        .await
        .unwrap();
    assert_eq!(edited["instance_id"], cfg.instance_id.to_string());
    assert!(edited["result"]["input_state_bytes"].as_u64().unwrap() > 0);
    let expected = api.get_project_state().await.unwrap();
    let edited_track = expected
        .state
        .tracks
        .iter()
        .find(|track| track.id == track_id)
        .unwrap();
    assert_ne!(edited_track.source, loaded_track.source);
    let undone = api.undo().await.unwrap();
    assert_eq!(
        undone
            .state
            .tracks
            .iter()
            .find(|track| track.id == track_id)
            .unwrap()
            .source,
        loaded_track.source
    );
    let redone = api.redo().await.unwrap();
    assert_eq!(
        redone
            .state
            .tracks
            .iter()
            .find(|track| track.id == track_id)
            .unwrap()
            .source,
        edited_track.source
    );

    fs::write(package.join("pause-prepare"), []).unwrap();
    let request: CallVst3AdapterCapabilityArgs = serde_json::from_value(args(0)).unwrap();
    let addr = daemon.bound_addr.to_string();
    let in_flight = tokio::spawn(async move {
        HumhumClient::connect(&addr)
            .await
            .unwrap()
            .call_adapter_capability(&request)
            .await
    });
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while !package.join("prepare-entered").exists() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let switched = api
        .manage_branch(&BranchCommand::Create {
            name: "other".into(),
            from: None,
            switch_to: true,
        })
        .await
        .unwrap();
    fs::write(package.join("prepare-resume"), []).unwrap();
    let result = in_flight.await.unwrap().unwrap_err();
    assert!(
        result.to_string().contains("active project changed"),
        "{result}"
    );
    let after_race = api.get_project_state().await.unwrap();
    assert_eq!(after_race.active_branch, "other");
    assert_eq!(after_race.revision, switched.revision);
    assert!(after_race.state == switched.state);
    api.manage_branch(&BranchCommand::Switch {
        name: "main".into(),
    })
    .await
    .unwrap();

    let project = root.path().join("verified");
    api.save_project(humhum_schema::SaveProjectArgs{file_path:Some(project.display().to_string()),..Default::default()}).await.unwrap();
    drop(mcp);
    mcp_task.await.unwrap().unwrap();
    daemon.shutdown().await;
    let cold = start_server(DaemonConfig {
        addr: "127.0.0.1:0".into(),
        headless: true,
        config_dir: Some(config),
        project_path: Some(project),
        app_root: Some(root.path().into()),
        ..Default::default()
    })
    .await
    .unwrap();
    let mut api = HumhumClient::connect(&cold.bound_addr.to_string())
        .await
        .unwrap();
    let query = serde_json::from_value(json!({"query":"Dexed Default"})).unwrap();
    let cached = api.search_instruments(&query).await.unwrap();
    assert_eq!(cached.instruments[0].id, hit["instruments"][0]["id"]);
    let restored = api.get_project_state().await.unwrap();
    let restored_track = restored
        .state
        .tracks
        .iter()
        .find(|track| track.id == track_id)
        .unwrap();
    assert_eq!(restored_track.source, edited_track.source);
    cold.shutdown().await;
}

async fn check_concurrent_sources(api: &mut HumhumClient, ids: [&str;2]) {
    let restored=api.get_project_state().await.unwrap();
    let mut tracks=restored.state.tracks.iter().filter(|t| t.kind==TrackKind::Instrument);
    let (track,other)=(tracks.next().unwrap(),tracks.next().unwrap());
    let version = restored.project_version.clone().unwrap();
    let mut a = api.clone().with_project_binding(version.clone(), "load-a".into());
    let mut b = api.clone().with_project_binding(version, "load-b".into());
    let select = |track_id, id: &str| humhum_schema::vst3_adapter::LoadInstrumentArgs {
        track_id, instrument_id: id.into(),
    };
    let left = select(track.id, ids[0]);
    let right = select(other.id, ids[1]);
    let start=std::time::Instant::now();
    let (a,b) = tokio::join!(
        async { (a.load_instrument(&left).await,start.elapsed()) },
        async { (b.load_instrument(&right).await,start.elapsed()) });
    eprintln!("parallel load completion times: {:?}, {:?}",a.1,b.1);
    let (a,b)=(a.0.unwrap(),b.0.unwrap());
    assert_ne!(a.instance_id, b.instance_id);
    let after = api.get_project_state().await.unwrap();
    assert_eq!(after.revision, restored.revision + 2);
    for (original, loaded) in [(track, a), (other,b)] {
        let changed = after.state.tracks.iter().find(|t| t.id == original.id).unwrap();
        assert_eq!(changed.clips, original.clips);
        assert!(matches!(&changed.source, SoundSource::ExternalVst3(c) if c.instance_id == loaded.instance_id));
        assert!(matches!(loaded.probe,Some(humhum_schema::vst3_adapter::InstrumentProbe::Measured {..})),
            "unexpected probe {:?}",loaded.probe);
    }
}

#[tokio::test]
#[ignore = "requires Kontakt, Alicia’s Keys and a locally built independent adapter"]
async fn kontakt_adapter_discovers_installed_instruments_via_mcp() {
    let repo = std::env::var_os("HUMHUM_KONTAKT_ADAPTER_REPO").expect("adapter source repo");
    let repo = Path::new(&repo);
    let root = tempfile::tempdir().unwrap();
    let package = root.path().join("adapter").join("Kontakt 8");
    fs::create_dir_all(package.join("bin")).unwrap();
    fs::copy(repo.join("manifest.json"), package.join("manifest.json")).unwrap();
    fs::copy(
        repo.join("target/release/humhum-vst3-adapter-kontakt.exe"),
        package.join("bin/humhum-vst3-adapter-kontakt.exe"),
    )
    .unwrap();
    let config = root.path().join("config");
    fs::create_dir_all(&config).unwrap();
    let settings = ResourcePaths {
        vst3_search_paths: vec![r"C:\Program Files\Common Files\VST3\Kontakt 8.vst3".into()],
        include_default_vst3_paths: false,
        ..Default::default()
    };
    fs::write(
        config.join("paths.json"),
        serde_json::to_vec(&settings).unwrap(),
    )
    .unwrap();
    let daemon = start_server(DaemonConfig {
        preset:humhum_daemon::ProjectPreset::Demo,
        addr: "127.0.0.1:0".into(),
        headless: true,
        config_dir:Some(support::isolated(config.clone())),
        app_root: Some(root.path().into()),
        ..Default::default()
    })
    .await
    .unwrap();

    let (writer, server_in) = tokio::io::duplex(64 * 1024);
    let (server_out, reader) = tokio::io::duplex(64 * 1024);
    let mcp_task = tokio::spawn(run_mcp_io(
        BufReader::new(server_in),
        server_out,
        daemon.bound_addr.to_string(),
    ));
    let mut mcp = Mcp {
        writer,
        reader: BufReader::new(reader),
        next_id: 0,
    };
    let scan = mcp.call("scan_vst3_plugins", json!({})).await.unwrap();
    assert!(scan["instruments"].as_u64().unwrap()>0);
    let cid = "5653544E694B386B6F6E74616B742038";
    let plugin=HumhumClient::connect(&daemon.bound_addr.to_string()).await.unwrap().list_vst3_plugins().await.unwrap().into_iter().find(|p|p.class_id.as_deref()==Some(cid)).unwrap();
    if std::env::var_os("HUMHUM_KONTAKT_TEST_EDIT").is_some() {
        drop(mcp);
        mcp_task.await.unwrap().unwrap();
        verify_kontakt_hosted_edits(daemon, root.path(), config, &plugin).await;
        return;
    }
    let target = json!({
        "type":"installation", "plugin_id":plugin.catalog_id()
    });
    let capabilities = mcp
        .call("list_adapter_capabilities", json!({"target":target}))
        .await
        .unwrap();
    assert_eq!(capabilities["capabilities"][0]["id"], "instrument.list@1");
    assert_eq!(capabilities["capabilities"][0]["available"], true);
    let mir_page = mcp
        .call(
            "list_adapter_capabilities",
            json!({"target":target,"query":"detect_pitch"}),
        )
        .await
        .unwrap();
    assert!(
        mir_page["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .any(|capability| capability["id"] == "native-instruments.kontakt/mir.detect_pitch@1")
    );
    let query = json!({
        "target":target, "capability_id":"instrument.list@1", "arguments":{"query":"Alicia"}
    });
    let listed = mcp
        .call("call_adapter_capability", query.clone())
        .await
        .unwrap();
    let again = mcp.call("call_adapter_capability", query).await.unwrap();
    assert_eq!(listed["result"]["items"], again["result"]["items"]);
    let items = listed["result"]["items"].as_array().unwrap();
    for name in ["Alicias Keys", "Alicias Keys Init", "Small Studio"] {
        let item = items.iter().find(|item| item["name"] == name).unwrap();
        assert!(item["instrument_id"].as_str().unwrap().starts_with("i_"));
        assert!(item.get("local_key").is_none());
    }
    if let Some(path) = std::env::var_os("HUMHUM_KONTAKT_TEST_NKI") {
        let operation = "native-instruments.kontakt/utility.get_file_info@1";
        let reply = mcp.call("call_adapter_capability", json!({
            "target":target, "capability_id":operation, "arguments":{"parameters":[Path::new(&path)]}
        })).await.unwrap();
        assert_eq!(reply["result"]["values"][0]["library"], "Alicias Keys");
        let base = items
            .iter()
            .find(|item| item["kind"] == "instrument")
            .unwrap();
        assert_eq!(base["metadata"]["library"], "Alicias Keys");
    }
    if std::env::var_os("HUMHUM_KONTAKT_TEST_PARALLEL").is_some() {
        let mut api = HumhumClient::connect(&daemon.bound_addr.to_string()).await.unwrap();
        let ids = ["Audience Big Concert Hall","Audience Dry"].map(|name| {
            items.iter().find(|item| item["name"]==name).unwrap()["instrument_id"].as_str().unwrap()
        });
        check_concurrent_sources(&mut api,ids).await;
    }
    let mut project = None;
    if std::env::var_os("HUMHUM_KONTAKT_TEST_LOAD").is_some() {
        let default_multi = Path::new(&std::env::var_os("LOCALAPPDATA").unwrap())
            .join(r"Native Instruments\Kontakt 8\default\kontakt_def.nkm");
        let original_default = fs::read(&default_multi).ok();
        let mut api = HumhumClient::connect(&daemon.bound_addr.to_string())
            .await
            .unwrap();
        let initial = api.get_project_state().await.unwrap();
        let tracks = initial
            .state
            .tracks
            .iter()
            .filter(|track| track.kind == TrackKind::Instrument);
        let parent = items
            .iter()
            .find(|item| item["name"] == "Alicias Keys")
            .unwrap();
        let mut instances = Vec::new();
        for (track, name) in tracks.zip(["Audience Big Concert Hall", "Audience Dry"]) {
            let snapshot = items.iter().find(|item| item["name"] == name).unwrap();
            assert_eq!(snapshot["loadable"], true);
            assert_eq!(snapshot["parent_instrument_id"], parent["instrument_id"]);
            let before = api.get_project_state().await.unwrap();
            let reply = mcp.call("call_adapter_capability", json!({
                "target":{"type":"track","track_id":track.id,"plugin_id":target["plugin_id"]},
                "capability_id":"instrument.load@1", "arguments":{"instrument_id":snapshot["instrument_id"]}
            })).await.unwrap();
            assert_eq!(reply["result"]["name"], snapshot["name"]);
            assert_eq!(reply["result"]["kind"], "snapshot");
            let after = api.get_project_state().await.unwrap();
            assert_eq!(after.revision, before.revision + 1);
            assert_eq!(reply["revision"], after.revision);
            let loaded = after
                .state
                .tracks
                .iter()
                .find(|t| t.id == track.id)
                .unwrap();
            let SoundSource::ExternalVst3(config) = &loaded.source else {
                panic!("missing Kontakt");
            };
            assert_eq!(config.class_id.as_deref(), Some(cid));
            assert_eq!(reply["instance_id"], config.instance_id.to_string());
            assert_eq!(loaded.clips, track.clips);
            for other in after.state.tracks.iter().filter(|t| t.id != track.id) {
                let original = before
                    .state
                    .tracks
                    .iter()
                    .find(|t| t.id == other.id)
                    .unwrap();
                assert!(
                    other.source == original.source,
                    "unexpected source change on track {}",
                    other.id
                );
            }
            instances.push((track.id, config.instance_id));
        }
        assert_eq!(instances.len(), 2);
        assert_ne!(instances[0].1, instances[1].1);
        let analysis = mcp.call("render_and_analyze", json!({})).await.unwrap();
        for (track, _) in &instances {
            assert_kontakt_peak(&analysis, &track.to_string());
        }
        assert!(api.undo().await.unwrap().can_redo);
        assert!(api.redo().await.unwrap().can_undo);
        let empty_multi = root.path().join("empty-kontakt.nkm");
        mcp.call("call_adapter_capability", json!({
            "target":target, "capability_id":"native-instruments.kontakt/utility.run_batch@1",
            "arguments":{"steps":[{"capability_id":"native-instruments.kontakt/multi.reset_multi@1", "parameters":[]}],
                "output_multi_path":empty_multi}
        })).await.unwrap();
        let empty_worker =
            Vst3WorkerProcess::spawn_with_file_view(48_000, &default_multi, &empty_multi).unwrap();
        let loaded = empty_worker
            .load_plugin_with_class_id(0, plugin.path.clone(), None, plugin.class_id.clone(), true)
            .unwrap();
        assert!(loaded.scoped_file_reads > 0);
        let empty_bin = root.path().join("empty_state.bin");
        let empty_state = empty_worker.get_state_chunk_to_file(0, &empty_bin).unwrap();
        assert!(empty_state.byte_len > 0);
        drop(empty_worker);
        let empty_instance = PluginInstanceId::new();
        let empty_track = initial
            .state
            .tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Instrument)
            .nth(2)
            .unwrap();
        api.execute_command(&Command::SetTrackSource {
            track_id: empty_track.id,
            source: SoundSource::ExternalVst3(Vst3PluginConfig {
                instance_id: empty_instance,
                plugin_id: plugin.plugin_id,
                installation_id:plugin.installation_id.clone().unwrap(),plugin_path:String::new(),
                plugin_name: plugin.name,
                vendor: plugin.vendor,
                class_id: plugin.class_id,
                is_instrument: true,
                reported_latency_samples: loaded.latency_samples,
                state_blob: None,
                instrument_selection: None,
            }),
        })
        .await
        .unwrap();
        mcp.call("call_adapter_capability", json!({
            "target": {"type": "instance", "instance_id": empty_instance},
            "capability_id": "native-instruments.kontakt/utility.run_batch@1",
            "arguments": {"steps": [{"capability_id": "native-instruments.kontakt/multi.reset_multi@1", "parameters": []}]}
        })).await.unwrap();

        let before_reads = api.get_project_state().await.unwrap();
        for (instance, expected_count) in [(empty_instance, 0), (instances[0].1, 1)] {
            let selected = json!({"type":"instance","instance_id":instance});
            let description = mcp.call("describe_adapter_capability", json!({
                "target":selected, "capability_id":"native-instruments.kontakt/utility.get_file_info@1"
            })).await.unwrap();
            assert_eq!(description["capability"]["effect"], "read");
            let result = mcp.call("call_adapter_capability", json!({
                "target":selected, "capability_id":"native-instruments.kontakt/utility.get_file_info@1",
                "arguments":{"parameters":[]}
            })).await.unwrap();
            let info = &result["result"]["values"][0];
            assert_eq!(info["format"], "Multi");
            assert_eq!(info["num_instruments"], expected_count);
            assert!(info.get("file").is_none());
            assert!(info.get("num_groups").is_none());
            assert!(info.get("num_zones").is_none());
        }
        let after_reads = api.get_project_state().await.unwrap();
        assert_eq!(after_reads.revision, before_reads.revision);
        assert!(after_reads.state == before_reads.state);
        let path = root.path().join("kontakt-loaded");
        api.save_project(humhum_schema::SaveProjectArgs{file_path:Some(path.display().to_string()),..Default::default()}).await.unwrap();
        assert!(fs::read(&default_multi).ok() == original_default);
        project = Some((path, instances));
    }
    drop(mcp);
    mcp_task.await.unwrap().unwrap();
    daemon.shutdown().await;
    if let Some((path, instances)) = project {
        let cold = start_server(DaemonConfig {
            addr: "127.0.0.1:0".into(),
            headless: true,
            config_dir: Some(config),
            project_path: Some(path),
            app_root: Some(root.path().into()),
            ..Default::default()
        })
        .await
        .unwrap();
        let mut api = HumhumClient::connect(&cold.bound_addr.to_string())
            .await
            .unwrap();
        let state = api.get_project_state().await.unwrap();
        let analysis = api.render_and_analyze(None, None).await.unwrap();
        let analysis = json!({"telemetry":analysis.telemetry});
        for &(track_id, instance_id) in &instances {
            let track = state
                .state
                .tracks
                .iter()
                .find(|t| t.id == track_id)
                .unwrap();
            let SoundSource::ExternalVst3(config) = &track.source else {
                panic!("missing Kontakt after cold startup");
            };
            assert_eq!(config.instance_id, instance_id);
            assert_kontakt_peak(&analysis, &track_id.to_string());
        }
        cold.shutdown().await;
    }
}

async fn verify_kontakt_hosted_edits(
    daemon: humhum_daemon::DaemonHandle,
    root: &Path,
    config: std::path::PathBuf,
    plugin: &Vst3PluginDescriptor,
) {
    let mut api = HumhumClient::connect(&daemon.bound_addr.to_string())
        .await
        .unwrap();
    let initial = api.get_project_state().await.unwrap();
    let tracks: Vec<_> = initial
        .state
        .tracks
        .iter()
        .filter(|track| track.kind == TrackKind::Instrument)
        .take(2)
        .map(|track| track.id)
        .collect();
    let tracks: [humhum_schema::TrackId; 2] = tracks.try_into().unwrap();
    let fixture_path = root.join("kontakt-edited");
    let edited = edit_two_kontakt_instances(
        &mut api,
        &daemon.bound_addr.to_string(),
        root,
        &fixture_path,
        tracks,
        plugin,
    )
    .await;
    daemon.shutdown().await;
    let reloaded = start_server(DaemonConfig {
        addr: "127.0.0.1:0".into(),
        headless: true,
        config_dir: Some(config),
        project_path: Some(fixture_path),
        app_root: Some(root.into()),
        ..Default::default()
    })
    .await
    .unwrap();
    let mut api = HumhumClient::connect(&reloaded.bound_addr.to_string())
        .await
        .unwrap();
    for (instance, (root_key, volume)) in edited.into_iter().zip([(62, -24.0), (60, -5.0)]) {
        for (operation, parameters, expected) in [
            ("zone.get_zone_root_key", json!([0, 0]), f64::from(root_key)),
            ("group.get_group_volume", json!([0, 1]), volume),
        ] {
            let reply = api
                .call_adapter_capability(
                    &serde_json::from_value(json!({
                        "target":{"type":"instance","instance_id":instance},
                        "capability_id":format!("native-instruments.kontakt/{operation}@1"),
                        "arguments":{"parameters":parameters},
                    }))
                    .unwrap(),
                )
                .await
                .unwrap();
            let actual = reply.result["values"][0].as_f64().unwrap();
            assert!((actual - expected).abs() < 0.01, "{operation}: {actual}");
            assert_eq!(reply.revision, None);
        }
    }
    for (operation, parameters, expected) in [
        ("instrument.get_instrument_aux_level", json!([0, 0]), "-inf"),
        (
            "instrument.get_instrument_script_linked_filename",
            json!([0, 0]),
            "hosted-fixture.txt",
        ),
    ] {
        let reply = api
            .call_adapter_capability(
                &serde_json::from_value(json!({
                    "target":{"type":"instance","instance_id":edited[0]},
                    "capability_id":format!("native-instruments.kontakt/{operation}@1"),
                    "arguments":{"parameters":parameters},
                }))
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(reply.result["values"], json!([expected]));
        assert_eq!(reply.revision, None);
    }
    let analysis = api.render_and_analyze(None, None).await.unwrap();
    for track in tracks {
        assert_kontakt_peak(&json!({"telemetry":analysis.telemetry}), &track.to_string());
    }
    reloaded.shutdown().await;
}

async fn edit_two_kontakt_instances(
    api: &mut HumhumClient,
    daemon_addr: &str,
    scratch: &Path,
    project_path: &Path,
    tracks: [humhum_schema::TrackId; 2],
    plugin: &Vst3PluginDescriptor,
) -> [PluginInstanceId; 2] {
    let (writer, server_in) = tokio::io::duplex(64 * 1024);
    let (server_out, reader) = tokio::io::duplex(64 * 1024);
    let mcp_task = tokio::spawn(run_mcp_io(
        BufReader::new(server_in),
        server_out,
        daemon_addr.into(),
    ));
    let mut mcp = Mcp {
        writer,
        reader: BufReader::new(reader),
        next_id: 0,
    };
    let tone = scratch.join("kontakt-test-tone.wav");
    write_kontakt_tone(&tone);
    let instances = [PluginInstanceId::new(), PluginInstanceId::new()];
    for (track, instance) in tracks.into_iter().zip(instances) {
        api.execute_command(&Command::SetTrackSource {
            track_id: track,
            source: SoundSource::ExternalVst3(Vst3PluginConfig {
                instance_id: instance,
                plugin_id: plugin.plugin_id.clone(),
                installation_id:plugin.installation_id.clone().unwrap(),plugin_path:String::new(),
                plugin_name: plugin.name.clone(),
                vendor: plugin.vendor.clone(),
                class_id: plugin.class_id.clone(),
                is_instrument: true,
                reported_latency_samples: 0,
                state_blob: None,
                instrument_selection: None,
            }),
        })
        .await
        .unwrap();
    }
    let step = |name: &str, parameters: Value| {
        json!({
            "capability_id":format!("native-instruments.kontakt/{name}@1"), "parameters":parameters,
        })
    };
    let batch = "utility.run_batch";
    let before_bank = api.get_project_state().await.unwrap();
    let bank_error = call_kontakt_instance(
        &mut mcp,
        instances[0],
        "instrument.add_instrument_bank",
        json!({"parameters":[0]}),
    )
    .await
    .unwrap_err();
    assert!(
        bank_error.contains("only empty instrument banks"),
        "{bank_error}"
    );
    let after_bank = api.get_project_state().await.unwrap();
    assert_eq!(after_bank.revision, before_bank.revision);
    assert!(after_bank.state == before_bank.state);
    for (index, instance) in instances.into_iter().enumerate() {
        let baseline = call_kontakt_instance(
            &mut mcp,
            instance,
            "multi.get_num_instruments",
            json!({"parameters":[]}),
        )
        .await
        .unwrap();
        assert_eq!(
            baseline["result"]["values"],
            json!([0]),
            "the synthetic test requires an empty Kontakt default Multi"
        );
        let instrument = json!({"result":[0,0]});
        let group = json!({"result":[1,0]});
        let zone = json!({"result":[2,0]});
        let reply = call_kontakt_instance(&mut mcp, instance, batch, json!({"steps":[
            step("instrument.add_instrument", json!([])),
            step("group.add_group", json!([instrument])),
            step("zone.add_zone", json!([instrument,group,tone])),
            step("instrument.set_instrument_name", json!([instrument,format!("HumHum rack {index}")])),
            step("group.set_group_volume", json!([instrument,group,-5.0])),
            step("zone.set_zone_root_key", json!([instrument,zone,60])),
            step("zone.set_zone_low_key", json!([instrument,zone,0])),
            step("zone.set_zone_high_key", json!([instrument,zone,127])),
        ]})).await.unwrap();
        assert_eq!(reply["result"]["values"][0][0], json!([0]));
        assert_eq!(reply["result"]["values"][0][1], json!([1]));
        assert_eq!(reply["result"]["values"][0][2], json!([0]));
        assert_eq!(reply["instance_id"], instance.to_string());
    }
    let before = api.get_project_state().await.unwrap();
    for instance in instances {
        assert_kontakt_mapping(&mut mcp, instance, -5.0, 60).await;
    }
    assert_eq!(
        api.get_project_state().await.unwrap().revision,
        before.revision
    );
    let prior_audio = mcp.call("render_and_analyze", json!({})).await.unwrap();
    let failed = call_kontakt_instance(
        &mut mcp,
        instances[0],
        batch,
        json!({"steps":[
            step("group.set_group_volume", json!([0,1,-17.0])),
            step("zone.set_zone_root_key", json!([0,30000,62])),
        ]}),
    )
    .await
    .unwrap_err();
    assert!(failed.contains("zone"), "{failed}");
    assert_eq!(
        api.get_project_state().await.unwrap().revision,
        before.revision
    );
    assert_kontakt_mapping(&mut mcp, instances[0], -5.0, 60).await;
    let changed = call_kontakt_instance(
        &mut mcp,
        instances[0],
        batch,
        json!({"steps":[
            step("group.set_group_volume", json!([0,1,-24.0])),
            step("zone.set_zone_root_key", json!([0,0,62])),
            step("group.get_group_volume", json!([0,1])),
            step("zone.get_zone_root_key", json!([0,0])),
        ]}),
    )
    .await
    .unwrap();
    assert_eq!(changed["instance_id"], instances[0].to_string());
    assert_eq!(changed["revision"], before.revision + 1);
    assert!((changed["result"]["values"][0][2][0].as_f64().unwrap() + 24.0).abs() < 0.01);
    assert_eq!(changed["result"]["values"][0][3], json!([62]));
    assert_kontakt_mapping(&mut mcp, instances[0], -24.0, 62).await;
    assert_kontakt_mapping(&mut mcp, instances[1], -5.0, 60).await;
    let committed = api.get_project_state().await.unwrap();
    assert_eq!(committed.revision, before.revision + 1);
    for track in before
        .state
        .tracks
        .iter()
        .filter(|track| track.id != tracks[0])
    {
        let current = committed
            .state
            .tracks
            .iter()
            .find(|entry| entry.id == track.id)
            .unwrap();
        assert!(
            current == track,
            "the edit changed the project data for track {}",
            track.id
        );
    }
    let after_audio = mcp.call("render_and_analyze", json!({})).await.unwrap();
    let track_peak = |analysis: &Value, track: humhum_schema::TrackId| {
        let track_id = track.to_string();
        analysis["telemetry"]["track_metrics"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["track_id"] == track_id)
            .unwrap()["peak_dbfs"]
            .as_f64()
            .unwrap()
    };
    let prior_target_peak = track_peak(&prior_audio, tracks[0]);
    let edited_target_peak = track_peak(&after_audio, tracks[0]);
    let prior_control_peak = track_peak(&prior_audio, tracks[1]);
    let edited_control_peak = track_peak(&after_audio, tracks[1]);
    println!("Kontakt target peak {prior_target_peak:.2} → {edited_target_peak:.2} dBFS");
    println!("Kontakt control peak {prior_control_peak:.2} → {edited_control_peak:.2} dBFS");
    assert!(prior_target_peak - edited_target_peak > 8.0);
    assert!((prior_control_peak - edited_control_peak).abs() < 1.0);
    for track in tracks {
        for analysis in [&prior_audio, &after_audio] {
            assert_kontakt_peak(analysis, &track.to_string());
        }
    }
    assert!(api.undo().await.unwrap().can_redo);
    assert_kontakt_mapping(&mut mcp, instances[0], -5.0, 60).await;
    assert!(api.redo().await.unwrap().can_undo);
    assert_kontakt_mapping(&mut mcp, instances[0], -24.0, 62).await;
    let export = scratch.join("hosted-export.nkm");
    let before_export = api.get_project_state().await.unwrap().revision;
    let saved = call_kontakt_instance(
        &mut mcp,
        instances[0],
        "multi.save_multi",
        json!({"parameters":[export,{"mode":"patch","absolute_paths":true}]}),
    )
    .await
    .unwrap();
    assert_eq!(saved["result"]["values"], json!([]));
    assert_eq!(saved["revision"], before_export + 1);
    assert!(export.is_file());
    let name = call_kontakt_instance(
        &mut mcp,
        instances[0],
        "multi.get_multi_name",
        json!({"parameters":[]}),
    )
    .await
    .unwrap();
    assert_eq!(name["result"]["values"], json!(["hosted-export"]));

    let scripts = scratch.join("Resources").join("scripts");
    std::fs::create_dir_all(&scripts).unwrap();
    let script_name = "hosted-fixture.txt";
    std::fs::write(
        scripts.join(script_name),
        "on init\nmessage(\"HumHum hosted resource\")\nend on\n",
    )
    .unwrap();
    let resource = scratch.join("hosted-fixture.nkr");
    let container = call_kontakt_instance(
        &mut mcp,
        instances[0],
        "utility.create_resource_container",
        json!({"parameters":[0,resource]}),
    )
    .await
    .unwrap();
    assert_eq!(container["revision"], before_export + 2);
    assert!(resource.is_file());
    let script = call_kontakt_instance(
        &mut mcp,
        instances[0],
        batch,
        json!({"steps":[
            step("instrument.set_instrument_aux_level", json!([0,0,"-inf"])),
            step("instrument.set_instrument_script_linked_filename", json!([0,0,script_name])),
            step("instrument.get_instrument_script_source", json!([0,0])),
        ]}),
    )
    .await
    .unwrap();
    assert_eq!(script["revision"], before_export + 3);
    assert!(
        script["result"]["values"][0][2][0]
            .as_str()
            .unwrap()
            .contains("HumHum hosted resource")
    );
    api.save_project(humhum_schema::SaveProjectArgs{file_path:Some(project_path.display().to_string()),..Default::default()})
        .await
        .unwrap();
    drop(mcp);
    mcp_task.await.unwrap().unwrap();
    instances
}

async fn call_kontakt_instance(
    mcp: &mut Mcp,
    instance: PluginInstanceId,
    operation: &str,
    arguments: Value,
) -> Result<Value, String> {
    mcp.call("call_adapter_capability", json!({
        "target":{"type":"instance","instance_id":instance},
        "capability_id":format!("native-instruments.kontakt/{operation}@1"), "arguments":arguments,
    })).await
}

async fn assert_kontakt_mapping(mcp: &mut Mcp, instance: PluginInstanceId, volume: f64, root: i32) {
    let group = call_kontakt_instance(
        mcp,
        instance,
        "group.get_group_volume",
        json!({"parameters":[0,1]}),
    )
    .await
    .unwrap();
    assert!(group["revision"].is_null());
    assert!(
        (group["result"]["values"][0].as_f64().unwrap() - volume).abs() < 0.01,
        "{group}"
    );
    let zone = call_kontakt_instance(
        mcp,
        instance,
        "zone.get_zone_root_key",
        json!({"parameters":[0,0]}),
    )
    .await
    .unwrap();
    assert!(zone["revision"].is_null());
    assert_eq!(zone["result"]["values"], json!([root]));
}

fn write_kontakt_tone(path: &Path) {
    let rate = 48_000_u32;
    let mut wave = Vec::new();
    wave.extend_from_slice(b"RIFF");
    wave.extend_from_slice(&(36 + rate * 2).to_le_bytes());
    wave.extend_from_slice(b"WAVEfmt ");
    wave.extend_from_slice(&16_u32.to_le_bytes());
    wave.extend_from_slice(&1_u16.to_le_bytes());
    wave.extend_from_slice(&1_u16.to_le_bytes());
    wave.extend_from_slice(&rate.to_le_bytes());
    wave.extend_from_slice(&(rate * 2).to_le_bytes());
    wave.extend_from_slice(&2_u16.to_le_bytes());
    wave.extend_from_slice(&16_u16.to_le_bytes());
    wave.extend_from_slice(b"data");
    wave.extend_from_slice(&(rate * 2).to_le_bytes());
    for frame in 0..rate {
        let t = f64::from(frame) / f64::from(rate);
        let sample = (18_000.0 * (std::f64::consts::TAU * 261.625565 * t).sin()) as i16;
        wave.extend_from_slice(&sample.to_le_bytes());
    }
    fs::write(path, wave).unwrap();
}

fn assert_kontakt_peak(analysis: &Value, track_id: &str) {
    let metrics = analysis["telemetry"]["track_metrics"].as_array().unwrap();
    let track = metrics
        .iter()
        .find(|entry| entry["track_id"] == track_id)
        .unwrap();
    assert!(
        track["peak_dbfs"]
            .as_f64()
            .is_some_and(|peak| peak.is_finite() && peak > -60.0),
        "{track}"
    );
}

#[test]
#[ignore = "requires the installed Native Instruments FM8 VST3"]
fn fm8_components_share_a_module_and_load_by_factory_cid() {
    let worker = Vst3WorkerProcess::spawn(48_000).unwrap();
    let module = r"C:\Program Files\Common Files\VST3\FM8.vst3";
    let plugins = worker.scan_plugins(vec![module.into()]).unwrap();
    let selectors = [
        ("FM8", "5653544E696638666D38000000000000"),
        ("FM8 FX", "5653544E698638666D38206678000000"),
    ];
    for (slot, (name, cid)) in selectors.into_iter().enumerate() {
        let found = plugins.iter().find(|item| item.name == name).expect(name);
        assert_eq!(found.class_id.as_deref(), Some(cid));
        let loaded = worker
            .load_plugin_with_class_id(slot as u32, module.into(), None, Some(cid.into()), true)
            .unwrap();
        assert_eq!(loaded.class_id, cid);
    }
    let ambiguous = worker
        .load_plugin(2, module.into(), None, true)
        .unwrap_err();
    assert!(ambiguous.to_string().contains("ambiguous"), "{ambiguous}");
}

#[tokio::test]
async fn dexed_standard_program_load_preserves_selection_and_component_state() {
    let vault = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/test-assets/vst3/Dexed.vst3")
        .canonicalize()
        .expect("Dexed test vault");
    let root = tempfile::tempdir().unwrap();
    let config = root.path().join("config");
    fs::create_dir(&config).unwrap();
    fs::write(
        config.join("paths.json"),
        serde_json::to_vec(&ResourcePaths {
            vst3_search_paths: vec![vault.display().to_string()],
            include_default_vst3_paths: false,
            ..Default::default()
        })
        .unwrap(),
    )
    .unwrap();
    let daemon = start_server(DaemonConfig {
        preset:humhum_daemon::ProjectPreset::Demo,
        addr: "127.0.0.1:0".into(),
        headless: true,
        config_dir:Some(support::isolated(config.clone())),
        app_root: Some(root.path().into()),
        ..Default::default()
    })
    .await
    .unwrap();
    let mut api = HumhumClient::connect(&daemon.bound_addr.to_string())
        .await
        .unwrap();
    let baseline = api.get_project_state().await.unwrap();
    let track = baseline
        .state
        .tracks
        .iter()
        .find(|t| t.kind == TrackKind::Instrument)
        .unwrap();

    let (writer, inbound) = tokio::io::duplex(64 * 1024);
    let (outbound, reader) = tokio::io::duplex(64 * 1024);
    let mcp_task = tokio::spawn(run_mcp_io(
        BufReader::new(inbound),
        outbound,
        daemon.bound_addr.to_string(),
    ));
    let mut mcp = Mcp {
        writer,
        reader: BufReader::new(reader),
        next_id: 0,
    };
    let scan = mcp.call("scan_vst3_plugins", json!({})).await.unwrap();
    assert!(scan["presets"].as_u64().unwrap()>0,"{scan}");
    let result = mcp
        .call("search_instruments", json!({"query":"LAURIE"}))
        .await
        .unwrap();
    let choice = result["instruments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["plugin"] == "Dexed" && item["name"] == "LAURIE")
        .expect("Dexed VST3 Program List should expose LAURIE without an adapter");
    let input = json!({
        "track_id":track.id, "source":{"type":"instrument","id":choice["id"]},
    });
    let loaded = mcp.call("set_track_source", input.clone()).await.unwrap();
    assert_eq!(loaded["name"], "LAURIE");
    assert_eq!(loaded["probe"]["status"], "measured", "{}", loaded["probe"]);
    assert!(loaded["probe"]["peak_dbfs"].as_f64().unwrap() > -80.);
    let changed = api.get_project_state().await.unwrap();
    let changed = changed
        .state
        .tracks
        .iter()
        .find(|t| t.id == track.id)
        .unwrap();
    assert_eq!(changed.clips, track.clips);
    let SoundSource::ExternalVst3(source) = &changed.source else {
        panic!("named program did not set a VST3 source");
    };
    assert_eq!(source.instrument_selection.as_ref().unwrap().name, "LAURIE");
    assert!(
        source
            .state_blob
            .as_deref()
            .is_some_and(humhum_schema::is_valid_blob_hash)
    );

    mcp.call("undo", json!({})).await.unwrap();
    assert_eq!(api.get_project_state().await.unwrap().state, baseline.state);
    mcp.call("redo", json!({})).await.unwrap();
    let saved = config.join("test-projects/standard");
    mcp.call("save_project", json!({"file_path": "standard"}))
        .await
        .unwrap();

    let cold = start_server(DaemonConfig {
        addr: "127.0.0.1:0".into(),
        headless: true,
        config_dir: Some(config),
        app_root: Some(root.path().into()),
        project_path: Some(saved),
        ..Default::default()
    })
    .await
    .unwrap();
    let mut cold_api = HumhumClient::connect(&cold.bound_addr.to_string())
        .await
        .unwrap();
    let query = serde_json::from_value(json!({"query":"LAURIE"})).unwrap();
    let cached=cold_api.search_instruments(&query).await.unwrap();
    assert_eq!(cached.instruments[0].id,choice["id"]);
    let restored = cold_api.get_project_state().await.unwrap();
    assert_eq!(
        restored.state.tracks.iter().find(|t| t.id == track.id),
        Some(changed)
    );
    let audio = cold_api.render_and_analyze(None, None).await.unwrap();
    let metric = audio
        .telemetry
        .track_metrics
        .iter()
        .find(|metric| metric.track_id == track.id)
        .unwrap();
    assert!(metric.peak_dbfs > -80.0);

    check_concurrent_sources(&mut cold_api, [&cached.instruments[0].id;2]).await;

    let matching=api.list_vst3_plugins().await.unwrap().into_iter().find(|p|p.name=="Dexed").unwrap();
    let adapter = root.path().join("adapter").join("broken");
    fs::create_dir_all(&adapter).unwrap();
    fs::write(
        adapter.join("manifest.json"),
        serde_json::to_vec(&json!({
            "manifest_version": 1, "id": "example.broken",
            "match": {"format":"vst3","class_id":matching.class_id,
                      "version":format!("={}",matching.version)},
            "runtime":{"kind":"process","entrypoint":"missing.exe","protocol_version":1},
            "capabilities":{"provides":["instrument.list@1","instrument.load@1"]}
        }))
        .unwrap(),
    )
    .unwrap();
    mcp.call("scan_vst3_plugins", json!({})).await.unwrap();
    let blocked = mcp
        .call("search_instruments", json!({"query":"LAURIE"}))
        .await
        .unwrap();
    assert_eq!(blocked["instruments"][0]["id"],choice["id"]);
    assert!(
        blocked["diagnostics"][0]["message"]
            .as_str()
            .unwrap()
            .contains("matching adapter is unavailable")
    );
    let rejected = mcp.call("set_track_source", input).await.unwrap_err();
    assert!(rejected.contains("matching adapter is unavailable"));
    assert_eq!(api.get_project_state().await.unwrap().state, restored.state);
    mcp_task.abort();
    cold.shutdown().await;
    daemon.shutdown().await;
}

#[tokio::test]
#[ignore = "requires local NI instrument and effect libraries and HUMHUM_NI_ADAPTER_REPO"]
async fn ni_family_indexes_scans_restores_and_renders_installed_components() {
    let repo = std::env::var_os("HUMHUM_NI_ADAPTER_REPO").expect("adapter source repo");
    let repo = Path::new(&repo);
    let root = tempfile::tempdir().unwrap();
    let package = root.path().join("adapter").join("ni-vst3");
    fs::create_dir_all(package.join("bin")).unwrap();
    fs::copy(repo.join("manifest.json"), package.join("manifest.json")).unwrap();
    fs::copy(
        repo.join("target/release/humhum-vst3-adapter-kontakt.exe"),
        package.join("bin/humhum-vst3-adapter-kontakt.exe"),
    )
    .unwrap();
    let config = root.path().join("config");
    fs::create_dir_all(&config).unwrap();
    let manifest: Value =
        serde_json::from_slice(&fs::read(repo.join("manifest.json")).unwrap()).unwrap();
    let vst3_root = Path::new(&std::env::var_os("CommonProgramFiles").unwrap()).join("VST3");
    let mut paths = vec![vst3_root.join("Kontakt 8.vst3")];
    let bindings = manifest["components"].as_array().unwrap();
    for binding in bindings {
        let slug = binding["id"]
            .as_str()
            .unwrap()
            .strip_prefix("native-instruments.")
            .unwrap();
        if matches!(slug, "fm8-fx" | "reaktor-6-fx") {
            continue;
        }
        paths.push(vst3_root.join(format!("{}.vst3", slug.replace('-', " "))));
    }
    let settings = ResourcePaths {
        vst3_search_paths: paths
            .into_iter()
            .map(|p| p.canonicalize().unwrap().display().to_string())
            .collect(),
        include_default_vst3_paths: false,
        ..Default::default()
    };
    fs::write(
        config.join("paths.json"),
        serde_json::to_vec(&settings).unwrap(),
    )
    .unwrap();
    let daemon = start_server(DaemonConfig {
        preset: humhum_daemon::ProjectPreset::Demo,
        addr: "127.0.0.1:0".into(),
        headless: true,
        config_dir: Some(support::isolated(config.clone())),
        app_root: Some(root.path().into()),
        ..Default::default()
    })
    .await
    .unwrap();
    let mut api = HumhumClient::connect(&daemon.bound_addr.to_string())
        .await
        .unwrap();
    let baseline = api.get_project_state().await.unwrap();
    let track = baseline
        .state
        .tracks
        .iter()
        .find(|t| t.kind == TrackKind::Instrument)
        .unwrap();

    let (writer, inbound) = tokio::io::duplex(64 * 1024);
    let (outbound, reader) = tokio::io::duplex(64 * 1024);
    let mcp_task = tokio::spawn(run_mcp_io(
        BufReader::new(inbound),
        outbound,
        daemon.bound_addr.to_string(),
    ));
    let mut mcp = Mcp {
        writer,
        reader: BufReader::new(reader),
        next_id: 0,
    };
    let scan = mcp.call("scan_vst3_plugins", json!({})).await.unwrap();
    assert_eq!(scan["status"], "complete", "{scan}");
    // The local Decoded Forms library may be missing two REX samples.
    // Check both the diagnostic and the exclusion, never accept other errors.
    assert!(scan.get("failures").is_none(), "{scan}");
    if let Some(warnings) = scan["warnings"].as_array() {
        assert_eq!(warnings.len(), 1, "{scan}");
        let expected = r"Decoded Forms / Sounds\Battery Kits\Wonder Kit.nbkt: 缺少采样 Conga[42] Wonder.rx2, HiHat[160] Wonder.rx2";
        assert_eq!(warnings[0], expected, "{scan}");
        let missing = mcp
            .call(
                "search_instruments",
                json!({"plugin":"Battery 4","query":"Wonder Kit","limit":100}),
            )
            .await
            .unwrap();
        assert_eq!(missing["diagnostics"][0]["message"], expected, "{missing}");
        assert!(missing["next_cursor"].is_null(), "{missing}");
        assert!(
            missing["instruments"]
                .as_array()
                .unwrap()
                .iter()
                .all(|r| r["name"] != "Wonder Kit" || r["library"] != "Decoded Forms"),
            "{missing}"
        );
    }
    assert!(api.get_active_vst3_scan().await.unwrap().is_none());
    let indexed = api.list_vst3_catalog().await.unwrap();
    assert_eq!(indexed.len(), bindings.len() + 1);
    for plugin in &indexed {
        assert!(plugin.adapter_id.is_some() && plugin.can_refresh_sounds);
        assert!(plugin.adapter_error.is_none() && plugin.scan_error.is_none());
        assert!(plugin.catalog.is_some(), "{}", plugin.descriptor.name);
    }
    eprintln!("NI scan {scan}");
    let entries = mcp
        .call("list_vst3_plugins", json!({"query":"Native Instruments"}))
        .await
        .unwrap();
    let entries = entries["plugins"].as_array().unwrap();
    assert_eq!(entries.len(), bindings.len() + 1);
    for p in entries {
        assert!(p["id"].is_string() && p["path"].is_null() && p["class_id"].is_null());
    }
    for (plugin, query) in [
        ("FM8", "Big Speaker"),
        ("FM8 FX", "08-15"),
        ("FM8 FX", "INPUT as Modulator"),
        ("Reaktor 6", "Spiral"),
        ("Reaktor 6 FX", "Classic Vocoder"),
        ("Reaktor 6", "Polyplex - User"),
    ] {
        let page = mcp
            .call("search_instruments", json!({"plugin":plugin,"query":query}))
            .await
            .unwrap();
        assert!(
            page["instruments"]
                .as_array()
                .unwrap()
                .iter()
                .all(|row| row["name"] != query),
            "{page}"
        );
    }
    let plugins = api.list_vst3_plugins().await.unwrap();
    assert_eq!(plugins.len(), bindings.len() + 1, "{scan}");
    for binding in std::iter::once(&manifest).chain(bindings) {
        let product = plugins
            .iter()
            .find(|p| p.class_id.as_deref() == binding["match"]["class_id"].as_str())
            .unwrap();
        let page = mcp
            .call(
                "search_instruments",
                json!({"plugin":product.name,"limit":2}),
            )
            .await
            .unwrap();
        let hits = page["instruments"].as_array().unwrap();
        eprintln!("{}: {} indexed", product.name, page["total"]);
        assert!(hits.iter().all(|r| r["plugin"] == product.name), "{page}");
        if product.name == "Komplete Kontrol" {
            assert_eq!(page["total"], 0);
            continue;
        }
        assert!(page["instruments"][0]["id"].is_string(), "{page}");
        if matches!(
            product.name.as_str(),
            "Battery 4" | "Guitar Rig 7" | "Massive X" | "FM8 FX"
        ) {
            let listed = mcp
                .call(
                    "call_adapter_capability",
                    json!({
                        "target":{"type":"installation","plugin_id":product.catalog_id()},
                        "capability_id":"instrument.list@1","arguments":{"limit":2}
                    }),
                )
                .await
                .unwrap();
            assert_eq!(listed["result"]["total"], page["total"]);
        }
    }
    mcp.call(
        "set_track_source",
        json!({"track_id":track.id,"source":{"type":"plugin","plugin_name":"Komplete Kontrol"}}),
    )
    .await
    .unwrap();
    let nested = mcp
        .call(
            "search_instruments",
            json!({"plugin":"Kontakt 8","query":"A Wall of Glass"}),
        )
        .await
        .unwrap();
    assert!(
        nested["instruments"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["name"] == "A Wall of Glass" && row["library"] == "Straylight"),
        "{nested}"
    );
    let mut last_choice = Value::Null;
    for (plugin, name) in [
        ("Battery 4", "Golden Kingdom Claps Kit"),
        ("Battery 4", "2 Funk Kit"),
        ("Reaktor 6", "Monark"),
        ("Massive", "Acid Raw"),
        ("FM8", "08-15"),
        ("Massive X", "Hypno Stance"),
        ("Massive X", "Advanced Optics"),
        ("Massive X", "Agonic Drone"),
    ] {
        let page = mcp
            .call("search_instruments", json!({"plugin":plugin,"query":name}))
            .await
            .unwrap();
        let choice = page["instruments"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["name"] == name)
            .unwrap();
        let changed = mcp
            .call(
                "set_track_source",
                json!({"track_id":track.id,"source":{"type":"instrument","id":choice["id"]}}),
            )
            .await
            .unwrap_or_else(|e| panic!("{plugin} {name}: {e}"));
        assert_eq!(changed["name"], name);
        eprintln!("{} restored {name}", plugin);
        if matches!(
            name,
            "2 Funk Kit" | "08-15" | "Acid Raw" | "Agonic Drone" | "Monark"
        ) {
            let audio = api.render_and_analyze(None, None).await.unwrap();
            let metric = audio
                .telemetry
                .track_metrics
                .iter()
                .find(|m| m.track_id == track.id)
                .unwrap();
            eprintln!("{name} peak {} dBFS", metric.peak_dbfs);
            assert!(metric.peak_dbfs.is_finite() && metric.peak_dbfs > -80.0);
        }
        last_choice = choice.clone();
    }
    for product in plugins.iter().filter(|p| !p.is_instrument) {
        let plugin = &product.name;
        let effect=mcp.call("edit_effect_chain",json!({
            "action":"insert","target":track.id,"effect":{"type":"external_vst3","plugin_name":plugin}
        })).await.unwrap_or_else(|e|panic!("insert {plugin}: {e}"));
        let query = match plugin.as_str() {
            "Raum" => "Yellow Memories",
            "Bite" => "Crappy Recording",
            "FM8 FX" => "Big Speaker",
            "Reaktor 6 FX" => "Fast FX",
            "Guitar Rig 7" => "3d Mangler",
            _ => "",
        };
        let page = mcp
            .call(
                "search_instruments",
                json!({"plugin":plugin,"query":query,"limit":1}),
            )
            .await
            .unwrap();
        let sound = &page["instruments"][0];
        if !query.is_empty() {
            assert_eq!(sound["name"], query, "{plugin}: {page}");
        }
        let applied = mcp
            .call(
                "call_adapter_capability",
                json!({
                    "target":{"type":"instance","instance_id":effect["instance_id"]},
                    "capability_id":"instrument.load@1","arguments":{"instrument_id":sound["id"]}
                }),
            )
            .await
            .unwrap_or_else(|e| panic!("{plugin} {sound}: {e}"));
        assert_eq!(applied["result"]["name"], sound["name"], "{applied}");
        eprintln!("{plugin} restored {}", sound["name"]);
        mcp.call(
            "edit_effect_chain",
            json!({"action":"remove","target":track.id,"node_id":effect["node_id"]}),
        )
        .await
        .unwrap();
    }
    let saved = root.path().join("ni-project");
    api.save_project(humhum_schema::SaveProjectArgs {
        file_path: Some(saved.display().to_string()),
        ..Default::default()
    })
    .await
    .unwrap();
    let before = api.get_project_state().await.unwrap();
    drop(mcp);
    mcp_task.await.unwrap().unwrap();
    daemon.shutdown().await;

    let cold = start_server(DaemonConfig {
        addr: "127.0.0.1:0".into(),
        headless: true,
        config_dir: Some(config),
        project_path: Some(saved),
        app_root: Some(root.path().into()),
        ..Default::default()
    })
    .await
    .unwrap();
    let mut api = HumhumClient::connect(&cold.bound_addr.to_string())
        .await
        .unwrap();
    let cached = api
        .search_instruments(
            &serde_json::from_value(json!({"plugin":"Massive X","query":"Agonic Drone"})).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(cached.instruments[0].id, last_choice["id"]);
    let after = api.get_project_state().await.unwrap();
    assert_eq!(
        after.state.tracks.iter().find(|t| t.id == track.id),
        before.state.tracks.iter().find(|t| t.id == track.id)
    );
    let audio = api.render_and_analyze(None, None).await.unwrap();
    let peak = audio
        .telemetry
        .track_metrics
        .iter()
        .find(|m| m.track_id == track.id)
        .unwrap()
        .peak_dbfs;
    eprintln!("Massive X after restart: {peak} dBFS");
    assert!(peak.is_finite() && peak > -80.0);
    cold.shutdown().await;
}
