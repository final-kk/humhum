use super::*;
use humhum_schema::SoundSource;
use std::process::Stdio;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
};
use worker::{Job, Outcome};
pub(super) struct Live {
    pub instance: Uuid,
    pub root: PathBuf,
    pub book: Workspace,
    pub active: HashMap<Uuid, [usize; 5]>,
    config: PathBuf,
    allowed: HashSet<Uuid>,
    requested: HashMap<Uuid, Status>,
    progress: HashMap<Uuid, Value>,
    fault: Option<String>,
    paused: bool,
    _lease: fs::File,
}
impl Live {
    pub fn open(root: PathBuf, config: PathBuf) -> Result<Self> {
        let mut book = ws::load(&root)?;
        let lease =
            humhum_paths::instance_lock(&safe_file(root.join("research/.owner"))?).map_err(err)?;
        let mut changed = false;
        for t in &mut book.trials {
            if t.status == Status::Running {
                t.status = Status::Interrupted;
                t.error = Some("上次运行意外结束，请检查保留的现场后独立复测".into());
                changed = true;
            }
        }
        if changed {
            ws::save(&root, &book)?
        }
        Ok(Self {
            instance: Uuid::new_v4(),
            root,
            book,
            config,
            allowed: HashSet::new(),
            requested: HashMap::new(),
            progress: HashMap::new(),
            fault: None,
            paused: false,
            active: HashMap::new(),
            _lease: lease,
        })
    }
    pub fn snapshot(&self) -> Result<Value> {
        Ok(
            json!({"instance":self.instance,"root":self.root,"book":self.book,"queuePaused":self.paused,"running":self.active.len(),"progress":self.progress,"requested":self.requested,"fault":self.fault,"votes":files(&self.root,"evaluations")?,"reports":files(&self.root,"reports")?,"notes":files(&self.root,"observations")?,"build":BUILD}),
        )
    }
    pub fn control(
        &mut self,
        command: &str,
        id: Option<Uuid>,
        group: Option<Uuid>,
        comment: Option<String>,
    ) -> Result<()> {
        if let Some(error) = &self.fault {
            return Err(error.clone());
        }
        match command {
            "hold" => self.paused = true,
            "continue" => self.paused = false,
            "start" => {
                let group = group.ok_or("请选择实验组")?;
                ws::group(&self.book, group)?;
                self.allowed.extend(
                    self.book
                        .trials
                        .iter()
                        .filter(|t| t.group == group && t.status == Status::Queued)
                        .map(|t| t.id),
                );
            }
            "retry" => {
                ws::retry(&self.root, &mut self.book, id.ok_or("请选择实验")?, BUILD)?;
            }
            _ => {
                let id = id.ok_or("请选择实验")?;
                let t = self
                    .book
                    .trials
                    .iter_mut()
                    .find(|t| t.id == id)
                    .ok_or("找不到实验")?;
                if t.status.terminal() {
                    return Err("历史结果只读，请创建独立复测".into());
                }
                match command {
                    "stop" | "pause" => {
                        let target = if command == "stop" {
                            Status::Stopped
                        } else {
                            Status::Paused
                        };
                        if self.active.contains_key(&id) {
                            self.requested.insert(id, target);
                        } else if target == Status::Stopped || t.status == Status::Queued {
                            t.status = target;
                            self.allowed.remove(&id);
                        }
                    }
                    "resume" if !self.active.contains_key(&id) => {
                        let project = ws::trial_directory(&self.root,t)?;
                        let _lease =
                            humhum_paths::instance_lock(&safe_file(project.join(".lab-owner"))?)
                                .map_err(|_| "请先保存并关闭正在编辑的实验工程")?;
                        let actual = Base::open(&project, None)?;
                        if actual.source.commit != t.head
                            && !matches!(t.status, Status::Paused | Status::Manual | Status::Review)
                        {
                            return Err("等待中的工程已被编辑。请先暂停并确认人工修改".into());
                        }
                        if t.status == Status::Review
                            && comment.as_deref().is_none_or(|s| s.trim().is_empty())
                        {
                            return Err("请填写本阶段评价".into());
                        }
                        if matches!(t.status, Status::Manual | Status::Review | Status::Paused) {
                            let row = json!({"before":t.head,"head":actual.source.commit,"at":now(),"comment":comment,"action":t.status});
                            if t.status == Status::Paused {
                                append(
                                    &self.root,
                                    "observations",
                                    json!({"group":t.group,"trial":id,"observation":row}),
                                )?;
                            } else {
                                let dir = ws::report(&self.root, id)?;
                                fs::create_dir_all(&dir).map_err(err)?;
                                write_json(&dir.join(format!("{}.json", t.stage)), &row)
                                    .map_err(err)?;
                                t.stage += 1;
                            }
                            t.head = actual.source.commit;
                        }
                        t.status = Status::Queued;
                        self.allowed.insert(id);
                    }
                    _ => return Err("任务状态已改变".into()),
                }
                t.updated = now();
            }
        }
        ws::save(&self.root, &self.book)
    }

