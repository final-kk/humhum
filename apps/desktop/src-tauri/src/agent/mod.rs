#[cfg(test)]
mod evaluation;
mod trial;
pub(crate) mod worker;
pub(crate) mod config;
mod listen;
mod decision;
pub(crate) mod precision;
pub(super) mod perception;
pub(super) mod local;
pub(crate) mod memory;
pub(crate) mod lab;
pub(super) mod media;
pub(super) mod proposals;
mod reference;
pub(crate) mod render_audio;
mod tools;

use crate::{DesktopState, ensure_client};
use humhum_api::{HumhumClient, pb::{AgentStatus, ProjectVersion}};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use tauri::{AppHandle, Emitter, State};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStdin, Command};
use tokio::sync::{Mutex, mpsc};
use config::AgentSettings;
use humhum_schema::agent_config::{AgentExecution,ModelRef,Reasoning};

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum ApprovalMode { Proposal, Session, Full }

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct StartRequest {
    #[serde(default)]
    execution: AgentExecution,
    run_id: uuid::Uuid,
    instance_id:String,
    session_id:uuid::Uuid,
    prompt: String,
    candidate_feedback: Option<precision::feedback::CandidateFeedback>,
    #[serde(skip)]
    audition: Option<Value>,
    #[serde(default)]
    attachments: Vec<local::SourceAttachment>,
    #[serde(default)]
    library: Vec<local::SourceAttachment>,
    history: Value,
    #[serde(default)]
    compact: bool,
    #[serde(skip)]
    lab_script:bool,
    #[serde(skip)]
    verify_generators:bool,
    #[serde(skip)]
    limits:Option<Value>,
    context: TurnContext,
    approval: ApprovalMode,
    model: Option<ModelRef>,
    reasoning: Option<Reasoning>,
    #[serde(default)]
    persistent: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct TurnContext {
    project_id: Option<String>,
    branch: Option<String>,
    references: Vec<Reference>,
    playhead_beat: Option<f64>,
    loop_enabled: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
struct Reference {
    kind: String,
    id: String,
    #[serde(default)]
    label: String,
    track_id: Option<String>,
    clip_id: Option<String>,
    start_beat: Option<f64>,
    end_beat: Option<f64>,
    details: Option<Value>,
}

pub(super) mod questions;

enum Control {
    Decision { approval_id: u64, allowed: bool, selection: Option<Vec<usize>> },
    PreviewProposal { approval_id: u64, selection: Vec<usize>, regenerate: Option<proposals::AuditionSide> },
    SaveProposal { approval_id: u64, selection: Vec<usize> },
    Cancel,
}

#[derive(Clone)]
struct ActiveRun {
    pause:Arc<std::sync::atomic::AtomicBool>,
    control: mpsc::Sender<Control>,
    questions: questions::Mailbox,
    execution: tokio::sync::watch::Sender<AgentExecution>,
}
type RunningAgents = Arc<Mutex<HashMap<uuid::Uuid, ActiveRun>>>;

#[tauri::command]
pub(super) async fn agent_set_mode(
    controller: State<'_, AgentController>, run_id: uuid::Uuid, execution: AgentExecution,
) -> Result<(), String> {
    let agents = controller.0.lock().await;
    let active = agents.get(&run_id).ok_or("此轮运行已结束。")?;
    active.execution.send_replace(execution);
    Ok(())
}

#[derive(Default)]
pub(super) struct AgentController(RunningAgents);

#[tauri::command]
pub(super) async fn agent_start(
    app: AppHandle,
    desktop: State<'_, Arc<DesktopState>>,
    controller: State<'_, AgentController>,
    mut request: StartRequest,
) -> Result<(), String> {
    if request.prompt.trim().is_empty() && request.attachments.is_empty() {
        return Err("请输入消息或添加附件。".into());
    }
    if request.history["schema"] != 3 || !request.history["turns"].is_array() {
        return Err("会话使用了无效的记录格式。".into());
    }
    if request.prompt.len() > 48_000 || request.history.to_string().len() > 16 * 1024 * 1024 || request.context.references.len() > 256 || request.attachments.len() > local::MAX_ATTACHMENTS {
        return Err("消息或选区超过本轮上限。".into());
    }
    if request.persistent && (request.model.is_none() || request.reasoning.is_some()) {
        return Err("持续模式需要明确的模型，且不能同时指定推理强度。".into());
    }
    let reasoning = if request.persistent { Some(Reasoning::Default) } else { request.reasoning };
    let settings=config::run_settings(&app,request.model.as_ref(),reasoning)?;
    if request.persistent {
        settings.check_persistent()?;
    }
    let storage=local::project_storage(&app,Some(&request.instance_id)).await?;
    let attachment_directory=storage.join("attachments");
    local::validate_selected_attachments(&attachment_directory, &request.attachments)?;
    request.library.extend_from_slice(&request.attachments);
    let mut client = ensure_client(&desktop).await?;
    if let Some(feedback) = &request.candidate_feedback {
        let version = client.get_agent_status().await.map_err(|e| e.to_string())?
            .version.ok_or("当前工程不可用。")?;
        if version.session_id != request.instance_id
            || Some(&version.branch) != request.context.branch.as_ref()
        {
            return Err("工程或分支已切换，请重新选择试听。".into());
        }
        request.audition = Some(precision::feedback::context(
            &storage, &version.branch, &version.session_id, feedback, &request.prompt,
        )?);
    }
    let (send, receive) = mpsc::channel(8);
    let id = request.run_id;
    let (execution, mode) = tokio::sync::watch::channel(request.execution);
    let questions = questions::Mailbox::default();
    let pause=Arc::new(std::sync::atomic::AtomicBool::new(false));
    let agents = Arc::clone(&controller.0);
    {
        let mut agents = agents.lock().await;
        if agents.contains_key(&id) {
            return Err("此运行已存在。".into());
        }
        agents.insert(id, ActiveRun { pause:pause.clone(),control: send, execution, questions:questions.clone() });
    }
    tauri::async_runtime::spawn(async move {
        let deliver=|event|{let _=app.emit("humhum://agent",event);};
        let events = RunEvents { deliver:&deliver,user_notes:local::app_paths(&app).agent(),cache:local::app_paths(&app).cache(), id, sequence: Default::default() };
        if let Err(error) = run(&events, settings, client, request, attachment_directory, receive, (mode,questions,pause)).await {
            events.emit(json!({"kind": "failed", "message": error}));
        }
        agents.lock().await.remove(&id);
    });
    Ok(())
}

#[tauri::command]
pub(super) async fn agent_decide(
    controller: State<'_, AgentController>,
    run_id: uuid::Uuid,
    approval_id: u64,
    allowed: bool,
    selection: Option<Vec<usize>>,
) -> Result<(), String> {
    send_control(&controller, run_id, Control::Decision { approval_id, allowed, selection }).await
}

#[tauri::command]
pub(super) async fn agent_preview_proposal(
    controller: State<'_, AgentController>,
    run_id: uuid::Uuid,
    approval_id: u64,
    selection: Vec<usize>,
    regenerate: Option<proposals::AuditionSide>,
) -> Result<(), String> {
    send_control(&controller, run_id, Control::PreviewProposal { approval_id, selection, regenerate }).await
}

#[tauri::command]
pub(super) async fn agent_save_proposal(
    controller: State<'_, AgentController>,
    run_id: uuid::Uuid,
    approval_id: u64,
    selection: Vec<usize>,
) -> Result<(), String> {
    send_control(&controller, run_id, Control::SaveProposal { approval_id, selection }).await
}

#[tauri::command]
pub(super) async fn agent_pause(controller:State<'_,AgentController>,run_id:uuid::Uuid)->Result<(),String>{
    let agents=controller.0.lock().await;
    let active=agents.get(&run_id).ok_or("本轮已结束")?;
    active.pause.store(true,std::sync::atomic::Ordering::Release);
    active.questions.wake();
    Ok(())
}
#[tauri::command]
pub(super) async fn agent_cancel(controller: State<'_, AgentController>, run_id: uuid::Uuid) -> Result<(), String> {
    send_control(&controller, run_id, Control::Cancel).await
}

#[tauri::command]
pub(super) async fn agent_audition_phrase(
    desktop: State<'_, Arc<DesktopState>>,
    command: humhum_schema::agent::PhraseAudition,
    version: Option<ProjectVersion>,
) -> Result<u32, String> {
    let mut client = ensure_client(&desktop).await?;
    if let Some(version) = version {
        client = client.with_command_guard(version, uuid::Uuid::new_v4().to_string());
    }
    client.control_phrase_audition(&command).await.map_err(|error| error.to_string())
}

async fn send_control(controller: &AgentController, id: uuid::Uuid, control: Control) -> Result<(), String> {
    let sender = controller.0.lock().await.get(&id).cloned().ok_or("此轮运行已结束。")?;
    sender.control.send(control).await.map_err(|_| "此轮运行已结束。".into())
}

#[tauri::command]
pub(super) async fn drain_agent(controller:State<'_,AgentController>)->Result<(),String>{
    let jobs:Vec<_>=controller.0.lock().await.values().cloned().collect();
    tokio::time::timeout(std::time::Duration::from_secs(15),async{
        for job in jobs{let _=job.control.send(Control::Cancel).await;}
        while !controller.0.lock().await.is_empty(){tokio::time::sleep(std::time::Duration::from_millis(15)).await;}
    }).await.map_err(|_|"正在等待 Agent 停止，暂时无法切换工程".to_string())
}

fn sidecar() -> Result<Command, String> {
    #[cfg(test)]
    if let Some(entry)=std::env::var_os("HUMHUM_EVAL_SIDECAR") {
        let entry=PathBuf::from(entry);
        if !entry.is_absolute() || !entry.is_file(){return Err("实验执行器路径无效".into());}
        let mut process=Command::new("node");
        process.arg("--use-system-ca").arg(entry);
        return Ok(process);
    }
    let file = if cfg!(windows) { "humhum-agent.exe" } else { "humhum-agent" };
    let location = std::env::current_exe().map_err(|error| error.to_string())?;
    let sibling = location.with_file_name(file);
    if sibling.is_file() {
        return Ok(Command::new(sibling));
    }
    #[cfg(debug_assertions)]
    {
        let main = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../target/humhum-agent/main.cjs");
        if main.is_file() {
            let mut process = Command::new("node");
            process.arg("--use-system-ca").arg(main);
            return Ok(process);
        }
    }
    Err("找不到 humhum Agent 进程。请检查桌面构建或便携目录。".into())
}

struct RunEvents<'a> {
    deliver:&'a (dyn Fn(Value)+Send+Sync),
    cache:PathBuf,
    user_notes:PathBuf,
    id: uuid::Uuid,
    sequence: std::sync::atomic::AtomicU64,
}

impl RunEvents<'_> {
    fn emit(&self, event: Value) {
        if event["callId"].as_str().is_some_and(|id| id.starts_with("script-read:")) {
            return;
        }
        let sequence = self.sequence.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        (self.deliver)(json!({ "runId": self.id, "sequence": sequence, "event": event }));
    }
}

