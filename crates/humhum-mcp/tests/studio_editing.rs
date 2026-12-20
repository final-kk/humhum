#[path="../../humhum-daemon/tests/support/mod.rs"]
mod support;
use humhum_api::HumhumClient;
use humhum_daemon::{start_server, DaemonConfig};
use humhum_mcp::dispatch_tool;
use serde_json::json;

#[tokio::test]
async fn studio_tools_freeze_edit_inspect_and_arm_via_daemon() {
    let dir=tempfile::tempdir().unwrap();
    let daemon=start_server(DaemonConfig {addr:"127.0.0.1:0".into(),headless:true,config_dir:Some(support::isolated(dir.path().join("config"))),..Default::default()}).await.unwrap();
    let mut client=HumhumClient::connect(&daemon.bound_addr.to_string()).await.unwrap();
    dispatch_tool(&mut client,"new_project",json!({"name":"Studio controls"})).await.unwrap();
    let result=dispatch_tool(&mut client,"apply_project_edits",json!({"steps":[
        {"tool":"add_track","as":"instrument","args":{"name":"Reference","kind":"instrument"}},
        {"tool":"write_notes","args":{"track_id":"$instrument","clip_duration_beats":2,"notes":[
            {"pitch":60,"start_beat":0,"duration_beats":1,"velocity":0.8}]}}
    ]})).await.unwrap();
    let track=&result["steps"][0]["track_id"];
    let freeze=dispatch_tool(&mut client,"freeze_track",json!({"action":"freeze","track_id":track,"outputs":[{"bus_index":0}]})).await.unwrap();
    assert_eq!(freeze["ports"][0]["stale"],false);
    let state=client.get_project_state().await.unwrap().state;
    let humhum_schema::ClipContent::Audio(audio)=&state.frozen_outputs[0].clip.content else{panic!()};
    dispatch_tool(&mut client,"import_media",json!({"paths":[audio.file_path],"start_beat":0})).await.unwrap();
    let state=client.get_project_state().await.unwrap().state;
    let sample=state.tracks.last().unwrap();let clip=sample.clips[0].id;
    dispatch_tool(&mut client,"edit_arrangement",json!({"type":"edit_audio_event","track_id":sample.id,"clip_id":clip,
        "changes":{"left_beat":0.25,"right_beat":1.5,"gain_db":-6.0}})).await.unwrap();
    let report=dispatch_tool(&mut client,"inspect_audio_media",json!({"type":"waveform","clip_id":clip,"start_frame":0,"frame_count":2,"bins":2})).await.unwrap();
    assert_eq!(report["extrema"].as_array().unwrap().len(),2);
    let pass=dispatch_tool(&mut client,"automation_gesture",json!({"action":"arm","mode":"touch","target":{"type":"volume"},
        "track_id":sample.id,"initial_value":-3})).await.unwrap();
    let done=dispatch_tool(&mut client,"automation_gesture",json!({"action":"cancel","pass_id":pass["pass_id"]})).await.unwrap();
    assert_eq!(done["mode"],"read");
    let status=dispatch_tool(&mut client,"freeze_track",json!({"action":"thaw","track_id":track})).await.unwrap();
    assert_eq!(status["ports"],json!([]));
    daemon.shutdown().await;
}
