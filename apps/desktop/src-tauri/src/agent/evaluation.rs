mod composition;
use super::*;
use humhum_schema::{
    BeatRange, ClipContent,
    agent::{ProposalOperation, ProposalResult},
    precision::*,
    vocal::VocalAction,
};
use std::{env, fs};
use uuid::Uuid;

fn environment(key: &str) -> String {
    env::var(key).unwrap_or_else(|_| panic!("set {key}"))
}
fn provider(key: &str) -> ModelRef {
    let (id, slug) = key.split_once('/').unwrap();
    ModelRef {
        provider_id: id.parse().unwrap(),
        slug: slug.into(),
    }
}
async fn setup(c: &mut HumhumClient, path: &Path) -> (NoteRegion, EditScope) {
    let mut c = c.clone();
    c.new_project("再答一句".into(), Some(path.display().to_string()))
        .await
        .unwrap();
    let (list, _) = c.vocal_operation(&VocalAction::ListVoices).await.unwrap();
    let voice = &list["voices"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["voice"]["voice_id"] == "qixuan")
        .unwrap()["voice"];
    let submit = json!({"destination":{"type":"new_track","track_name":"主唱","voice":voice,"clip_name":"副歌","start_beat":140.0,"duration_beats":4.0},
        "notes":([60,62,64,67,65,64,62,60]).iter().enumerate().map(|(i,p)|json!({"note_key":format!("n{i}"),"pitch":p,"start_beat":i as f64/2.,"duration_beats":0.5,"velocity":0.78})).collect::<Vec<_>>(),
        "lyrics":{"type":"text","text":"等你回头再答一句"}});
    let args = json!({"operation_id":"fixture","steps":[
        {"tool":"add_track","as":"keys","args":{"name":"保留的切分伴奏","kind":"instrument"}},
        {"tool":"write_notes","args":{"track_id":"$keys","clip_start_beat":140,"clip_duration_beats":4,
            "notes":([0.,0.75,1.5,2.,2.75,3.5]).iter().enumerate().map(|(i,b)|json!({"pitch":48+i%2*7,"start_beat":b,"duration_beats":0.25,"velocity":0.7})).collect::<Vec<_>>()}},
        {"tool":"submit_vocal_score","args":submit}
    ]});
    let reply = humhum_mcp::dispatch_tool(&mut c, "apply_project_edits", args)
        .await
        .unwrap();
    assert!(reply["committed_version"].is_object(), "{reply}");
    let snap = c.get_project_state().await.unwrap();
    let t = &snap.state.tracks[1];
    let mut region = NoteRegion {
        track_id: t.id,
        clip_id: t.clips[0].id,
        range: BeatRange {
            start_beat: 140.,
            end_beat: 144.,
        },
        note_ids: vec![],
        fields: vec![NoteField::Pitch],
    };
    humhum_state::precision::select(&snap.state, &mut region).unwrap();
    let scope = EditScope {
        editable: Some(region.clone()),
        locked: vec![],
    };
    let op = ProposalOperation::EditScope {
        version: snap.project_version.unwrap().into(),
        update: Some(scope.clone()),
        previous: Some(EditScope::default()),
    };
    assert!(matches!(
        c.proposal_operation(&op).await.unwrap(),
        ProposalResult::EditScope { .. }
    ));
    (region, scope)
}

