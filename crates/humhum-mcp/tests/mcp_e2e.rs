#[path="../../humhum-daemon/tests/support/mod.rs"]
mod support;
use humhum_daemon::{DaemonConfig, start_server};
use humhum_mcp::run_mcp_io;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

#[tokio::test]
async fn mcp_stdio_roundtrip_against_headless_daemon() {
    let config = tempfile::tempdir().unwrap();
    let daemon = start_server(DaemonConfig {
        preset:humhum_daemon::ProjectPreset::Demo,
        config_dir:Some(support::isolated(config.path().to_path_buf())),
        addr: "127.0.0.1:0".to_string(),
        headless: true,
        ..Default::default()
    })
    .await
    .expect("start daemon");
    let addr = daemon.bound_addr.to_string();

    let (client_in, server_in) = tokio::io::duplex(64 * 1024);
    let (server_out, client_out) = tokio::io::duplex(64 * 1024);

    let mcp_task = tokio::spawn(run_mcp_io(BufReader::new(server_in), server_out, addr));

    let mut writer = client_in;
    let mut reader = BufReader::new(client_out);

    async fn rpc(
        writer: &mut tokio::io::DuplexStream,
        reader: &mut BufReader<tokio::io::DuplexStream>,
        msg: Value,
    ) -> Value {
        let mut s = serde_json::to_string(&msg).unwrap();
        s.push('\n');
        writer.write_all(s.as_bytes()).await.unwrap();
        writer.flush().await.unwrap();
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        serde_json::from_str(&line).unwrap()
    }

    let init = rpc(
        &mut writer,
        &mut reader,
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }),
    )
    .await;
    assert_eq!(init["result"]["serverInfo"]["name"], "humhum-mcp");

    let tools = rpc(
        &mut writer,
        &mut reader,
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} }),
    )
    .await;
    let tool_arr = tools["result"]["tools"].as_array().unwrap();
    assert!(tool_arr.len() >= 19);

    let overview = rpc(
        &mut writer,
        &mut reader,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": { "name": "get_project_overview", "arguments": {} }
        }),
    )
    .await;
    assert_eq!(overview["result"]["isError"], false);
    let overview_text = overview["result"]["content"][0]["text"].as_str().unwrap();
    let overview_json: Value = serde_json::from_str(overview_text).unwrap();
    let tracks = overview_json["tracks"].as_array().unwrap();
    assert!(!tracks.is_empty());

    // L2: get_track for the first track with clips
    let track_with_clip = tracks
        .iter()
        .find(|t| !t["clips"].as_array().unwrap().is_empty())
        .expect("demo project has at least one track with a clip");
    let track_id = track_with_clip["id"].as_str().unwrap();
    let clip_id = track_with_clip["clips"][0]["id"].as_str().unwrap();

    let track_resp = rpc(
        &mut writer,
        &mut reader,
        json!({
            "jsonrpc": "2.0",
            "id": 31,
            "method": "tools/call",
            "params": { "name": "get_track", "arguments": { "track_id": track_id } }
        }),
    )
    .await;
    assert_eq!(track_resp["result"]["isError"], false);
    let track_json: Value =
        serde_json::from_str(track_resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(track_json["id"], track_id);
    assert!(track_json.get("source").is_some());
    assert!(track_json.get("mixer").is_some());

    // Adapter rejections should reach the Agent without a transport status envelope.
    let missing_sound = rpc(
        &mut writer,
        &mut reader,
        json!({
            "jsonrpc": "2.0", "id": 310,
            "method": "tools/call",
            "params": {
                "name": "set_track_source",
                "arguments": {
                    "track_id": track_id,
                    "source": {"type": "instrument", "id": "i_00000000000000000000"}
                }
            }
        }),
    )
    .await;
    assert_eq!(missing_sound["result"]["isError"], true);
    let failure: Value = serde_json::from_str(
        missing_sound["result"]["content"][0]["text"].as_str().unwrap(),
    )
    .unwrap();
    assert_eq!(
        failure["error"],
        "Unknown sound ID. Refresh the instrument catalog and search again."
    );

    // L3: get_clip (full and sliced by beat_range)
    let clip_full = rpc(
        &mut writer,
        &mut reader,
        json!({
            "jsonrpc": "2.0",
            "id": 32,
            "method": "tools/call",
            "params": {
                "name": "get_clip",
                "arguments": { "track_id": track_id, "clip_id": clip_id }
            }
        }),
    )
    .await;
    assert_eq!(clip_full["result"]["isError"], false);
    let clip_full_json: Value =
        serde_json::from_str(clip_full["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    let total_notes = clip_full_json["total_note_count"].as_u64().unwrap();
    assert!(total_notes > 0);
    assert_eq!(
        clip_full_json["returned_note_count"].as_u64().unwrap(),
        total_notes
    );

    let clip_sliced = rpc(
        &mut writer,
        &mut reader,
        json!({
            "jsonrpc": "2.0",
            "id": 33,
            "method": "tools/call",
            "params": {
                "name": "get_clip",
                "arguments": {
                    "track_id": track_id,
                    "clip_id": clip_id,
                    "beat_range": { "start_beat": 0.0, "end_beat": 2.0 }
                }
            }
        }),
    )
    .await;
    assert_eq!(clip_sliced["result"]["isError"], false);
    let clip_sliced_json: Value = serde_json::from_str(
        clip_sliced["result"]["content"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert!(clip_sliced_json["returned_note_count"].as_u64().unwrap() <= total_notes);

    // L4: query_notes across tracks within beat_range
    let queried = rpc(
        &mut writer,
        &mut reader,
        json!({
            "jsonrpc": "2.0",
            "id": 34,
            "method": "tools/call",
            "params": {
                "name": "query_notes",
                "arguments": {
                    "beat_range": { "start_beat": 0.0, "end_beat": 4.0 },
                    "track_ids": [track_id]
                }
            }
        }),
    )
    .await;
    assert_eq!(queried["result"]["isError"], false);
    let queried_json: Value =
        serde_json::from_str(queried["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert!(queried_json["total_notes"].as_u64().unwrap() > 0);
    assert_eq!(queried_json["tracks"].as_array().unwrap().len(), 1);

    // L4 error guard: query_notes without beat_range or section_id must fail cleanly
    let bad_query = rpc(
        &mut writer,
        &mut reader,
        json!({
            "jsonrpc": "2.0",
            "id": 35,
            "method": "tools/call",
            "params": { "name": "query_notes", "arguments": {} }
        }),
    )
    .await;
    assert_eq!(bad_query["result"]["isError"], true);

    let branch = rpc(
        &mut writer,
        &mut reader,
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "branch_create",
                "arguments": { "name": "mcp-test-branch" }
            }
        }),
    )
    .await;
    assert_eq!(branch["result"]["isError"], false);

    let bounce = rpc(
        &mut writer,
        &mut reader,
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": { "name": "render_and_analyze", "arguments": {} }
        }),
    )
    .await;
    assert_eq!(bounce["result"]["isError"], false);
    let bounce_text = bounce["result"]["content"][0]["text"].as_str().unwrap();
    let bounce_json: Value = serde_json::from_str(bounce_text).unwrap();
    assert!(
        bounce_json["telemetry"]["integrated_lufs"]
            .as_f64()
            .unwrap()
            > -45.0
    );

    drop(writer);
    let _ = mcp_task.await;
    daemon.shutdown().await;
}

#[tokio::test]
async fn mcp_progressive_queries_on_directory_bundle_project() {
    let project_dir = std::env::temp_dir().join(format!(
        "humhum_mcp_e2e_bundle_{}",
        uuid::Uuid::new_v4()
    ));
    let project = humhum_state::create_demo_project();
    humhum_state::ProjectStore::new(project.clone()).save_to_dir(&project_dir)
        .expect("save directory bundle for mcp e2e test");

    let config = tempfile::tempdir().unwrap();
    let daemon = start_server(DaemonConfig {
        config_dir: Some(support::isolated(config.path().to_path_buf())),
        addr: "127.0.0.1:0".to_string(),
        headless: true,
        project_path: Some(project_dir.clone()),
        ..Default::default()
    })
    .await
    .expect("start daemon with directory bundle project");
    let addr = daemon.bound_addr.to_string();

    let (client_in, server_in) = tokio::io::duplex(64 * 1024);
    let (server_out, client_out) = tokio::io::duplex(64 * 1024);
    let mcp_task = tokio::spawn(run_mcp_io(BufReader::new(server_in), server_out, addr));

    let mut writer = client_in;
    let mut reader = BufReader::new(client_out);

    async fn rpc(
        writer: &mut tokio::io::DuplexStream,
        reader: &mut BufReader<tokio::io::DuplexStream>,
        msg: Value,
    ) -> Value {
        let mut s = serde_json::to_string(&msg).unwrap();
        s.push('\n');
        writer.write_all(s.as_bytes()).await.unwrap();
        writer.flush().await.unwrap();
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        serde_json::from_str(&line).unwrap()
    }

    // L1: overview returns sections + 4 tracks without note payloads
    let overview_resp = rpc(
        &mut writer,
        &mut reader,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": "get_project_overview", "arguments": {} }
        }),
    )
    .await;
    assert_eq!(overview_resp["result"]["isError"], false);
    let overview: Value = serde_json::from_str(
        overview_resp["result"]["content"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(overview["schema_version"], 2);
    assert_eq!(overview["tracks"].as_array().unwrap().len(), 4);

    // Find Intro / Groove A section id and query cross-track notes by section_id (L4)
    let intro = overview["global"]["sections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "Intro / Groove A")
        .expect("Intro / Groove A section exists");
    let intro_id = intro["id"].as_str().unwrap();

    let intro_notes_resp = rpc(
        &mut writer,
        &mut reader,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "query_notes",
                "arguments": { "section_id": intro_id }
            }
        }),
    )
    .await;
    assert_eq!(intro_notes_resp["result"]["isError"], false);
    let intro_notes: Value = serde_json::from_str(
        intro_notes_resp["result"]["content"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert!(intro_notes["total_notes"].as_u64().unwrap() > 20);
    assert_eq!(intro_notes["tracks"].as_array().unwrap().len(), 4);

    let destination = config.path().join("test-projects/saved");
    let saved = rpc(
        &mut writer,
        &mut reader,
        json!({
            "jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": { "name": "save_project", "arguments": { "file_path": "saved" } }
        }),
    )
    .await;
    assert_eq!(saved["result"]["isError"], false, "{saved}");
    let (loaded, _) = humhum_state::load_project_dir(&destination).unwrap();
    assert_eq!(loaded, project);

    let pin_args = json!({"name":"first save"});
    let pin = |id| json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":"create_checkpoint","arguments":pin_args}});
    let unpack = |reply: Value| serde_json::from_str::<Value>(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(unpack(rpc(&mut writer, &mut reader, pin(10)).await)["persisted"], false);
    let same = rpc(&mut writer, &mut reader, json!({"jsonrpc":"2.0","id":11,"method":"tools/call",
        "params":{"name":"save_project","arguments":{}}})).await;
    assert_eq!(unpack(same), json!({"saved": true, "file_path": null}));
    let mut observer=humhum_api::HumhumClient::connect(&daemon.bound_addr.to_string()).await.unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5),async{
        while observer.get_workspace().await.unwrap().active.unwrap().dirty{tokio::task::yield_now().await;}
    }).await.unwrap();
    assert_eq!(unpack(rpc(&mut writer, &mut reader, pin(12)).await)["persisted"], true);

    drop(writer);
    let _ = mcp_task.await;
    daemon.shutdown().await;
    let _ = std::fs::remove_dir_all(project_dir);
}