async fn write_line(input: &mut ChildStdin, message: Value) -> Result<(), String> {
    let mut bytes = serde_json::to_vec(&message).map_err(|error| error.to_string())?;
    bytes.push(b'\n');
    input.write_all(&bytes).await.map_err(|error| error.to_string())
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SidecarMessage {
    Event { event: Value },
    Request { id: u64, #[serde(flatten)] request: SidecarRequest },
}

#[derive(Deserialize)]
#[serde(tag = "method", rename_all = "snake_case")]
enum SidecarRequest {
    MediaTools,
    Snapshot,
    WaitQuestions { question_ids: Vec<uuid::Uuid> },
    Memo { note:humhum_schema::agent_memory::Memo, revision:String },
    Performance,
    Reads { calls:Vec<BatchCall> },
    Prepares { calls: Vec<BatchCall> },
    Edits { calls:Vec<BatchCall> },
    Tool {
        name: String,
        input: Value,
        #[serde(rename = "callId")]
        call_id: String,
    },
}

#[derive(Deserialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
struct BatchCall {
    name: String,
    input: Value,
    call_id: String,
}

async fn run(
    events: &RunEvents<'_>,
    mut settings: AgentSettings,
    client: HumhumClient,
    request: StartRequest,
    attachment_directory: PathBuf,
    mut control: mpsc::Receiver<Control>,
    inputs: (tokio::sync::watch::Receiver<AgentExecution>,questions::Mailbox,Arc<std::sync::atomic::AtomicBool>),
) -> Result<(), String> {
    let (mode,questions,pause) = inputs;
    let mut experiments=None;
    // One run may issue parallel reads through clones, never reuse another run's evidence.
    let mut client = client;
    client.note_reads = Default::default();
    client.pronunciation_cache=Default::default();
    let mut process = sidecar()?;
    #[cfg(windows)]
    process.creation_flags(0x0800_0000);
    let mut child = process.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null())
        .kill_on_drop(true).spawn()
        .map_err(|error| format!("Agent 进程无法启动：{error}"))?;
    let mut input = child.stdin.take().ok_or("无法打开 Agent 输入管道。")?;
    let mut output = BufReader::new(child.stdout.take().ok_or("无法打开 Agent 输出管道。")?).lines();
    let storage=attachment_directory.parent().ok_or("附件目录无效")?;
    let parent = request.candidate_feedback.as_ref().map(|f| humhum_schema::precision::CandidateRef {
        candidate_id: f.candidate_id,
        index: f.index,
    });
    let result_directory=storage.join("tool-results").join(request.session_id.to_string());
    if result_directory.try_exists().map_err(|e|e.to_string())? {
        humhum_paths::reject_link(&result_directory).map_err(|e|e.to_string())?;
    }
    let start = json!({
        "kind": "run",
        "turnId": request.run_id,
        "parallelInstruments": parent.is_none() && request.approval != ApprovalMode::Proposal,
        "mode": request.execution,
        "settings": settings,
        "history": request.history,
        "compact": request.compact,
        "persistent": request.persistent,
        "prompt": request.prompt,
        "attachments": request.attachments,
        "library": request.library,
        "attachmentDirectory": attachment_directory,
        "resultDirectory": result_directory,
        "capabilityDirectory": events.cache.join("models"),
        "context": request.context,
        "tools": settings.tools(),
        "liveMedia": settings.live_media,
    });
    let start = {
        let mut message = start;
        if let Some(reference) = &request.audition {
            message["audition"] = reference.clone();
        }
        if request.verify_generators {message["verifyGenerators"]=json!(true);}
        if request.lab_script {message["labScript"]=json!(true);}
        if let Some(limits) = &request.limits {
            message["limits"] = limits.clone();
        }
        message
    };
    write_line(&mut input, start).await?;
    let render_directory = result_directory.join("listen-renders");
    let mut listen_transfers = Vec::new();
    let mut selected_version: Option<(ProjectVersion, Value)> = None;
    let mut turn_context = request.context.clone();
    let mut seen_calls = std::collections::HashSet::new();
    loop {
        let line = tokio::select! {
            line = output.next_line() => line.map_err(|error| error.to_string())?,
            command = control.recv() => {
                match command {
                    Some(Control::Cancel) | None => {
                        events.emit(json!({"kind": "cancelled"}));
                        return Ok(());
                    }
                    Some(Control::Decision { .. } | Control::PreviewProposal { .. } | Control::SaveProposal { .. }) => continue,
                }
            }
        };
        let line = line.ok_or("Agent 进程在完成前退出。")?;
        let message = serde_json::from_str::<SidecarMessage>(&line).map_err(|_| "Agent 进程返回了无效消息。")?;
        match message {
            SidecarMessage::Event { event } => {
                let kind = event["kind"].as_str().unwrap_or_default();
                let terminal = matches!(kind, "done" | "failed");
                events.emit(event);
                if terminal { return Ok(()); }
            }
            SidecarMessage::Request { id: request_id, request: msg } => {
                let preparing = matches!(msg, SidecarRequest::Prepares { .. });
                let result = match msg {
                    SidecarRequest::MediaTools => settings.refresh_media(&events.user_notes),
                    SidecarRequest::WaitQuestions { question_ids } => {
                        loop {
                            tokio::select! {
                                result = questions.wait(&question_ids, &pause) => break result.map(|()| Value::Null),
                                _ = child.wait() => return Err("Agent 进程在完成前退出。".into()),
                                cmd = control.recv() => if matches!(cmd, None | Some(Control::Cancel)) {
                                    events.emit(json!({"kind":"cancelled"}));
                                    return Ok(());
                                }
                            }
                        }
                    }
                    SidecarRequest::Performance => match crate::performance::baseline(client.clone()).await {
                        Ok(before) => crate::performance::describe(before).await,
                        Err(error) => Err(error),
                    },
                    SidecarRequest::Memo {note,revision} => {
                        let (version,_)=selected_version.as_ref().ok_or("请先读取工程")?;
                        let active=client.get_project_state().await.map_err(|e|e.to_string())?;
                        if active.project_version.as_ref().is_none_or(|v| v.session_id!=version.session_id||v.branch!=version.branch){
                            Err("工程或分支已切换".into())
                        }else if active.state.global.composition.as_deref().is_some_and(|c|c.intent==humhum_schema::composition::IntentStrategy::Off){
                            Err("历史意图已关闭".into())
                        }else {
                            memory::access(&events.user_notes,storage,&version.branch,Some((note,&revision,&request.run_id.to_string())))
                        }
                    }
                    SidecarRequest::Snapshot => {
                        let mut value = snapshot(client.clone(), &turn_context,Some(&request.instance_id), &mut selected_version).await?;
                        let branch=value["version"]["branch"].as_str().ok_or("缺少分支信息。")?;
                        let notes=memory::access(&events.user_notes,storage,branch,None)?;
                        let epoch=precision::epoch();
                        if !matches!(&experiments,Some((ver,b,_)) if *ver==epoch && b==branch){
                            experiments=Some((epoch,branch.to_string(),precision::handoff(storage,branch)?));
                        }
                        let scope = humhum_state::precision::load(storage,branch)?;
                        value["edit_scope"] = if scope.locked.is_empty() {
                            json!(scope)
                        } else {
                            let (binding, _) = selected_version.as_ref().ok_or("编辑保护缺少工程版本。")?;
                            json!(precision::scope(&mut client.clone(), binding.clone().into(), None, None).await?)
                        };
                        value["experiments"]=experiments.as_ref().map(|(_,_,v)|v.clone()).unwrap_or_default();
                        value["creativeMemory"]=notes;
                        value["pauseRequested"]=json!(pause.load(std::sync::atomic::Ordering::Acquire));
                        value["user_answers"] = questions.delivered().await;
                        value["requestedMode"] = json!(*mode.borrow());
                        Ok(value)
                    }
                    SidecarRequest::Reads{calls} | SidecarRequest::Prepares{calls} => {
                        let (binding,_)=selected_version.as_ref().ok_or("工具调用前缺少工程绑定。")?;
                        let valid = |c: &BatchCall| {
                            if !preparing { return tools::parallel_read(&c.name); }
                            c.name == "render_vocal" || (request.approval != ApprovalMode::Proposal
                                && c.name == "set_track_source" && c.input["source"]["type"] == "instrument")
                        };
                        let limit = if preparing { 8 } else { 16 };
                        if calls.is_empty() || calls.len() > limit || calls.iter().any(|c| !valid(c) || !seen_calls.insert(c.call_id.clone())) {
                            return Err("无效的并行工具请求。".into());
                        }
                        if preparing && calls.iter().any(|c|c.name=="set_track_source") &&
                            (parent.is_some() || humhum_state::precision::load(storage,&binding.branch)?.editable.is_some()) {
                            let results=calls.iter().map(|c|tools::tool_error(&c.name,"本轮仅允许试听或修改指定音符，不能更换工程音色。")).collect::<Vec<_>>();
                            write_line(&mut input,json!({"kind":"response","id":request_id,"result":results})).await?;
                            continue;
                        }
                        let baseline = if preparing { Some(crate::performance::baseline(client.clone()).await) } else { None };
                        let mut jobs=tokio::task::JoinSet::new();
                        for (index,c) in calls.iter().enumerate() {
                            let mut bound=client.clone().with_project_binding(binding.clone(),c.call_id.clone());
                            let name=c.name.clone();
                            let args=c.input.clone();
                            events.emit(json!({"kind":"tool_running","callId":c.call_id,"name":name,"phase":"executing"}));
                            jobs.spawn(async move {
                                let mut result=humhum_mcp::dispatch_tool(&mut bound,&name,args).await.unwrap_or_else(|e|tools::tool_error(&name,&e));
                                if let Some(fields)=result.as_object_mut(){fields.remove("humhum_approval");}
                                (index,result)
                            });
                        }
                        let mut results=vec![Value::Null;calls.len()];
                        while !jobs.is_empty() {
                            tokio::select! {
                                job=jobs.join_next()=> {
                                    let (i,result)=job.ok_or("读取任务丢失")?.map_err(|e|e.to_string())?;
                                    if !preparing {
                                        events.emit(json!({"kind":"tool_result","callId":calls[i].call_id,"name":calls[i].name,"result":result}));
                                    }
                                    results[i]=result;
                                }
                                cmd=control.recv()=>if matches!(cmd,None|Some(Control::Cancel)) {
                                    events.emit(json!({"kind":"cancelled"}));
                                    return Ok(());
                                }
                            }
                        }
                        if let Some(before) = baseline {
                            tools::attach_resources(&mut results[0], before).await;
                            for (call, result) in calls.iter().zip(&results) {
                                events.emit(json!({"kind":"tool_result","callId":call.call_id,"name":call.name,"result":result}));
                            }
                            if let Some(version) = results.iter().filter_map(|r| r.get("committed_version").filter(|v| v.is_object()))
                                .max_by_key(|v| v["sequence"].as_u64()) {
                                selected_version = Some((serde_json::from_value(version.clone()).map_err(|e| e.to_string())?, Value::Null));
                            }
                        }
                        Ok(Value::Array(results))
                    }
                    SidecarRequest::Edits{calls} => {
                        let (binding,_)=selected_version.as_ref().ok_or("工具调用前缺少工程绑定。")?;
                        if calls.is_empty() || calls.len()>64 || calls.iter().any(|c|!seen_calls.insert(c.call_id.clone())) {
                            return Err("无效的批量编辑请求。".into());
                        }
                        if parent.is_some() {
                            let results = calls.iter().map(|c| tools::tool_error(&c.name, tools::PREVIEW_ONLY)).collect::<Vec<_>>();
                            write_line(&mut input,json!({"kind":"response","id":request_id,"result":results})).await?;
                            continue;
                        }
                        let run=tools::ToolRun { events, mode:request.approval,settings:&settings, parent:None,
                            client:client.clone(),request_id,render_directory:Some(&render_directory),
                            storage,attachment_directory:&attachment_directory,attachments:&request.library,
                            listen_transfer: Default::default(), automatic:true };
                        let Some(results)=tools::ordinary_edits(&run,&calls,binding,&mut control).await else {
                            events.emit(json!({"kind":"cancelled"}));
                            return Ok(());
                        };
                        if let Some(version) = results.iter().rev().find_map(|v| v.get("committed_version").filter(|v| v.is_object())) {
                            selected_version = Some((serde_json::from_value(version.clone()).map_err(|e| e.to_string())?, Value::Null));
                        }
                        Ok(Value::Array(results))
                    }
                    SidecarRequest::Tool { name, mut input, call_id } if name=="ask_user" => {
                        let result=if seen_calls.insert(call_id.clone()) {
                            let (binding, _) = selected_version.as_ref().ok_or("工具调用前缺少本轮工程绑定。")?;
                            let result = match render_audio::validate_questions(&mut input, storage, &render_directory, &binding.branch).await {
                                Ok(()) => questions.ask(input.clone(), request.approval).await,
                                Err(error) => Err(error),
                            };
                            result.unwrap_or_else(|error|tools::tool_error(&name,&error))
                        } else { json!({"error":"该调用 ID 已处理。"}) };
                        events.emit(json!({"kind":"tool_result","callId":call_id,"name":name,"input":input,"result":result}));
                        Ok(result)
                    }
                    SidecarRequest::Tool { name, input, call_id } => {
                        let outcome = if seen_calls.insert(call_id.clone()) {
                            let (binding, _) = selected_version.as_ref().ok_or("工具调用前缺少本轮工程绑定。")?;
                            let run = tools::ToolRun { events, mode: request.approval, settings: &settings, parent:parent.as_ref(),
                                client: client.clone(), request_id, render_directory: Some(&render_directory),
                                storage, attachment_directory: &attachment_directory, attachments: &request.library,
                                listen_transfer: Default::default(), automatic:false };
                            let outcome = tools::handle(&run, &name, input, call_id, binding, &mut control).await;
                            if let Some(files) = run.listen_transfer.into_inner() {
                                listen_transfers.push(files);
                            }
                            if let Some(value) = &outcome {
                                if value["replayed"]!=true && let Some(version) = value.get("committed_version").filter(|v| v.is_object()) {
                                    selected_version = Some((serde_json::from_value(version.clone()).map_err(|e| e.to_string())?, Value::Null));
                                }
                                if name == "branch_switch" && value["active_branch"].is_string() {
                                    let switched: ProjectVersion = serde_json::from_value(value["committed_version"].clone())
                                        .map_err(|error| error.to_string())?;
                                    turn_context.branch = Some(switched.branch.clone());
                                    selected_version = Some((switched, Value::Null));
                                    snapshot(client.clone(), &turn_context,Some(&request.instance_id), &mut selected_version).await?;
                                }
                            }
                            outcome
                        } else {
                            let result = json!({"error": "该调用 ID 已处理。"});
                            events.emit(json!({"kind": "tool_result", "callId": call_id, "name": name, "result": result}));
                            Some(result)
                        };
                        match outcome {
                            Some(value) => Ok(value),
                            None => {
                                events.emit(json!({"kind": "cancelled"}));
                                return Ok(());
                            }
                        }
                    }
                };
                let response = match result {
                    Ok(value) => json!({"kind": "response", "id": request_id, "result": value}),
                    Err(error) => json!({"kind": "response", "id": request_id, "error": error}),
                };
                write_line(&mut input, response).await?;
            }
        }
    }
}

async fn snapshot(
    mut client: HumhumClient,
    context: &TurnContext,
    instance_id:Option<&str>,
    selected: &mut Option<(ProjectVersion, Value)>,
) -> Result<Value, String> {
    let status = client.get_agent_status().await.map_err(|error| error.to_string())?;
    let observed = status.version.as_ref().ok_or("当前 daemon 不支持 Agent 工程版本同步。")?;
    if instance_id!=Some(observed.session_id.as_str()){return Err("活动工程已更改".into())}
    if let Some((version, retained)) = selected.as_ref()
        && version == observed && !retained.is_null()
    {
        let mut result = retained.clone();
        result["transport"] = transport_value(&status);
        return Ok(result);
    }
    let response = client.get_project_state().await.map_err(|error| error.to_string())?;
    let version = response.project_version.ok_or("当前 daemon 不支持 Agent 工程版本同步。")?;
    if instance_id!=Some(version.session_id.as_str()) || context.project_id.as_deref().is_some_and(|id| id != response.state.id.to_string())
        || context.branch.as_deref().is_some_and(|branch| branch != version.branch)
        || selected.as_ref().is_some_and(|(bound, _)| bound.session_id != version.session_id || bound.branch != version.branch)
    {
        return Err("工程或分支已切换。请在当前工程重新发送请求。".into());
    }
    let references: Vec<_> = context.references.iter().map(|reference| reconcile_reference(reference, &response.state, &version)).collect();
    let mut assets = vec![json!({ "id": response.state.id, "name": "工程混音" })];
    let mut seen = std::collections::HashSet::from([response.state.id]);
    for reference in &context.references {
        if let Ok(id) = reference.id.parse()
            && let Some(name) = listen::project_asset_name(&response.state, id)
            && seen.insert(id)
        {
            assets.push(json!({ "id": id, "name": name }));
        }
    }
    let result = json!({
        "listenAssets": assets,
        "activeSections": response.state.global.sections.iter().filter(|s|context.playhead_beat.is_some_and(|at|s.start_beat<=at && at<s.start_beat+s.duration_beats)).map(|s|s.id).collect::<Vec<_>>(),
        "version": version,
        "project_id": response.state.id,
        "project_name": response.state.name,
        "composition": response.state.global.composition.as_ref().map(|c|json!({"model":c.model,"intent":c.intent})) ,
        "tempo": response.state.global.tempo_map.first(),
        "meter": response.state.global.time_signatures.first(),
        "key": response.state.global.key_signature,
        "playhead_beat_at_send": context.playhead_beat,
        "loop_enabled_at_send": context.loop_enabled,
        "transport": transport_value(&status),
        "references": references,
    });
    *selected = Some((version, result.clone()));
    Ok(result)
}

fn transport_value(status: &AgentStatus) -> Value {
    json!({ "playing": status.playing, "loop": status.loop_enabled, "metronome": status.metronome_enabled, "beat": status.beat,
        "generation": status.transport_generation })
}

fn reconcile_reference(reference: &Reference, project: &humhum_schema::ProjectState, version: &ProjectVersion) -> Value {
    let mut value = json!(reference);
    let current = match reference.kind.as_str() {
        "branch" if reference.id == version.branch => Some(json!({
            "label": format!("{} · r{}", version.branch, version.revision),
            "details": { "revision": version.revision, "tempo": project.global.tempo_map.first().map(|point| point.bpm),
                "key": project.global.key_signature },
        })),
        "branch" => None,
        "track" => project.tracks.iter().find(|track| track.id.to_string() == reference.id)
            .map(|track| {
                let mut details = json!({ "volume_db": track.mixer.volume_db, "pan": track.mixer.pan });
                if let humhum_schema::SoundSource::ExternalVst3(plugin) = &track.source {
                    details["instance_id"] = json!(plugin.instance_id);
                    details["plugin_name"] = json!(plugin.plugin_name);
                }
                json!({ "label": track.name, "details": details })
            }),
        "clip" => project.tracks.iter().find_map(|track| track.clips.iter()
            .find(|clip| clip.id.to_string() == reference.id).map(|clip| json!({
                "label": clip.name, "track_id": track.id, "clip_id": clip.id,
                "start_beat": clip.start_beat, "end_beat": clip.start_beat + clip.duration_beats,
                "details": match &clip.content {
                    humhum_schema::ClipContent::Audio(_) => json!({ "content": "audio" }),
                    humhum_schema::ClipContent::Symbolic(data) => json!({ "content": "symbolic", "note_count": data.notes.len() }),
                },
            }))),
        "effect" => project.tracks.iter().find_map(|track| track.dsp_chain.iter()
            .find(|slot| slot.id.to_string() == reference.id).map(|slot| {
                let mut details = json!({ "enabled": slot.enabled,
                    "effect": reference.details.as_ref().and_then(|detail| detail.get("effect")) });
                let label = if let humhum_schema::DspKind::ExternalVst3(plugin) = &slot.kind {
                    details["instance_id"] = json!(plugin.instance_id);
                    details["effect"] = json!("external_vst3");
                    &plugin.plugin_name
                } else {
                    &reference.label
                };
                json!({ "track_id": track.id, "label": label, "details": details })
            })),
        "expression" => project.tracks.iter().find_map(|track| track.clips.iter()
            .filter(|clip| reference.clip_id.as_ref().is_some_and(|id| &clip.id.to_string() == id))
            .find_map(|clip| {
                let humhum_schema::ClipContent::Symbolic(data) = &clip.content else { return None; };
                let point_count = if reference.id == "velocity" { data.notes.len() } else {
                    let kind: humhum_schema::ExpressionKind = serde_json::from_value(json!(reference.id)).ok()?;
                    data.expression_lanes.iter().find(|lane| lane.kind == kind).map_or(0, |lane| lane.points.len())
                };
                Some(json!({ "track_id": track.id, "clip_id": clip.id,
                    "details": { "lane": reference.id, "point_count": point_count } }))
            })),
        "section" => project.global.sections.iter().find(|section| section.id.to_string() == reference.id)
            .map(|section| json!({ "label": section.name, "start_beat": section.start_beat, "end_beat": section.start_beat + section.duration_beats })),
        "chord" => project.global.chord_track.iter().find(|chord| chord.id.to_string() == reference.id)
            .map(|chord| json!({ "label": chord.label, "start_beat": chord.start_beat, "end_beat": chord.start_beat + chord.duration_beats })),
        "note" => project.tracks.iter().find_map(|track| track.clips.iter()
            .filter(|clip| reference.clip_id.as_ref().is_none_or(|id| &clip.id.to_string() == id))
            .find_map(|clip| {
                let humhum_schema::ClipContent::Symbolic(data) = &clip.content else { return None; };
                data.notes.iter().find(|note| note.id.to_string() == reference.id).map(|note| json!({
                    "label": midi_note_label(note.pitch), "pitch": note.pitch, "track_id": track.id, "clip_id": clip.id,
                    "start_beat": clip.start_beat + note.start_beat,
                    "end_beat": clip.start_beat + note.start_beat + note.duration_beats,
                    "details": { "pitch": note.pitch, "velocity": note.velocity, "articulation": note.articulation },
                }))
            })),
        _ => Some(json!({})),
    };
    value["available"] = json!(current.is_some());
    if let Some(Value::Object(fields)) = current {
        for (key, field) in fields {
            value[key] = field;
        }
    }
    value
}

fn midi_note_label(pitch: u8) -> String {
    const NAMES: [&str; 12] = ["C", "C#", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B"];
    let pitch = usize::from(pitch);
    format!("{}{}", NAMES[pitch % 12], (pitch / 12) as i16 - 1)
}
