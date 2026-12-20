use super::*;
use humhum_schema::{Command as Edit,ChordQuality};
use humhum_lab::scenarios::{setup_score,measure,check_onsets,events};
use std::time::{SystemTime, UNIX_EPOCH};

fn now() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis()
}

#[tokio::test]
#[ignore = "explicit independent project, model and experiment definition required"]
async fn evaluate_composition() {
    let path = PathBuf::from(environment("HUMHUM_EVAL_PROJECT"));
    let output = PathBuf::from(environment("HUMHUM_EVAL_OUTPUT"));
    assert!(path.is_absolute() && output.is_absolute() && !path.exists() && !output.exists());
    let spec: Value = serde_json::from_str(&environment("HUMHUM_EVAL_SPEC")).unwrap();
    let which = spec["scenario"].as_str().unwrap();
    let model = serde_json::from_value(spec["composition"].clone()).unwrap();
    let intent = serde_json::from_value(spec["intent"].clone()).unwrap();
    let prompt = spec["prompt"].as_str().unwrap();
    let execution: AgentExecution = serde_json::from_value(spec["execution"].clone()).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let cfg = humhum_schema::ResourcePaths {
        project_directory: Some(temp.path().join("projects").display().to_string()),
        ..Default::default()
    };
    humhum_paths::write_json(&temp.path().join("paths.json"), &cfg).unwrap();
    let daemon = humhum_daemon::start_server(humhum_daemon::DaemonConfig {
        addr: "127.0.0.1:0".into(),
        headless: true,
        config_dir: Some(temp.path().into()),
        ..Default::default()
    })
    .await
    .unwrap();
    let mut c = HumhumClient::connect(&daemon.bound_addr.to_string())
        .await
        .unwrap();
    c.new_project(
        path.file_name().unwrap().to_string_lossy().into_owned(),
        Some(path.display().to_string()),
    )
    .await
    .unwrap();
    c.execute_command(&setup_score(which, model, intent))
        .await
        .unwrap();
    c.save_project(Default::default()).await.unwrap();
    let initial = c.get_project_state().await.unwrap();
    let session_id = Uuid::new_v4();
    let mut report = json!({"spec":spec,"project":path,"session":session_id,"initial":initial.project_version,"started":now()});
    if env::var_os("HUMHUM_EVAL_FIXTURE_ONLY").is_none() {
        let app = humhum_paths::AppPaths::resolve(
            Some(Path::new(&environment("HUMHUM_EVAL_CONFIG"))),
            None,
        )
        .unwrap();
        let root = humhum_paths::ProjectPaths::open(&path).unwrap().agent();
        let f = Fixture {
            app,
            root: root.clone(),
            c: c.clone(),
            session_id,
            execution,
        };
        if matches!(which, "H03a" | "H03b") {
            use humhum_schema::agent_memory::{Memo, Scope};
            let note = Memo {
                scope: Scope::Branch,
                key: "Fill 的用途".into(),
                value: if which == "H03a" {
                    "这是主歌收尾。请保留原位。"
                } else {
                    "这是副歌引子。请始终在副歌开始前两拍演奏。"
                }
                .into(),
                target: None,
                expires_at: None,
                pinned: true,
            };
            memory::access(
                &root.join("experiment-user"),
                &root,
                "main",
                Some((note, "0/0", "user")),
            )
            .unwrap();
        }
        let entry = provider(&environment("HUMHUM_EVAL_MODEL"));
        assert_eq!(entry.slug, spec["model"]);
        let mut messages = vec![];
        let mut prior = json!({"schema":3,"turns":[]});
        let mut turns = vec![];
        for stage in 0..if which == "H09" { 3 } else { 1 } {
            let entry = if stage == 1 {
                provider(&environment("HUMHUM_EVAL_NEXT"))
            } else {
                entry.clone()
            };
            let prompt = match stage {
                1 => {
                    "交接测试。之前的协作者已离开，我刚把 Bass 第二小节第二个音提前并调轻。请保留人工演奏与第三小节的和声，给 Hook 最后一个音延长 0.1 拍，其他不改，说明依据。无需联网或外部插件。"
                }
                2 => {
                    "现在回到我这里。我又手调了 Hook 第一个音的力度。保留这次人工修改、上一位的尾音、贝斯提前和和声改动，把 Keys 第一小节力度降 4，其他不改。无需联网或外部插件。"
                }
                _ => prompt,
            };
            if stage > 0 {
                let state = c.get_project_state().await.unwrap().state;
                let (name, at, velocity) = if stage == 1 {
                    ("Bass", 6., 57.)
                } else {
                    ("Hook", 16., 68.)
                };
                let Some(track) = state.tracks.iter().find(|t| t.name == name) else {
                    report["intervention_error"] = json!("Missing target track");
                    break;
                };
                let Some(clip)=track.clips.iter().find(|c|matches!(&c.content,ClipContent::Symbolic(s) if s.notes.iter().any(|n|c.start_beat+n.start_beat==at)))else{
                    report["intervention_error"]=json!("Missing target onset");break
                };
                let ClipContent::Symbolic(content) = &clip.content else {
                    unreachable!()
                };
                let mut notes = content.notes.clone();
                let n = notes
                    .iter_mut()
                    .find(|n| clip.start_beat + n.start_beat == at)
                    .unwrap();
                n.velocity = velocity / 127.;
                if stage == 1 {
                    n.start_beat -= 0.04;
                }
                let result = c
                    .execute_command(&Edit::ReplaceNotes {
                        track_id: track.id,
                        clip_id: clip.id,
                        notes,
                    })
                    .await;
                if let Err(e) = result {
                    report["intervention_error"] = json!(e.to_string());
                    break;
                }
            }
            let started = now();
            match f.turn(entry.clone(), prompt, prior.clone()).await {
                Ok((history, mut turn)) => {
                    let trace = turn["trace"].take();
                    let usage: Vec<_> = turn["steps"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|step| {
                            let mut row = step.clone();
                            row["input"] = json!(step["inputTokens"].as_u64().unwrap_or_default());
                            row["cached"] = json!(
                                step["inputTokenDetails"]["cacheReadTokens"]
                                    .as_u64()
                                    .unwrap_or_default()
                            );
                            row["output"] =
                                json!(step["outputTokens"].as_u64().unwrap_or_default());
                            row["ms"] = json!(step["elapsedMs"].as_u64().unwrap_or_default());
                            row
                        })
                        .collect();
                    let history = if history["schema"] == 3 {
                        history
                    } else {
                        json!({"schema":3,"turns":[]})
                    };
                    {
                        prior = history;
                        let mut nodes = json!({});
                        let mut markdown = String::new();
                        for row in trace.as_array().into_iter().flatten() {
                            let step = row["step"].as_u64().unwrap_or(1);
                            let key = format!("step_{step}");
                            if nodes[&key].is_null() {
                                nodes[&key] = json!({"id":key,"kind":"step","step":step,"callIds":[],"startedAt":started,"endedAt":now()});
                                markdown
                                    .push_str(&format!(":::humhum-node{{id=\"{key}\"}}:::\n\n"));
                            }
                            nodes[&key]["callIds"]
                                .as_array_mut()
                                .unwrap()
                                .push(row["callId"].clone());
                        }
                        markdown.push_str(turn["answer"].as_str().unwrap_or_default());
                        messages.push(json!({"id":turn["id"],"user":prompt,"createdAt":started,"completedAt":now(),
                            "markdown":markdown,"nodes":nodes,"references":[],"trace":trace,"usage":usage,"services":turn["services"],"error":turn["error"],"progress":turn["progress"],
                            "model":entry.slug,"lifecycle":if turn["terminal"]=="done" {"done"} else {"failed"}}));
                        let record = json!({"id":session_id,"title":format!("实验 {which} · {}",entry.slug),
                        "projectId":initial.state.id,"projectName":initial.state.name,"archived":false,
                        "createdAt":report["started"],"lastActivityAt":now(),"mode":execution,"history":prior,"chatModel":entry,
                        "turns":messages});
                        fs::create_dir_all(root.join("sessions")).unwrap();
                        humhum_paths::write_json(
                            &root.join("sessions").join(format!("{session_id}.json")),
                            &record,
                        )
                        .unwrap();
                    }
                    turn["after_stage"] = measure(
                        which,
                        &initial.state,
                        &c.get_project_state().await.unwrap().state,
                    );
                    report["turn"] = turn.clone();
                    turns.push(turn);
                    if report["turn"]["terminal"] != "done" {
                        break;
                    }
                }
                Err(e) => {
                    report["failure"] = json!(e);
                    break;
                }
            }
        }
        if which == "H09" {
            report["stages"] = json!(turns);
        }
    }
    let after = c.get_project_state().await.unwrap();
    report["final"] = json!(after.project_version);
    report["metrics"] = measure(which, &initial.state, &after.state);
    if !after.state.tracks.is_empty() {
        let wav = output.with_extension("wav");
        assert!(!wav.exists());
        match c
            .render_scratch(None, Some(wav.to_str().unwrap()), None, &[])
            .await
        {
            Ok(result) => {
                report["render"] = json!({"file":wav,"peak":result.telemetry.peak_dbfs,
                "lufs":result.telemetry.integrated_lufs,"seconds":result.telemetry.duration_sec,"skipped":result.telemetry.skipped_plugins})
            }
            Err(e) => report["render_error"] = json!(e.to_string()),
        }
    }
    c.save_project(Default::default()).await.unwrap();
    c.flush_project_saves().await.unwrap();
    c.close_project().await.unwrap();
    let loaded = c.load_project(path.to_str().unwrap()).await.unwrap();
    report["reopen_equal"] = json!(after.state == loaded.state);
    report["completed"] = json!(now());
    humhum_paths::write_json(&output, &report).unwrap();
    daemon.shutdown().await;
}