    pub fn dispatch(&mut self, mgr: Manager) -> Result<()> {
        if self.paused || self.fault.is_some() {
            return Ok(());
        }
        loop {
            let limit = ws::limits(&self.book.resources);
            let mut used = [0; 5];
            for bill in self.active.values() {
                for i in 0..5 {
                    used[i] += bill[i]
                }
            }
            let mut dirty = false;
            let mut jobs = vec![];
            for t in &mut self.book.trials {
                if t.status != Status::Queued || !self.allowed.contains(&t.id) {
                    continue;
                }
                let group = self
                    .book
                    .studies
                    .iter()
                    .find(|g| g.id == t.group)
                    .ok_or("实验组缺失")?;
                let Some(stage) = group.stages.get(t.stage) else {
                    t.status = Status::Done;
                    dirty = true;
                    continue;
                };
                if used[0] >= limit[0] {
                    break;
                }
                let dir = ws::report(&self.root, t.id)?;
                fs::create_dir_all(&dir).map_err(err)?;
                let file = dir.join(format!("{}.json", t.stage));
                if file.try_exists().map_err(err)? {
                    t.status = Status::Interrupted;
                    t.error = Some("已有阶段报告，无法覆盖".into());
                    dirty = true;
                    continue;
                }
                match stage {
                    Stage::Model { model } => {
                        write_json(&file, &json!({"model":model,"head":t.head,"at":now()}))
                            .map_err(err)?;
                        t.stage += 1;
                        dirty = true;
                        continue;
                    }
                    Stage::Manual { .. } | Stage::Review { .. } => {
                        t.status = if matches!(stage, Stage::Review { .. }) {
                            Status::Review
                        } else {
                            Status::Manual
                        };
                        self.allowed.remove(&t.id);
                        dirty = true;
                        continue;
                    }
                    _ => {}
                }
                let project = ws::trial_directory(&self.root,t)?;
                let source = match Base::open(&project, None) {
                    Ok(s) => s,
                    Err(e) => {
                        t.status = Status::Failed;
                        t.error = Some(e);
                        dirty = true;
                        continue;
                    }
                };
                let instruments = source
                    .state
                    .tracks
                    .iter()
                    .any(|t| matches!(t.source, SoundSource::ExternalVst3(_)));
                let vocal = source
                    .state
                    .tracks
                    .iter()
                    .any(|t| matches!(t.source, SoundSource::Vocal(_)));
                // Agent and script stages can load a new instrument or request an offline
                // render even when there are no such resources in the initial snapshot.
                let dynamic = matches!(stage, Stage::Agent { .. } | Stage::Script { .. });
                let bill = [
                    1,
                    (dynamic || instruments) as usize,
                    (dynamic || matches!(stage, Stage::Render)) as usize,
                    (dynamic || vocal) as usize,
                    matches!(stage, Stage::Agent { .. }) as usize,
                ];
                if (0..5).any(|i| used[i] + bill[i] > limit[i]) {
                    continue;
                }
                for i in 0..5 {
                    used[i] += bill[i]
                }
                t.updated = now();
                t.status = Status::Running;
                let job = Job {
                    root: self.root.clone(),
                    config: self.config.clone(),
                    study: group.clone(),
                    trial: t.clone(),
                    stage: stage.clone(),
                };
                jobs.push((job, bill));
                dirty = true;
            }
            if !dirty {
                return Ok(());
            }
            if let Err(e) = ws::save(&self.root, &self.book) {
                self.fault = Some(e.clone());
                return Err(e);
            }
            for (job, bill) in jobs {
                self.active.insert(job.trial.id, bill);
                self.progress.remove(&job.trial.id);
                let manager = mgr.clone();
                tauri::async_runtime::spawn(async move {
                    let id = job.trial.id;
                    let started = std::time::Instant::now();
                    let result = launch(&job, &manager).await;
                    let mut guard = manager.0.lock().await;
                    if let Some(live) = guard.as_mut() {
                        live.active.remove(&id);
                        if let Err(e) = live
                            .finish(id, result, started.elapsed().as_millis() as u64)
                            .and_then(|_| live.dispatch(manager.clone()))
                        {
                            live.fault = Some(e);
                        }
                    }
                });
            }
            if used[0] >= limit[0] {
                return Ok(());
            }
        }
    }
    fn finish(&mut self, id: Uuid, result: Result<Outcome>, elapsed: u64) -> Result<()> {
        let t = self
            .book
            .trials
            .iter_mut()
            .find(|t| t.id == id)
            .ok_or("任务已失效")?;
        t.elapsed_ms += elapsed;
        t.updated = now();
        let mut row = match result {
            Ok(out) => {
                t.head = out.head;
                t.error = out.error;
                out.data
            }
            Err(e) => {
                t.error = Some(e);
                json!({})
            }
        };
        row["elapsed_ms"] = json!(elapsed);
        row["error"] = json!(t.error);
        row["build"] = json!(BUILD);
        let path = ws::report(&self.root, id)?.join(format!("{}.json", t.stage));
        write_json(&path, &row).map_err(err)?;
        t.stage += 1;
        let done = self
            .book
            .studies
            .iter()
            .any(|s| s.id == t.group && s.stages.len() == t.stage);
        let signal = self.requested.remove(&id);
        t.status = if t.error.is_some() {
            Status::Failed
        } else if let Some(status) = signal {
            status
        } else if done {
            Status::Done
        } else {
            Status::Queued
        };
        if t.status != Status::Queued {
            self.allowed.remove(&id);
        }
        ws::save(&self.root, &self.book)
    }
}
async fn launch(job: &Job, manager: &Manager) -> Result<Outcome> {
    let id = job.trial.id;
    let dir = ws::report(&job.root, id)?;
    let mut log = tokio::fs::File::create_new(dir.join(format!("{}.jsonl", job.trial.stage)))
        .await
        .map_err(err)?;
    let mut command = Command::new(std::env::current_exe().map_err(err)?);
    #[cfg(windows)]
    command.creation_flags(0x08000000);
    let mut child = command
        .arg("--lab-worker")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(err)?;
    let mut stream = BufReader::new(child.stderr.take().ok_or("无法打开进度管道")?).lines();
    let mut input = child.stdin.take().ok_or("无法打开任务管道")?;
    input
        .write_all(&serde_json::to_vec(job).map_err(err)?)
        .await
        .map_err(err)?;
    drop(input);
    let progress = async {
        while let Some(line) = stream.next_line().await.map_err(err)? {
            if let Ok(event) = serde_json::from_str::<Value>(&line)
                && event["kind"].is_string()
            {
                log.write_all(line.as_bytes()).await.map_err(err)?;
                log.write_all(b"\n").await.map_err(err)?;
                if let Some(l) = manager.0.lock().await.as_mut() {
                    l.progress.insert(id,json!({"kind":event["kind"],"name":event["name"],"step":event["step"],"at":now()}));
                }
            }
        }
        log.flush().await.map_err(err)
    };
    let (out, ()) = tokio::try_join!(
        async { child.wait_with_output().await.map_err(err) },
        progress
    )?;
    if !out.status.success() {
        return Err(format!("实验 Worker 退出 {}", out.status));
    }
    serde_json::from_slice::<Result<Outcome>>(&out.stdout)
        .map_err(|e| format!("Worker 返回无效 {e}"))?
}
