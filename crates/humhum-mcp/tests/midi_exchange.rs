#[path="../../humhum-daemon/tests/support/mod.rs"]
mod support;
use humhum_daemon::{DaemonConfig, start_server};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream};

async fn call(
    io: &mut BufReader<DuplexStream>,
    name: &str,
    arguments: Value,
) -> Result<Value, Value> {
    let request = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":arguments}});
    io.get_mut()
        .write_all(format!("{request}\n").as_bytes())
        .await
        .unwrap();
    let mut line = String::new();
    io.read_line(&mut line).await.unwrap();
    let message: Value = serde_json::from_str(&line).unwrap();
    let result: Value =
        serde_json::from_str(message["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    if message["result"]["isError"] == true {
        Err(result)
    } else {
        Ok(result)
    }
}

#[tokio::test]
async fn external_mcp_edits_an_unread_midi_range_and_exchanges_projects() {
    let root = tempfile::tempdir().unwrap();
    let daemon = start_server(DaemonConfig {
        addr: "127.0.0.1:0".into(),
        headless: true,
        config_dir:Some(support::isolated(root.path().join("settings"))),
        ..Default::default()
    })
    .await
    .unwrap();
    let (client, server) = tokio::io::duplex(65536);
    let (rx, tx) = tokio::io::split(server);
    let server = tokio::spawn(humhum_mcp::run_mcp_io(
        BufReader::new(rx),
        tx,
        daemon.bound_addr.to_string(),
    ));
    let mut io = BufReader::new(client);
    call(&mut io, "new_project", json!({"name":"Piano recording"}))
        .await
        .unwrap();
    let result = call(&mut io,"apply_project_edits",json!({"steps":[
        {"tool":"add_track","as":"keys","args":{"name":"Keys","kind":"instrument"}},
        {"tool":"write_notes","args":{"track_id":"$keys","clip_start_beat":4,"clip_duration_beats":4,
          "notes":[{"pitch":60,"channel":3,"start_beat":0,"duration_beats":1,"velocity":0.75},
            {"pitch":62,"start_beat":1,"duration_beats":1,"velocity":0.75}]}}]})).await.unwrap();
    let track = &result["steps"][0]["track_id"];
    let clip = &result["steps"][1]["clip_id"];
    let mut read = json!({"track_id":track,"clip_id":clip,"limit":1,"beat_range":{"start_beat":4,"end_beat":6}});
    let edit = json!({"track_id":track,"clip_id":clip,"action":"replace_range","range":{"start_beat":0,"end_beat":2},
        "events":[{"beat":0.5,"channel":3,"type":"control_change","cc":64,"value":127}]});
    let mut initial = edit.clone();
    initial["events"][0]["value"] = json!(74);
    call(&mut io, "edit_midi_events", initial).await.unwrap();
    let first = call(&mut io, "get_clip", read.clone()).await.unwrap();
    assert_eq!(first["notes"][0]["channel"], 3);
    read["cursor"] = first["next_cursor"].clone();
    call(&mut io, "edit_midi_events", edit).await.unwrap();
    assert!(call(&mut io, "get_clip", read).await.is_err(), "cursor belongs to old revision");
    let content = call(
        &mut io,
        "get_clip",
        json!({"track_id":track,"clip_id":clip}),
    )
    .await
    .unwrap();
    assert_eq!(content["midi_events"][0]["cc"], 64);
    assert_eq!(content["midi_events"][0]["value"], 127);
    let saved = "orig";
    call(&mut io, "save_project", json!({"file_path":saved}))
        .await
        .unwrap();
    let mid = "song.mid";
    let result = call(&mut io, "export_midi", json!({"path":mid}))
        .await
        .unwrap();
    assert_eq!(result["channel_events"], 1);
    call(&mut io, "new_project", json!({"name":"Empty"}))
        .await
        .unwrap();
    assert_eq!(
        call(&mut io, "open_project", json!({"file_path":saved}))
            .await
            .unwrap()["track_count"],
        1
    );
    let path = "song.dawproject";
    let exported = call(
        &mut io,
        "dawproject",
        json!({"operation":"export","destination_path":path}),
    )
    .await
    .unwrap();
    assert!(
        exported["report"]["issues"]
            .as_array()
            .unwrap()
            .iter()
            .any(|issue| issue["feature"] == "midi_events")
    );
    let source = call(&mut io, "get_project_overview", json!({})).await.unwrap();
    let destination = "exchange";
    let staged = call(
        &mut io,
        "dawproject",
        json!({"operation":"preflight","source_path":exported["destination_path"]}),
    )
    .await
    .unwrap();
    call(
        &mut io,
        "dawproject",
        json!({"operation":"confirm_import","preparation_id":staged["preparation_id"],
        "destination_path":destination}),
    )
    .await
    .unwrap();
    let imported = call(&mut io, "get_project_overview", json!({})).await.unwrap();
    assert_ne!(imported["project_id"], source["project_id"]);
    assert_eq!(imported["active_branch"], "main");
    call(&mut io, "open_project", json!({"file_path": saved})).await.unwrap();
    let original = call(&mut io, "get_project_overview", json!({})).await.unwrap();
    assert_eq!(original["project_id"], source["project_id"]);
    assert_eq!(original["head_commit"], source["head_commit"]);
    call(&mut io, "open_project", json!({"file_path": destination})).await.unwrap();
    let reopened = call(&mut io, "get_project_overview", json!({})).await.unwrap();
    assert_eq!(reopened["project_id"], imported["project_id"]);
    assert_eq!(reopened["head_commit"], imported["head_commit"]);
    call(&mut io, "add_track", json!({"name":"Receiver edit","kind":"instrument"})).await.unwrap();
    let edited = call(&mut io, "get_project_overview", json!({})).await.unwrap();
    assert_ne!(edited["head_commit"], imported["head_commit"]);
    call(&mut io, "save_project", json!({})).await.unwrap();
    call(&mut io, "open_project", json!({"file_path": destination})).await.unwrap();
    call(&mut io, "undo", json!({})).await.unwrap();
    let undone = call(&mut io, "get_project_overview", json!({})).await.unwrap();
    assert_eq!(undone["head_commit"], imported["head_commit"]);
    call(&mut io, "redo", json!({})).await.unwrap();
    let redone = call(&mut io, "get_project_overview", json!({})).await.unwrap();
    assert_eq!(redone["head_commit"], edited["head_commit"]);
    call(&mut io, "open_project", json!({"file_path": saved})).await.unwrap();
    let original = call(&mut io, "get_project_overview", json!({})).await.unwrap();
    assert_eq!(original["track_count"], 1);
    assert_eq!(original["head_commit"], source["head_commit"]);
    drop(io);
    server.await.unwrap().unwrap();
    daemon.shutdown().await;
}

#[tokio::test]
async fn external_mcp_creates_reads_and_removes_a_routed_cue() {
    let root = tempfile::tempdir().unwrap();
    let daemon = start_server(DaemonConfig {
        addr: "127.0.0.1:0".into(),
        headless: true,
        config_dir:Some(support::isolated(root.path().join("settings"))),
        ..Default::default()
    })
    .await
    .unwrap();
    let (client, server) = tokio::io::duplex(65536);
    let (rx, tx) = tokio::io::split(server);
    let server = tokio::spawn(humhum_mcp::run_mcp_io(
        BufReader::new(rx),
        tx,
        daemon.bound_addr.to_string(),
    ));
    let mut io = BufReader::new(client);
    call(&mut io, "new_project", json!({"name":"Cue mix"}))
        .await
        .unwrap();
    let result = call(&mut io, "apply_project_edits", json!({"steps":[
        {"tool":"add_track","as":"vocals","args":{"name":"Vocals","kind":"audio"}},
        {"tool":"edit_audio_route","args":{"enabled":true,"route":{"type":"cue","source_track":"$vocals","output_pair":2,"pre_fader":true,"gain_db":-3}}}
    ]})).await.unwrap();
    let result_track = &result["steps"][0]["track_id"];
    let read = call(&mut io, "get_audio_routing", json!({})).await.unwrap();
    assert_eq!(&read["routes"][0]["source_track"], result_track);
    assert_eq!(read["routes"][0]["output_pair"], 2);
    assert_eq!(read["virtual_output"], true);
    assert!(call(&mut io, "edit_audio_route",json!({"enabled":true,"route":{"type":"cue","source_track":result_track,"output_pair":1}})).await.is_err());
    call(
        &mut io,
        "edit_audio_route",
        json!({"enabled":false,"route":&read["routes"][0]}),
    )
    .await
    .unwrap();
    assert_eq!(
        call(&mut io, "get_audio_routing", json!({})).await.unwrap()["routes"],
        json!([])
    );
    drop(io);
    server.await.unwrap().unwrap();
    daemon.shutdown().await;
}

#[tokio::test]
async fn edit_and_undo_receipts_stay_small_on_a_multi_megabyte_project() {
    use humhum_schema::{ClipContent, ClipId, NoteId, ProjectState, TrackId};
    let directory = tempfile::tempdir().unwrap();
    let mut demo = humhum_state::create_demo_project();
    let mut instrument = demo.tracks.remove(0);
    instrument.sends.clear();
    instrument.clips.truncate(1);
    let mut state = ProjectState::new("Large IPC project");
    for idx in 0..16 {
        let mut track = instrument.clone();
        track.id = TrackId::new();
        track.name = format!("Instrument {idx}");
        track.clips[0].id = ClipId::new();
        track.clips[0].start_beat = 0.;
        track.clips[0].duration_beats = 2048.;
        let ClipContent::Symbolic(clip) = &mut track.clips[0].content else {
            panic!()
        };
        let template = clip.notes[0].clone();
        clip.notes = (0..2048)
            .map(|i| humhum_schema::SemanticNote {
                id: NoteId::new(),
                start_beat: f64::from(i),
                duration_beats: 0.25,
                ..template.clone()
            })
            .collect();
        state.tracks.push(track);
    }
    let full = serde_json::to_vec(&state).unwrap().len();
    let path = directory.path().join("settings/test-projects/large");
    humhum_state::ProjectStore::new(state.clone()).save_to_dir(&path).unwrap();
    let daemon = start_server(DaemonConfig {
        addr: "127.0.0.1:0".into(),
        headless: true,
        config_dir:Some(support::isolated(directory.path().join("settings"))),
        ..Default::default()
    })
    .await
    .unwrap();
    let mut client = humhum_api::HumhumClient::connect(&daemon.bound_addr.to_string())
        .await
        .unwrap();
    let opened = client
        .project_receipt(&humhum_schema::query::ProjectReceiptAction::Open(
            humhum_schema::media::OpenProjectArgs {
                file_path: "large".into(),
            },
        ))
        .await
        .unwrap();
    assert_eq!(opened["track_count"], 16);
    let request = vec![
        humhum_mcp::edits::single_step(
            "update_mixer",
            json!({"target":state.tracks[0].id,"volume_db":-17}),
        )
        .unwrap(),
    ];
    let start = std::time::Instant::now();
    let (plan, version) = client.plan_edits(&request).await.unwrap();
    let planned_bytes = serde_json::to_vec(&plan).unwrap().len();
    let command = humhum_schema::Command::Batch {
        commands: plan.commands,
    };
    let reply = client
        .commit_edit_receipt(&command, version.clone())
        .await
        .unwrap();
    assert!(client.commit_edit_receipt(&command, version).await.is_err());
    let undone = client
        .project_receipt(&humhum_schema::query::ProjectReceiptAction::Undo)
        .await
        .unwrap();
    let bytes = [
        serde_json::to_vec(&opened).unwrap().len(),
        planned_bytes,
        serde_json::to_vec(&reply).unwrap().len(),
        serde_json::to_vec(&undone).unwrap().len(),
    ];
    assert!(full > 3_000_000 && bytes.iter().all(|n| *n < 4096));
    eprintln!(
        "32,768 notes: state={full} bytes; open/plan/commit/undo JSON={bytes:?}; plan+commit+stale check+undo elapsed={:.2}s",
        start.elapsed().as_secs_f64()
    );
    let (stdio, connection) = tokio::io::duplex(65536);
    let (rx,tx)=tokio::io::split(connection);
    let server=tokio::spawn(humhum_mcp::run_mcp_io(BufReader::new(rx),tx,daemon.bound_addr.to_string()));
    let mut io=BufReader::new(stdio);
    let args=json!({"track_ids":[state.tracks[3].id],"beat_range":{"start_beat":120,"end_beat":400},"limit":32});
    let mut times=Vec::new();
    let mut query_bytes=0;
    for _ in 0..31 {
        let tick=std::time::Instant::now();
        let page=call(&mut io,"query_notes",args.clone()).await.unwrap();
        times.push(tick.elapsed().as_micros());
        assert_eq!(page["total_notes"],280);
        query_bytes=serde_json::to_vec(&page).unwrap().len();
    }
    times.sort_unstable();
    assert!(query_bytes<8192);
    eprintln!("32-note JSON-RPC page through localhost gRPC: bytes={query_bytes} p50={}us p95={}us",times[15],times[29]);
    let clip_id = state.tracks[3].clips[0].id;
    let track_id = state.tracks[3].id;
    for full_clip in [false, true] {
        let mut timings = Vec::new();
        let mut bytes = 0;
        let mut count = 0;
        let mut pages = 0;
        for _ in 0..31 {
            let mut args = json!({"track_id":track_id,"clip_id":clip_id});
            if full_clip { args["limit"] = json!(1024); }
            let tick = std::time::Instant::now();
            let mut replies = Vec::new();
            loop {
                let reply = call(&mut io, "get_clip", args.clone()).await.unwrap();
                let next = reply.get("next_cursor").cloned();
                replies.push(reply);
                match next {
                    Some(cursor) if full_clip => args["cursor"] = cursor,
                    _ => break,
                }
            }
            timings.push(tick.elapsed().as_micros());
            count = replies.iter().map(|reply| reply["notes"].as_array().unwrap().len()).sum::<usize>();
            assert_eq!(count, if full_clip { 2048 } else { 256 });
            pages = replies.len();
            bytes = replies.iter().map(|reply| serde_json::to_vec(reply).unwrap().len()).sum::<usize>();
        }
        timings.sort_unstable();
        eprintln!("get_clip via 31 external MCP JSON-RPC calls per page sequence: full_clip={full_clip} returned_notes={count} pages={pages} result_json_bytes={bytes} p50={}us p95={}us max={}us",timings[15],timings[29],timings[30]);
    }
    drop(io);
    server.await.unwrap().unwrap();
    daemon.shutdown().await;
}
