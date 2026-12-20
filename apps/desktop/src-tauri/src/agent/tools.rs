use super::{AgentSettings, ApprovalMode, Control, RunEvents, listen, local::SourceAttachment, media, reference, render_audio};
use humhum_api::{HumhumClient, pb::ProjectVersion};
use humhum_mcp::{dispatch_tool, tools::{common_tools, is_read_only_tool, read_vocal_audio, vocal_write_ids}};
use humhum_schema::history::{AuditionProjectVersionArgs, HistoryOperation};
use humhum_schema::agent::{AgentRenderArgs, AudioChart, AudioChartData, GenerateMusicArgs, ListAgentToolsArgs, ListenArgs, ReadToolResultArgs, ReferenceEditArgs, ReferenceInspectArgs, ReferenceReadArgs, ReferenceSearchArgs, SynthesizeSpeechArgs};
use humhum_schema::vocal::VocalAudioArgs;
use humhum_schema::vst3::SetVst3ParameterArgs;
use humhum_schema::{Command, command::ProjectEditsArgs};
use schemars::schema_for;
use serde_json::{Value, json};
use std::path::Path;
use std::time::Duration;
use tokio::sync::mpsc;

const REFERENCE_EDIT: &str = "insert_from_reference";
const PROPOSAL: &str = "apply_project_edits";
const CHART: &str = "show_audio_chart";
const SPEECH: &str = "synthesize_speech";
const JUDGE:&str="judge_audio";
const MUSIC: &str = "generate_music_clip";
const VOCAL_PREVIEW: &str = "audition_vocal";
const LISTEN: &str = "listen";
const HISTORY_AUDITION: &str = "audition_project_version";

fn desktop_exposes_mcp_tool(name: &str) -> bool {
    !matches!(name, "open_project" | "save_project" | "new_project" | "close_project")
}

pub(super) async fn attach_resources(result: &mut Value, baseline: Result<crate::performance::Baseline, String>) {
    if !result.is_object() { return; }
    let measurement = match baseline {
        Ok(sample) => crate::performance::describe(sample).await,
        Err(e) => Err(e),
    };
    match measurement {
        Ok(stats) => result["resources"] = stats,
        Err(e) => result["resource_warning"] = json!(e),
    }
}

pub(super) fn parallel_read(name: &str) -> bool {
    // Desktop auditions also publish a playable asset and need the media handler.
    is_read_only_tool(name) && !matches!(name, "audition_range" | "probe_instrument")
}

pub(super) fn media_specs() -> [Value;2] {
    [
        json!({
            "name":JUDGE,
            "description":"Billable structured decisions. Good for short melody matching, obvious reverb or cut tails. Weak for complex orchestration/harmony, whole-song timestamps and taste. Watch order bias, swap A/B when needed. Use listen for explanations. Native input + questions (noul, choice, score). Replace media bytes with {type:audio,sample:{id,...}} or image/video/document source_id. No automatic edits.",
            "inputSchema":schema_for!(humhum_schema::agent::JudgeAudioArgs),
        }),
        json!({
            "name": MUSIC,
            "description": "Generate music from a prompt. For capable models use music.reference_id OR music.continue_from (full original, requires store). Never promise melody lock. Only enable store with explicit permission. Returns a local audition card; only the user can insert the result. Optionally bind an existing audio track and an absolute beat. This contacts a potentially billable external provider.",
            "inputSchema": schema_for!(GenerateMusicArgs),
        }),
    ]
}