use super::trial::TrialHost as Fixture;
#[tokio::test]
#[ignore = "paid model evaluation, explicit fresh destination and model references required"]
async fn evaluate_precision() {
    let output = PathBuf::from(environment("HUMHUM_EVAL_OUTPUT"));
    let path = PathBuf::from(environment("HUMHUM_EVAL_PROJECT"));
    assert!(!path.exists() && path.is_absolute() && output.is_absolute() && !output.exists());
    let temp = tempfile::tempdir().unwrap();
    let app =
        humhum_paths::AppPaths::resolve(Some(Path::new(&environment("HUMHUM_EVAL_CONFIG"))), None)
            .unwrap();
    let mut settings = humhum_schema::ResourcePaths {
        project_directory: Some(temp.path().join("projects").display().to_string()),
        ..Default::default()
    };
    settings
        .diffsinger_search_paths
        .push(environment("HUMHUM_TEST_VOICEBANKS"));
    fs::write(
        temp.path().join("paths.json"),
        serde_json::to_vec(&settings).unwrap(),
    )
    .unwrap();
    let daemon = humhum_daemon::start_server(humhum_daemon::DaemonConfig {
        addr: "127.0.0.1:0".into(),
        headless: true,
        config_dir: Some(temp.path().into()),
        app_root: Some(environment("HUMHUM_VOCAL_ACCEPTANCE_APP").into()),
        ..Default::default()
    })
    .await
    .unwrap();
    let mut c = HumhumClient::connect(&daemon.bound_addr.to_string())
        .await
        .unwrap();
    let (region, scope) = setup(&mut c, &path).await;
    let root = humhum_paths::ProjectPaths::open(&path).unwrap().agent();
    let f = Fixture {
        app,
        root: root.clone(),
        c: c.clone(),
        session_id: Uuid::new_v4(),
        execution: serde_json::from_value(json!(environment("HUMHUM_EVAL_MODE"))).expect("tools or script"),
    };
    let initial = c.get_project_state().await.unwrap();
    let mut report = json!({"project":path,"session":f.session_id,"mode":f.execution,"initial":initial.project_version});
    if env::var_os("HUMHUM_EVAL_FIXTURE_ONLY").is_some() {
        let assessment = perception::analyze(
            &mut c,
            &root,
            initial.project_version.clone().unwrap().into(),
            humhum_schema::agent::AnalyzeMusicArgs {
                bars: [36, 36],
                tracks: vec![],
                measure: true,
            },
        )
        .await
        .unwrap();
        assert_eq!(assessment["measured"].as_array().unwrap().len(), 1);
        report["analysis"] = assessment;
        report["handoff"] = c
            .project_receipt(&humhum_schema::query::ProjectReceiptAction::Handoff { dry: true })
            .await
            .unwrap();
    } else {
        let model = provider(&environment("HUMHUM_EVAL_MODEL"));
        let prompt = "第 33 到 40 小节是副歌。只重写第 36 小节主唱的旋律，保留歌词、节奏、音色和切分伴奏。请在聊天里留下三版不同的试听，连原版一起供我选择，暂不采用也不要改工程。简述每一版区别。只用工程素材。";
        let (history, r) = f
            .turn(model, prompt, json!({"schema":3,"turns":[]}))
            .await
            .unwrap();
        let current = c.get_project_state().await.unwrap();
        let sets = precision::handoff(&root, &initial.active_branch).unwrap();
        report["unchanged"] = json!(
            current.state == initial.state && current.project_version == initial.project_version
        );
        report["A"] = r;
        report["candidates"] = sets;
        report["a_pass"] =
            json!(report["unchanged"] == true && precision::qualified(&root, &region).unwrap());
        if let Ok(next) = env::var("HUMHUM_EVAL_HANDOFF")
            && history["turns"].is_array()
        {
            humhum_paths::write_json(&output, &report).unwrap();
            let mut locked = scope.clone();
            locked.editable = None;
            let t = &initial.state.tracks[0];
            let clip = &t.clips[0];
            let ClipContent::Symbolic(s) = &clip.content else {
                panic!()
            };
            locked.locked.push(NoteRegion {
                track_id: t.id,
                clip_id: clip.id,
                range: region.range,
                note_ids: s.notes.iter().map(|n| n.id).collect(),
                fields: vec![
                    NoteField::Pitch,
                    NoteField::Timing,
                    NoteField::Velocity,
                    NoteField::Performance,
                    NoteField::Channel,
                ],
            });
            c.proposal_operation(&ProposalOperation::EditScope {
                version: current.project_version.unwrap().into(),
                update: Some(locked.clone()),
                previous: Some(scope),
            })
            .await
            .unwrap();
            let prompt = "接手继续。切分伴奏我喜欢，完整保留。主唱的歌词和律动还差一点。只动第36小节主唱，保留前四字和全部音符节奏，把后四字改为「再说一遍」，并把后四个音的力度各减弱约10%。不要改音色。完成后复测这一小节的主唱与伴奏存在感，给两条有依据的建议，暂不做额外调整，不要重复建轨或再做三版。";
            let (_, b) = f.turn(provider(&next), prompt, history).await.unwrap();
            let after = c.get_project_state().await.unwrap();
            let before = &initial.state.tracks[1].clips[0];
            let target = &after.state.tracks[1].clips[0];
            let ClipContent::Symbolic(x) = &before.content else {
                panic!()
            };
            let ClipContent::Symbolic(y) = &target.content else {
                panic!()
            };
            let lyrics = y.vocal.as_ref().map(|v| {
                v.syllables
                    .iter()
                    .map(|w| w.text.clone())
                    .collect::<String>()
            });
            let notes = y.notes.len() == 8
                && x.notes.iter().zip(&y.notes).enumerate().all(|(i, (p, q))| {
                    p.pitch == q.pitch
                        && p.id == q.id
                        && p.duration_beats == q.duration_beats
                        && p.start_beat == q.start_beat
                        && if i < 4 {
                            p.velocity == q.velocity
                        } else {
                            (p.velocity * 0.9 - q.velocity).abs() < 0.015
                        }
                });
            let mut residual = after.state.clone();
            residual.tracks[1].clips[0].content = before.content.clone();
            report["B"] = b;
            report["b_non_target_unchanged"] = json!(residual == initial.state);
            report["b_lyrics"] = json!(lyrics);
            report["b_notes"] = json!(notes);
            report["b_pass"] = json!(
                notes && lyrics.as_deref() == Some("等你回头再说一遍") && residual == initial.state
            );
            report["final"] = json!(after.project_version);
        }
    }
    humhum_paths::write_json(&output, &report).unwrap();
    daemon.shutdown().await;
}

