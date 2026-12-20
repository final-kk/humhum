use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
};
use tauri::{AppHandle, Manager};
use uuid::Uuid;

pub const MAX_ATTACHMENTS: usize = 4;
const MAX_IMAGE_BYTES: usize = 5 * 1024 * 1024;
const MAX_REFERENCE_BYTES: usize = 20 * 1024 * 1024;
const MAX_SESSION_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
enum SourceMedia {
    #[serde(rename = "image/png")]
    Png,
    #[serde(rename = "image/jpeg")]
    Jpeg,
    #[serde(rename = "image/webp")]
    Webp,
    #[serde(rename = "application/pdf")]
    Pdf,
    #[serde(rename = "audio/wav")]
    Wav,
    #[serde(rename = "audio/mpeg")]
    Mp3,
    #[serde(rename = "audio/flac")]
    Flac,
    #[serde(rename = "audio/mp4")]
    M4a,
    #[serde(rename = "video/mp4")]
    Mp4,
    #[serde(rename = "video/webm")]
    Webm,
    #[serde(rename = "video/x-matroska")]
    Mkv,
    #[serde(rename = "audio/midi")]
    Midi,
    #[serde(rename = "application/vnd.recordare.musicxml+xml")]
    MusicXml,
    #[serde(rename = "application/vnd.recordare.musicxml")]
    Mxl,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SourceAttachment {
    id: Uuid,
    name: String,
    media_type: SourceMedia,
    bytes: usize,
    sha256: String,
    #[serde(skip_serializing_if="Option::is_none")]
    duration_seconds: Option<f64>,
    has_audio: bool,
}

impl SourceAttachment {
    pub(super) fn audio_id(&self) -> Option<Uuid> {
        self.has_audio.then_some(self.id)
    }
}

pub(super) fn app_paths(app:&AppHandle)->humhum_paths::AppPaths{
    app.state::<std::sync::Arc<crate::DesktopState>>().daemon.paths.clone()
}

pub(crate) async fn project_storage(app:&AppHandle, instance:Option<&str>)->Result<PathBuf,String>{
    let desktop=app.state::<std::sync::Arc<crate::DesktopState>>();
    let mut client=crate::ensure_client(&desktop).await?;
    let active=client.get_workspace().await.map_err(|e|e.to_string())?.active.ok_or("请先打开工程")?;
    if instance.is_some_and(|id|id!=active.instance_id){return Err("工程已切换，操作已取消".into());}
    let root=humhum_paths::ProjectPaths::at(Path::new(&active.root)).map_err(|e|e.to_string())?.agent();
    for path in [root.clone(),root.join("sessions"),root.join("attachments"),root.join("tool-results"),root.join("audio")] {
        if path.try_exists().map_err(|e|e.to_string())? {humhum_paths::reject_link(&path).map_err(|e|e.to_string())?;}
    }
    Ok(root)
}

fn image_type(data: &[u8]) -> Option<SourceMedia> {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(SourceMedia::Png)
    } else if data.starts_with(b"\xff\xd8\xff") {
        Some(SourceMedia::Jpeg)
    } else if data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WEBP") {
        Some(SourceMedia::Webp)
    } else {
        None
    }
}

fn attachment_type(data: &[u8], name: &str) -> Option<SourceMedia> {
    if let Some(image) = image_type(data) {
        return (data.len() <= MAX_IMAGE_BYTES).then_some(image);
    }
    if data.len() > MAX_REFERENCE_BYTES { return None; }
    if data.starts_with(b"%PDF-") { Some(SourceMedia::Pdf) }
    else if data.starts_with(b"MThd") { Some(SourceMedia::Midi) }
    else if data.starts_with(b"PK\x03\x04") && name.to_ascii_lowercase().ends_with(".mxl") { Some(SourceMedia::Mxl) }
    else if data[..data.len().min(4096)].windows(16).any(|window| matches!(window,
        b"<score-partwise " | b"<score-timewise " | b"<score-partwise>" | b"<score-timewise>")) {
        Some(SourceMedia::MusicXml)
    } else { None }
}