pub fn specs() -> Value {
    let tools: Vec<_> = common_tools().into_iter().filter(|tool| desktop_exposes_mcp_tool(tool.name)).collect();
    let mut specs = serde_json::to_value(tools).unwrap_or_else(|_| json!([]));
    if let Some(specs) = specs.as_array_mut() {
        for spec in specs.iter_mut() {
            if spec["name"] == PROPOSAL {
                spec["inputSchema"] = json!(schema_for!(humhum_schema::agent::AgentEditBatch));
                spec["description"] = json!("Apply ordered steps atomically using the ordinary tool names and args. Bind a new entity with as and use $alias in later ID fields. Include audition_range for A/B review. Use $cut.right_clip_id for named results. preview=true returns a diff only. Use groups for independently selectable changes. Maximum 1024 steps. Repair a failed batch with only retry_batch and replace_steps [{index, args}] (one-based, full step args).");
            }
            if spec["name"] == "render_and_analyze" {
                spec["description"] = json!("Measure a mix or bars [first,last] inclusive. Short previews can omit idle MIDI presets. Set exact=true for final checks or self-generating sounds. review checks notes and sources. capture_audio saves audio_render.id. Compare independent temporary variants [{summary,steps}] or repeat a baseline over the same range without editing. Use comparisons[].id or audio_render.id for listen or for audio_id in an ask_user question.");
                spec["inputSchema"] = json!(schema_for!(AgentRenderArgs));
            }
            if spec["name"].as_str().is_some_and(parallel_read) {
                spec["parallelRead"] = json!(true);
            }
            if spec["name"].as_str().is_some_and(humhum_mcp::edits::is_edit) || spec["name"]=="set_track_source" {
                spec["batchable"] = json!(true);
            }
        }
        specs.extend([
            json!({"name":"run_generator","description":"Procedural only. TypeScript body returns {key:string,pitch:number,start:number,duration:number,velocity:number,channel?:number}[] for one clip. Stable unique keys, clip-local beats, velocity 1..127. Readonly inputs[i].notes, parameters, chords, start, duration, seed, random(). No host calls. Preview before explicitly replacing manual notes.","inputSchema":schema_for!(humhum_schema::composition::RunGenerator)}),
            json!({"name":"native_search","description":"Search via the current model's hosted web search. Returns cited sources.","inputSchema":schema_for!(ReferenceSearchArgs)}),
            json!({"name":"find_sources","description":"Find external references for a work and return candidate IDs.","inputSchema":schema_for!(ReferenceSearchArgs)}),
            json!({"name":"list_sources","description":"List this chat’s attachments, usable views and current pins, newest first.","inputSchema":schema_for!(humhum_schema::agent::ListSourcesArgs)}),
            json!({"name":"pin_source","description":"Keep an attachment view in context once, for this turn or across the session. One view per attachment. Audio pins retain a selector for listen.","inputSchema":schema_for!(humhum_schema::agent::PinSourceArgs)}),
            json!({"name":"unpin_source","description":"Release a pinned view without deleting the attachment.","inputSchema":schema_for!(humhum_schema::agent::UnpinSourceArgs)}),
            json!({"name":"analyze_source","description":"Local audio analysis. Estimate beats, tempo, onsets, chroma and levels for an attachment or video soundtrack.","inputSchema":schema_for!(humhum_schema::agent::SourceAnalysisArgs)}),
            json!({"name":"transcribe_source","description":"Estimate candidate melody and simultaneous pitches in a source window. Times in seconds. Verify before writing notes.","inputSchema":schema_for!(humhum_schema::agent::SourceAnalysisArgs)}),
            json!({"name":"inspect_source","description":"Open a session attachment source_id, candidate or URL to see its format and how to read it.","inputSchema":schema_for!(ReferenceInspectArgs)}),
            json!({"name":"read_source","description":"Read a URL, attachment source_id, candidate_id or inspected source_id. Video frame range uses seconds. Audio returns a listen selector. stems separates a window up to 15s into harmonic and percussive listen samples. Direct reads pick the first useful range by format. Follow next_read for more.","inputSchema":schema_for!(ReferenceReadArgs)}),
            json!({"name":REFERENCE_EDIT,"description":"Place already-read musical evidence on a project instrument track.","inputSchema":schema_for!(ReferenceEditArgs),"batchable":true}),
        ]);
        specs.push(json!({
            "name":"analyze_music",
            "description":"Per-bar notation, rests, lyric landings, repetition with transposition and rhythm overlap. Set measure for real per-bar levels, local audio and masking. Bars are inclusive from 1.",
            "inputSchema":schema_for!(humhum_schema::agent::AnalyzeMusicArgs),
        }));
        specs.push(json!({
            "name":"compare_audio",
            "description":"Local aligned measurements of equal duration clips, tracks, bus, renders, candidates or session audio/video soundtracks. No upload. Order baseline, optional repeat, then alternatives.",
            "inputSchema":schema_for!(humhum_schema::agent::CompareAudioArgs),
        }));
        specs.push(json!({
            "name":"read_note_candidates",
            "description":"Read a saved audition group on the current branch by UUID or unique 8-character prefix. Returns the original selection, note changes and temporary mix by version name. Read current notes with get_clip or query_notes before editing.",
            "inputSchema":schema_for!(humhum_schema::precision::ReadNoteCandidates),
        }));
        specs.push(json!({
            "name":"create_note_candidates",
            "description":"Create independent alternatives from the same source without editing the project. Use short descriptive names, a common project beat range and optional surrounding audition_range. Preserve lyrics, rhythm and backing for pitch choices. A comparison card with the original and alternatives appears automatically in chat. Individual audio IDs support listen. Only note changes can be applied. Identical temporary mix overrides for all melodic alternatives also apply to the reference.",
            "inputSchema":schema_for!(humhum_schema::precision::NoteCandidates),
        }));
        specs.push(json!({
            "name": "ask_user",
            "description": "Ask creative questions and wait for user_answers. Send one or more {id,question,options} with up to 4 options each. For playback attach audio_id from a session render (comparisons[].id, audio_render.id or a stem ID). Use candidate_id only for a create_note_candidates group. Make this the last call in the step. Skips and timeouts grant no approval. Never poll.",
            "inputSchema": schema_for!(humhum_schema::agent::AskUserArgs),
        }));
        specs.push(json!({
            "name": "working_memory",
            "description": "Read task notes with {} or replace only specified fields. Keep short decisions, unresolved issues and next actions across context compression. Host evidence is separate.",
            "inputSchema": schema_for!(humhum_schema::agent::WorkingMemoryUpdate),
        }));
        specs.push(json!({
            "name": "read_tool_result",
            "description": "Read a complete archived tool result or failure list in this session. Omit receipt_id to list receipts, optionally filtered by tool_name. Start with /result or /failures and follow returned item paths for nested fields. Reuse next_cursor with the same receipt_id and path for further pages.",
            "inputSchema": schema_for!(ReadToolResultArgs),
        }));
        specs.push(json!({
            "name": "list_agent_tools",
            "description": "List the exact tool names registered in the current agent session. Filter by prefix or search by object and intent with query for matching input schemas.",
            "inputSchema": schema_for!(ListAgentToolsArgs),
        }));
        specs.push(json!({
            "name": CHART,
            "description": "Render a version-bound SVG audio card in the conversation. Input is a generated preview or comparison. Use measured_spectrum with render or export receipt IDs to compare real FFT data. An optional proposal_id links an existing saved proposal.",
            "inputSchema": schema_for!(AudioChart),
        }));
        specs.push(json!({
            "name": SPEECH,
            "description": "Generate a playable speech card using the user's configured speech model. Text is spoken verbatim. Optional directions describe delivery, not additional text. This contacts a potentially billable external provider.",
            "inputSchema": schema_for!(SynthesizeSpeechArgs),
        }));
        specs.extend(media_specs());
        specs.push(json!({
            "name": VOCAL_PREVIEW,
            "description": "Show a playable local dry-singing card from a ready vocal phrase. Returns card ID and length. The audio remains in the app.",
            "inputSchema": schema_for!(VocalAudioArgs),
        }));
        specs.push(json!({
            "name": LISTEN,
            "description": "Listen to audio or compare samples. Ask a question and select visible audio IDs. Samples are numbered in order. Optional labels identify originals and candidates.",
            "inputSchema": schema_for!(ListenArgs),
        }));
        specs.push(json!({
            "name": HISTORY_AUDITION,
            "description": "Render a local playable excerpt of an immutable project version by commit hash or checkpoint. Leaves the current branch and HEAD in place.",
            "inputSchema": schema_for!(AuditionProjectVersionArgs),
        }));
    }
    specs
}

pub(super) struct ToolRun<'a> {
    pub parent: Option<&'a humhum_schema::precision::CandidateRef>,
    pub events: &'a RunEvents<'a>,
    pub mode: ApprovalMode,
    pub settings: &'a AgentSettings,
    pub client: HumhumClient,
    pub request_id: u64,
    pub render_directory: Option<&'a Path>,
    pub listen_transfer: std::sync::OnceLock<listen::Transfer>,
    pub storage:&'a Path,
    pub attachment_directory: &'a Path,
    pub attachments: &'a [SourceAttachment],
    pub automatic: bool,
}

mod ordinary;
pub(super) use ordinary::ordinary_edits;

pub(super) async fn handle(
    run: &ToolRun<'_>,
    name: &str,
    input: Value,
    call_id: String,
    binding: &ProjectVersion,
    control: &mut mpsc::Receiver<Control>,
) -> Option<Value> {
    let outcome = execute(run, name, &input, &call_id, binding, control).await;
    let result = match outcome {
        Ok(value) => value?,
        Err(error) => tool_error(name,&error),
    };
    if name != LISTEN || result.get("privateListenInput").is_none() {
        run.events.emit(json!({
            "kind": "tool_result", "callId": call_id, "name": name, "input": input, "result": result,
        }));
    }
    Some(result)
}

pub(super) fn tool_error(name:&str,error: &str) -> Value {
    if error.contains("project or branch changed") {
        json!({
            "error_code": "project_binding_changed",
            "error": "工程或分支已切换。请在当前工程重新发起请求。"
        })
    } else if error.contains("project version changed") {
        json!({
            "stale": true,
            "error_code": "reviewed_version_changed",
            "error": "操作所依据的工程版本已变化。请重新读取并准备该操作。"
        })
    } else {
        humhum_mcp::tools::failure_receipt(name,error)
    }
}

pub(super) const PREVIEW_ONLY: &str = "This turn refines an audition. Use create_note_candidates to preview changes. Only the user can apply a version.";