#[tokio::test]
async fn uncommitted_candidate_rounds_preserve_parent_and_apply_only_once() {
    use humhum_schema::{Command, ProjectVersion};
    let temp = tempfile::tempdir().unwrap();
    let settings = humhum_schema::ResourcePaths {
        project_directory: Some(temp.path().join("projects").display().to_string()),
        ..Default::default()
    };
    fs::write(temp.path().join("paths.json"), serde_json::to_vec(&settings).unwrap()).unwrap();
    let daemon = humhum_daemon::start_server(humhum_daemon::DaemonConfig {
        addr: "127.0.0.1:0".into(),
        headless: true,
        config_dir: Some(temp.path().into()),
        preset: humhum_daemon::ProjectPreset::Demo,
        ..Default::default()
    }).await.unwrap();
    let mut client = HumhumClient::connect(&daemon.bound_addr.to_string()).await.unwrap();
    let project = client.get_workspace().await.unwrap().active.unwrap().root;
    let dir = humhum_paths::ensure_directory(std::path::Path::new(&project), "agent").unwrap();
    let original = client.get_project_state().await.unwrap();
    let base: ProjectVersion = original.project_version.unwrap().into();
    let keys = &original.state.tracks[0];
    let mut selection = NoteRegion {
        track_id: keys.id, clip_id: keys.clips[0].id, note_ids: vec![],
        range: BeatRange { start_beat: 0., end_beat: 4. }, fields: vec![NoteField::Pitch],
    };
    humhum_state::precision::select(&original.state, &mut selection).unwrap();
    selection.note_ids.truncate(2);
    let args = |parent: Option<CandidateRef>, variants: Value| -> NoteCandidates {
        serde_json::from_value(json!({
            "parent":parent,"track_id":keys.id,"clip_id":selection.clip_id,
            "range":selection.range,"variants":variants,
        })).unwrap()
    };
    let group_id = |reply: &Value| -> Uuid {
        assert_eq!(reply["complete"], true, "{reply}");
        serde_json::from_value(reply["candidate_id"].clone()).unwrap()
    };
    let patches = |reply: &Value, i: usize| reply["entries"][i]["patches"].clone();
    let pitch = |reply: &Value, i: usize, n: usize| {
        patches(reply, i).as_array().unwrap().iter()
            .find(|p| p["note_id"] == json!(selection.note_ids[n])).unwrap()["pitch"].as_u64().unwrap()
    };
    let mix = json!([TrialTrack {
        track_id: keys.id,
        voice: None,
        gain_delta_db: Some(-3.),
        muted: None,
    }]);
    let mut first = args(None, json!([
        {"name":"A","pitches":[69,62],"mix":mix},
        {"name":"B","pitches":[66,63],"mix":mix}
    ]));
    first.note_ids = selection.note_ids.clone();
    first.audition_range = Some(selection.range);
    let first = precision::create(&mut client, &dir, base.clone(), first).await.unwrap();
    let parent = CandidateRef { candidate_id: group_id(&first), index: 2 };
    // Use the files produced by the real renderer, including its duration and time map.
    let feedback = serde_json::from_value(json!({
        "candidate_id":parent.candidate_id, "index":2,
        "marks":[{"index":2,"seconds":0.1,"offset":2},{"index":1,"seconds":0.25,"offset":4}],
    })).unwrap();
    let context = precision::feedback::context(
        &dir, &base.branch, &base.session_id, &feedback, "保留上扬，参考 A。",
    ).unwrap();
    assert_eq!(context["target"]["patches"], patches(&first, 2));
    assert_eq!(context["target"]["pitch_order"], first["entries"][2]["pitch_order"]);
    assert_eq!(context["marks"][0]["audio_id"], first["entries"][2]["audio_id"]);
    assert_eq!(context["marks"][1]["audio_id"], first["entries"][1]["audio_id"]);
    assert_eq!(context["marks"][1]["in_selection"], true);
    let variants = json!([{"name":"C","pitches":[68,71]}]);
    let second = args(Some(parent), variants.clone());
    let mut invalid = second.clone();
    invalid.parent.as_mut().unwrap().index = 3;
    assert!(precision::create(&mut client, &dir, base.clone(), invalid).await.is_err());
    let mut wrong = second.clone();
    wrong.range.end_beat = 8.;
    assert!(precision::create(&mut client, &dir, base.clone(), wrong).await.is_err());
    assert_eq!(client.get_project_state().await.unwrap().project_version, Some(base.clone().into()));

    let edit = client.execute_command(&Command::SetProjectMeta { name: "Unrelated".into() }).await.unwrap();
    let current: ProjectVersion = edit.project_version.unwrap().into();
    let child = precision::create(&mut client, &dir, current.clone(), second.clone()).await.unwrap();
    let child_id = group_id(&child);
    assert_eq!(child["parent"], json!(parent));
    assert_eq!(child["parent_name"], "B");
    assert_eq!(child["entries"][0]["name"], "B");
    assert_eq!(patches(&child, 0), patches(&first, 2));
    assert_eq!(child["entries"][0]["pitch_order"], json!([selection.note_ids[1], selection.note_ids[0]]));
    assert_eq!(child["range"], json!(selection.range));
    // B inverted the two simultaneous notes. The first input pitch now belongs to note 2.
    assert_eq!([pitch(&child, 1, 0), pitch(&child, 1, 1)], [71, 68]);
    let other_parent = CandidateRef { index: 1, ..parent };
    let other = precision::create(&mut client, &dir, current.clone(),
        args(Some(other_parent), variants)).await.unwrap();
    assert_eq!(other["entries"][0]["reused"], false);
    assert_eq!(other["entries"][1]["reused"], false);
    let child_ref = CandidateRef { candidate_id: child_id, index: 1 };
    let third = precision::create(&mut client, &dir, current.clone(), args(Some(child_ref), json!([
        {"name":"D","transform":{"type":"stretch","factor":0.5}}
    ]))).await.unwrap();
    let third_id = group_id(&third);
    let read = precision::read_candidates(&dir, "main", ReadNoteCandidates { candidate_id: third_id.to_string() }).unwrap();
    assert_eq!(read["parent"], json!(child_ref));
    assert_eq!(read["parent_name"], "C");
    assert_eq!(read["entries"][0]["mix"], mix);
    assert_eq!(read["entries"][1]["mix"], mix);
    assert_eq!([pitch(&third, 1, 0), pitch(&third, 1, 1)], [71, 68]);
    assert_eq!(patches(&third, 1)[0]["duration_beats"], 0.875);
    let before = client.get_project_state().await.unwrap();
    assert_eq!(before.project_version, Some(current.clone().into()));
    assert_eq!(before.state, edit.state);

    // The demo workspace does not autosave. Reopen the same saved source commit.
    client.save_project(humhum_schema::SaveProjectArgs::default()).await.unwrap();
    client.flush_project_saves().await.unwrap();
    client.close_project().await.unwrap();
    let reopened = client.load_project(&project).await.unwrap();
    let active: ProjectVersion = reopened.project_version.unwrap().into();
    assert_eq!(active.head_commit, current.head_commit);
    assert_ne!(active.session_id, current.session_id);
    assert!(precision::create(&mut client, &dir, active.clone(), second).await.is_err());
    let parts = |i| vec![(i, selection.note_ids.clone())];
    assert!(precision::adopt(&mut client, &dir, active.clone(), third_id, parts(1), false).await.is_err());
    let rebuilt = precision::rebuild(&mut client, &dir, active.clone(), third_id).await.unwrap();
    let id = group_id(&rebuilt);
    assert_eq!(rebuilt["parent"], json!(child_ref));
    assert_eq!(patches(&rebuilt, 0), patches(&third, 0));
    assert_eq!(patches(&rebuilt, 1), patches(&third, 1));
    let done = precision::adopt(&mut client, &dir, active.clone(), id, parts(1), false).await.unwrap();
    assert_eq!(done["version"]["sequence"], active.sequence + 1);
    let final_state = client.get_project_state().await.unwrap();
    assert_eq!(final_state.state.tracks[0].mixer, keys.mixer);
    assert_eq!(final_state.state.name, "Unrelated");
    let (_, clip) = humhum_state::precision::clip(&final_state.state, &selection).unwrap();
    for (id, pitch) in selection.note_ids.iter().zip([71, 68]) {
        let note = clip.notes.iter().find(|n| n.id == *id).unwrap();
        assert_eq!(note.pitch, pitch);
        assert_eq!(note.duration_beats, 0.875);
    }
    let changed: ProjectVersion = final_state.project_version.unwrap().into();
    let next = args(Some(CandidateRef { candidate_id: id, index: 1 }),
        json!([{"name":"E","transform":{"type":"transpose","semitones":1}}]));
    assert!(precision::create(&mut client, &dir, changed, next).await.is_err());
    client.desktop_undo().await.unwrap();
    let undone = client.get_project_state().await.unwrap();
    assert_eq!(undone.state, reopened.state);
    let version = undone.project_version.unwrap().into();
    precision::adopt(&mut client, &dir, version, id, parts(0), false).await.unwrap();
    let kept = client.get_project_state().await.unwrap();
    let (_, clip) = humhum_state::precision::clip(&kept.state, &selection).unwrap();
    let note = clip.notes.iter().find(|n| n.id == selection.note_ids[0]).unwrap();
    assert_eq!((note.pitch, note.duration_beats), (71, 1.75));
    daemon.shutdown().await;
}

