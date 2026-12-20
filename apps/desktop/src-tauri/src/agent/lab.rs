//! Workspace commands are bound to an explicitly opened workspace. Merely opening a research
//! file never grants permission to run its prompts, programs or waiting jobs.
mod audio;
mod imports;
mod scheduler;
use super::{AppHandle, Arc, DesktopState, Path, PathBuf, State, ensure_client, local, worker};
use humhum_lab::{
    Result, err, now, workspace as ws,
    worktree::{self, Base},
};
use humhum_paths::{ProjectPaths, read_json, reject_link, write_json};
use humhum_schema::{
    composition::{CompositionModel, IntentStrategy},
    lab::*,
};
use scheduler::Live;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs, io,
};
use tokio::sync::Mutex;
use uuid::Uuid;
#[derive(Default, Clone)]
pub(crate) struct Manager(Arc<Mutex<Option<Live>>>);

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Action {
    Create {
        name: String,
    },
    Open {
        path: PathBuf,
    },
    Recent,
    Identify {
        path: PathBuf,
    },
    Directory,
    Standalone {
        name: String,
        parent: PathBuf,
        instance: Option<String>,
        route: Option<CompositionModel>,
        bpm: f64,
        numerator: u8,
        denominator: u8,
        source: Option<Source>,
    },
    History {
        path: PathBuf,
    },
    Catalog,
    Register {
        records: Vec<(String, Uuid)>,
    },
    Snapshot,
    ProjectLocation {id:Uuid},
    ExportReports,
    Design {
        design: Design,
    },
    Resources {
        resources: Resources,
    },
    Control {
        command: String,
        id: Option<Uuid>,
        group: Option<Uuid>,
        comment: Option<String>,
    },
    InspectCommit {
        id: Uuid,
        head: String,
    },
    Extract {
        id: Uuid,
        head: String,
        name: String,
    },
    Detail {
        id: Uuid,
    },
    Report {
        takes: Vec<Uuid>,
        heads: Vec<String>,
        metrics: Vec<Value>,
    },
    Note {
        group: Uuid,
        related: Vec<Uuid>,
        question: String,
        observation: String,
        alternatives: String,
        hypothesis: String,
    },
    Vote {
        takes: Vec<Uuid>,
        choice: String,
        reason: String,
        heard: Vec<usize>,
        order: Vec<usize>,
        matched: bool,
        anonymous: bool,
        ratings: Value,
    },
}
pub(super) const BUILD: &str = env!("HUMHUM_LAB_BUILD");