async fn execute(
    run: &ToolRun<'_>,
    name: &str,
    input: &Value,
    call_id: &str,
    binding: &ProjectVersion,
    control: &mut mpsc::Receiver<Control>,
) -> Result<Option<Value>, String> {
    if !desktop_exposes_mcp_tool(name) {
        return Ok(Some(json!({ "error_code": "unknown_tool", "error": "请使用桌面工程菜单执行此操作。" })));
    }
    if name=="compare_audio"{
        let a:humhum_schema::agent::CompareAudioArgs=serde_json::from_value(input.clone()).map_err(|e|e.to_string())?;
        if a.samples.len()<2+usize::from(a.repeat){return Err("需要基准和至少一个对照。".into())}
        let mut client=run.client.clone().with_command_guard(binding.clone(),call_id.into());
        let storage=run.render_directory.ok_or("缺少音频目录")?;
        let args=ListenArgs{query:"local measurements".into(),samples:a.samples,independent:false,blind:false,transcription:false,match_loudness:Some(false)};
        let selection=listen::Listening::prepare(run.storage,&mut client,storage,run.attachment_directory,run.attachments,args).await?;
        let encoded=selection.encode(&mut client,storage).await?;
        let mut metrics=tokio::task::spawn_blocking(move||super::perception::audio::compare(encoded,a.repeat)).await.map_err(|e|e.to_string())??;
        metrics["measured_at"]=json!(binding);
        return Ok(Some(metrics))
    }
    if name=="analyze_music"{
        let mut client=run.client.clone().with_command_guard(binding.clone(),call_id.into());
        return super::perception::analyze(&mut client,run.storage,binding.clone().into(),serde_json::from_value(input.clone()).map_err(|e|e.to_string())?).await.map(Some)
    }
    if name == "read_note_candidates" {
        let args = serde_json::from_value(input.clone()).map_err(|e| e.to_string())?;
        let storage = run.storage.to_owned();
        let branch = binding.branch.clone();
        let result = tokio::task::spawn_blocking(move || super::precision::read_candidates(&storage, &branch, args))
            .await.map_err(|e| e.to_string())?;
        let status = run.client.clone().get_agent_status().await.map_err(|e| e.to_string())?;
        if !status.version.is_some_and(|v| v.session_id == binding.session_id && v.branch == binding.branch) {
            return Err("project or branch changed".into());
        }
        return result.map(Some);
    }
    if name=="create_note_candidates" {
        let mut client=run.client.clone().with_project_binding(binding.clone(),call_id.into());
        let mut args: humhum_schema::precision::NoteCandidates =
            serde_json::from_value(input.clone()).map_err(|e|e.to_string())?;
        if let Some(parent) = run.parent {
            if args.parent.as_ref().is_some_and(|p| p.candidate_id != parent.candidate_id || p.index != parent.index) {
                return Err("本轮引用的试听版本已固定，不能切换修改对象。".into());
            }
            args.parent = Some(*parent);
        }
        return super::precision::create(&mut client,run.storage,binding.clone().into(),args).await.map(Some)
    }
    if !matches!(name, PROPOSAL | REFERENCE_EDIT | CHART | SPEECH | MUSIC | JUDGE | VOCAL_PREVIEW | LISTEN | HISTORY_AUDITION) && !common_tools().iter().any(|spec| spec.name == name) {
        return Ok(Some(json!({ "error_code": "unknown_tool", "error": "当前会话没有这个工具。请用 list_agent_tools 查询有效名称。" })));
    }

    let mut client = run.client.clone().with_project_binding(binding.clone(), call_id.into());
    let read_only = is_read_only_tool(name) || matches!(name, CHART | "render_vocal" | VOCAL_PREVIEW | HISTORY_AUDITION)
        || (name == "recording_control" && matches!(input["type"].as_str(), Some("status" | "measure_calibration")))
        || name == "render_and_analyze";
    if run.parent.is_some() && !read_only && !matches!(name, LISTEN | JUDGE) {
        return Err(PREVIEW_ONLY.into());
    }
    if name==PROPOSAL && let Some(old)=humhum_mcp::edits::operation(&mut client,input,None).await? {return Ok(Some(old))}
    let scope=humhum_state::precision::load(run.storage,&binding.branch)?;
    if scope.editable.is_some() && !read_only && !humhum_mcp::edits::is_edit(name)
        && !matches!(name,PROPOSAL|REFERENCE_EDIT|LISTEN|SPEECH|MUSIC|JUDGE|"export_audio"|"export_midi"|"export_dawproject"|"export_handoff"|"create_checkpoint") {
        return Err(format!("精细编辑仅允许选定音符字段。{name} 可能改变选区外内容，请用户先调整范围。"))
    }
    let is_plugin_insert = |name: &str, args: &Value| (name == "edit_effect_chain" && args["effect"]["type"] == "external_vst3") || (name=="set_track_source" && args["source"]["type"]=="plugin");
    let mut nested_steps = input["steps"].as_array().into_iter().flatten().chain(
        input["groups"].as_array().into_iter().flatten().flat_map(|group| group["steps"].as_array().into_iter().flatten()));
    let inserts_plugin = is_plugin_insert(name, input) || (name == PROPOSAL &&
        nested_steps.any(|step| is_plugin_insert(step["tool"].as_str().unwrap_or_default(), &step["args"])));
    let mut needs_approval = requires_approval(run.mode, name, read_only, inserts_plugin);
    let review_version = needs_approval && !matches!(name, LISTEN | SPEECH | MUSIC | JUDGE | "scan_vst3_plugins");
    let mut requires_exact = matches!(name, REFERENCE_EDIT | "patch_notes" | "undo" | "redo" | "move_branch_head");
    let mut expected = binding.clone();
    if (review_version && !requires_exact) || name == CHART {
        let status = client.get_agent_status().await.map_err(|error| error.to_string())?;
        expected = status.version.ok_or("daemon 缺少工程版本信息。")?;
        if expected.session_id != binding.session_id || expected.branch != binding.branch {
            return Err("project or branch changed".into());
        }
    }
    if name == CHART {
        let mut chart: AudioChart = serde_json::from_value(input.clone()).map_err(|error| error.to_string())?;
        if input.get("commands").is_some() || serde_json::to_vec(input).map_or(true, |bytes| bytes.len() > 80_000) {
            return Err("图表仅接受展示数据和已有提案 ID。".into());
        }
        let mut source = "generated";
        if let AudioChartData::MeasuredSpectrum { receipts } = &chart.data {
            let dir = run.render_directory.and_then(Path::parent).ok_or("缺少当前会话的回执目录。")?;
            chart.data = measured_spectrum(dir, receipts).await?;
            source = "engine";
        }
        if let Some(id) = chart.proposal_id {
            use humhum_schema::agent::{ProposalOperation, ProposalResult};
            let proposals = client.proposal_operation(&ProposalOperation::List).await.map_err(|error| error.to_string())?;
            if !matches!(proposals, ProposalResult::List { proposals } if proposals.iter().any(|item| item.id == id)) {
                return Err("当前工程找不到该待审提案。".into());
            }
        }
        run.events.emit(json!({
            "kind": "chart", "callId": call_id, "chart": { "schema_version": 1, "source": source, "version": expected, "data": chart },
        }));
        return Ok(Some(json!({"rendered": true})));
    }
    run.events.emit(json!({
        "kind": "tool_running", "callId": call_id, "name": name, "input": input,
        "phase": if read_only { "executing" } else { "validating" },
    }));
    validate_paths(name, input)?;
    let mut music = None;
    let audio = match name {
        SPEECH => {
            let args: SynthesizeSpeechArgs = serde_json::from_value(input.clone()).map_err(|error| error.to_string())?;
            media::validate_prompt(media::AudioKind::Speech, &args.text, args.instructions.as_deref())?;
            Some((media::AudioKind::Speech, run.settings.speech.as_ref().ok_or("请配置语音模型。")?, args.text, args.instructions, None))
        }
        MUSIC => {
            let args: GenerateMusicArgs = serde_json::from_value(input.clone()).map_err(|error| error.to_string())?;
            media::validate_prompt(media::AudioKind::Music, &args.prompt, None)?;
            let status = client.get_agent_status().await.map_err(|error| error.to_string())?;
            let placement_version = status.version.ok_or("daemon 缺少工程版本信息。")?;
            if placement_version.session_id != binding.session_id || placement_version.branch != binding.branch {
                return Err("project or branch changed".into());
            }
            let placement = media::capture_placement(&mut client, &placement_version, args.track_id, args.start_beat.unwrap_or(status.beat)).await?;
            music = args.music;
            Some((media::AudioKind::Music, run.settings.music.as_ref().ok_or("请配置音乐模型。")?, args.prompt, None, Some(placement)))
        }
        _ => None,
    };
    let mut judging = None;
    let mut listening = None;
    let mut group_receipts = Vec::new();
    let mut accepted_steps = Vec::new();
    let mut accepted_groups = None;
    let mut saved_proposal = None;
    let mut audition = None;
    let mut review = None;
    let (mut command, diffs, summary) = if name == "move_branch_head" {
        let args = serde_json::from_value(input.clone()).map_err(|error| error.to_string())?;
        let preview = client.project_history(&HistoryOperation::InspectMove { args }, None)
            .await.map_err(|error| error.to_string())?;
        expected = serde_json::from_value(preview["version"].clone()).map_err(|error| error.to_string())?;
        let movement = &preview["movement"];
        let short_hash = |field: &str| movement[field].as_str().and_then(|hash| hash.get(..12)).unwrap_or_default();
        let summary = format!("移动 {} 的 HEAD · {} → {}", movement["branch"].as_str().unwrap_or_default(),
            short_hash("from"), short_hash("to"));
        (None, json!([{ "summary": summary, "movement": movement }]), summary)
    } else if name == PROPOSAL || name == REFERENCE_EDIT || humhum_mcp::edits::is_edit(name) || humhum_mcp::edits::plannable_source(name,input) {
        use humhum_schema::{command::ProjectEditGroup, edits::EditGroup};
        let proposal = if name == PROPOSAL {
            serde_json::from_value::<ProjectEditsArgs>(input.clone()).map_err(|error| error.to_string())?
        } else {
            ProjectEditsArgs { operation_id:None,preview:false, summary: name.into(), steps: vec![humhum_mcp::edits::single_step(name, input.clone())?],
                groups: Vec::new(), audition_range: None }
        };
        if proposal.summary.len() > 1000 { return Err("编辑摘要过长。".into()); }
        if proposal.preview && !proposal.groups.is_empty() {return Err("preview accepts steps only".into());}
        let summary = if proposal.summary.is_empty() { "修改工程".into() } else { proposal.summary };
        let groups = if proposal.groups.is_empty() {
            vec![EditGroup { summary: summary.clone(), steps: proposal.steps }]
        } else {
            if !proposal.steps.is_empty() || proposal.audition_range.is_none() || proposal.groups.iter().any(|group| group.summary.trim().is_empty()) {
                return Err("独立分组需提供摘要和试听范围。".into());
            }
            proposal.groups
        };
        if groups.iter().map(|group| group.steps.len()).sum::<usize>() > 1024 { return Err("单次最多 1024 步。".into()); }
        let snapshot = client.get_project_state().await.map_err(|error| error.to_string())?;
        expected = snapshot.project_version.ok_or("工程缺少版本。")?;
        if call_id.starts_with("script-call:") && expected.sequence != binding.sequence {
            return Err("project version changed before script edit".into());
        }
        requires_exact = true;
        let profiles = if groups.iter().flat_map(|group| &group.steps).any(|step| step.tool == humhum_schema::edits::EditTool::SetTrackProfile) {
            client.list_profiles().await.map_err(|error| error.to_string())?
        } else { Vec::new() };
        let directory = run.render_directory.and_then(Path::parent).map(|directory| directory.join("sources"));
        let mut compiled = Vec::new();
        let original=(scope.editable.is_some() || !scope.locked.is_empty()).then(|| snapshot.state.clone());
        let mut state = snapshot.state;
        let base = (groups.len() > 1).then(|| state.clone());
        let mut independent = base.clone().map(humhum_state::ProjectStore::new);
        for group in groups {
            if run.automatic {
                let mut receipts = Vec::new();
                let mut commands = Vec::new();
                for step in group.steps {
                    let result = async {
                        validate_paths(step.tool.name(), &Value::Object(step.args.clone()))?;
                        let (edits,receipt,candidate)=ordinary::stage(&mut client,&state,&profiles,step.clone(),
                            directory.as_deref()).await?;
                        humhum_mcp::edits::validate_reads(&mut client,&edits,expected.clone().into()).await?;
                        if let Some(initial)=&original {humhum_state::precision::verify(&scope,initial,&candidate)?;}
                        state = candidate;
                        commands.extend(edits);
                        accepted_steps.push(step.clone());
                        Ok::<_,String>(receipt)
                    }.await;
                    receipts.push(result.unwrap_or_else(|e| tool_error(step.tool.name(), &e)));
                }
                if commands.is_empty() {return Ok(Some(json!({"steps":receipts})))}
                group_receipts.push(receipts);
                compiled.push(ProjectEditGroup { summary: group.summary, commands });
                continue;
            }
            if let Some(base) = &base { state.clone_from(base); }
            for step in &group.steps {
                validate_paths(step.tool.name(), &Value::Object(step.args.clone()))?;
            }
            let planned = humhum_mcp::edits::plan_group(&mut client, &mut state, &profiles, group.steps, |args| {
                let storage = directory.as_deref();
                async move {
                    let args = serde_json::from_value(args).map_err(|error| error.to_string())?;
                    let (command, provenance, _) = reference::prepare(storage.ok_or("缺少资料目录。")?, args).await?;
                    Ok((command, json!({"reference": provenance})))
                }
            }).await?;
            humhum_mcp::edits::validate_reads(&mut client,&planned.commands,expected.clone().into()).await?;
            if let Some(initial)=&original {humhum_state::precision::verify(&scope,initial,&state)?;}
            if let (Some(store), Some(base)) = (&mut independent, &base) {
                let batch = Command::Batch { commands: planned.commands.clone() };
                store.preview_rebased_command(base, batch.clone())
                    .map_err(|error| format!("分组需可独立采纳。有关联的编辑请放在同一组。{error}"))?;
                store.apply_command(batch).map_err(|error| error.to_string())?;
            }
            group_receipts.push(planned.results);
            compiled.push(ProjectEditGroup { summary: group.summary, commands: planned.commands });
        }
        let command = Command::Batch { commands: compiled.iter().flat_map(|group| group.commands.iter().cloned()).collect() };
        if proposal.preview {
            let mut preview = humhum_mcp::edits::preview_edit(
                &mut client,
                &command,
                expected.clone(),
                proposal.audition_range,
            )
            .await?;
            humhum_mcp::edits::attach_normalization(&mut preview, group_receipts.iter().flatten());
            return Ok(Some(preview));
        }
        let diffs = if needs_approval {
            let (diffs, impact) = client.preview_approval(&command, expected.clone()).await.map_err(|error| error.to_string())?;
            review = Some(impact);
            json!(diffs)
        } else { Value::Null };
        if let Some(range) = proposal.audition_range {
            if !range.start_beat.is_finite() || !range.end_beat.is_finite() || range.start_beat < 0.0 || range.end_beat <= range.start_beat {
                return Err("请输入有效的试听拍范围。".into());
            }
            audition = Some(super::proposals::Audition::new(compiled, range));
        }
        (Some(command), diffs, summary)
    } else if name == "set_vst3_parameters" && needs_approval {
        let target: humhum_schema::vst3::SetVst3ParametersArgs = serde_json::from_value(input.clone()).map_err(|error| error.to_string())?;
        let instance = target.instance_id.parse().map_err(|error: uuid::Error| error.to_string())?;
        let current = client.query_vst3_parameters(instance, None).await.map_err(|error| error.to_string())?;
        let mut summaries = Vec::new();
        for change in target.parameters {
            humhum_schema::numeric::Domain::Native.in_range(change.normalized_value,0.,1.)?;
            let p = current.iter().find(|p| p.param_id == Some(change.param_id)).ok_or("当前插件实例中没有该参数。")?;
            summaries.push(json!({"summary": format!("{}（{}） · 归一化 {:.4} → {:.4}", p.name, p.text, p.value, change.normalized_value)}));
        }
        (None, json!(summaries), "批量调节 VST3 参数".into())
    } else if name == "set_vst3_parameter" && needs_approval {
        let target: SetVst3ParameterArgs = serde_json::from_value(input.clone()).map_err(|error| error.to_string())?;
        let instance = target.instance_id.parse().map_err(|error: uuid::Error| error.to_string())?;
        let current = client.query_vst3_parameters(instance,Some(target.param_id)).await.map_err(|error| error.to_string())?
            .into_iter().find(|parameter| parameter.param_id == Some(target.param_id))
            .ok_or("当前插件实例中没有该参数。")?;
        let description = format!("{}（{}） · 归一化 {:.4} → {:.4}", current.name, current.text,
            current.value, humhum_schema::numeric::Domain::Native.in_range(target.normalized_value,0.,1.)?);
        (None, json!([{ "summary": description }]), "调节 VST3 参数".into())
    } else if name == JUDGE {
        let prepared=super::decision::Prepared::new(run,&mut client,input).await?;
        let model=run.settings.decision.as_ref().ok_or("未配置音频判断模型。")?;
        let summary=format!("向 {} 发送判断请求，可能产生费用",model.model.label);
        let diffs=json!(prepared.review);
        judging=Some(prepared);
        (None,diffs,summary)
    } else if name == LISTEN {
        let args: ListenArgs = serde_json::from_value(input.clone()).map_err(|error| error.to_string())?;
        let model = run.settings.listen_target().ok_or("请配置听辨模型。")?;
        let storage = run.render_directory.ok_or("本轮缺少试听渲染目录。")?;
        let selection = listen::Listening::prepare(run.storage, &mut client, storage,
            run.attachment_directory, run.attachments, args).await?;
        if selection.only_attachments() { needs_approval = false; }
        let diffs = selection.review();
        let summary = if run.settings.native_listen {
            format!("向主模型 {} 发送 {} 段音频，音频会随对话上下文重发", model.model.label, diffs.len())
        } else {
            format!("向 {} 发送 {} 段音频", model.model.label, diffs.len())
        };
        listening = Some(selection);
        (None, json!(diffs), summary)
    } else if let Some((kind, model, _, _, _)) = &audio {
        let title = if *kind == media::AudioKind::Speech { "合成语音" } else { "生成音乐" };
        let note=if music.as_ref().is_some_and(|m|m.store) {"，允许服务端保留本次交互用于接续"} else {""};
        let source=if music.as_ref().is_some_and(|m|m.reference_id.is_some()) {"及参考音频"} else {""};
        (None, json!([{ "summary": format!("向 {} 发送生成请求{source}{note}，可能产生费用", model.model.label) }]), title.into())
    } else {
        (None, Value::Null, name.into())
    };

    if needs_approval || audition.is_some() {
        let proposal = audition.as_ref().map(|audition| json!({
            "range": audition.range,
            "groups": audition.groups.iter().map(|group| &group.summary).collect::<Vec<_>>(),
        }));
        let mut event = json!({
            "kind": if needs_approval { "approval" } else { "tool_running" }, "callId": call_id,
            "name": name, "input": input, "diffs": diffs, "summary": summary, "version": expected, "proposal": proposal,
        });
        if run.automatic {
            event["input"]["steps"] = json!(accepted_steps);
            event["summary"] = json!(format!("批量编辑 · {} 项通过校验", accepted_steps.len()));
        }
        if let Some(review) = review { event["review"] = json!(review); }
        if needs_approval { event["approvalId"] = json!(run.request_id); }
        run.events.emit(event);
        let mut poll = tokio::time::interval(Duration::from_millis(500));
        poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let expires = tokio::time::sleep(Duration::from_secs(600));
        tokio::pin!(expires);
        let mut preview_request = audition.as_ref().map(|audition| ((0..audition.groups.len()).collect::<Vec<_>>(), None));
        let mut reviewed_selection = preview_request.as_ref().map(|(selection, _)| selection.clone());
        let allowed = 'approval: loop {
            if let Some((selection, regenerate)) = preview_request.take()
                && let Some(audition) = audition.as_mut() {
                let mut loading = json!({ "kind": "proposal_preview", "callId": call_id, "selection": selection, "loading": true });
                if needs_approval && reviewed_selection.as_ref() != Some(&selection) {
                    let selected = async {
                        let command = audition.command(&selection)?;
                        client.preview_approval(&command, expected.clone()).await.map_err(|error| error.to_string())
                    }.await;
                    match selected {
                        Ok((diffs, review)) => {
                            loading["review"] = json!(review);
                            loading["diffs"] = json!(diffs);
                            reviewed_selection = Some(selection.clone());
                        }
                        Err(error) => {
                            reviewed_selection = None;
                            run.events.emit(json!({ "kind": "proposal_preview", "callId": call_id,
                                "selection": selection, "error": error }));
                            continue;
                        }
                    }
                }
                run.events.emit(loading);
                let storage = run.render_directory.ok_or("本轮缺少试听渲染目录。")?;
                let render = audition.render(client.clone(), storage, expected.clone(), selection.clone(), regenerate);
                tokio::pin!(render);
                let result = loop {
                    tokio::select! {
                        result = &mut render => break result,
                        _ = &mut expires => {
                            if needs_approval {
                                return Ok(Some(json!({"denied": true, "reason": "审批等待已超时。"})));
                            }
                            break Err("试听渲染已超时。".into());
                        }
                        interrupted = control.recv() => match interrupted {
                            Some(Control::Cancel) | None => return Ok(None),
                            Some(Control::Decision { approval_id, allowed: false, .. }) if needs_approval && approval_id == run.request_id => break 'approval false,
                            _ => continue,
                        },
                    }
                };
                let mut event = json!({ "kind": "proposal_preview", "callId": call_id, "selection": selection });
                match result {
                    Ok(comparison) => event["comparison"] = json!(comparison),
                    Err(error) => event["error"] = json!(error),
                }
                run.events.emit(event);
            }
            if !needs_approval { break true; }
            tokio::select! {
                message = control.recv() => match message {
                    Some(Control::Decision { approval_id, allowed, selection }) if approval_id == run.request_id => {
                        if allowed && let Some(audition) = &audition {
                            let Some(selected) = selection.as_ref().filter(|value| Some(*value) == reviewed_selection.as_ref())
                                .and_then(|selection| audition.approved_command(selection)) else {
                                run.events.emit(json!({ "kind": "proposal_preview", "callId": call_id,
                                    "error": "请先生成与当前勾选项一致的试听。" }));
                                continue;
                            };
                            accepted_groups = selection.clone();
                            command = Some(selected);
                        }
                        break allowed;
                    }
                    Some(Control::PreviewProposal { approval_id, selection, regenerate }) if approval_id == run.request_id && audition.is_some() => {
                        preview_request = Some((selection, regenerate));
                    }
                    Some(Control::SaveProposal { approval_id, selection }) if approval_id == run.request_id && audition.is_some() => {
                        let Some(audition) = &audition else { continue };
                        let storage = run.render_directory.ok_or("本轮缺少试听渲染目录。")?;
                        let result = audition.save(client.clone(), storage, expected.clone(), &summary, selection).await;
                        let mut event = json!({ "kind": "proposal_saved", "callId": call_id });
                        match result {
                            Ok(id) => {
                                saved_proposal = Some(id);
                                event["savedProposalId"] = json!(id);
                            }
                            Err(error) => event["error"] = json!(error),
                        }
                        run.events.emit(event);
                    }
                    Some(Control::Decision { .. } | Control::PreviewProposal { .. } | Control::SaveProposal { .. }) => continue,
                    Some(Control::Cancel) | None => return Ok(None),
                },
                _ = &mut expires => return Ok(Some(json!({"denied": true, "reason": "审批等待已超时。"}))),
                _ = poll.tick(), if review_version => {
                    let current = client.get_agent_status().await.map_err(|error| error.to_string())?.version;
                    if current.as_ref() != Some(&expected) {
                        return Ok(Some(json!({
                            "stale": true, "error": "审批期间工程已变化，需刷新并确认新提案。",
                            "reviewed": expected, "current": current,
                        })));
                    }
                }
            }
        };
        if !allowed {
            return Ok(Some(json!({
                "denied": true, "reason": "用户拒绝此操作。", "proposal_id": saved_proposal,
                "humhum_approval": { "decision": "denied", "approval_id": run.request_id, "reviewed": expected },
            })));
        }
        if review_version {
            let now = client.get_agent_status().await.map_err(|error| error.to_string())?.version;
            if now.as_ref() != Some(&expected) {
                return Ok(Some(json!({
                    "stale": true, "error": "审批期间工程已变化，需刷新并确认新提案。",
                    "reviewed": expected, "current": now,
                })));
            }
        }
    }
    run.events.emit(json!({
        "kind": "tool_running", "callId": call_id, "name": name, "phase": "executing",
        "summary": (command.is_some() || name == LISTEN).then_some(&summary),
        "diffs": (name == LISTEN).then_some(&diffs),
    }));
    let decision = needs_approval.then(|| json!({
        "decision": "approved", "approval_id": run.request_id, "reviewed": expected,
    }));
    let resource_op = |op: &str| matches!(op,
        "set_track_source" | "load_instruments" | "set_vst3_parameters" | "set_vst3_parameter" | "add_track" | "submit_vocal_score" | "edit_effect_chain"
        | "call_adapter_capability" | "render_and_analyze" | "probe_instrument" | "export_audio" | "export_handoff" | "scan_vst3_plugins"
    );
    let measure = resource_op(name) || input["steps"].as_array().is_some_and(|steps|
        steps.iter().any(|s|resource_op(s["tool"].as_str().unwrap_or_default())));
    let baseline=if measure { Some(crate::performance::baseline(run.client.clone()).await) } else { None };
    let result = if let Some(prepared)=judging {
        let job=prepared.execute(run,&mut client,binding);
        tokio::pin!(job);
        loop {
            tokio::select! {
                result=&mut job=>break result,
                command=control.recv()=>if matches!(command,None|Some(Control::Cancel)){return Ok(None)}
            }
        }
    } else if let Some(listening) = listening {
        let storage = run.render_directory.ok_or("本轮缺少试听音频目录。")?;
        let (audio, files) = {
            let encode = listening.transfer(&mut client, storage);
            tokio::pin!(encode);
            loop {
                tokio::select! {
                    result = &mut encode => break result?,
                    message = control.recv() => match message {
                        Some(Control::Cancel) | None => return Ok(None),
                        Some(Control::Decision { .. } | Control::PreviewProposal { .. } | Control::SaveProposal { .. }) => continue,
                    }
                }
            }
        };
        let version = client.get_agent_status().await.map_err(|error| error.to_string())?.version
            .ok_or("daemon 缺少工程版本信息。")?;
        if version.session_id != binding.session_id || version.branch != binding.branch ||
           (version.sequence!=binding.sequence && audio["samples"].as_array().is_some_and(|s|s.iter().any(|w|w["liveProject"]==true))) {
            return Err("Project changed while preparing audio. Refresh and retry the requested range.".into());
        }
        run.listen_transfer.set(files).map_err(|_| "听辨文件重复移交。")?;
        Ok(json!({ "privateListenInput": audio }))
    } else if name == HISTORY_AUDITION {
        let args: AuditionProjectVersionArgs = serde_json::from_value(input.clone()).map_err(|error| error.to_string())?;
        media::historical_preview(run.storage, &mut client, args).await.map(|(audio, commit)| {
            let preview = serde_json::to_value(audio).unwrap_or(Value::Null);
            run.events.emit(json!({"kind":"audio","callId":call_id,"audio":preview}));
            json!({"sample":{"id":preview["id"]},"audio_id":preview["id"],"seconds":preview["seconds"],"commit":commit})
        })
    } else if name == "audition_range" {
        let mut args: humhum_schema::takes::RangeAudition = serde_json::from_value(input.clone()).map_err(|e| e.to_string())?;
        args.include_audio = true;
        let (mut result, wav) = client.audition_range(&args).await.map_err(|e| e.to_string())?;
        let artifact = media::local_preview(run.storage, wav, media::AudioKind::Audition, "humhum").await?;
        let preview = serde_json::to_value(artifact).map_err(|e| e.to_string())?;
        run.events.emit(json!({"kind":"audio","callId":call_id,"audio":preview}));
        result["audio_id"] = preview["id"].clone();
        Ok(result)
    } else if name == VOCAL_PREVIEW {
        let wav = read_vocal_audio(&mut client, input.clone()).await?;
        media::local_preview(run.storage, wav, media::AudioKind::Vocal, "DiffSinger / CPU").await.map(|audio| {
            let preview = serde_json::to_value(audio).unwrap_or(Value::Null);
            run.events.emit(json!({"kind":"audio","callId":call_id,"audio":preview}));
            json!({"sample":{"id":preview["id"]},"audio_id":preview["id"],"seconds":preview["seconds"],"rendered":true,"model":preview["model"]})
        })
    } else if let Some((kind, model, text, directions, placement)) = audio {
        let started=std::time::Instant::now();
        let generate = media::generate(run.storage, &run.settings.network, media::GenerateAudio {
            kind, model, text: &text, directions: directions.as_deref(), placement, music: music.as_ref(), client: &mut client, version: binding,
        });
        tokio::pin!(generate);
        let generated = loop {
            tokio::select! {
                response = &mut generate => break response,
                control = control.recv() => match control {
                    Some(Control::Cancel) | None => return Ok(None),
                    Some(Control::Decision { .. } | Control::PreviewProposal { .. } | Control::SaveProposal { .. }) => continue,
                }
            }
        };
        run.events.emit(json!({"kind":"service_usage","service":{
            "role":if kind==media::AudioKind::Speech {"speech"}else{"music"},
            "id":format!("{}/{}",model.model.id.provider_id,model.model.id.slug),
            "rates":model.model.rates,"ok":generated.is_ok(),"ms":started.elapsed().as_millis(),"attempt":1
        }}));
        generated.map(|audio| {
            let preview = serde_json::to_value(&audio).unwrap_or(Value::Null);
            run.events.emit(json!({"kind": "audio", "callId": call_id, "audio": preview}));
            json!({"sample":{"id":preview["id"]},"audio_id": preview["id"], "seconds": preview["seconds"], "model": preview["model"], "rendered": true,
                "generation":preview["generation"], "summary": "音频已生成并显示在对话卡片中。"})
        })
    } else {
        if review_version || requires_exact {
            client = client.with_command_guard(expected.clone(), call_id.into());
        }
        if name == "render_and_analyze" {
            let mut args: AgentRenderArgs = serde_json::from_value(input.clone()).map_err(|error| error.to_string())?;
            if !args.windows.is_empty() && (args.repeat || !args.variants.is_empty()) {
                return Err("Use windows on one bounce. Run independent variant comparisons separately.".into());
            }
            client = client.with_measurements(std::mem::take(&mut args.windows),args.exact);
            if !args.exact && !args.repeat && args.variants.is_empty() && args.stem_track_ids.is_empty() {
                client = client.with_range_preview();
            }
            if args.capture_audio || !args.stem_track_ids.is_empty() || args.review || args.bars.is_some() || args.repeat || !args.variants.is_empty() {
                let storage = run.render_directory.ok_or("本轮缺少试听渲染目录。")?;
                render_audio::render(&mut client, storage, args).await
            } else {
                dispatch_tool(&mut client, name, json!({"start_beat":args.start_beat,"end_beat":args.end_beat})).await
            }
        } else if let Some(command) = command {
            if name==PROPOSAL && input.get("operation_id").is_some(){
                let steps=group_receipts.iter().enumerate().filter(|(i,_)|accepted_groups.as_ref().is_none_or(|g|g.contains(i))).flat_map(|(_,s)|s.iter().cloned()).collect();
                let mut receipt=humhum_mcp::edits::operation(&mut client,input,Some(humhum_schema::query::EditSubmission{version:expected.clone().into(),command,steps})).await?.ok_or("没有收到提交回执")?;
                if let Some(id)=saved_proposal && receipt["replayed"]!=true && !receipt["committed_version"].is_null(){
                    let version=serde_json::from_value(receipt["committed_version"].clone()).map_err(|e|e.to_string())?;
                    if let Err(e)=run.client.clone().proposal_operation(&humhum_schema::agent::ProposalOperation::Complete{id,version}).await{receipt["proposal_save_warning"]=json!(e.to_string())}
                    receipt["proposal_id"]=json!(id);
                }
                if let Some(groups)=accepted_groups{receipt["accepted_groups"]=json!(groups);}
                Ok(receipt)
            } else {match client.execute_command(&command).await {
                Ok(committed) => {
                    let mut result = vocal_write_ids(&command);
                    if result.is_null() {
                        result = json!({});
                    } else {
                        result["render_scheduled"] = json!(true);
                    }
                    if let (Some(id), Some(version)) = (saved_proposal, committed.project_version.clone()) {
                        let mut unguarded = run.client.clone();
                        if let Err(error) = unguarded.proposal_operation(&humhum_schema::agent::ProposalOperation::Complete {
                            id, version: version.into(),
                        }).await {
                            result["proposal_save_warning"] = json!(error.to_string());
                        }
                    }
                    if let Some(id) = saved_proposal { result["proposal_id"] = json!(id); }
                    result["revision"] = json!(committed.revision);
                    result["committed_version"] = json!(committed.project_version);
                    result["diffs"] = json!(committed.diffs);
                    if !group_receipts.is_empty() {
                        let steps: Vec<_> = group_receipts.into_iter().enumerate()
                            .filter(|(index, _)| accepted_groups.as_ref().is_none_or(|selected| selected.contains(index)))
                            .flat_map(|(_, steps)| steps).collect();
                        if name == PROPOSAL {
                            result["steps"] = json!(steps);
                            if let Some(selected) = &accepted_groups {
                                result["accepted_groups"] = json!(selected);
                            }
                        }
                        else if let Some(fields) = steps.first().and_then(Value::as_object) {
                            for (key, value) in fields { result[key] = value.clone(); }
                        }
                    }
                    Ok(result)
                }
                Err(error) => Err(error.to_string()),
            }}
        } else {
            dispatch_tool(&mut client, name, input.clone()).await.map_err(|error| error.to_string())
        }
    };
    let mut result = result.unwrap_or_else(|error| tool_error(name,&error));
    if let Some(baseline) = baseline && result.is_object() {
        attach_resources(&mut result, baseline).await;
    }
    match (&mut result, decision) {
        (Value::Object(fields), Some(decision)) => { fields.insert("humhum_approval".into(), decision); }
        (Value::Object(fields), None) => { fields.remove("humhum_approval"); }
        (_, Some(decision)) => result = json!({ "result": result, "humhum_approval": decision }),
        (_, None) => {}
    }
    if matches!(name, "render_and_analyze" | "export_audio") {
        let telemetry = result.get("telemetry").unwrap_or(&result);
        if let (Some(meter), Some(peak), Some(range)) = (
            telemetry["integrated_lufs"].as_f64(),
            telemetry["true_peak_dbtp"].as_f64(),
            telemetry["dynamic_range_lu"].as_f64(),
        ) {
            let chart = AudioChart {
                title: "离线渲染分析".into(),
                data: AudioChartData::BounceTelemetry {
                    integrated_lufs: meter as f32,
                    true_peak_dbtp: peak as f32,
                    dynamic_range_lu: range as f32,
                    waveform: serde_json::from_value(telemetry["waveform_peaks"].clone()).unwrap_or_default(),
                },
                proposal_id: None,
            };
            run.events.emit(json!({
                "kind": "chart", "callId": call_id, "chart": { "schema_version": 1, "source": "engine", "version": result.get("version").cloned().unwrap_or_else(|| json!(expected)), "data": chart },
            }));
        }
    }
    Ok(Some(result))
}

