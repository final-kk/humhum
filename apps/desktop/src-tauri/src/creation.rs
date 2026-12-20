use super::{DesktopState, ensure_client};
use base64::{Engine, engine::general_purpose::STANDARD};
use humhum_api::pb::ProjectVersion;
use humhum_schema::creation::HummedNote;
use humhum_schema::{BeatRange, Command, creation::*};
use serde::Serialize;
use std::sync::Arc;
use std::{
    collections::HashMap,
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use tauri::State;
use uuid::Uuid;

static TRANSCRIPTIONS: LazyLock<Mutex<HashMap<Uuid, Arc<AtomicBool>>>> =
    LazyLock::new(Mutex::default);

#[tauri::command]
pub(crate) async fn control_jam(
    state: State<'_, Arc<DesktopState>>,
    request: JamRequest,
    expected_version: ProjectVersion,
) -> Result<JamReport, String> {
    ensure_client(&state)
        .await?
        .with_command_guard(expected_version, Uuid::new_v4().to_string())
        .control_jam(&request)
        .await
        .map_err(|e| e.to_string())
}

async fn preview(state:&State<'_,Arc<DesktopState>>, expected:&ProjectVersion)->Result<tempfile::TempDir,String>{
    let active=ensure_client(state).await?.get_workspace().await.map_err(|e|e.to_string())?.active
        .filter(|project|project.instance_id==expected.session_id).ok_or("工程已切换")?;
    humhum_paths::ProjectPaths::open(std::path::Path::new(&active.root)).and_then(|p|p.preview()).map_err(|e|e.to_string())
}

#[tauri::command]
pub(crate) async fn humming_source(
    state: State<'_, Arc<DesktopState>>,
    clip_id: humhum_schema::ClipId,
    range: BeatRange,
    expected_version: ProjectVersion,
) -> Result<tauri::ipc::Response, String> {
    let dir = preview(&state,&expected_version).await?;
    let path = dir.path().join("source.wav");
    let mut client = ensure_client(&state)
        .await?
        .with_command_guard(expected_version, Uuid::new_v4().to_string());
    client
        .render_clip_range(
            clip_id, range,
            path.to_str().ok_or("无效的试听文件路径")?,
            96 * 1024 * 1024,
        )
        .await
        .map_err(|e| e.to_string())?;
    Ok(tauri::ipc::Response::new(
        tokio::fs::read(path).await.map_err(|e| e.to_string())?,
    ))
}

#[tauri::command]
pub(crate) async fn transcribe_humming(job: Uuid, pcm: String) -> Result<Vec<HummedNote>, String> {
    if pcm.len() > humhum_vocal::humming::RATE * 120 * 2 * 4 / 3 + 4 {
        return Err("单次转写最多两分钟".into());
    }
    let cancelled = Arc::new(AtomicBool::new(false));
    {
        let mut jobs = TRANSCRIPTIONS.lock().map_err(|_| "转写任务锁错误")?;
        if jobs.contains_key(&job) {
            return Err("重复的转写任务".into());
        }
        jobs.insert(job, Arc::clone(&cancelled));
    }
    let result = tokio::task::spawn_blocking(move || {
        let raw = STANDARD.decode(pcm).map_err(|e| e.to_string())?;
        let (pairs, tail) = raw.as_chunks::<2>();
        if !tail.is_empty() {
            return Err("无效的录音数据".into());
        }
        let samples: Vec<_> = pairs
            .iter()
            .map(|p| f32::from(i16::from_le_bytes(*p)) / 32768.)
            .collect();
        let dll = std::env::var_os("HUMHUM_ORT_DLL")
            .map(std::path::PathBuf::from)
            .unwrap_or(
                std::env::current_exe()
                    .map_err(|e| e.to_string())?
                    .with_file_name("onnxruntime.dll"),
            );
        humhum_vocal::humming::transcribe(&samples, &dll, || cancelled.load(Ordering::Relaxed))
    })
    .await;
    TRANSCRIPTIONS
        .lock()
        .map_err(|_| "转写任务锁错误")?
        .remove(&job);
    result.map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) fn cancel_humming(job: Uuid) -> Result<(), String> {
    if let Some(flag) = TRANSCRIPTIONS
        .lock()
        .map_err(|_| "转写任务锁错误")?
        .get(&job)
    {
        flag.store(true, Ordering::Relaxed);
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn arrangement_candidates(
    state: State<'_, Arc<DesktopState>>,
    request: ArrangementRequest,
    expected_version: ProjectVersion,
) -> Result<Vec<ArrangementCandidate>, String> {
    let snapshot = ensure_client(&state)
        .await?
        .get_project_state()
        .await
        .map_err(|e| e.to_string())?;
    if snapshot.project_version.as_ref() != Some(&expected_version) {
        return Err("工程已更改，请重新生成编配".into());
    }
    humhum_edit::creation::arrangements(&snapshot.state, &request)
}

#[derive(Serialize)]
pub(crate) struct RenderedCandidate {
    audio: String,
    lufs: f32,
}

#[tauri::command]
pub(crate) async fn generate_drum_edit(
    state: State<'_, Arc<DesktopState>>,
    track_id: humhum_schema::TrackId,
    clip_id: humhum_schema::ClipId,
    range: BeatRange,
    recipe: DrumRecipe,
    expected_version: ProjectVersion,
) -> Result<Command, String> {
    let snapshot = ensure_client(&state)
        .await?
        .get_project_state()
        .await
        .map_err(|e| e.to_string())?;
    if snapshot.project_version.as_ref() != Some(&expected_version) {
        return Err("工程已更改，请重新生成".into());
    }
    humhum_edit::creation::arrange_drums(&snapshot.state, track_id, clip_id, range, recipe)
}

#[tauri::command]
pub(crate) async fn render_creation_candidate(
    state: State<'_, Arc<DesktopState>>,
    command: Command,
    range: BeatRange,
    expected_version: ProjectVersion,
) -> Result<RenderedCandidate, String> {
    let dir = preview(&state,&expected_version).await?;
    let path = dir.path().join("preview.wav");
    let reply = ensure_client(&state)
        .await?
        .render_proposal_excerpt(
            expected_version,
            Some(&command),
            range,
            path.to_str().ok_or("无效的试听文件路径")?,
        )
        .await
        .map_err(|e| e.to_string())?;
    let bytes = tokio::fs::read(path).await.map_err(|e| e.to_string())?;
    Ok(RenderedCandidate {
        audio: STANDARD.encode(bytes),
        lufs: reply.telemetry.integrated_lufs,
    })
}