#[tokio::test]
async fn desktop_stale_read_modes_and_approval() {
    let temp = tempfile::tempdir().unwrap();
    let settings = humhum_schema::ResourcePaths {
        project_directory: Some(temp.path().join("projects").display().to_string()),
        ..Default::default()
    };
    fs::write(
        temp.path().join("paths.json"),
        serde_json::to_vec(&settings).unwrap(),
    )
    .unwrap();
    let daemon = humhum_daemon::start_server(humhum_daemon::DaemonConfig {
        addr: "127.0.0.1:0".into(),
        headless: true,
        config_dir: Some(temp.path().into()),
        preset: humhum_daemon::ProjectPreset::Demo,
        ..Default::default()
    })
    .await
    .unwrap();
    let mut manual = HumhumClient::connect(&daemon.bound_addr.to_string())
        .await
        .unwrap();
    let agent = HumhumClient::connect(&daemon.bound_addr.to_string())
        .await
        .unwrap();
    let settings = AgentSettings {
        search: None,
        search_keys: Default::default(),
        network: Default::default(),
        chat: None,
        native_listen: false,
        listen: None,
        speech: None,
        music: None,
        decision: None,
        live_media: false,
        prompt_script: String::new(),
    };
    let (signal, mut notices) = mpsc::unbounded_channel();
    let deliver = |e: Value| {
        if e["event"]["kind"] == "approval" || e["event"]["kind"] == "proposal_preview" {
            signal.send(e).unwrap()
        }
    };
    let events = RunEvents {
        deliver: &deliver,
        id: Uuid::new_v4(),
        user_notes:temp.path().into(),
        cache: temp.path().into(),
        sequence: Default::default(),
    };
    let mut run = tools::ToolRun {
        parent: None,
        events: &events,
        mode: ApprovalMode::Full,
        settings: &settings,
        client: agent,
        request_id: 7,
        render_directory: None,
        listen_transfer: Default::default(),
        storage: temp.path(),
        attachment_directory: temp.path(),
        attachments: &[],
        automatic: false,
    };
    let (tx, mut rx) = mpsc::channel(4);
    let before = manual.get_project_state().await.unwrap();
    let binding = before.project_version.unwrap();
    let t = &before.state.tracks[0];
    let clip = &t.clips[0];
    let make = json!({"track_id":t.id,"clip_id":clip.id,
        "range":{"start_beat":clip.start_beat,"end_beat":clip.start_beat+clip.duration_beats},
        "variants":[{"name":"motif","transform":{"type":"motif","seed":29,"low":24,"high":100,"radius":3}}]});
    let mut first = Value::Null;
    for id in ["direct-candidate", "script-call:second-candidate"] {
        let outcome = tools::handle(
            &run,
            "create_note_candidates",
            make.clone(),
            id.into(),
            &binding,
            &mut rx,
        )
        .await
        .unwrap();
        assert_eq!(outcome["complete"], true, "{outcome}");
        let key = outcome["candidate_id"].as_str().unwrap();
        let key = if first.is_null() { &key[..8] } else { key };
        let read = tools::handle(
            &run,
            "read_note_candidates",
            json!({"candidate_id":key}),
            format!("{id}-lookup"),
            &binding,
            &mut rx,
        ).await.unwrap();
        assert_eq!(read["candidate_id"], outcome["candidate_id"]);
        assert_eq!(read["entries"][1]["patches"], outcome["entries"][1]["patches"]);
        let patches = serde_json::from_value(read["entries"][1]["patches"].clone()).unwrap();
        let cmd = humhum_schema::Command::PatchNotes { track_id: t.id, clip_id: clip.id, patches };
        assert!(run.client.note_reads.validate(
            &[cmd], &binding.clone().into(), &Default::default(),
        ).is_err());
        let mut entries = outcome["entries"].clone();
        for e in entries.as_array_mut().unwrap() {
            assert_eq!(e["reused"], !first.is_null());
            e.as_object_mut().unwrap().remove("reused");
        }
        if first.is_null() {
            first = entries
        } else {
            assert_eq!(first, entries);
        }
    }
    // A reference from the earlier comparison has a different monitoring mix.
    // It must not be reused even though the commit, range and note IDs match.
    let mut mixed = make;
    mixed["variants"][0]["mix"] = json!([{"track_id": t.id, "gain_delta_db": -9.0}]);
    let preview = tools::handle(
        &run,
        "create_note_candidates",
        mixed,
        "mixed-preview".into(),
        &binding,
        &mut rx,
    ).await.unwrap();
    assert_eq!(preview["complete"], true, "{preview}");
    assert_eq!(preview["shared_mix"], true);
    assert_eq!(preview["entries"][0]["reused"], false);
    assert_ne!(preview["entries"][0]["audio_id"], first[0]["audio_id"]);
    assert_eq!(preview["entries"][1]["audition_only"], false);
    assert_eq!(preview["entries"][1]["patches"], first[1]["patches"]);
    // Even full access cannot turn a quoted preview into a direct edit.
    let parent = humhum_schema::precision::CandidateRef {
        candidate_id: serde_json::from_value(preview["candidate_id"].clone()).unwrap(),
        index: 1,
    };
    run.parent = Some(&parent);
    let mut refine = json!({
        "track_id": t.id, "clip_id": clip.id,
        "range": {"start_beat": clip.start_beat, "end_beat": clip.start_beat + clip.duration_beats},
        "variants": [{"name":"higher","transform":{"type":"transpose","semitones":1}}]
    });
    let next = tools::handle(&run, "create_note_candidates", refine.clone(),
        "script-call:refine".into(), &binding, &mut rx).await.unwrap();
    assert_eq!(next["parent_name"], "motif", "{next}");
    assert_eq!(next["entries"][0]["patches"], preview["entries"][1]["patches"]);
    refine["parent"] = json!({"candidate_id":parent.candidate_id,"index":0});
    let switched = tools::handle(&run, "create_note_candidates", refine,
        "wrong-parent".into(), &binding, &mut rx).await.unwrap();
    assert!(switched["error"].is_string(), "{switched}");
    for tool in ["patch_notes", "apply_project_edits", "set_track_source"] {
        let blocked = tools::handle(&run, tool, json!({}), format!("feedback-{tool}"),
            &binding, &mut rx).await.unwrap();
        assert_eq!(blocked["error"], tools::PREVIEW_ONLY, "{blocked}");
    }
    run.parent = None;
    let unchanged = manual.get_project_state().await.unwrap();
    assert_eq!(unchanged.project_version.as_ref(), Some(&binding));
    assert_eq!(unchanged.state, before.state);
    for (i, id) in [
        "direct",
        "script-call:immediate",
        "script-call:draft",
        "approval",
    ]
    .iter()
    .enumerate()
    {
        let before = manual.get_project_state().await.unwrap();
        let binding = before.project_version.unwrap();
        let t = &before.state.tracks[0];
        let clip = &t.clips[0];
        let ids = json!({"track_id":t.id,"clip_id":clip.id});
        let read = tools::handle(
            &run,
            "get_clip",
            ids.clone(),
            format!("read-{i}"),
            &binding,
            &mut rx,
        )
        .await
        .unwrap();
        let n = &read["notes"][0];
        assert!(n["id"].is_string(), "{read}");
        let mut args = ids;
        args["patches"] = json!([{"note_id":n["id"],"pitch":90}]);
        let input = if i < 2 {
            args.clone()
        } else {
            json!({"summary":"single pitch","steps":[{"tool":"patch_notes","args":args}]})
        };
        let tool = if i < 2 {
            "patch_notes"
        } else {
            "apply_project_edits"
        };
        args["type"] = json!("patch_notes");
        args["patches"][0]["pitch"] = json!(80 + i);
        let command = humhum_schema::Command::PatchNotes {
            track_id: t.id,
            clip_id: clip.id,
            patches: serde_json::from_value(args["patches"].clone()).unwrap(),
        };
        if i == 3 {
            run.mode = ApprovalMode::Proposal;
        }
        let attempt = tools::handle(&run, tool, input, id.to_string(), &binding, &mut rx);
        let (written, result) = if i < 3 {
            (
                manual.execute_command(&command).await.unwrap(),
                attempt.await.unwrap(),
            )
        } else {
            let approve = async {
                let e = notices.recv().await.unwrap();
                assert_eq!(e["event"]["review"]["notes"]["pitch"], 1);
                assert!(!e["event"]["diffs"][0]["summary"].as_str().unwrap().contains("音高 1"));
                let changed = manual.execute_command(&command).await.unwrap();
                tx.send(Control::Decision {
                    approval_id: 7,
                    allowed: true,
                    selection: None,
                })
                .await
                .unwrap();
                changed
            };
            let (changed, r) = tokio::time::timeout(std::time::Duration::from_secs(12), async {
                tokio::join!(approve, attempt)
            })
            .await
            .unwrap();
            (changed, r.unwrap())
        };
        assert!(result["error"].is_string(), "{result}");
        if i == 3 {
            assert_eq!(result["stale"], true, "{result}");
        }
        let now = manual.get_project_state().await.unwrap();
        assert_eq!(now.project_version, written.project_version);
        assert_eq!(now.state, written.state);
    }

    // Re-selecting a group must review the same batch as its audition, even if an
    // earlier (larger) candidate is still cached and could otherwise be committed.
    let project = manual.get_project_state().await.unwrap();
    let version = project.project_version.unwrap();
    let track = &project.state.tracks[0];
    let clip = &track.clips[0];
    let ids = json!({"track_id": track.id, "clip_id": clip.id});
    let read = tools::handle(&run, "get_clip", ids.clone(), "read-groups".into(), &version, &mut rx)
        .await.unwrap();
    let group = |index: usize| {
        let mut args = ids.clone();
        args["patches"] = json!([{"note_id": read["notes"][index]["id"], "pitch": 95 + index}]);
        json!({"summary":format!("note {index}"), "steps":[{"tool":"patch_notes","args":args}]})
    };
    let input = json!({"summary":"two notes", "groups":[group(0),group(1)],
        "audition_range":{"start_beat":clip.start_beat, "end_beat":clip.start_beat+1.0}});
    run.render_directory = Some(temp.path());
    let attempt = tools::handle(&run, "apply_project_edits", input, "groups".into(), &version, &mut rx);
    let decide = async {
        let approval = notices.recv().await.unwrap();
        assert_eq!(approval["event"]["review"]["notes"]["pitch"], 2);
        let _loading = notices.recv().await.unwrap();
        let first = notices.recv().await.unwrap();
        assert!(first["event"]["comparison"]["b"].is_object(), "{first}");
        tx.send(Control::PreviewProposal { approval_id: 7, selection: vec![1], regenerate: None }).await.unwrap();
        let subset = notices.recv().await.unwrap();
        assert_eq!(subset["event"]["selection"], json!([1]));
        assert_eq!(subset["event"]["review"]["notes"]["pitch"], 1);
        assert_eq!(subset["event"]["diffs"].as_array().unwrap().len(), 1);
        let second = notices.recv().await.unwrap();
        assert!(second["event"]["comparison"]["b"].is_object(), "{second}");
        for selection in [vec![0, 1], vec![1]] {
            tx.send(Control::Decision { approval_id: 7, allowed: true, selection: Some(selection.clone()) }).await.unwrap();
            if selection.len() == 2 {
                let rejected = notices.recv().await.unwrap();
                assert!(rejected["event"]["error"].is_string());
            }
        }
    };
    tokio::time::timeout(std::time::Duration::from_secs(30), async {
        let submit = async {
            let result = attempt.await.unwrap();
            assert!(result.get("error").is_none(), "{result}");
        };
        tokio::join!(decide, submit);
    }).await.unwrap();
    let updated = manual.get_project_state().await.unwrap();
    let read_after = tools::handle(&run, "get_clip", ids, "read-after".into(),
        &updated.project_version.unwrap(), &mut rx).await.unwrap();
    // Notes at the same onset can reorder when the pitch changes.
    let notes = read_after["notes"].as_array().unwrap();
    for (index, original) in read["notes"].as_array().unwrap().iter().enumerate() {
        let current = notes.iter().find(|n| n["id"] == original["id"]).unwrap();
        let expected = if index == 1 { json!(96) } else { original["pitch"].clone() };
        assert_eq!(current["pitch"], expected, "unexpected pitch for note {index}");
    }
    daemon.shutdown().await;
}
