use crate::{DesktopState, ensure_client};
use humhum_paths::{
    AppPaths, ProjectPaths,
    cache::{self, Scope},
    reject_link, require_absolute,
};
use humhum_schema::{AppSettings, ui::UiSettings};
use serde::{Deserialize, Serialize};
use std::{
    io,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
};
use tauri::State;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
enum StorageArea {
    Entry,
    Project,
    TrackFiles,
    Clips,
    Blobs,
    Media,
    History,
    Proposals,
    Sessions,
    Exports,
    Recovery,
    Cache,
    Temp,
    Config,
    Paths,
    Ui,
    Agent,
    Voices,
    Plugins,
    Singers,
    AdaptersIndex,
    Models,
    Webview,
    Logs,
    Runtime,
}

#[derive(Serialize)]
pub(crate) struct Usage {
    area: StorageArea,
    path: PathBuf,
    bytes: u64,
}
#[derive(Serialize)]
pub(crate) struct Report {
    entries: Vec<Usage>,
    scheduled: bool,
    webview: bool,
}
type Desktop<'a> = State<'a, Arc<DesktopState>>;

struct ProjectUsage {
    paths: ProjectPaths,
    exports: PathBuf,
}
async fn project(state: &Desktop<'_>, id: Option<&str>) -> Result<Option<ProjectUsage>, String> {
    let Some(id) = id else { return Ok(None) };
    let workspace = ensure_client(state)
        .await?
        .get_workspace()
        .await
        .map_err(|e| e.to_string())?;
    let active = workspace
        .active
        .filter(|p| p.instance_id == id)
        .ok_or("当前工程已改变。")?;
    let paths = ProjectPaths::open(Path::new(&active.root)).map_err(|e| e.to_string())?;
    let exports = paths.exports();
    Ok(Some(ProjectUsage { paths, exports }))
}
fn report(app: AppPaths, project: Option<ProjectUsage>) -> io::Result<Report> {
    let mut entries = vec![];
    let mut add = |area, path: PathBuf| -> io::Result<()> {
        entries.push(Usage {
            area,
            bytes: cache::size(&path)?,
            path,
        });
        Ok(())
    };
    let scope = if let Some(ProjectUsage { paths: p, exports }) = &project {
        reject_link(p.root())?;
        add(StorageArea::Entry, p.entry())?;
        add(StorageArea::Project, p.settings())?;
        add(StorageArea::TrackFiles, p.root().join("tracks"))?;
        add(StorageArea::Clips, p.root().join("clips"))?;
        add(StorageArea::Blobs, p.root().join("blobs"))?;
        add(StorageArea::Media, p.media())?;
        add(StorageArea::History, p.root().join("history"))?;
        add(StorageArea::Proposals, p.root().join("proposals"))?;
        add(StorageArea::Sessions, p.agent())?;
        if let Ok(relative) = exports.strip_prefix(p.root()) {
            let mut path = p.root().to_owned();
            for component in relative.components() {
                path.push(component);
                if path.try_exists()? {
                    reject_link(&path)?;
                }
            }
            add(StorageArea::Exports, exports.clone())?;
        }
        add(StorageArea::Recovery, p.recovery())?;
        add(StorageArea::Cache, p.cache())?;
        add(StorageArea::Temp, p.temp())?;
        Scope::Project
    } else {
        add(StorageArea::Config, app.data.join("settings.json"))?;
        add(StorageArea::Paths, app.data.join("paths.json"))?;
        add(StorageArea::Ui, app.data.join("ui.json"))?;
        add(StorageArea::Agent, app.agent())?;
        add(StorageArea::Voices, app.voicebanks())?;
        if app.cache().try_exists()? {
            reject_link(&app.cache())?;
        }
        add(StorageArea::Plugins, app.cache().join("vst3.json"))?;
        add(StorageArea::Singers, app.cache().join("voicebanks.json"))?;
        add(StorageArea::AdaptersIndex, app.cache().join("adapters.json"))?;
        add(StorageArea::Models, app.cache().join("models"))?;
        add(StorageArea::Webview, app.webview())?;
        add(StorageArea::Logs, app.data.join("logs"))?;
        add(StorageArea::Runtime, app.runtime())?;
        add(StorageArea::Temp, app.temp())?;
        Scope::Application
    };
    Ok(Report {
        entries,
        scheduled: cache::scheduled(&app, scope, project.as_ref().map(|project| &project.paths))?,
        webview: cache::scheduled(&app, Scope::Webview, None)?,
    })
}
#[tauri::command]
pub(crate) async fn storage_report(
    state: Desktop<'_>,
    instance_id: Option<String>,
) -> Result<Report, String> {
    let app = state.daemon.paths.clone();
    let project = project(&state, instance_id.as_deref()).await?;
    tokio::task::spawn_blocking(move || report(app, project))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) async fn schedule_cache_cleanup(
    state: Desktop<'_>,
    scope: Scope,
    instance_id: Option<String>,
    enable: bool,
) -> Result<Report, String> {
    let app = state.daemon.paths.clone();
    let project = project(&state, instance_id.as_deref()).await?;
    if project.is_some() != (scope == Scope::Project) {
        return Err("缓存范围不匹配。".into());
    }
    tokio::task::spawn_blocking(move || {
        cache::schedule(
            &app,
            scope,
            project.as_ref().map(|project| &project.paths),
            enable,
        )?;
        report(app, project)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) fn reveal_storage(path: PathBuf) -> Result<(), String> {
    require_absolute(&path).map_err(|e| e.to_string())?;
    let dir = if path.is_file() {
        path.parent().ok_or("找不到父目录")?
    } else {
        &path
    };
    if !dir.is_dir() {
        return Err("目录尚未创建或已移走。".into());
    }
    let program = if cfg!(windows) {
        "explorer.exe"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    Command::new(program)
        .arg(dir)
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[derive(Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct SettingsPackage {
    settings: AppSettings,
    ui: UiSettings,
}
#[tauri::command]
pub(crate) async fn application_file(
    state: Desktop<'_>,
    path: Option<PathBuf>,
    export: bool,
) -> Result<SettingsPackage, String> {
    let Some(path) = path else {
        return Ok(SettingsPackage::default());
    };
    require_absolute(&path).map_err(|e| e.to_string())?;
    if !export {
        return humhum_paths::read_json(&path)
            .map_err(|e| e.to_string())?
            .ok_or("应用配置文件不存在。".into());
    }
    let mut settings = ensure_client(&state)
        .await?
        .get_settings()
        .await
        .map_err(|e| e.to_string())?
        .settings;
    settings.preferences.last_project_path = None;
    settings.preferences.recent_project_paths.clear();
    let ui = humhum_paths::read_json(&state.daemon.paths.data.join("ui.json"))
        .map_err(|e| e.to_string())?
        .unwrap_or_default();
    let package = SettingsPackage { settings, ui };
    humhum_paths::write_json(&path, &package).map_err(|e| e.to_string())?;
    Ok(package)
}

#[tauri::command]
pub(crate) async fn copy_export_batch(
    state: Desktop<'_>,
    instance_id: String,
    source: PathBuf,
    destination: PathBuf,
) -> Result<String, String> {
    let project = project(&state, Some(&instance_id))
        .await?
        .ok_or("未打开工程")?;
    tokio::task::spawn_blocking(move || -> io::Result<String> {
        let name = humhum_paths::relative_to(&project.exports, &source)?;
        humhum_paths::validate_name(&name)?;
        let from = project.paths.resolve(&format!("exports/{name}"))?;
        if !humhum_paths::is_batch_name(&name) || !from.is_dir() {
            return Err(io::Error::other("请选择工程 exports 下的批次目录"));
        }
        require_absolute(&destination)?;
        reject_link(&destination)?;
        let parent = destination.canonicalize()?;
        if parent
            .ancestors()
            .any(|p| p.join(humhum_paths::ENTRY).exists() || p.join("workspace.humlab").exists())
        {
            return Err(io::Error::other("副本目标须在工程和实验目录之外"));
        }
        let stage = tempfile::tempdir_in(&parent)?;
        let temp = stage.path().join("batch");
        humhum_paths::copy_tree(&from, &temp)?;
        let target = parent.join(name);
        humhum_paths::publish_directory(&temp, &target)?;
        Ok(humhum_paths::display_path(&target).display().to_string())
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}