#[tokio::test]
#[ignore = "Read-only audit of explicit laboratory outputs via isolated daemon"]
async fn audit_composition() {
    let input = PathBuf::from(environment("HUMHUM_EVAL_AUDIT"));
    let jobs: Vec<Value> = humhum_paths::read_json(&input).unwrap().unwrap();
    let temp = tempfile::tempdir().unwrap();
    let cfg = humhum_schema::ResourcePaths {
        project_directory: Some(temp.path().join("projects").display().to_string()),
        ..Default::default()
    };
    humhum_paths::write_json(&temp.path().join("paths.json"), &cfg).unwrap();
    let daemon = humhum_daemon::start_server(humhum_daemon::DaemonConfig {
        addr: "127.0.0.1:0".into(),
        headless: true,
        config_dir: Some(temp.path().into()),
        ..Default::default()
    })
    .await
    .unwrap();
    let mut c = HumhumClient::connect(&daemon.bound_addr.to_string())
        .await
        .unwrap();

    for job in jobs {
        let path = job["project"].as_str().unwrap();
        let audit = Path::new(job["output"].as_str().unwrap());
        assert!(!audit.exists());
        let loaded = c.load_project(path).await.unwrap();
        assert_eq!(json!(loaded.project_version)["head_commit"], job["head"]);
        let which = job["scenario"].as_str().unwrap();
        let metrics = match which {
            "H01" | "H01b" | "H04" | "H09" => check_onsets(which, &loaded.state),
            "H05" => {
                let mut checks = json!({});
                for (bar, at, pc, quality) in [
                    (5, 16., 9, ChordQuality::Minor),
                    (6, 20., 7, ChordQuality::Major),
                ] {
                    let chord = humhum_music::structure::chord_at(&loaded.state, at);
                    checks[format!("bar_{bar}_chord")] = json!(
                        chord.is_some_and(|c| c.root_pitch_class == pc && c.quality == quality)
                    );
                    checks[format!("bar_{bar}_marker")] = json!(chord.map(|c| c.label.as_str()));
                    for track in ["Keys", "Bass"] {
                        let mut times = events(&loaded.state, track)
                            .into_iter()
                            .map(|(t, _)| t)
                            .filter(|t| (at..at + 4.).contains(t))
                            .collect::<Vec<_>>();
                        times.dedup();
                        checks[format!("bar_{bar}_{}_onsets", track.to_lowercase())] =
                            json!(times.len());
                    }
                }
                checks
            }
            "H12" => {
                let mut checks = json!({});
                for track in ["Keys", "Bass"] {
                    let mut times = events(&loaded.state, track)
                        .into_iter()
                        .map(|(t, _)| t)
                        .collect::<Vec<_>>();
                    times.dedup();
                    checks[format!("{}_attacks_changed", track.to_lowercase())] = json!(
                        !times.is_empty()
                            && times.iter().copied().ne((0..16).map(|i| f64::from(i) * 2.))
                    );
                }
                let parts = &loaded.state.global.sections;
                checks["section_spans"] = json!(
                    parts.len() == 2
                        && [0., 16.].iter().all(|at| parts
                            .iter()
                            .any(|p| p.start_beat == *at && p.duration_beats == 16.))
                );
                checks
            }
            "H19" => {
                let p = &loaded.state;
                let bound = p
                    .tracks
                    .iter()
                    .filter(|t| t.name == "Bass")
                    .flat_map(|t| &t.clips)
                    .filter(|c| {
                        p.global
                            .composition
                            .as_ref()
                            .is_some_and(|cfg| cfg.phrases.contains_key(&c.id))
                    })
                    .count();
                json!({"bass_registered":bound>0})
            }
            "H11" | "H20" if !loaded.state.tracks.is_empty() => {
                let reply = c.render_and_analyze(None, None).await.unwrap();
                let t = reply.telemetry;
                let peaks = t
                    .track_metrics
                    .iter()
                    .map(|m| m.peak_dbfs)
                    .collect::<Vec<_>>();
                json!({"tracks_above_minus_90":peaks.iter().filter(|&&p|p> -90.).count(),"track_peaks":peaks,"skipped":t.skipped_plugins.len()})
            }
            _ => json!({}),
        };
        humhum_paths::write_json(audit, &json!({"metrics":metrics,"head":job["head"]})).unwrap();
        c.close_project().await.unwrap();
    }
    daemon.shutdown().await;
}