#[tokio::test]
async fn mcp_audit_fixes_regression_suite() {
    let config = tempfile::tempdir().unwrap();
    let daemon = start_server(DaemonConfig {
        preset:humhum_daemon::ProjectPreset::Demo,
        config_dir:Some(support::isolated(config.path().to_path_buf())),
        addr: "127.0.0.1:0".to_string(),
        headless: true,
        ..Default::default()
    })
    .await
    .expect("start daemon");
    let addr = daemon.bound_addr.to_string();

    let (client_in, server_in) = tokio::io::duplex(64 * 1024);
    let (server_out, client_out) = tokio::io::duplex(64 * 1024);
    let mcp_task = tokio::spawn(run_mcp_io(BufReader::new(server_in), server_out, addr));

    let mut writer = client_in;
    let mut reader = BufReader::new(client_out);

    async fn rpc(
        writer: &mut tokio::io::DuplexStream,
        reader: &mut BufReader<tokio::io::DuplexStream>,
        msg: Value,
    ) -> Value {
        let mut s = serde_json::to_string(&msg).unwrap();
        s.push('\n');
        writer.write_all(s.as_bytes()).await.unwrap();
        writer.flush().await.unwrap();
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        serde_json::from_str(&line).unwrap()
    }

    async fn call_tool(
        writer: &mut tokio::io::DuplexStream,
        reader: &mut BufReader<tokio::io::DuplexStream>,
        id: u64,
        name: &str,
        arguments: Value,
    ) -> Value {
        rpc(
            writer,
            reader,
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": "tools/call",
                "params": { "name": name, "arguments": arguments }
            }),
        )
        .await
    }

    // 1. tools/list contains the fixed tool set and accurate descriptions
    let tools_resp = rpc(
        &mut writer,
        &mut reader,
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }),
    )
    .await;
    let tool_arr = tools_resp["result"]["tools"].as_array().unwrap();
    assert_eq!(tool_arr.len(), 84);
    assert!(!tool_arr.iter().any(|t| t["name"] == "publish_program"));
    for name in ["start_composition", "run_generator", "inspect_composition", "edit_composition", "compile_vocal_phrase", "export_handoff", "get_workspace","close_project","new_project", "open_project", "dawproject", "edit_midi_events", "export_midi",
        "list_audio_devices", "set_track_input", "edit_take_comp", "audition_range", "inspect_audio_media",
        "load_instruments", "probe_instrument", "set_vst3_parameters",
        "recover_audio_asset", "get_audio_routing", "edit_audio_route", "freeze_track", "automation_gesture"] {
        assert_eq!(tool_arr.iter().filter(|tool| tool["name"] == name).count(), 1, "expected one {name}");
    }
    for removed in ["branch_list", "get_project_state", "set_track_dsp", "add_vst3_effect", "set_track_vst3_instrument","load_instrument","set_track_sends","insert_effect","update_track_mixer","list_vocal_voices","list_vocal_voice_catalog","set_chord_progression","sync_vst3_state","close_vst3_editor","open_vst3_editor"] {
        assert!(!tool_arr.iter().any(|tool| tool["name"] == removed));
    }
    for name in ["list_project_history", "create_checkpoint", "compare_project_versions", "move_branch_head"] {
        assert!(tool_arr.iter().any(|tool| tool["name"] == name), "missing history tool {name}");
    }
    for name in ["find_vocal_voices", "check_vocal_pronunciation",
        "check_vocal_score", "submit_vocal_score", "edit_vocal_score", "render_vocal", "vocal_status", "get_vocal_clip"]
    {
        assert!(tool_arr.iter().any(|tool| tool["name"] == name), "missing vocal tool {name}");
    }
    assert!(!tool_arr.iter().any(|tool| tool["name"] == "read_vocal_audio"));
    for name in ["import_media", "export_audio", "set_automation_lane", "recording_control"] {
        assert!(tool_arr.iter().any(|tool| tool["name"] == name), "missing tool {name}");
    }
    let find_desc = |tool_name: &str| -> String {
        tool_arr.iter().find(|t| t["name"] == tool_name).unwrap()["description"]
            .as_str()
            .unwrap()
            .to_string()
    };
    assert!(find_desc("branch_merge").contains("Three-way structural merge"));
    assert!(find_desc("branch_merge").contains("branch_replace"));
    assert!(find_desc("branch_replace").contains("Wholesale overwrite"));
    assert!(find_desc("edit_chords").contains("replace_all"));
    let global_tool = tool_arr.iter().find(|tool| tool["name"] == "set_global_context").unwrap();
    assert!(global_tool["inputSchema"]["properties"]["time_signatures"].is_object());
    assert!(find_desc("write_notes").contains("performance.transition_from"));
    assert!(find_desc("set_track_profile").contains("playback mode"));
    assert!(find_desc("edit_effect_chain").contains("reverb"));
    assert!(find_desc("edit_effect_chain").contains("external_vst3"));
    assert!(find_desc("transport_control").contains("audition_note"));
    assert!(find_desc("list_vst3_parameters").contains("automatable_only"));
    assert!(!find_desc("list_vst3_parameters").contains("index, id,"));
    assert!(find_desc("scan_vst3_plugins").contains("configured VST3 roots"));
    assert!(find_desc("list_adapter_capabilities").contains("availability"));
    assert!(find_desc("describe_adapter_capability").contains("schemas"));
    assert!(find_desc("call_adapter_capability").contains("versioned"));
    assert!(find_desc("search_instruments").contains("musical role"));
    assert!(find_desc("search_knowledge").contains("kind=guide"));
    assert!(!tool_arr.iter().any(|tool| tool["name"] == "manage_knowledge"));
    assert!(find_desc("set_track_source").contains("preserving its clips"));
    assert!(find_desc("save_project").contains(".humhum"));

    let status = call_tool(&mut writer, &mut reader, 10001, "vocal_status", json!({"wait_seconds":0})).await;
    assert_eq!(status["result"]["isError"], false);
    let progress: Value = serde_json::from_str(status["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(progress["summary"]["pending"], 0);
    assert_eq!(progress["complete"], true);

    // 2. get_clip [41, 42) boundary excludes beat 42 for both notes and expression points
    let add_tr = call_tool(
        &mut writer,
        &mut reader,
        2,
        "add_track",
        json!({ "name": "Boundary Track", "kind": "instrument" }),
    )
    .await;
    assert_eq!(add_tr["result"]["isError"], false);
    let tr_body: Value =
        serde_json::from_str(add_tr["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    let track_id = tr_body["track_id"].as_str().unwrap().to_string();

    let previous_note_id = humhum_schema::NoteId::new();
    let linked_note_id = humhum_schema::NoteId::new();
    let wn = call_tool(
        &mut writer,
        &mut reader,
        3,
        "write_notes",
        json!({
            "track_id": track_id,
            "clip_name": "Boundary Clip",
            "clip_start_beat": 40.0,
            "clip_duration_beats": 4.0,
            "notes": [
                { "id": previous_note_id, "pitch": 60, "start_beat": 1.0, "duration_beats": 0.5, "velocity": 0.8 },
                { "id": linked_note_id, "pitch": 64, "start_beat": 2.0, "duration_beats": 0.5, "velocity": 0.8,
                  "humanize_offset_ms": 11.0, "performance": { "transition_from": previous_note_id } }
            ]
        }),
    )
    .await;
    assert_eq!(wn["result"]["isError"], false);
    let wn_body: Value =
        serde_json::from_str(wn["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    let clip_id = wn_body["clip_id"].as_str().unwrap().to_string();

    let expr = call_tool(
        &mut writer,
        &mut reader,
        4,
        "set_expression_curve",
        json!({ "action":"replace_all",
            "track_id": track_id,
            "clip_id": clip_id,
            "lane": {
                "kind": "dynamics",
                "points": [
                    { "beat": 1.0, "value": 0.4 },
                    { "beat": 2.0, "value": 0.9 }
                ]
            }
        }),
    )
    .await;
    assert_eq!(expr["result"]["isError"], false);

    let sliced = call_tool(
        &mut writer,
        &mut reader,
        5,
        "get_clip",
        json!({
            "track_id": track_id,
            "clip_id": clip_id,
            "beat_range": { "start_beat": 41.0, "end_beat": 42.0 }
        }),
    )
    .await;
    assert_eq!(sliced["result"]["isError"], false);
    let sliced_body: Value =
        serde_json::from_str(sliced["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(sliced_body["notes"].as_array().unwrap().len(), 1);
    assert_eq!(sliced_body["notes"][0]["pitch"], 60);
    let pts = sliced_body["expression_lanes"][0]["points"]
        .as_array()
        .unwrap();
    assert_eq!(pts.len(), 1);
    assert_eq!(pts[0]["beat"], 1.0);

    let range_query = json!({ "track_ids": [track_id], "beat_range": { "start_beat": 40, "end_beat": 44 } });
    let before = call_tool(&mut writer, &mut reader, 501, "query_notes", range_query.clone()).await;
    let body = |reply: &Value| -> Value {
        serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
    };
    let before = body(&before);
    let edit = json!({
        "track_id": track_id, "clip_id": clip_id,
        "patches": [{ "note_id": linked_note_id, "velocity": 0.5 }],
    });
    let mut bad_edit = edit.clone();
    bad_edit["patches"].as_array_mut().unwrap().push(json!({
        "note_id": humhum_schema::NoteId::new(), "velocity": 0.25,
    }));
    let missing = call_tool(&mut writer, &mut reader, 502, "patch_notes", bad_edit).await;
    assert_eq!(missing["result"]["isError"], true);
    let patched = call_tool(&mut writer, &mut reader, 503, "patch_notes", edit.clone()).await;
    assert_eq!(patched["result"]["isError"], false);
    assert!(body(&patched)["diffs"][0]["summary"].as_str().unwrap().contains("velocity: 0.8 → 0.5"));
    call_tool(&mut writer,&mut reader,5031,"query_notes",range_query.clone()).await;
    let mut followup = edit;
    followup["patches"][0]["velocity"] = json!(0.75);
    let changed = call_tool(&mut writer, &mut reader, 504, "patch_notes", followup).await;
    assert_eq!(changed["result"]["isError"], false, "{changed}");
    let undo_followup = call_tool(&mut writer, &mut reader, 5041, "undo", json!({})).await;
    assert_eq!(undo_followup["result"]["isError"], false);
    let patched = call_tool(&mut writer, &mut reader, 505, "query_notes", range_query.clone()).await;
    let mut expected_tracks = before["tracks"].clone();
    expected_tracks[0]["clips"][0]["notes"][1]["velocity"] = json!(0.5);
    assert_eq!(body(&patched)["tracks"], expected_tracks);
    let undone = call_tool(&mut writer, &mut reader, 506, "undo", json!({})).await;
    assert_eq!(undone["result"]["isError"], false);
    let restored = call_tool(&mut writer, &mut reader, 507, "query_notes", range_query).await;
    assert_eq!(body(&restored)["tracks"], before["tracks"]);

    let page = call_tool(&mut writer, &mut reader, 508, "list_project_history", json!({ "limit": 1 })).await;
    assert_eq!(page["result"]["isError"], false);
    let head = body(&page)["head"].clone();
    let pin = call_tool(&mut writer, &mut reader, 509, "create_checkpoint", json!({ "name": "After note restore" })).await;
    assert_eq!(pin["result"]["isError"], false);
    assert_eq!(body(&pin)["checkpoint"]["commit"], head);
    let target = json!({ "type": "checkpoint", "name": "After note restore" });
    let cmp = call_tool(&mut writer, &mut reader, 510, "compare_project_versions", json!({ "from": target })).await;
    assert_eq!(cmp["result"]["isError"], false);
    assert_eq!(body(&cmp)["to"], head);
    let no_change = call_tool(&mut writer, &mut reader, 511, "move_branch_head", json!({ "target": target })).await;
    assert_eq!(no_change["result"]["isError"], false);
    assert_eq!(body(&no_change)["moved"], false);
    let still_redo = call_tool(&mut writer, &mut reader, 512, "get_project_overview", json!({})).await;
    assert_eq!(body(&still_redo)["can_redo"], true);

    assert_eq!(body(&pin)["persisted"], false);
    let export_arg = call_tool(&mut writer, &mut reader, 930, "render_and_analyze", json!({"output_wav_path":"unused.wav"})).await;
    assert_eq!(export_arg["result"]["isError"], true);
    let half_range = call_tool(&mut writer, &mut reader, 931, "render_and_analyze", json!({"start_beat":4})).await;
    assert_eq!(half_range["result"]["isError"], true);
    let branch = call_tool(&mut writer, &mut reader, 904, "branch_create",
        json!({"name":"pinned","from":{"type":"checkpoint","name":"After note restore"}})).await;
    assert_eq!(branch["result"]["isError"], false, "{branch}");
    let tips = body(&call_tool(&mut writer, &mut reader, 905, "list_project_history", json!({"view":"branches"})).await);
    assert!(tips["branches"].as_array().unwrap().iter().any(|tip| tip["name"] == "pinned" && tip["head"] == head));
    assert!(tips.get("commits").is_none());
    let transaction = json!({"steps":[
        {"tool":"add_track","args":{"name":"Piano","kind":"instrument"},"as":"piano"},
        {"tool":"write_notes","args":{"track_id":"$piano","clip_duration_beats":16,"notes":[
            {"pitch":60,"start_beat":0,"duration_beats":16,"velocity":0.8}]},"as":"phrase"},
        {"tool":"update_mixer","args":{"target":"$piano","volume_db":-2}},
        {"tool":"edit_effect_chain","args":{"action":"insert","target":"$piano","effect":{"type":"gain","gain_db":-1,"pan":0}},"as":"gain"},
        {"tool":"update_effect","args":{"target":"$piano","node_id":"$gain","enabled":false}}
    ]});
    let mut invalid = transaction.clone();
    invalid["steps"][4]["args"]["track_id"] = json!("$missing");
    let rejected = call_tool(&mut writer, &mut reader, 906, "apply_project_edits", invalid).await;
    assert_eq!(rejected["result"]["isError"], true);
    let unchanged = body(&call_tool(&mut writer, &mut reader, 907, "list_project_history", json!({"limit":1})).await);
    assert_eq!(unchanged["head"], head);
    let applied = call_tool(&mut writer, &mut reader, 908, "apply_project_edits", transaction).await;
    assert_eq!(applied["result"]["isError"], false, "{applied}");
    let applied = body(&applied);
    let added_track = &applied["steps"][0]["track_id"];
    let track = body(&call_tool(&mut writer, &mut reader, 909, "get_track", json!({"track_id":added_track})).await);
    assert_eq!(track["mixer"]["volume_db"], -2.0);
    assert_eq!(track["dsp_chain"][0]["enabled"], false);
    let phrase = body(&call_tool(&mut writer, &mut reader, 910, "get_clip",
        json!({"track_id":added_track,"clip_id":applied["steps"][1]["clip_id"]})).await);
    assert_eq!(phrase["notes"][0]["duration_beats"], 16.0);
    let undo = body(&call_tool(&mut writer, &mut reader, 911, "undo", json!({})).await);
    assert_eq!(undo["committed_version"]["head_commit"],head);

    // Omitted loop preserves the saved range, null clears it, and partial meter edits preserve the denominator.
    let g1 = call_tool(
        &mut writer,
        &mut reader,
        6,
        "set_global_context",
        json!({
            "loop_region": { "start_beat": 4.0, "end_beat": 12.0 },
            "numerator": 3,
            "denominator": 8,
            "key_root_pitch_class": 7,
            "key_mode": "minor"
        }),
    )
    .await;
    assert_eq!(g1["result"]["isError"], false);

    let meter_map = json!([
        {"beat":0.0, "numerator":4, "denominator":4},
        {"beat":216.0, "numerator":2, "denominator":4},
        {"beat":218.0, "numerator":4, "denominator":4}
    ]);
    let previous_version = body(&g1)["committed_version"].clone();
    let preview = call_tool(&mut writer, &mut reader, 940, "apply_project_edits", json!({
        "preview":true, "steps":[{"tool":"set_global_context","args":{"time_signatures":meter_map}}]
    })).await;
    assert_eq!(preview["result"]["isError"], false, "{preview}");
    assert_eq!(body(&preview)["version"], previous_version);
    let invalid_meter_edits = [
        json!({"time_signatures":[], "name":"should roll back"}),
        json!({"time_signatures":[meter_map[1]]}),
        json!({"time_signatures":[meter_map[0],meter_map[2],meter_map[1]]}),
        json!({"time_signatures":[meter_map[0],meter_map[0]]}),
        json!({"time_signatures":[{"beat":0,"numerator":0,"denominator":4}]}),
        json!({"time_signatures":[{"beat":0,"numerator":4,"denominator":3}]}),
        json!({"time_signatures":meter_map,"numerator":4}),
        json!({"time_signatures":meter_map,"denominator":4}),
    ];
    for (index, args) in invalid_meter_edits.into_iter().enumerate() {
        let invalid = call_tool(&mut writer, &mut reader, 941 + index as u64, "apply_project_edits",
            json!({"steps":[{"tool":"set_global_context","args":{"name":"tentative"}},
                            {"tool":"set_global_context","args":args}]})).await;
        assert_eq!(invalid["result"]["isError"], true, "{invalid}");
    }
    let untouched = body(&call_tool(&mut writer, &mut reader, 949, "list_project_history", json!({"limit":1})).await);
    assert_eq!(untouched["head"], previous_version["head_commit"]);
    let replaced = call_tool(&mut writer, &mut reader, 950, "set_global_context",
        json!({"time_signatures":meter_map})).await;
    assert_eq!(replaced["result"]["isError"], false, "{replaced}");
    let initial_only = call_tool(&mut writer, &mut reader, 951, "apply_project_edits", json!({"steps":[
        {"tool":"set_global_context","args":{"time_signatures":[meter_map[0]]}},
        {"tool":"set_global_context","args":{"time_signatures":meter_map}},
        {"tool":"set_global_context","args":{"denominator":8}}
    ]})).await;
    assert_eq!(initial_only["result"]["isError"], false, "{initial_only}");
    let overview = body(&call_tool(&mut writer, &mut reader, 952, "get_project_overview", json!({})).await);
    let mut changed = meter_map.clone();
    changed[0]["denominator"] = json!(8);
    assert_eq!(overview["global"]["time_signatures"], changed);
    let undo_meter_batch = body(&call_tool(&mut writer, &mut reader, 953, "undo", json!({})).await);
    assert_eq!(undo_meter_batch["committed_version"]["head_commit"], body(&replaced)["committed_version"]["head_commit"]);
    let restored = body(&call_tool(&mut writer, &mut reader, 954, "get_project_overview", json!({})).await);
    assert_eq!(restored["global"]["time_signatures"], meter_map);
    let undo_meter = body(&call_tool(&mut writer, &mut reader, 955, "undo", json!({})).await);
    assert_eq!(undo_meter["committed_version"]["head_commit"], previous_version["head_commit"]);

    let g2 = call_tool(
        &mut writer,
        &mut reader,
        7,
        "set_global_context",
        json!({ "numerator": 6, "key_mode": "dorian" }),
    )
    .await;
    assert_eq!(g2["result"]["isError"], false);

    let ov1 = call_tool(
        &mut writer,
        &mut reader,
        8,
        "get_project_overview",
        json!({}),
    )
    .await;
    let ov1_body: Value =
        serde_json::from_str(ov1["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(ov1_body["global"]["loop_region"]["start_beat"], 4.0);
    assert_eq!(ov1_body["global"]["loop_region"]["end_beat"], 12.0);
    assert_eq!(ov1_body["global"]["time_signatures"][0]["numerator"], 6);
    assert_eq!(ov1_body["global"]["time_signatures"][0]["denominator"], 8);
    assert_eq!(ov1_body["global"]["key_signature"]["root_pitch_class"], 7);
    assert_eq!(ov1_body["global"]["key_signature"]["mode"], "dorian");

    let g_bad = call_tool(
        &mut writer,
        &mut reader,
        9,
        "set_global_context",
        json!({
            "loop_region": { "start_beat": 0.0, "end_beat": 4.0 },
            "clear_loop_region": true
        }),
    )
    .await;
    assert_eq!(g_bad["result"]["isError"], true);

    let g3 = call_tool(
        &mut writer,
        &mut reader,
        10,
        "set_global_context",
        json!({ "loop_region": null }),
    )
    .await;
    assert_eq!(g3["result"]["isError"], false);

    let ov2 = call_tool(
        &mut writer,
        &mut reader,
        11,
        "get_project_overview",
        json!({}),
    )
    .await;
    let ov2_body: Value =
        serde_json::from_str(ov2["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert!(
        ov2_body["global"].get("loop_region").is_none()
            || ov2_body["global"]["loop_region"].is_null()
    );

    // 4. write_notes append vs replace + single undo
    let wn_append = call_tool(
        &mut writer,
        &mut reader,
        12,
        "write_notes",
        json!({
            "track_id": track_id,
            "clip_id": clip_id,
            "notes": [{ "pitch": 67, "start_beat": 1.0, "duration_beats": 0.5, "velocity": 0.8 }]
        }),
    )
    .await;
    assert_eq!(wn_append["result"]["isError"], false);

    let direct_replace = call_tool(&mut writer, &mut reader, 901, "replace_notes",
        json!({"track_id":track_id,"clip_id":clip_id,"notes":[]})).await;
    assert_eq!(direct_replace["result"]["isError"], true, "{direct_replace}");
    let read = call_tool(&mut writer, &mut reader, 902, "get_clip", json!({"track_id":track_id,"clip_id":clip_id})).await;
    let repeated_id = body(&read)["notes"][0]["id"].clone();
    let duplicate = call_tool(&mut writer, &mut reader, 903, "write_notes", json!({"track_id":track_id,"clip_id":clip_id,
        "notes":[{"id": repeated_id,"pitch":88,"start_beat":0,"duration_beats":1,"velocity":0.4}]})).await;
    assert_eq!(duplicate["result"]["isError"], true, "{duplicate}");
    let wn_replace = call_tool(
        &mut writer,
        &mut reader,
        13,
        "replace_notes",
        json!({
            "track_id": track_id,
            "clip_id": clip_id,
            "notes": [{ "pitch": 72, "start_beat": 0.0, "duration_beats": 1.0, "velocity": 0.9 }]
        }),
    )
    .await;
    assert_eq!(wn_replace["result"]["isError"], false);

    // Independent writes do not depend on a prior query or on note pagination.
    let scoped = call_tool(&mut writer, &mut reader, 130, "apply_project_edits", json!({
        "summary":"scoped edits",
        "steps":[
            {"tool":"write_notes","args":{"track_id":track_id,"clip_id":clip_id,"notes":[[67,1.0,0.5,127]]}},
            {"tool":"patch_notes","args":{"track_id":track_id,"clip_id":clip_id,
             "select":{"pitch":67,"range":{"start_beat":1,"end_beat":2}},
             "set":{"transpose":2,"velocity_midi":100}}},
            {"tool":"edit_midi_events","args":{"track_id":track_id,"clip_id":clip_id,
             "action":"replace_cc","cc":1,"channel":1,"points":[[0,40]]}},
            {"tool":"edit_midi_events","args":{"track_id":track_id,"clip_id":clip_id,
             "action":"replace_cc","cc":64,"channel":1,"points":[[0,100],[1,0]]}},
            {"tool":"edit_midi_events","args":{"track_id":track_id,"clip_id":clip_id,
             "action":"replace_cc","cc":64,"channel":1,"range":{"start_beat":0,"end_beat":1},"points":[[0,90]]}}
        ]
    })).await;
    assert_eq!(scoped["result"]["isError"], false, "{scoped}");
    let fields = body(&call_tool(&mut writer, &mut reader, 131, "get_clip",
        json!({"track_id":track_id,"clip_id":clip_id,"fields":["midi_events"]})).await);
    assert!(fields.get("notes").is_none());
    assert_eq!(fields["midi_events"][0]["cc"], 1);
    assert_eq!(fields["midi_events"][1]["value"], 90);
    assert_eq!(fields["midi_events"][2]["value"], 0);
    let notes = body(&call_tool(&mut writer, &mut reader, 132, "get_clip",
        json!({"track_id":track_id,"clip_id":clip_id,"fields":["notes"]})).await);
    assert_eq!(notes["notes"][0]["pitch"], 72);
    assert_eq!(notes["notes"][1]["pitch"], 69);
    assert!((notes["notes"][1]["velocity"].as_f64().unwrap() - 100. / 127.).abs() < 1e-6);
    let restore = call_tool(&mut writer, &mut reader, 133, "undo", json!({})).await;
    assert_eq!(restore["result"]["isError"], false);

    let clip_after_replace = call_tool(
        &mut writer,
        &mut reader,
        14,
        "get_clip",
        json!({ "track_id": track_id, "clip_id": clip_id }),
    )
    .await;
    let replaced_body: Value = serde_json::from_str(
        clip_after_replace["result"]["content"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(replaced_body["total_note_count"], 1);
    assert_eq!(replaced_body["notes"][0]["pitch"], 72);

    let undo_replace = call_tool(&mut writer, &mut reader, 15, "undo", json!({})).await;
    assert_eq!(undo_replace["result"]["isError"], false);
    let clip_after_undo = call_tool(
        &mut writer,
        &mut reader,
        16,
        "get_clip",
        json!({ "track_id": track_id, "clip_id": clip_id }),
    )
    .await;
    let undone_body: Value = serde_json::from_str(
        clip_after_undo["result"]["content"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(undone_body["total_note_count"], 3);

    // 5. branch_merge (3-way + conflict) and branch_replace
    let br_create = call_tool(
        &mut writer,
        &mut reader,
        17,
        "branch_create",
        json!({ "name": "feat", "from": {"type":"branch", "name":"main"} }),
    )
    .await;
    assert_eq!(br_create["result"]["isError"], false);

    let main_rename = call_tool(
        &mut writer,
        &mut reader,
        18,
        "set_global_context",
        json!({ "name": "Main Title" }),
    )
    .await;
    assert_eq!(main_rename["result"]["isError"], false);

    let sw_feat = call_tool(
        &mut writer,
        &mut reader,
        19,
        "branch_switch",
        json!({ "name": "feat" }),
    )
    .await;
    assert_eq!(sw_feat["result"]["isError"], false);

    let feat_pan = call_tool(
        &mut writer,
        &mut reader,
        20,
        "update_mixer",
        json!({ "target": track_id, "pan": -0.6 }),
    )
    .await;
    assert_eq!(feat_pan["result"]["isError"], false);

    let switch_main = call_tool(&mut writer, &mut reader, 210, "branch_switch", json!({ "name": "main" })).await;
    assert_eq!(switch_main["result"]["isError"], false);
    let br_merge = call_tool(
        &mut writer,
        &mut reader,
        21,
        "branch_merge",
        json!({ "source_branch": "feat" }),
    )
    .await;
    assert_eq!(br_merge["result"]["isError"], false);

    let ov_merged = call_tool(
        &mut writer,
        &mut reader,
        22,
        "get_project_overview",
        json!({}),
    )
    .await;
    let ov_merged_body: Value =
        serde_json::from_str(ov_merged["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(ov_merged_body["active_branch"], "main");
    assert_eq!(ov_merged_body["project_name"], "Main Title");
    let merged_tr = ov_merged_body["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == track_id)
        .unwrap();
    assert!((merged_tr["pan"].as_f64().unwrap() - (-0.6)).abs() < 1e-5);

    // Conflict leaves main intact
    call_tool(
        &mut writer,
        &mut reader,
        23,
        "set_global_context",
        json!({ "name": "Main Conflict" }),
    )
    .await;
    call_tool(
        &mut writer,
        &mut reader,
        24,
        "branch_switch",
        json!({ "name": "feat" }),
    )
    .await;
    call_tool(
        &mut writer,
        &mut reader,
        25,
        "set_global_context",
        json!({ "name": "Feat Conflict" }),
    )
    .await;
    let switch_main = call_tool(&mut writer, &mut reader, 260, "branch_switch", json!({ "name": "main" })).await;
    assert_eq!(switch_main["result"]["isError"], false);
    let br_conflict = call_tool(
        &mut writer,
        &mut reader,
        26,
        "branch_merge",
        json!({ "source_branch": "feat" }),
    )
    .await;
    assert_eq!(br_conflict["result"]["isError"], true);

    call_tool(
        &mut writer,
        &mut reader,
        27,
        "branch_switch",
        json!({ "name": "main" }),
    )
    .await;
    let ov_conflict = call_tool(
        &mut writer,
        &mut reader,
        28,
        "get_project_overview",
        json!({}),
    )
    .await;
    let ov_conflict_body: Value = serde_json::from_str(
        ov_conflict["result"]["content"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(ov_conflict_body["project_name"], "Main Conflict");

    // branch_replace overwrites main and supports undo
    let br_replace = call_tool(
        &mut writer,
        &mut reader,
        29,
        "branch_replace",
        json!({ "source_branch": "feat" }),
    )
    .await;
    assert_eq!(br_replace["result"]["isError"], false);
    let ov_replaced = call_tool(
        &mut writer,
        &mut reader,
        30,
        "get_project_overview",
        json!({}),
    )
    .await;
    let ov_replaced_body: Value = serde_json::from_str(
        ov_replaced["result"]["content"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(ov_replaced_body["project_name"], "Feat Conflict");

    call_tool(&mut writer, &mut reader, 31, "undo", json!({})).await;
    let ov_after_undo = call_tool(
        &mut writer,
        &mut reader,
        32,
        "get_project_overview",
        json!({}),
    )
    .await;
    let ov_after_undo_body: Value = serde_json::from_str(
        ov_after_undo["result"]["content"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(ov_after_undo_body["project_name"], "Main Conflict");

    drop(writer);
    let _ = mcp_task.await;
    daemon.shutdown().await;
}

#[tokio::test]
async fn two_editors_preserve_other_fields_and_reject_stale_replacements() {
    use humhum_api::HumhumClient;
    use humhum_mcp::dispatch_tool as call;
    let dir = tempfile::tempdir().unwrap();
    let daemon = start_server(DaemonConfig {
        config_dir: Some(support::isolated(dir.path().join("config"))),
        addr: "127.0.0.1:0".into(), headless: true, ..Default::default()
    }).await.unwrap();
    let addr = daemon.bound_addr.to_string();
    let mut a = HumhumClient::connect(&addr).await.unwrap();
    let mut b = HumhumClient::connect(&addr).await.unwrap();
    call(&mut a, "new_project", json!({"name":"Duet"})).await.unwrap();
    let created = call(&mut a, "apply_project_edits", json!({"steps":[
        {"tool":"add_track","as":"lead","args":{"name":"Lead","kind":"instrument"}},
        {"tool":"write_notes","args":{"track_id":"$lead","clip_duration_beats":4,"notes":[
            {"pitch":60,"start_beat":0,"duration_beats":1,"velocity":0.8},
            {"pitch":62,"start_beat":1,"duration_beats":1,"velocity":0.9}]}}
    ]})).await.unwrap();
    let track = &created["steps"][0]["track_id"];
    let clip = &created["steps"][1]["clip_id"];
    let target = json!({"track_id":track,"clip_id":clip});
    let old = call(&mut b,"get_clip",target.clone()).await.unwrap();
    let replace = |notes: &Value| json!({"track_id":track,"clip_id":clip,"notes":notes});
    let mut notes = old["notes"].clone();
    notes[0]["pitch"] = json!(65);
    let mut page = target.clone();
    page["limit"] = json!(1);
    let first = call(&mut a,"get_clip",page.clone()).await.unwrap();
    assert!(call(&mut a,"replace_notes",replace(&notes)).await.is_err(), "a partial page cannot authorize replacement");
    page["cursor"] = first["next_cursor"].clone();
    call(&mut a,"get_clip",page).await.unwrap();
    let patch = |i:usize, field:&str, value:Value| json!({"track_id":track,"clip_id":clip,
        "patches":[{"note_id":notes[i]["id"],(field):value}]});
    call(&mut b,"patch_notes",patch(1,"velocity",json!(0.55))).await.unwrap();
    let after_b = call(&mut b,"get_clip",target.clone()).await.unwrap();
    let stale = call(&mut a,"apply_project_edits",json!({"steps":[{"tool":"replace_notes","args":replace(&notes)}]})).await.unwrap_err();
    assert!(stale.contains("get_clip"),"{stale}");
    let conflict = call(&mut a,"patch_notes",patch(1,"velocity",json!(0.95))).await.unwrap_err();
    assert!(conflict.contains("changed velocity") && conflict.contains("current 0.55"),"{conflict}");
    let check = call(&mut b,"get_clip",target.clone()).await.unwrap();
    assert_eq!(check["version"],after_b["version"]);
    assert_eq!(check["notes"][0]["pitch"],60);
    call(&mut a,"patch_notes",patch(0,"pitch",json!(65))).await.unwrap();
    let merged = call(&mut a,"get_clip",target.clone()).await.unwrap();
    assert_eq!(merged["notes"][0]["pitch"],65);
    assert!((merged["notes"][1]["velocity"].as_f64().unwrap()-0.55).abs()<1e-6);
    call(&mut a,"replace_notes",replace(&merged["notes"])).await.unwrap();
    let before_delete = call(&mut b,"get_clip",target.clone()).await.unwrap();
    call(&mut a,"get_clip",target.clone()).await.unwrap();
    call(&mut b,"delete_notes",json!({"track_id":track,"clip_id":clip,"note_ids":[before_delete["notes"][0]["id"]]})).await.unwrap();
    assert!(call(&mut a,"patch_notes",patch(0,"pitch",json!(66))).await.is_err());
    assert!(call(&mut a,"replace_notes",replace(&merged["notes"])).await.is_err());
    call(&mut a,"get_clip",target.clone()).await.unwrap();
    call(&mut b,"branch_create",json!({"name":"unread"})).await.unwrap();
    call(&mut b,"branch_switch",json!({"name":"unread"})).await.unwrap();
    let switched = call(&mut b,"get_clip",target.clone()).await.unwrap();
    assert!(call(&mut a,"patch_notes",patch(1,"pitch",json!(69))).await.is_err());
    let reread = call(&mut a,"get_clip",target).await.unwrap();
    assert_eq!(reread["version"],switched["version"]);
    call(&mut a,"patch_notes",patch(1,"pitch",json!(69))).await.unwrap();
}

#[tokio::test]
async fn lost_batch_response_not_reapplied_after_reopen(){
    use humhum_api::HumhumClient;
    use humhum_mcp::dispatch_tool as call;
    let dir=tempfile::tempdir().unwrap();
    let path=dir.path().join("one");
    let daemon=start_server(DaemonConfig{config_dir:Some(support::isolated(dir.path().join("config"))),addr:"127.0.0.1:0".into(),headless:true,..Default::default()}).await.unwrap();
    let addr=daemon.bound_addr.to_string();
    let mut a=HumhumClient::connect(&addr).await.unwrap();
    a.new_project("one".into(),Some(path.display().to_string())).await.unwrap();
    let request=json!({"operation_id":"bar36-lead","steps":[{"tool":"add_track","args":{"name":"Lead","kind":"instrument"}}]});
    let before=a.get_project_state().await.unwrap();
    let mut broken=request.clone();
    broken["steps"].as_array_mut().unwrap().push(json!({"tool":"patch_notes","args":{"track_id":"$invalid","clip_id":"$bad","patches":[]}}));
    let err=call(&mut a,"apply_project_edits",broken).await.unwrap_err();
    assert!(err.contains('2'),"{err}");
    assert_eq!(a.get_project_state().await.unwrap().state,before.state);
    drop(call(&mut a,"apply_project_edits",request.clone()).await.unwrap());
    a.close_project().await.unwrap();
    drop(a);
    let mut b=HumhumClient::connect(&addr).await.unwrap();
    let loaded=b.load_project(path.to_str().unwrap()).await.unwrap();
    assert_eq!(loaded.state.tracks.len(),1);
    let retry=call(&mut b,"apply_project_edits",request.clone()).await.unwrap();
    assert_eq!(retry["replayed"],true);
    assert_eq!(retry["steps"][0]["track_id"],json!(loaded.state.tracks[0].id));
    let mut different=request;
    different["steps"][0]["args"]["name"]=json!("More");
    assert!(call(&mut b,"apply_project_edits",different).await.unwrap_err().contains("different"));
    assert_eq!(b.get_project_state().await.unwrap().project_version,loaded.project_version);
    daemon.shutdown().await;
}

#[tokio::test]
#[ignore="requires installed qixuan and vocal renderer"]
async fn vocal_compiler_checks_timing_and_reuses_pronunciations(){
    use humhum_api::HumhumClient;
    use humhum_mcp::dispatch_tool as call;
    let dir=tempfile::tempdir().unwrap();
    let config=support::isolated(dir.path().join("config"));
    let file=config.join("paths.json");
    let mut paths:humhum_schema::ResourcePaths=serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    paths.diffsinger_search_paths.push(std::env::var("HUMHUM_TEST_VOICEBANKS").unwrap());
    std::fs::write(file,serde_json::to_vec(&paths).unwrap()).unwrap();
    let daemon=start_server(DaemonConfig{config_dir:Some(config),addr:"127.0.0.1:0".into(),headless:true,
        app_root:Some(std::env::var("HUMHUM_VOCAL_ACCEPTANCE_APP").unwrap().into()),..Default::default()}).await.unwrap();
    let mut c=HumhumClient::connect(&daemon.bound_addr.to_string()).await.unwrap();
    c.new_project("vocal".into(),None).await.unwrap();
    let (list,_)=c.vocal_operation(&humhum_schema::vocal::VocalAction::ListVoices).await.unwrap();
    let voice=&list["voices"].as_array().unwrap().iter().find(|entry|entry["voice"]["voice_id"]=="qixuan").unwrap()["voice"];
    let request=json!({"score":{
        "destination":{"type":"new_track","track_name":"Vocal","clip_name":"lead","start_beat":0,"duration_beats":5,"voice":voice},
        "notes":(0..4).map(|i|json!({"note_key":format!("n{i}"),"pitch":60+i,"start_beat":i,"duration_beats":1,"velocity":0.8})).collect::<Vec<_>>(),
        "lyrics":{"type":"text","text":"你，你好呀！"}},"consonant_ms":50,
        "controls":[{"note_key":"n1","vowel_offset_ms":-25,"emphasis":1.1},{"note_key":"n2","breath_ms":100}]});
    let compile="compile_vocal_phrase";
    let result=call(&mut c,compile,request.clone()).await.unwrap();
    assert_eq!(result["dictionary_queries"],3,"{result}");
    let cached=call(&mut c,compile,request.clone()).await.unwrap();
    assert_eq!(cached["dictionary_queries"],0);
    let compiled=cached["score"].clone();
    assert!(compiled["notes"][2]["duration_beats"].as_f64().unwrap()<0.81);
    let mut bad=request.clone();
    bad["score"]["notes"][0]["duration_beats"]=json!(2);
    assert!(call(&mut c,compile,bad).await.unwrap().to_string().contains("overlapping"));
    for (word,ms) in [(0,-60),(1,600)]{
        let mut invalid=json!({"score":compiled});
        invalid["score"]["lyrics"]["syllables"][word]["phonemes"][0]["start_ms"]=json!(ms);
        assert!(call(&mut c,compile,invalid).await.unwrap().to_string().contains("boundary"));
    }
    let mut gap=json!({"score":compiled});
    let mut syllables=gap["score"]["lyrics"]["syllables"].as_array().unwrap().clone();
    syllables.remove(1);
    syllables[0]["note_keys"]=json!(["n0","n1"]);
    gap["score"]["lyrics"]["syllables"]=json!(syllables);
    gap["score"]["notes"][0]["duration_beats"]=json!(0.7);
    assert!(call(&mut c,compile,gap).await.unwrap().to_string().contains("melisma"));
    let done=call(&mut c,"submit_vocal_score",compiled).await.unwrap();
    assert!(done["revision"].is_number(),"{done}");
    let version=c.get_project_state().await.unwrap().project_version.unwrap();
    let current=c.get_project_state().await.unwrap();
    let t=&current.state.tracks[0];
    let ids=json!({"track_id":t.id,"clip_id":t.clips[0].id});
    let mut limited=ids.clone();
    limited["fields"]=json!(["render_summary"]);
    call(&mut c,"get_vocal_clip",limited).await.unwrap();
    let read=call(&mut c,"get_vocal_clip",ids.clone()).await.unwrap();
    let note=&read["clip"]["content"]["notes"][0];
    assert!(note["id"].is_string());
    let patch=json!({"track_id":ids["track_id"],"clip_id":ids["clip_id"],"patches":[{"note_id":note["id"],"velocity":0.72}]});
    let file=dir.path().join("sing.wav");
    let audio=c.render_proposal_excerpt(version,None,humhum_schema::BeatRange{start_beat:0.,end_beat:5.},file.to_str().unwrap()).await.unwrap();
    assert!(audio.telemetry.integrated_lufs > -80.);
    let receipt=call(&mut c,"patch_notes",patch).await.unwrap();
    assert!(receipt["revision"].is_number(),"{receipt}");
    daemon.shutdown().await;
}