async fn measured_spectrum(directory: &Path, receipts: &[humhum_schema::agent::SpectrumReceipt]) -> Result<AudioChartData, String> {
    use humhum_schema::agent::SpectrumSeries;
    if !(1..=4).contains(&receipts.len()) { return Err("选择 1–4 个测量回执。".into()); }
    let mut series = Vec::new();
    for item in receipts {
        let id = &item.receipt_id;
        if !id.strip_prefix("r_").is_some_and(|s| s.len() == 12 && s.bytes().all(|b| b.is_ascii_hexdigit())) {
            return Err("无效的测量回执 ID。".into());
        }
        let mut entries = tokio::fs::read_dir(directory).await.map_err(|e| e.to_string())?;
        let mut path = None;
        while let Some(entry) = entries.next_entry().await.map_err(|e| e.to_string())? {
            let filename = entry.file_name();
            let Some((stamp, tail)) = filename.to_str().and_then(|s| s.split_once('-')) else { continue; };
            if stamp.len() == 13 && stamp.bytes().all(|b| b.is_ascii_digit())
                && ["render_and_analyze", "export_audio"].iter().any(|tool| tail == format!("{tool}-{id}.json")) {
                path = Some(entry.path());
                break;
            }
        }
        let bytes = tokio::fs::read(path.ok_or_else(|| format!("当前会话没有测量回执 {id}"))?).await.map_err(|e| e.to_string())?;
        let receipt: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        let bands: Vec<humhum_schema::SpectrumBand> = serde_json::from_value(receipt["result"]["spectrum"].clone())
            .map_err(|e| format!("回执 {id} 缺少频谱数据: {e}"))?;
        if bands.is_empty() { return Err(format!("回执 {id} 没有频段数据")); }
        series.push(SpectrumSeries { label: item.label.clone().unwrap_or_else(|| id.clone()),
            points: bands.into_iter().map(|band| [band.center_hz, band.magnitude_db]).collect() });
    }
    Ok(AudioChartData::EqMasking { low_hz: 20.0, high_hz: 20.0, series })
}

