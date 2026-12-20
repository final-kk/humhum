#[path="../../humhum-daemon/tests/support/mod.rs"]
mod support;
use base64::{Engine, engine::general_purpose::STANDARD};
use humhum_daemon::{DaemonConfig, start_server};
use humhum_schema::{
    AudioClip, BeatRange, Clip, ClipContent, ClipId, Command, ProjectState, SoundSource, Track,
    TrackId, TrackKind,
    takes::{CompSegment, TakeGroup, TakeSelection},
};
use humhum_state::ProjectStore;
use serde_json::{Value, json};
use std::{io::Cursor, path::Path};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream};

struct Session {
    io: BufReader<DuplexStream>,
    server: tokio::task::JoinHandle<std::io::Result<()>>,
    id: u32,
}

impl Session {
    async fn open(address: &str, protocol: &str, allow_audio: bool) -> Self {
        let (client, server) = tokio::io::duplex(65_536);
        let (rx, tx) = tokio::io::split(server);
        let server = tokio::spawn(humhum_mcp::server::run_mcp_io_with_audio(
            BufReader::new(rx),
            tx,
            address.to_owned(),
            false,
            allow_audio,
        ));
        let mut session = Self {
            io: BufReader::new(client),
            server,
            id: 0,
        };
        let initialized = session.request("initialize", json!({
            "protocolVersion":protocol,"capabilities":{},"clientInfo":{"name":"recording-regression","version":"1"}
        })).await;
        assert_eq!(initialized["protocolVersion"], protocol);
        session
    }

    async fn request(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        let request = json!({"jsonrpc":"2.0","id":self.id,"method":method,"params":params});
        self.io
            .get_mut()
            .write_all(format!("{request}\n").as_bytes())
            .await
            .unwrap();
        let mut line = String::new();
        self.io.read_line(&mut line).await.unwrap();
        let response: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(response["id"], self.id);
        assert!(response.get("error").is_none(), "{response}");
        response["result"].clone()
    }

    async fn call(&mut self, name: &str, args: Value) -> Value {
        self.request("tools/call", json!({"name":name,"arguments":args}))
            .await
    }

    async fn read(&mut self, name: &str, args: Value) -> Value {
        let result = self.call(name, args).await;
        assert_ne!(result["isError"], true, "{name}: {result}");
        let content = result["content"].as_array().unwrap();
        assert_eq!(content.len(), 1, "{name} should return only the JSON text");
        assert_eq!(content[0]["type"], "text");
        serde_json::from_str(content[0]["text"].as_str().unwrap()).unwrap()
    }

    async fn close(self) {
        drop(self.io);
        self.server.await.unwrap().unwrap();
    }
}