pub(crate) mod uploads;
pub(crate) use uploads::Uploads;
pub(super) use uploads::{validate_selected_attachments, audio_attachment};

pub(super) fn atomic_write(path: &Path, data: &[u8]) -> Result<(), String> {
    humhum_paths::write_bytes(path,data).map_err(|e|e.to_string())
}

#[tauri::command]
pub(crate) async fn read_agent_image(app: AppHandle, id: Uuid) -> Result<tauri::ipc::Response, String> {
    let path = project_storage(&app,None).await?.join("attachments").join(id.to_string());
    let data = fs::read(path).map_err(|_| "图片已丢失。")?;
    if data.len() > MAX_IMAGE_BYTES || image_type(&data).is_none() {
        return Err("图片数据无效。".into());
    }
    Ok(tauri::ipc::Response::new(data))
}

#[tauri::command]
pub(crate) async fn read_agent_sessions(app: AppHandle,instance_id:String) -> Result<Vec<Value>, String> {
    let directory = project_storage(&app,Some(&instance_id)).await?.join("sessions");
    if !directory.exists() {
        return Ok(Vec::new());
    }
    let mut sessions = Vec::new();
    for entry in fs::read_dir(directory).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json")
            || path
                .file_stem()
                .and_then(|id| id.to_str())
                .and_then(|id| Uuid::parse_str(id).ok())
                .is_none()
        {
            continue;
        }
        humhum_paths::reject_link(&path).map_err(|e|e.to_string())?;
        if entry.metadata().map_err(|error| error.to_string())?.len() > MAX_SESSION_BYTES {return Err(format!("会话超过 32 MB：{}",path.display()))}
        let bytes = fs::read(path).map_err(|error| error.to_string())?;
        let session:Value=serde_json::from_slice(&bytes).map_err(|e|e.to_string())?;
        if !current_session(&session) || session["id"].as_str()!=entry.path().file_stem().and_then(|s|s.to_str()){
            return Err(format!("无效会话：{}",entry.path().display()));
        }
        sessions.push(session);
    }
    Ok(sessions)
}

fn current_session(session: &Value) -> bool {
    session.get("approval").is_none() && session["history"]["schema"] == 3
        && session["history"]["turns"].is_array()
        && session["turns"].as_array().is_some_and(|turns| {
            turns
                .iter()
                .all(|turn| turn["markdown"].is_string() && turn["nodes"].is_object())
        })
}

#[tauri::command]
pub(crate) async fn save_agent_session(app: AppHandle,instance_id:String, id: Uuid, session: Value) -> Result<(), String> {
    if session["id"]
        .as_str()
        .and_then(|id| Uuid::parse_str(id).ok())
        != Some(id)
    {
        return Err("会话标识不匹配。".into());
    }
    if !current_session(&session) {
        return Err("会话使用了无效的记录格式。".into());
    }
    let data = serde_json::to_vec(&session).map_err(|error| error.to_string())?;
    if data.len() as u64 > MAX_SESSION_BYTES {
        return Err("本地会话超过 32 MB。".into());
    }
    let directory = project_storage(&app,Some(&instance_id)).await?.join("sessions");
    fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    atomic_write(&directory.join(format!("{id}.json")), &data)
}

#[tauri::command]
pub(crate) async fn delete_agent_session(app: AppHandle,instance_id:String, id: Uuid) -> Result<(), String> {
    let storage = project_storage(&app,Some(&instance_id)).await?;
    let session_file = storage.join("sessions").join(format!("{id}.json"));
    if let Err(error) = fs::remove_file(&session_file)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        return Err(error.to_string());
    }
    let result_dir = storage.join("tool-results").join(id.to_string());
    if result_dir.exists(){humhum_paths::walk_files(&result_dir,&mut |_|Ok(())).map_err(|e|e.to_string())?;}
    if let Err(error) = fs::remove_dir_all(&result_dir)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        return Err(error.to_string());
    }
    Ok(())
}