fn is_regular_edit(name: &str) -> bool {
    humhum_mcp::edits::is_edit(name)
        || matches!(
            name,
            PROPOSAL | REFERENCE_EDIT | "set_track_source" | "load_instruments" | "submit_vocal_score" | "edit_vocal_score" | "create_checkpoint"
        )
}

fn requires_approval(mode: ApprovalMode, name: &str, read_only: bool, inserts_plugin: bool) -> bool {
    if name == LISTEN { return mode == ApprovalMode::Proposal; }
    name == "move_branch_head"
        || (mode != ApprovalMode::Full && (inserts_plugin || (!read_only && (mode == ApprovalMode::Proposal || !is_regular_edit(name)))))
}

fn validate_paths(
    name: &str,
    input: &Value,
) -> Result<(), String> {
    let export = match name {
        "export_audio" | "export_midi" => Some(&input["path"]),
        "dawproject" if input["operation"] == "export" => Some(&input["destination_path"]),
        _ => None,
    };
    if let Some(value)=export {
        let file=value.as_str().ok_or("请提供导出文件名")?;
        return humhum_paths::validate_name(file).map_err(|e|e.to_string())
    }
    match name {
        "dawproject" => {
            for field in ["source_path", "destination_path"] {
                if let Some(path) = input[field].as_str() {
                    humhum_paths::validate_relative(path).map_err(|e| e.to_string())?;
                }
            }
        }
        "import_media" => {
            for path in input["paths"].as_array().into_iter().flatten() {
                humhum_paths::validate_relative(path.as_str().ok_or("缺少文件名")?).map_err(|e| e.to_string())?;
            }
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use humhum_schema::agent::SpectrumReceipt;

    #[test]
    fn session_authorization_covers_edits_and_listening() {
        for name in [PROPOSAL, LISTEN] {
            assert!(requires_approval(ApprovalMode::Proposal, name, false, false));
            assert!(!requires_approval(ApprovalMode::Session, name, false, false));
            assert!(!requires_approval(ApprovalMode::Full, name, false, false));
        }
        assert!(requires_approval(ApprovalMode::Session, PROPOSAL, false, true));
        assert!(!requires_approval(ApprovalMode::Full, PROPOSAL, false, true));
        assert!(requires_approval(ApprovalMode::Proposal, "set_track_source", false, false));
        assert!(!requires_approval(ApprovalMode::Session, "set_track_source", false, false));
        assert!(requires_approval(ApprovalMode::Session, "set_track_source", false, true));
        assert!(!requires_approval(ApprovalMode::Full, "set_track_source", false, true));
        assert!(requires_approval(ApprovalMode::Proposal, "create_checkpoint", false, false));
        assert!(!requires_approval(ApprovalMode::Session, "create_checkpoint", false, false));
        assert!(requires_approval(ApprovalMode::Full, "move_branch_head", false, false));
    }

    #[test]
    fn project_file_tools_are_exposed_only_through_mcp() {
        let desktop = specs();
        let desktop = desktop.as_array().unwrap();
        let mcp = humhum_mcp::list_tools();
        for name in ["list_sources", "pin_source", "unpin_source", "inspect_source", "read_source", "analyze_source", "transcribe_source"] {
            assert!(desktop.iter().any(|tool| tool["name"] == name));
            assert!(!mcp.iter().any(|tool| tool.name == name));
        }
        for name in ["open_project", "save_project", "new_project"] {
            assert!(mcp.iter().any(|tool| tool.name == name));
            assert!(!desktop.iter().any(|tool| tool["name"] == name));
            assert!(!desktop_exposes_mcp_tool(name));
        }
        assert!(desktop.iter().any(|tool| tool["name"] == "get_project_overview" && tool["parallelRead"] == true));
        assert!(desktop.iter().any(|tool| tool["name"] == "audition_range" && tool["parallelRead"] != true));
        assert!(desktop.iter().any(|tool| tool["name"] == "write_notes" && tool["batchable"] == true));
        assert!(desktop.iter().any(|tool| tool["name"] == PROPOSAL && tool["batchable"] != true));
    }

    #[tokio::test]
    async fn comparison_reads_fft_from_the_selected_session_receipts_in_order() {
        let directory = std::env::temp_dir().join(format!("humhum-spectrum-{}", uuid::Uuid::new_v4()));
        tokio::fs::create_dir(&directory).await.unwrap();
        let mut refs = Vec::new();
        for (index, tool) in ["export_audio", "render_and_analyze"].iter().enumerate() {
            let id = format!("r_{index:012x}");
            let path = directory.join(format!("1234567890123-{tool}-{id}.json"));
            tokio::fs::write(path, json!({"result":{"spectrum":[
                {"center_hz":440,"magnitude_db":-20.0 - index as f32}
            ]}}).to_string()).await.unwrap();
            refs.push(SpectrumReceipt { receipt_id: id, label: Some(format!("take {index}")) });
        }
        let AudioChartData::EqMasking { series, .. } = measured_spectrum(&directory, &refs).await.unwrap() else { panic!("expected spectrum"); };
        assert_eq!(series[0].points, vec![[440.0,-20.0]]);
        assert_eq!(series[1].points, vec![[440.0,-21.0]]);
        assert_eq!(series[1].label, "take 1");
        refs[0].receipt_id = "r_00000000000f".into();
        assert!(measured_spectrum(&directory, &refs).await.is_err());
        tokio::fs::remove_dir_all(directory).await.unwrap();
    }
}