pub(super) fn recent(app: &humhum_paths::AppPaths) -> Result<Vec<PathBuf>> {
    read_json::<Vec<PathBuf>>(&app.data.join("lab-recent.json")).map_err(err)?.unwrap_or_default()
        .into_iter().map(|p|app.resolve_project(&p).map_err(err)).collect()
}
fn files(root: &Path, key: &str) -> Result<Vec<Value>> {
    let mut list = vec![];
    for entry in fs::read_dir(ws::area(root, key)?).map_err(err)? {
        let item = entry.map_err(err)?;
        if item.file_type().map_err(err)?.is_file()
            && item.path().extension().is_some_and(|s| s == "json")
        {
            let record = read_json::<Value>(&item.path())
                .map_err(err)?
                .ok_or("记录消失")?;
            list.push(record);
        }
    }
    list.sort_by_key(|x| std::cmp::Reverse(x["at"].as_u64()));
    Ok(list)
}
fn append(root: &Path, key: &str, mut data: Value) -> Result<()> {
    data["at"] = json!(now());
    write_json(
        &ws::area(root, key)?.join(format!("{}.json", Uuid::new_v4())),
        &data,
    )
    .map_err(err)
}
pub(super) fn safe_file(path: PathBuf) -> Result<PathBuf> {
    if path.try_exists().map_err(err)? {
        reject_link(&path).map_err(err)?;
    }
    Ok(path)
}
fn import_path(base: &Path, item: &Import) -> Result<PathBuf> {
    let project = ProjectPaths::open(&ws::path(base, &item.collection_folder)?).map_err(err)?;
    if humhum_state::manifest_id(project.root()).map_err(err)? != item.project {
        return Err("外部实验来源工程已变化，请重新登记".into())
    }
    let dir = safe_file(safe_file(project.agent())?.join("lab"))?;
    safe_file(dir.join(item.record.to_string()))
}
fn imported(base: &Path, item: &Import) -> Result<Value> {
    let p = safe_file(import_path(base, item)?.join("report.json"))?;
    let r = read_json::<Value>(&p).map_err(err)?.ok_or("缺少原始报告")?;
    if r["final"]["head_commit"] != item.head {
        return Err("已登记的实验版本不匹配".into());
    }
    Ok(r)
}
fn detail(root: &Path, b: &Workspace, base: &Path, id: Uuid) -> Result<Value> {
    if let Some(i) = b.imports.iter().find(|i| i.id == id) {
        let report = imported(base, i)?;
        let project = Base::open(&ws::path(base, &i.collection_folder)?, Some(&i.head))?;
        let start = report["initial"]["head_commit"]
            .as_str()
            .map(|hash| Base::open(&base.join(&i.collection_folder), Some(hash)))
            .transpose()?;
        let music = humhum_lab::comparison::observe(
            start.as_ref().map_or(&project.state, |x| &x.state),
            &project.state,
        );
        return Ok(
            json!({"import":report,"music":music,"audio":import_path(base,i)?.join("preview.wav").is_file()}),
        );
    }
    let t = ws::trial(b, id)?;
    let g = ws::group(b, t.group)?;
    let dir = ws::report(root, id)?;
    let mut stages = vec![];
    let mut audio = None;
    for n in 0..t.stage {
        if let Some(r) =
            read_json::<Value>(&safe_file(dir.join(format!("{n}.json")))?).map_err(err)?
        {
            if r["render"].is_object() {
                audio = Some(n);
            }
            stages.push(r);
        } else {
            return Err(format!("阶段 {} 记录缺失", n + 1));
        }
    }
    let p = ws::trial_directory(root,t)?;
    let store = humhum_state::ProjectStore::load_from_dir(&p).map_err(err)?;
    let state = Base::from_store(&store, Some(&t.head))?;
    for r in &mut stages {
        if r["action"] == "manual" || r["action"] == "review" {
            let prior = Base::from_store(
                &store,
                Some(r["before"].as_str().ok_or("人工阶段缺少起点")?),
            )?;
            let edited =
                Base::from_store(&store, Some(r["head"].as_str().ok_or("人工阶段缺少终点")?))?;
            r["changes"] = humhum_lab::comparison::transition(&prior.state, &edited.state);
            r["retention"] =
                humhum_lab::comparison::retention(&prior.state, &edited.state, &state.state);
        }
    }
    let base = ws::baseline(root, g)?;
    let music = humhum_lab::comparison::observe(&base.state, &state.state);
    let mut events = vec![];
    for n in 0..=t.stage {
        let f = safe_file(dir.join(format!("{n}.jsonl")))?;
        if f.is_file() {
            use std::io::BufRead;
            for line in std::io::BufReader::new(fs::File::open(f).map_err(err)?).lines() {
                let line = line.map_err(err)?;
                if let Ok(mut event) = serde_json::from_str::<Value>(&line)
                    && event.is_object()
                {
                    event["labStage"] = json!(n + 1);
                    events.push(event);
                }
            }
        }
    }
    Ok(json!({"trial":id,"stages":stages,"music":music,"events":events,"audio":audio}))
}
fn id_for(b: &Workspace, id: Uuid) -> Result<String> {
    if let Some(t) = b.trials.iter().find(|t| t.id == id) {
        return Ok(t.head.clone());
    }
    b.imports
        .iter()
        .find(|i| i.id == id)
        .map(|i| i.head.clone())
        .ok_or("实验不存在".into())
}
#[tauri::command]
pub(crate) async fn lab_audio(
    desktop: State<'_, Arc<DesktopState>>,
    manager: State<'_, Manager>,
    workspace: Uuid,
    id: Uuid,
    stage: Option<usize>,
    selection: audio::Selection,
) -> Result<tauri::ipc::Response> {
    let base = imports::base(&desktop).await?;
    let file = {
        let guard = manager.0.lock().await;
        let live = guard
            .as_ref()
            .filter(|l| l.instance == workspace)
            .ok_or("实验项目已切换")?;
        if let Some(item) = live.book.imports.iter().find(|i| i.id == id) {
            imported(&base, item)?;
            import_path(&base, item)?.join("preview.wav")
        } else {
            ws::trial(&live.book, id)?;
            ws::report(&live.root, id)?.join(format!("{}.wav", stage.ok_or("请指定试听阶段")?))
        }
    };
    blocking(move || audio::mix(&file, selection, stage))
        .await
        .map(tauri::ipc::Response::new)
}
async fn blocking<T: Send + 'static>(
    task: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(task).await.map_err(err)?
}
#[tauri::command]
pub(crate) async fn lab_action(
    app: AppHandle,
    desktop: State<'_, Arc<DesktopState>>,
    manager: State<'_, Manager>,
    workspace: Option<Uuid>,
    action: Action,
) -> Result<Value> {
    let paths = local::app_paths(&app);
    match action {
        Action::Identify { path } => return Ok(json!(ws::is_workspace(&path))),
        Action::Recent => return Ok(json!(recent(&paths)?)),
        Action::Directory => return Ok(json!(imports::base(&desktop).await?)),
        Action::Standalone {
            name,
            parent,
            instance,
            route,
            bpm,
            numerator,
            denominator,
            source,
        } => {
            let input = if let Some(src) = source {
                let mut c = ensure_client(&desktop).await?;
                c.flush_project_saves().await.map_err(err)?;
                let project = c.get_project_state().await.map_err(err)?;
                if project.state.id != src.project
                    || project
                        .project_version
                        .is_none_or(|v| v.head_commit != src.commit)
                {
                    return Err("工程已变化，请重新打开转换窗口".into());
                }
                let snap = c.get_workspace().await.map_err(err)?;
                let active = snap.active.ok_or("没有活动工程")?;
                if instance.as_ref() != Some(&active.instance_id) {
                    return Err("工程实例已变化，请重新打开转换窗口".into());
                }
                Some((PathBuf::from(active.root), src.commit))
            } else {
                None
            };
            return blocking(move || {
                if let Some((path, commit)) = input {
                    Base::open(&path, Some(&commit))?.fork(
                        &parent,
                        &name,
                        route.map(|r| (r, IntentStrategy::Context)),
                        true,
                    )?;
                } else {
                    let mut state = humhum_schema::ProjectState::new(&name);
                    state.global.tempo_map[0].bpm =
                        humhum_schema::numeric::Domain::Bpm.normalize(bpm)?;
                    state.global.time_signatures[0].numerator = numerator;
                    state.global.time_signatures[0].denominator = denominator;
                    let mut store = humhum_state::ProjectStore::new(state);
                    if let Some(model) = route {
                        store = worktree::organized(store, model, IntentStrategy::Context)?;
                    }
                    worktree::publish(&parent, &name, store, None)?;
                }
                Ok(json!(parent.join(name)))
            })
            .await;
        }
        Action::History { path } => {
            return blocking(move || {
                let project = ProjectPaths::open(&path).map_err(err)?;
                let s = humhum_state::ProjectStore::load_from_dir(project.root()).map_err(err)?;
                let mut cursor = None;
                let mut commits = vec![];
                loop {
                    let result = s
                        .history(humhum_schema::history::ListProjectHistoryArgs {
                            limit: Some(100),
                            cursor,
                            ..Default::default()
                        })
                        .map_err(err)?;
                    commits.extend(result.commits);
                    if result.next_cursor.is_none() {
                        break;
                    }
                    cursor = result.next_cursor;
                }
                Ok(json!({"head":s.head_commit(),"commits":commits}))
            })
            .await;
        }
        _ => {}
    }
    if matches!(action, Action::Snapshot) {
        let guard = manager.0.lock().await;
        return guard
            .as_ref()
            .filter(|l| Some(l.instance) == workspace)
            .ok_or("实验项目已切换")?
            .snapshot();
    }
    let base = imports::base(&desktop).await?;
    if matches!(action, Action::Catalog) {
        return blocking(move || imports::collection(&base).map_err(err)).await;
    }
    let mgr = manager.inner().clone();
    let mut guard = mgr.0.lock().await;
    if matches!(&action, Action::Create { .. })
        && guard.as_ref().is_some_and(|l| !l.active.is_empty())
    {
        return Err("请先暂停队列并等待当前阶段结束".into());
    }
    let op = match &action {
        Action::Create { name } => Some(ws::create(&base, name)?),
        Action::Open { path } => { humhum_paths::require_absolute(path).map_err(err)?; Some(if ws::entry_path(path) {
            path.parent().ok_or("入口路径无效")?.to_owned()
        } else {
            path.clone()
        })},
        _ => None,
    };
    if let Some(root) = op {
        reject_link(&root).map_err(err)?;
        let root = humhum_paths::display_path(&root.canonicalize().map_err(err)?).to_owned();
        if guard
            .as_ref()
            .is_some_and(|l| l.root != root && !l.active.is_empty())
        {
            return Err("还有后台实验。请暂停队列并等待当前阶段结束".into());
        }
        if guard.as_ref().is_none_or(|l| l.root != root) {
            let live = Live::open(root.clone(), paths.data.clone())?;
            let mut list = recent(&paths)?;
            list.retain(|r| *r != root);
            list.insert(0, root);
            list.truncate(30);
            let saved:Vec<_>=list.iter().map(|p|paths.persisted_project(p)).collect();
            write_json(&paths.data.join("lab-recent.json"), &saved).map_err(err)?;
            *guard = Some(live);
        }
        return guard
            .as_ref()
            .ok_or("实验项目未打开".to_owned())?
            .snapshot();
    }
    let live = guard
        .as_mut()
        .filter(|l| Some(l.instance) == workspace)
        .ok_or("实验项目已切换")?;
    let root = live.root.clone();
    match action {
        Action::ProjectLocation{id}=>{
            let dir=if let Some(item)=live.book.imports.iter().find(|i|i.id==id){
                imported(&base,item)?;
                ws::path(&base,&item.collection_folder)?
            }else{
                ws::trial_directory(&root,ws::trial(&live.book,id)?)?
            };
            let active=ensure_client(&desktop).await?.get_workspace().await.map_err(err)?.active;
            let opened=active.filter(|p|Path::new(&p.root).canonicalize().ok().is_some_and(|p|dir.canonicalize().is_ok_and(|d|d==p)));
            return Ok(json!({"path":dir,"opened":opened.map(|p|p.instance_id)}))
        }
        Action::ExportReports=>{
            if !live.active.is_empty(){return Err("请等待在途阶段完成再导出研究结果".into())}
            let book=live.book.clone();
            return blocking(move || ws::export_reports(&root, &book).map(Value::String)).await;
        }
        Action::InspectCommit { id, head } => {
            let p = ws::trial_directory(&root,ws::trial(&live.book, id)?)?;
            drop(guard);
            return blocking(move || {
                let store = humhum_state::ProjectStore::load_from_dir(&p).map_err(err)?;
                humhum_lab::comparison::commit(&store, &head)
            })
            .await;
        }
        Action::Extract { id, head, name } => {
            let t = ws::trial(&live.book, id)?;
            if t.status == Status::Running || t.head != head {
                return Err("实验正在运行或记录版本已变化，请刷新后再提取".into());
            }
            let source = ws::trial_directory(&root,t)?;
            drop(guard);
            return blocking(move || {
                Base::open(&source, Some(&head))?.fork(&base, &name, None, true)?;
                Ok(json!(base.join(name)))
            })
            .await;
        }
        Action::Register { records } => {
            let mut b = live.book.clone();
            for (folder, record) in records {
                if b.imports
                    .iter()
                    .any(|i| i.collection_folder == folder && i.record == record)
                {
                    continue;
                }
                let mut i = Import {
                    id: Uuid::new_v4(),
                    project:humhum_state::manifest_id(&ws::path(&base,&folder)?).map_err(err)?,
                    collection_folder:folder,
                    record,
                    head: String::new(),
                    title: String::new(),
                };
                let file = safe_file(import_path(&base, &i)?.join("report.json"))?;
                let data = read_json::<Value>(&file).map_err(err)?.ok_or("缺少报告")?;
                i.head = data["final"]["head_commit"]
                    .as_str()
                    .ok_or("报告缺少版本")?
                    .into();
                i.title = ["scenario", "composition", "model"]
                    .map(|k| data["spec"][k].as_str().unwrap_or("—"))
                    .join(" · ");
                b.imports.push(i);
            }
            ws::save(&root, &b)?;
            live.book = b;
        }
        Action::Design { design } => {
            let mut b = live.book.clone();
            live.book = blocking(move || {
                ws::design(&root, &mut b, design, BUILD)?;
                Ok(b)
            })
            .await?;
        }
        Action::Control {
            command,
            id,
            group,
            comment,
        } => live.control(&command, id, group, comment)?,
        Action::Resources { resources } => {
            let mut b = live.book.clone();
            b.resources = resources;
            ws::save(&root, &b)?;
            live.book = b;
        }
        Action::Detail { id } => {
            let b = live.book.clone();
            drop(guard);
            return blocking(move || detail(&root, &b, &base, id)).await;
        }
        Action::Report {
            takes,
            heads,
            metrics,
        } => {
            if !(2..=6).contains(&takes.len())
                || takes.len() != heads.len()
                || heads.len() != metrics.len()
            {
                return Err("对照项目数量无效".into());
            }
            let mut records = vec![];
            for (n, id) in takes.iter().enumerate() {
                if id_for(&live.book, *id)? != heads[n] {
                    return Err("工程记录已经变化，请刷新对照".into());
                }
                let mut row = json!({"id":id,"head":heads[n],"metrics":metrics[n]});
                if let Ok(t) = ws::trial(&live.book, *id) {
                    let g = ws::group(&live.book, t.group)?;
                    row["trial"] = json!(t);
                    row["study"] = json!({"id":g.id,"name":g.name,"question":g.question,"base":g.base,"parent":g.parent,"scenario":g.scenario});
                }
                records.push(row);
            }
            append(
                &root,
                "reports",
                json!({"records":records,"build":BUILD,"workspace":live.book.id}),
            )?;
        }
        Action::Note {
            group,
            related,
            question,
            observation,
            alternatives,
            hypothesis,
        } => {
            ws::group(&live.book, group)?;
            let heads = related
                .iter()
                .map(|id| id_for(&live.book, *id))
                .collect::<Result<Vec<_>>>()?;
            append(
                &root,
                "observations",
                json!({"group":group,"related":related,"heads":heads,"question":question,"observation":observation,"alternatives":alternatives,"hypothesis":hypothesis}),
            )?;
        }
        Action::Vote {
            takes,
            choice,
            reason,
            heard,
            order,
            matched,
            anonymous,
            ratings,
        } => {
            if takes.iter().collect::<HashSet<_>>().len() != takes.len()
                || heard.iter().collect::<HashSet<_>>().len() != takes.len()
            {
                return Err("请先听完所有候选样本再评价".into());
            }
            let mut sorted = order.clone();
            sorted.sort_unstable();
            if !(2..=6).contains(&takes.len())
                || sorted != (0..takes.len()).collect::<Vec<_>>()
                || heard.iter().any(|i| *i >= takes.len())
                || (!matches!(choice.as_str(), "same" | "reject")
                    && choice
                        .parse::<usize>()
                        .ok()
                        .is_none_or(|i| i >= takes.len()))
            {
                return Err("试听选择无效".into());
            }
            let mut heads = vec![];
            for (i, id) in takes.iter().enumerate() {
                let head = if let Some(t) = live.book.trials.iter().find(|t| t.id == *id) {
                    let n = ratings["stages"][i]
                        .as_u64()
                        .filter(|n| *n < (t.stage as u64))
                        .ok_or("缺少渲染阶段")?;
                    let report = read_json::<Value>(&safe_file(
                        ws::report(&root, *id)?.join(format!("{n}.json")),
                    )?)
                    .map_err(err)?
                    .ok_or("找不到渲染记录")?;
                    if !report["render"].is_object() {
                        return Err("无效渲染记录".into());
                    }
                    report["head"].as_str().ok_or("缺少渲染版本")?.to_owned()
                } else {
                    id_for(&live.book, *id)?
                };
                if ratings["versions"][i] != head {
                    return Err("试听版本已变更，请重新试听".into());
                }
                heads.push(head);
            }
            append(
                &root,
                "evaluations",
                json!({"takes":takes,"choice":choice,"reason":reason,"heard":heard,"order":order,"matched":matched,"anonymous":anonymous,"ratings":ratings,"heads":heads}),
            )?;
        }
        _ => return Err("工作空间操作无效".into()),
    }
    live.dispatch(mgr.clone())?;
    live.snapshot()
}