/// Project documents and tool payloads stay on the host. Only explicit usage queries scan the collection.
#[tauri::command]
pub(crate) async fn agent_usage(app:AppHandle,desktop:tauri::State<'_,std::sync::Arc<crate::DesktopState>>)->Result<Value,String>{
    let mut client=super::ensure_client(&desktop).await?;
    let settings=client.get_settings().await.map_err(|e|e.to_string())?;
    let base=PathBuf::from(settings.settings.paths.project_directory.as_ref().unwrap_or(&settings.default_projects_dir));
    let mut extra:Vec<PathBuf>=settings.settings.preferences.recent_project_paths.iter().map(PathBuf::from).collect();
    if let Some(p)=client.get_workspace().await.map_err(|e|e.to_string())?.active{extra.push(PathBuf::from(p.root));}
    let recent=super::lab::recent(&app_paths(&app))?;
    tokio::task::spawn_blocking(move||usage_rows(&base,extra,recent)).await.map_err(|e|e.to_string())?
}

fn usage_rows(base:&Path,mut extra:Vec<PathBuf>,mut labs:Vec<PathBuf>)->Result<Value,String>{
    use humhum_paths::{reject_link,ProjectPaths};
    use humhum_lab::workspace;
    use serde_json::json;
    let mut issues=vec![];
    if base.try_exists().map_err(|e|e.to_string())?{
        for e in fs::read_dir(base).map_err(|e|e.to_string())?{
            let p=e.map_err(|e|e.to_string())?.path();
            if p.join(workspace::ENTRY).is_file(){labs.push(p.clone())}
            if p.join(humhum_paths::ENTRY).is_file(){extra.push(p)}
        }
    }
    let mut groups=std::collections::HashMap::new();
    for root in labs{
        match workspace::load(&root){
            Ok(book)=>for t in &book.trials{
                let p=root.join(&t.folder);
                if let Ok(g)=workspace::group(&book,t.group) && let Ok(c)=p.canonicalize(){
                    groups.insert(c,format!("{} / {} · {}",book.name,g.name,&g.id.to_string()[..8]));
                }
                extra.push(p);
            },
            Err(e)=>issues.push(e)
        }
    }
    let mut visited=std::collections::HashSet::new();
    let mut rows=vec![];
    for p in extra{
        let mut task=||->std::io::Result<()>{
            reject_link(&p)?;
            let project=ProjectPaths::open(&p)?;
            let c=project.root().canonicalize()?;
            let root=project.agent().join("sessions");
            if !visited.insert(c.clone())||!root.try_exists()?{return Ok(())}
            reject_link(&root)?;
            for file in fs::read_dir(root)?{
                let path=file?.path();
                if path.extension().is_none_or(|e|e!="json")||path.file_stem().and_then(|s|s.to_str()?.parse::<Uuid>().ok()).is_none(){continue}
                reject_link(&path)?;
                if path.metadata()?.len()>MAX_SESSION_BYTES{return Err(std::io::Error::other("会话过大"))}
                if let Some(session)=humhum_paths::read_json::<Value>(&path)?{
                    for turn in session["turns"].as_array().into_iter().flatten().filter(|t|t["inherited"]!=true){
                        if let Some(services)=turn["services"].as_array(){
                            rows.push(json!({"project":project.root(),"group":groups.get(&c),"id":turn["id"],"createdAt":turn["createdAt"],"services":services}));
                        }
                    }
                }
            }
            Ok(())
        };
        if let Err(e)=task(){issues.push(format!("{} · {e}",p.display()))}
    }
    Ok(json!({"rows":rows,"issues":issues}))
}

pub(super) fn decision_attachment(directory:&Path, assets:&[SourceAttachment], id:Uuid, kind:&str) -> Result<serde_json::Value,String> {
    let item = assets.iter().find(|item|item.id==id).ok_or("只能使用本会话中的附件")?;
    let path = uploads::original(directory,item)?;
    let mime = serde_json::to_value(item.media_type).map_err(|e|e.to_string())?;
    let expected=if mime=="application/pdf" {"document"} else {mime.as_str().unwrap_or_default().split('/').next().unwrap_or_default()};
    if kind!=expected {return Err("附件类型与判断输入不一致".into());}
    Ok(serde_json::json!({"path":path,"sha256":item.sha256,"mime_type":mime}))
}