fn audio_take(dir: &Path, name: &str, amplitude: f32) -> Clip {
    let path = dir.join(format!("{name}.wav"));
    let mut writer = hound::WavWriter::create(
        &path,
        hound::WavSpec {
            channels: 1,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )
    .unwrap();
    for frame in 0..24_000 {
        let phase = frame as f32 * std::f32::consts::TAU * 440. / 48_000.;
        writer
            .write_sample((phase.sin() * amplitude * 32767.).round() as i16)
            .unwrap();
    }
    writer.finalize().unwrap();
    Clip {
        id: ClipId::new(),
        name: name.into(),
        start_beat: 0.,
        duration_beats: 1.,
        muted: false,
        content: ClipContent::Audio(AudioClip {
            generation: None,
            warp: None,
            file_path: path.to_str().unwrap().into(),
            trim_start_sec: 0.,
            gain_db: 0.,
            fade_in_ms: 0.,
            fade_out_ms: 0.,
            source_window: None,
        }),
    }
}

fn save_takes(dir: &Path, package: &Path) -> (TrackId, ClipId, ClipId, ClipId) {
    let mut project = ProjectState::new("Two takes");
    let track_id = TrackId::new();
    project.tracks.push(Track {
        id: track_id,
        name: "Recorded audio".into(),
        color: "#10b981".into(),
        color_mode: None,
        kind: TrackKind::Audio,
        source: SoundSource::AudioPlayer,
        input: None,
        profile_id: None,
        mixer: Default::default(),
        sends: vec![],
        dsp_chain: vec![],
        clips: vec![],
    });
    let mut store = ProjectStore::new(project);
    let quiet = audio_take(dir, "Quiet", 0.06);
    let loud = audio_take(dir, "Loud", 0.36);
    let (group_id, quiet_id, loud_id) = (ClipId::new(), quiet.id, loud.id);
    store
        .apply_command(Command::AddRecordedTakes {
            group: TakeGroup {
                id: group_id,
                track_id,
                takes: vec![quiet, loud],
                comp: vec![CompSegment {
                    clip_id: ClipId::new(),
                    children: vec![],
                    selection: TakeSelection {
                        take_id: quiet_id,
                        range: BeatRange {
                            start_beat: 0.,
                            end_beat: 1.,
                        },
                        crossfade_ms: 0.,
                    },
                }],
            },
        })
        .unwrap();
    store.save_to_dir(package).unwrap();
    (track_id, group_id, quiet_id, loud_id)
}

async fn waveform_rms(session: &mut Session, mut audition: Value) -> f64 {
    audition["include_audio"] = json!(true);
    let result = session.call("audition_range", audition.clone()).await;
    assert_ne!(result["isError"], true, "{result}");
    let content = result["content"].as_array().unwrap();
    assert_eq!(content.len(), 2);
    assert_eq!(content[0]["type"], "text");
    let metadata: Value = serde_json::from_str(content[0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(metadata["source"], audition["source"]);
    assert_eq!(metadata["range"], audition["range"]);
    let audio = &content[1];
    assert_eq!(audio["type"], "audio");
    assert_eq!(audio["mimeType"], "audio/wav");
    let bytes = STANDARD.decode(audio["data"].as_str().unwrap()).unwrap();
    let mut reader = hound::WavReader::new(Cursor::new(bytes)).unwrap();
    assert_eq!(reader.spec().channels, 2);
    assert_eq!(reader.spec().sample_rate, 24_000);
    assert_eq!(reader.spec().bits_per_sample, 16);
    assert!(
        reader.duration().abs_diff(6_000) <= 1,
        "half a beat at 120 bpm"
    );
    let samples = reader
        .samples::<i16>()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    let rms =
        (samples.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / samples.len() as f64).sqrt();
    assert!(rms > 50.0, "decoded preview is silent: {rms}");
    rms
}

#[tokio::test]
async fn external_mcp_routes_inputs_selects_recorded_takes_and_negotiates_waveforms() {
    let root = tempfile::tempdir().unwrap();
    let package = root.path().join("settings/test-projects/takes");
    let (track, group, quiet, loud) = save_takes(root.path(), &package);
    let daemon = start_server(DaemonConfig {
        addr: "127.0.0.1:0".into(),
        headless: true,
        config_dir:Some(support::isolated(root.path().join("settings"))),
        ..Default::default()
    })
    .await
    .unwrap();
    let address = daemon.bound_addr.to_string();
    let mut session = Session::open(&address, "2025-06-18", true).await;
    let catalog = session.request("tools/list", json!({})).await;
    let entries = catalog["tools"].as_array().unwrap();
    let batch = entries
        .iter()
        .find(|entry| entry["name"] == "apply_project_edits")
        .unwrap();
    let names = batch["inputSchema"]["$defs"]["EditTool"]["enum"]
        .as_array()
        .unwrap();
    assert!(names.iter().any(|name| name == "edit_take_comp"));
    for name in names.iter().map(|name| name.as_str().unwrap()) {
        assert!(entries.iter().any(|entry| entry["name"] == name), "{name}");
        let reply = session
            .call(name, json!({"unexpected_regression_argument":true}))
            .await;
        assert_eq!(reply["isError"], true, "{name}");
        let failure: Value =
            serde_json::from_str(reply["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(failure["tool"], name);
        assert_ne!(
            failure["error_code"], "unknown_tool",
            "missing single-step dispatch for {name}"
        );
    }
    session
        .read("open_project", json!({"file_path":"takes"}))
        .await;
    let status = session
        .read("recording_control", json!({"type":"status"}))
        .await;
    assert_eq!(status["recording"], false);
    assert_eq!(status["pending_take"], false);
    assert_eq!(status["armed_track_ids"], json!([]));
    assert_eq!(status["recording_offset_samples"], 0);

    let track_args = json!({"track_id":track});
    let stereo = json!({"type":"audio","channels":{"type":"stereo","left":2,"right":1}});
    let route = json!({"track_id":track,"input":stereo});
    let clear = json!({"track_id":track,"input":null});
    session.read("set_track_input", route.clone()).await;
    assert_eq!(
        session.read("get_track", track_args.clone()).await["input"],
        stereo
    );
    session.read("set_track_input", clear.clone()).await;
    assert_eq!(
        session.read("get_track", track_args.clone()).await["input"],
        Value::Null
    );
    session
        .read(
            "apply_project_edits",
            json!({"steps":[{"tool":"set_track_input","args":route}]}),
        )
        .await;
    let before_invalid = session.read("get_track", track_args.clone()).await;
    assert_eq!(before_invalid["input"], stereo);
    let invalid =
        json!({"track_id":track,"input":{"type":"audio","channels":{"type":"mono","channel":0}}});
    let failed = session
        .call(
            "apply_project_edits",
            json!({"steps":[
        {"tool":"set_track_input","args":clear},{"tool":"set_track_input","args":invalid}]}),
        )
        .await;
    assert_eq!(failed["isError"], true, "{failed}");
    let read = session.read("get_track", track_args.clone()).await;
    assert_eq!(read["version"], before_invalid["version"]);
    assert_eq!(read["input"], stereo);
    assert_eq!(
        read["take_groups"][0]["comp"][0]["selection"]["take_id"],
        json!(quiet)
    );

    let range = json!({"start_beat":0.0,"end_beat":0.5});
    let comp = json!({"range":range,"source":{"type":"comp","group_id":group,"solo":true}});
    let quiet_level = waveform_rms(&mut session, comp.clone()).await;
    session
        .read(
            "edit_take_comp",
            json!({"group_id":group,"action":"select","selection":{
        "take_id":loud,"range":{"start_beat":0.0,"end_beat":1.0},"crossfade_ms":0}}),
        )
        .await;
    let read = session.read("get_track", track_args).await;
    let selected_version = &read["version"];
    assert_eq!(
        read["take_groups"][0]["comp"][0]["selection"]["take_id"],
        json!(loud)
    );
    let metadata = session.read("audition_range", comp.clone()).await;
    assert_eq!(metadata["source"], comp["source"]);
    assert_eq!(metadata["range"], range);
    assert!(!metadata["commit_hash"].as_str().unwrap().is_empty());
    assert_eq!(
        metadata["commit_hash"],
        metadata["project_version"]["head_commit"]
    );
    assert_eq!(&metadata["project_version"], selected_version);
    let peak = metadata["telemetry"]["peak_dbfs"].as_f64().unwrap();
    assert!((-40.0..0.0).contains(&peak));
    let loud_level = waveform_rms(&mut session, comp.clone()).await;
    assert!(
        loud_level > quiet_level * 5.,
        "selected take: {loud_level}, previous take: {quiet_level}"
    );
    let original = json!({"range":range,"source":{"type":"take","group_id":group,"take_id":quiet,"solo":true}});
    let original_level = waveform_rms(&mut session, original).await;
    assert!((original_level - quiet_level).abs() < 1.0);
    session.close().await;

    for (protocol, allowed, reason) in [
        ("2025-06-18", false, "--allow-project-audio"),
        ("2024-11-05", true, "audio-capable MCP version"),
    ] {
        let mut session = Session::open(&address, protocol, allowed).await;
        let measurements = session.read("audition_range", comp.clone()).await;
        assert_eq!(measurements["telemetry"], metadata["telemetry"]);
        assert_eq!(&measurements["project_version"], selected_version);
        let mut request = comp.clone();
        request["include_audio"] = json!(true);
        let denied = session.call("audition_range", request).await;
        assert_eq!(denied["isError"], true);
        let content = denied["content"].as_array().unwrap();
        assert_eq!(content.len(), 1);
        assert_eq!(content[0]["type"], "text");
        assert!(
            content[0]["text"].as_str().unwrap().contains(reason),
            "{denied}"
        );
        session.close().await;
    }
    daemon.shutdown().await;
}
