//! One isolated, headless process per dispatched stage. No desktop instance or audio device.
use super::{trial::TrialHost, *};
use humhum_lab::{Result, err, now, workspace as ws, worktree::Base};
use humhum_paths::{AppPaths, ProjectPaths, read_json, reject_link, write_json};
use humhum_schema::{
    history::{CreateCheckpointArgs, HistoryOperation},
    lab::*,
};
use std::{fs, io::Write};

#[derive(Serialize, Deserialize)]
pub(super) struct Job {
    pub root: PathBuf,
    pub config: PathBuf,
    pub study: Study,
    pub trial: Trial,
    pub stage: Stage,
}
#[derive(Serialize, Deserialize)]
pub(super) struct Outcome {
    pub head: String,
    pub data: Value,
    pub error: Option<String>,
}

pub(crate) fn main() {
    let run = || -> Result<Outcome> {
        #[cfg(windows)]
        std::mem::forget(confine_children()?);
        let job: Job = serde_json::from_reader(std::io::stdin().lock()).map_err(err)?;
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_stack_size(16 * 1024 * 1024)
            .enable_all()
            .build()
            .map_err(err)?
            .block_on(execute(job))
    };
    // The host bridge has deeply nested futures in unoptimized builds. A dedicated stack
    // also keeps the UI process stack independent of script and plug-in initialization.
    let out = std::thread::Builder::new()
        .stack_size(32 * 1024 * 1024)
        .spawn(run)
        .map_err(err)
        .and_then(|t| t.join().map_err(|_| "实验线程异常退出".to_owned()))
        .and_then(|r| r);
    let _ = serde_json::to_writer(std::io::stdout().lock(), &out);
}
async fn execute(job: Job) -> Result<Outcome> {
    let app = AppPaths::resolve(Some(&job.config), None).map_err(err)?;
    let temp = tempfile::tempdir().map_err(err)?;
    let mut resources = read_json::<humhum_schema::ResourcePaths>(&app.data.join("paths.json"))
        .map_err(err)?
        .unwrap_or_default();
    resources.project_directory = Some(temp.path().join("projects").display().to_string());
    write_json(&temp.path().join("paths.json"), &resources).map_err(err)?;
    let cache = app.cache().join("vst3.json");
    if cache.is_file() {
        fs::create_dir_all(temp.path().join("cache")).map_err(err)?;
        fs::copy(cache, temp.path().join("cache/vst3.json")).map_err(err)?;
    }
    let daemon = humhum_daemon::start_server(humhum_daemon::DaemonConfig {
        addr: "127.0.0.1:0".into(),
        headless: true,
        config_dir: Some(temp.path().into()),
        app_root: Some(app.install.clone()),
        ..Default::default()
    })
    .await
    .map_err(err)?;
    let result = async {
        let mut client = HumhumClient::connect(&daemon.bound_addr.to_string())
            .await
            .map_err(err)?;
        let path = ws::trial_directory(&job.root,&job.trial)?;
        client
            .load_project(path.to_str().ok_or("工程路径无效")?)
            .await
            .map_err(err)?;
        let result = stage(&job, &app, &path, &mut client).await;
        client.flush_project_saves().await.map_err(err)?;
        client.close_project().await.map_err(err)?;
        result
    }
    .await;
    daemon.shutdown().await;
    result
}
async fn stage(job: &Job, app: &AppPaths, path: &Path, c: &mut HumhumClient) -> Result<Outcome> {
    let t = &job.trial;
    let before = c.get_project_state().await.map_err(err)?;
    let v = before.project_version.ok_or("无法读取实验版本")?;
    if v.head_commit != t.head {
        return Err("起始版本已改变，请先核对人工修改".into());
    }
    let cfg = before
        .state
        .global
        .composition
        .as_ref()
        .ok_or("找不到实验组织方式")?;
    if cfg.model != t.condition.route || cfg.intent != t.condition.intent {
        return Err("工程组织方式或意图策略已改变".into());
    }
    let base = ws::baseline(&job.root, &job.study)?;
    let dir = ws::report(&job.root, t.id)?;
    let mut data = json!({"started":now(),"before":t.head});
    let mut failure = None;
    match &job.stage {
        Stage::Checkpoint { name } => {
            c.project_history(
                &HistoryOperation::Checkpoint {
                    args: CreateCheckpointArgs {
                        name: name.clone(),
                        target: None,
                        persist: true,
                        description: Some(job.study.name.clone()),
                    },
                },
                Some(v),
            )
            .await
            .map_err(err)?;
            data["checkpoint"] = json!(name);
        }
        Stage::Render => {
            let file = dir.join(format!("{}.wav", t.stage));
            if file.try_exists().map_err(err)? {
                return Err("此阶段已有渲染，请复测以保留原记录".into());
            }
            let ids: Vec<_> = before.state.tracks.iter().map(|track| track.id).collect();
            let stems = dir.join(format!("{}-stems", t.stage));
            let target = file.to_str().ok_or("试听路径无效")?;
            let rendered = if ids.is_empty() {
                c.render_scratch(None, Some(target), None, &[])
                    .await
                    .map_err(err)?
            } else {
                fs::create_dir(&stems).map_err(err)?;
                let mut first = None;
                for (i, chunk) in ids.chunks(4).enumerate() {
                    let extra = dir.join(format!("{}-pass-{i}.wav", t.stage));
                    let dest = if i == 0 {
                        target
                    } else {
                        extra.to_str().ok_or("路径无效")?
                    };
                    let pass = c
                        .render_scratch(None, Some(dest), stems.to_str(), chunk)
                        .await
                        .map_err(err)?;
                    if i == 0 {
                        first = Some(pass)
                    } else {
                        fs::remove_file(&extra).map_err(err)?;
                    }
                }
                first.ok_or("未能渲染")?
            };
            data["audio_map"] = json!({"tempo":before.state.global.tempo_map,"meters":before.state.global.time_signatures,
                "tracks":before.state.tracks.iter().map(|track|json!({"id":track.id,"name":track.name})).collect::<Vec<_>>()});
            data["render"] = json!({"lufs":rendered.telemetry.integrated_lufs,"peak":rendered.telemetry.peak_dbfs,"seconds":rendered.telemetry.duration_sec,"skipped":rendered.telemetry.skipped_plugins,"ms":rendered.render_ms});
        }
        Stage::Verify {
            min_tracks,
            min_notes,
            preserve_expression,
        } => {
            let first = humhum_music::diff::performance(&base.state);
            let last = humhum_music::diff::performance(&before.state);
            let diff = humhum_music::diff::compare(&first, &last);
            let kept =
                diff.removed + diff.velocities + diff.expression + diff.onsets + diff.durations
                    == 0;
            data["checks"] = json!({"tracks":before.state.tracks.len()>=*min_tracks,"notes":last.len()>=*min_notes,
                "expression":if *preserve_expression&&!first.is_empty(){Some(kept)}else{None}});
            // Undo / redo is verified against a private in-memory copy, never the running project.
            let mut scratch = humhum_state::ProjectStore::load_from_dir(path).map_err(err)?;
            let initial = scratch
                .historical_state(&humhum_schema::history::HistoryTarget::Commit {
                    hash: t.initial.clone(),
                })
                .map_err(err)?;
            data["checks"]["history"] = json!(humhum_music::diff::performance(&initial.1) == first);
            if scratch.can_undo() {
                scratch.undo().map_err(err)?;
                scratch.redo().map_err(err)?;
                data["checks"]["undo"] = json!(
                    scratch.head_commit() == v.head_commit
                        && *scratch.current_state() == before.state
                );
            }
            let op = humhum_schema::dawproject::DawProjectOperation::VerifyExport;
            match c.daw_project_operation(&op, Some(v)).await {
                Ok(receipt) => {
                    data["checks"]["export"] = json!(receipt.report.issues.is_empty());
                    data["export"] = json!(receipt.report);
                }
                Err(e) => {
                    data["checks"]["export"] = json!(false);
                    data["export_error"] = json!(err(e));
                }
            }
            if let Some(which) = &job.study.scenario {
                data["scenario"] = humhum_lab::scenarios::measure(which, &initial.1, &before.state);
            }
        }
        Stage::Agent { prompt } | Stage::Script { source: prompt } => {
            let script = matches!(job.stage, Stage::Script { .. });
            let mut model = t.condition.model.clone();
            for s in job.study.stages.iter().take(t.stage) {
                if let Stage::Model { model: m } = s {
                    model = Some(m.clone());
                }
            }
            if !script && model.is_none() {
                return Err("未分配实验模型".into());
            }
            let root = ProjectPaths::open(path).map_err(err)?.agent();
            if root.try_exists().map_err(err)? {
                reject_link(&root).map_err(err)?;
            }
            let session = t.id;
            let sessions = root.join("sessions");
            fs::create_dir_all(&sessions).map_err(err)?;
            reject_link(&sessions).map_err(err)?;
            let file = sessions.join(format!("{session}.json"));
            if file.try_exists().map_err(err)? {
                reject_link(&file).map_err(err)?;
            }
            let mut record=read_json::<Value>(&file).map_err(err)?.unwrap_or_else(||json!({
                "id":session,"title":job.study.name,"projectId":before.state.id,"projectName":before.state.name,
                "archived":false,"createdAt":now(),"history":{"schema":3,"turns":[]},"turns":[]}));
            let execution = if script {
                AgentExecution::Script
            } else {
                t.condition.execution
            };
            let host = TrialHost {
                app: app.clone(),
                root,
                c: c.clone(),
                session_id: session,
                execution,
            };
            let observe = |event: &Value| {
                if !matches!(event["kind"].as_str(), Some("thinking_delta" | "reasoning")) {
                    let mut stream = std::io::stderr().lock();
                    if let Ok(line) = serde_json::to_string(event) {
                        let _ = writeln!(stream, "{line}");
                    }
                }
            };
            let (history, mut turn) = host
                .perform(
                    if script { None } else { model.clone() },
                    prompt,
                    record["history"].clone(),
                    false,
                    &observe,
                )
                .await?;
            if turn["terminal"] != "done" {
                failure = Some(
                    turn["error"]
                        .as_str()
                        .unwrap_or("模型没有正常结束")
                        .to_owned(),
                );
            }
            let trace = turn["trace"].take();
            let usage: Vec<_> = turn["steps"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|s| {
                    let mut row = s.clone();
                    row["input"] = s["inputTokens"].clone();
                    row["cached"] = s["inputTokenDetails"]["cacheReadTokens"].clone();
                    row["output"] = s["outputTokens"].clone();
                    row["ms"] = s["elapsedMs"].clone();
                    row
                })
                .collect();
            let mut nodes = json!({});
            let mut md = String::new();
            for event in trace.as_array().into_iter().flatten() {
                let step = event["step"].as_u64().unwrap_or(1);
                let key = format!("step_{step}");
                if nodes[&key].is_null() {
                    nodes[&key] = json!({"id":key,"kind":"step","step":step,"callIds":[],"startedAt":data["started"],"endedAt":now()});
                    md.push_str(&format!(":::humhum-node{{id=\"{key}\"}}:::\n\n"));
                }
                if let Some(ids) = nodes[&key]["callIds"].as_array_mut() {
                    ids.push(event["callId"].clone());
                }
            }
            md.push_str(turn["answer"].as_str().unwrap_or(""));
            record["turns"].as_array_mut().ok_or("实验会话损坏")?.push(json!({
                "id":turn["id"],"user":prompt,"createdAt":data["started"],"completedAt":now(),"markdown":md,
                "nodes":nodes,"trace":trace,"references":[],"usage":usage,"services":turn["services"],"model":turn["model"],
                "error":turn["error"],"progress":turn["progress"],"lifecycle":if failure.is_none(){"done"}else{"failed"}}));
            if history["schema"] == 3 {
                record["history"] = history;
            }
            record["lastActivityAt"] = json!(now());
            record["mode"] = json!(execution);
            record["chatModel"] = json!(model);
            write_json(&file, &record).map_err(err)?;
            data["turn"] = turn;
        }
        _ => return Err("该阶段应由桌面调度器处理".into()),
    }
    c.save_project(Default::default()).await.map_err(err)?;
    c.flush_project_saves().await.map_err(err)?;
    let after = c.get_project_state().await.map_err(err)?;
    let head = after.project_version.ok_or("缺少完成版本")?.head_commit;
    let loaded = Base::open(path, None)?;
    let equal = head == loaded.source.commit && *loaded.state == after.state;
    if head != t.head {
        data["changes"] = humhum_lab::comparison::transition(&before.state, &after.state);
    }
    data["reopen_equal"] = json!(equal);
    if !equal {
        failure = Some("重新读取后的工程与运行结果不一致".into());
    }
    data["head"] = json!(head);
    data["completed"] = json!(now());
    Ok(Outcome {
        head,
        data,
        error: failure,
    })
}

#[cfg(windows)]
fn confine_children() -> Result<std::os::windows::io::OwnedHandle> {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use windows_sys::Win32::System::{JobObjects::*, Threading::GetCurrentProcess};
    // Non-inheritable job handle: the OS also closes it after an abnormal worker exit.
    unsafe {
        let raw = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if raw.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let job = OwnedHandle::from_raw_handle(raw);
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if SetInformationJobObject(
            raw,
            JobObjectExtendedLimitInformation,
            (&raw const info).cast(),
            size_of_val(&info) as u32,
        ) == 0
            || AssignProcessToJobObject(raw, GetCurrentProcess()) == 0
        {
            return Err(std::io::Error::last_os_error().to_string());
        }
        // Keep the job alive for the process lifetime, including the final stdout flush.
        Ok(job)
    }
}
