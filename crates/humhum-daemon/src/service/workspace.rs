use super::{DaemonCore, HumhumGrpcService};
use humhum_api::pb::{JsonReply, SaveProjectRequest};
use humhum_paths::{ProjectPaths, copy_tree, read_json, reject_link, require_absolute, write_json};
use humhum_schema::settings::{
    ActiveProject, ProjectSettings, ProjectSettingsUpdate, WorkspaceSnapshot,
};
use humhum_state::ProjectStore;
use std::{
    fs, io,
    path::{Path, PathBuf},
};
use tonic::{Response, Status};

fn invalid(error: impl ToString) -> Status {
    Status::invalid_argument(error.to_string())
}
fn internal(error: impl ToString) -> Status {
    Status::internal(error.to_string())
}

pub(super) fn validate(settings: &ProjectSettings) -> io::Result<()> {
    let view = &settings.view;
    if ![44100, 48000, 96000].contains(&settings.export.sample_rate)
        || !view.scroll_beat.is_finite()
        || !view.scroll_y.is_finite()
        || view
            .track_header_width
            .is_some_and(|w| !(142..=520).contains(&w))
        || view.track_height.is_some_and(|h| !(24..=240).contains(&h))
        || view.track_heights.values().any(|h| !(24..=240).contains(h))
        || view.overview_height.is_some_and(|h| h > 360)
        || [view.arrangement_zoom, view.piano_roll_zoom]
            .into_iter()
            .flatten()
            .any(|z| !z.is_finite() || z <= 0.0)
    {
        return Err(io::Error::other("工程导出采样率或视图参数无效"));
    }
    Ok(())
}

pub(super) fn load_settings(paths: &ProjectPaths) -> io::Result<ProjectSettings> {
    let settings = read_json(&paths.settings())?.unwrap_or_default();
    validate(&settings)?;
    Ok(settings)
}

pub(super) fn named_directory(
    name: &str,
    explicit: Option<&str>,
    collection: &Path,
) -> Result<PathBuf, Status> {
    humhum_paths::validate_name(name).map_err(invalid)?;
    let directory = explicit
        .map(PathBuf::from)
        .unwrap_or_else(|| collection.join(name));
    ProjectPaths::at(&directory).map_err(invalid)?;
    Ok(directory)
}

pub(super) fn publish(
    store: &ProjectStore,
    dest: &Path,
    copy: Option<(&ProjectPaths, &SaveProjectRequest)>,
) -> Result<ProjectStore, Status> {
    ProjectPaths::at(dest).map_err(invalid)?;
    if dest.try_exists().map_err(internal)? {
        return Err(Status::already_exists(format!(
            "目标目录已存在：{}",
            dest.display()
        )));
    }
    let parent = dest.parent().ok_or_else(|| invalid("工程目录缺少父目录"))?;
    require_absolute(parent).map_err(invalid)?;
    for ancestor in parent.ancestors() {
        if ancestor
            .join(humhum_paths::ENTRY)
            .try_exists()
            .map_err(internal)?
        {
            return Err(invalid("不能在工程内部创建另一个工程"));
        }
    }
    fs::create_dir_all(parent).map_err(internal)?;
    for ancestor in parent.canonicalize().map_err(internal)?.ancestors() {
        if ancestor
            .join(humhum_paths::ENTRY)
            .try_exists()
            .map_err(internal)?
        {
            return Err(invalid("不能在工程内部创建另一个工程"));
        }
    }
    let stage = tempfile::tempdir_in(parent).map_err(internal)?;
    store.save_to_dir(stage.path()).map_err(internal)?;
    let mut settings = ProjectSettings::default();
    if let Some((origin, options)) = copy {
        settings = load_settings(origin).map_err(invalid)?;
        let mut extras = vec![origin.root().join("proposals")];
        if !options.exclude_sessions {
            extras.push(origin.agent())
        }
        if options.include_exports {
            extras.push(origin.exports());
        }
        for source in extras {
            if !source.try_exists().map_err(internal)? {
                continue;
            }
            let relative = source.strip_prefix(origin.root()).map_err(internal)?;
            let mut current = origin.root().to_owned();
            for part in relative.components() {
                current.push(part);
                reject_link(&current).map_err(invalid)?;
            }
            let destination = stage.path().join(relative);
            if let Some(parent) = destination.parent() {
                fs::create_dir_all(parent).map_err(internal)?;
            }
            copy_tree(&source, &destination).map_err(internal)?;
        }
    }
    validate(&settings).map_err(invalid)?;
    write_json(&stage.path().join("settings.json"), &settings).map_err(internal)?;
    let verified = ProjectStore::load_from_dir(stage.path()).map_err(internal)?;
    if verified.head_commit() != store.head_commit() {
        return Err(internal("工程写入后 HEAD 校验失败"));
    }
    drop(verified);
    humhum_paths::publish_directory(stage.path(), dest).map_err(internal)?;
    ProjectStore::load_from_dir(dest).map_err(|e| {
        internal(format!(
            "工程已发布到 {}，重新加载失败：{e}",
            dest.display()
        ))
    })
}

pub(super) struct ExportBatch {
    project: ProjectPaths,
    stage: tempfile::TempDir,
    file: String,
    batch: String,
}
impl ExportBatch {
    pub(super) fn new(project: ProjectPaths, file: String) -> Result<Self, Status> {
        let temp = humhum_paths::ensure_directory(project.root(), ".temp").map_err(internal)?;
        let stage = tempfile::tempdir_in(temp).map_err(internal)?;
        Ok(Self {
            project,
            stage,
            file,
            batch: humhum_paths::batch_name(),
        })
    }
    pub(super) fn root(&self) -> &Path {
        self.stage.path()
    }
    pub(super) fn destination(&self) -> String {
        self.root().join(&self.file).to_string_lossy().into_owned()
    }
    pub(super) fn receipt(&self, path: &str) -> Result<String, Status> {
        let relative = humhum_paths::relative_to(self.root(), Path::new(path)).map_err(internal)?;
        Ok(format!("exports/{}/{}", self.batch, relative))
    }
    pub(super) fn publish(self) -> Result<String, Status> {
        let exports =
            humhum_paths::ensure_directory(self.project.root(), "exports").map_err(internal)?;
        humhum_paths::publish_directory(self.root(), &exports.join(&self.batch))
            .map_err(internal)?;
        Ok(format!("exports/{}", self.batch))
    }
}

/// Only the host knows the physical location of files passed to a native adapter.
pub(super) fn adapter_files(
    paths: ProjectPaths,
    arguments: &mut serde_json::Value,
) -> Result<Option<ExportBatch>, Status> {
    fn check(value: &serde_json::Value) -> Result<(), Status> {
        use serde_json::Value;
        match value {
            Value::String(s)
                if Path::new(s).is_absolute()
                    || s.as_bytes().get(1) == Some(&b':')
                    || s.starts_with('\\')
                    || s.split(['/', '\\']).any(|c| c == "..") =>
            {
                Err(invalid("适配器参数不能指定本机绝对路径或上级目录"))
            }
            Value::Object(map) => map.values().try_for_each(check),
            Value::Array(items) => items.iter().try_for_each(check),
            _ => Ok(()),
        }
    }
    check(arguments)?;
    if let Some(value) = arguments.get_mut("multi_path") {
        let file = paths
            .resolve(value.as_str().ok_or_else(|| invalid("缺少工程相对路径"))?)
            .map_err(invalid)?;
        if !file.is_file()
            || !file
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("nkm"))
        {
            return Err(invalid("请选择工程内的 NKM 文件"));
        }
        *value = file.display().to_string().into();
    }
    if let Some(value) = arguments.get_mut("output_multi_path") {
        let name = value.as_str().ok_or_else(|| invalid("缺少 NKM 文件名"))?;
        humhum_paths::validate_name(name).map_err(invalid)?;
        if !name.to_ascii_lowercase().ends_with(".nkm") {
            return Err(invalid("请指定 NKM 文件名"));
        }
        let batch = ExportBatch::new(paths, name.into())?;
        *value = batch.destination().into();
        return Ok(Some(batch));
    }
    Ok(None)
}

impl DaemonCore {
    pub(crate) fn paths(&self) -> Result<ProjectPaths, Status> {
        let dir = self
            .project_path
            .as_deref()
            .ok_or_else(|| Status::failed_precondition("请先新建或打开一个工程"))?;
        ProjectPaths::at(dir).map_err(internal)
    }
    pub(super) fn prepare_export(
        &self,
        name: &str,
        extension: &str,
    ) -> Result<ExportBatch, Status> {
        let file = if name.is_empty() {
            format!("{}.{}", self.store.current_state().id, extension)
        } else {
            name.to_owned()
        };
        humhum_paths::validate_name(&file).map_err(invalid)?;
        ExportBatch::new(self.paths()?, file)
    }

    pub(super) fn is_dirty(&self) -> bool {
        self.pending_edit.is_some() || !self.unsaved_checkpoints.is_empty()
    }

    pub(super) fn workspace(&self) -> Result<Response<JsonReply>, Status> {
        let active = if self.project_path.is_some() {
            let paths = self.paths()?;
            Some(ActiveProject {
                root: paths.root().display().to_string(),
                instance_id: self.project_session.to_string(),
                name: self.store.current_state().name.clone(),
                dirty: self.is_dirty(),
                settings: load_settings(&paths).map_err(internal)?,
            })
        } else {
            None
        };
        let snapshot = WorkspaceSnapshot {
            active,
            startup_error: self.startup_error.clone(),
        };
        Ok(Response::new(JsonReply {
            result_json: serde_json::to_string(&snapshot).map_err(internal)?,
        }))
    }
}
impl HumhumGrpcService {
    pub(crate) fn collection_location(&self, name: &str) -> Result<PathBuf, Status> {
        let base = self
            .shared
            .config
            .lock()
            .map_err(|_| internal("配置锁已损坏"))?
            .projects_dir();
        humhum_paths::validate_relative(name).map_err(invalid)?;
        fs::create_dir_all(&base).map_err(internal)?;
        humhum_paths::resolve_under(&base, name).map_err(invalid)
    }
    pub(crate) fn input_file(
        &self,
        path: &str,
        scope: humhum_schema::media::MediaScope,
        project: Option<&ProjectPaths>,
    ) -> Result<String, Status> {
        let file = match scope {
            humhum_schema::media::MediaScope::Import => {
                let config = self
                    .shared
                    .config
                    .lock()
                    .map_err(|_| internal("配置锁已损坏"))?;
                let base = config
                    .settings()
                    .paths
                    .import_directory
                    .as_deref()
                    .ok_or_else(|| invalid("请先配置导入目录"))?;
                humhum_paths::resolve_under(Path::new(base), path).map_err(invalid)?
            }
            humhum_schema::media::MediaScope::Project => {
                if Path::new(path).is_absolute() {
                    // A native file selection is consumed only by this operation.
                    require_absolute(Path::new(path)).map_err(invalid)?;
                    return Ok(path.to_owned());
                }
                project
                    .ok_or_else(|| invalid("未打开工程"))?
                    .resolve(path)
                    .map_err(invalid)?
            }
        };
        Ok(file.display().to_string())
    }

    pub(crate) fn require_project(&self) -> Result<ProjectPaths, Status> {
        self.shared.core.lock().map_err(internal)?.paths()
    }
    pub(super) async fn change_preferences(
        &self,
        mut update: ProjectSettingsUpdate,
    ) -> Result<Response<JsonReply>, Status> {
        let _edit = self.shared.project_edits.lock().await;
        let paths = {
            let core = self.shared.core.lock().map_err(internal)?;
            if update.instance_id != core.project_session.to_string() {
                return Err(Status::aborted("活动工程已切换"));
            }
            core.paths()?
        };
        validate(&update.settings).map_err(invalid)?;
        let prior = load_settings(&paths).map_err(internal)?;
        let v = &mut update.settings.view;
        let old = &prior.view;
        use humhum_schema::numeric::Domain;
        if old.scroll_beat != v.scroll_beat {
            v.scroll_beat = Domain::Offset.normalize(v.scroll_beat).map_err(invalid)?;
        }
        if old.scroll_y != v.scroll_y {
            v.scroll_y = Domain::Continuous.normalize(v.scroll_y).map_err(invalid)?;
        }
        for (zoom, last) in [
            (&mut v.arrangement_zoom, old.arrangement_zoom),
            (&mut v.piano_roll_zoom, old.piano_roll_zoom),
        ] {
            if *zoom != last
                && let Some(x) = zoom
            {
                *x = Domain::Continuous.normalize(*x).map_err(invalid)?;
            }
        }
        validate(&update.settings).map_err(invalid)?;
        if prior.revision != update.settings.revision {
            return Err(Status::aborted("工程配置已更改，请重新加载"));
        }
        if prior == update.settings {
            return self.shared.core.lock().map_err(internal)?.workspace();
        }
        update.settings.revision = update
            .settings
            .revision
            .checked_add(1)
            .ok_or_else(|| internal("配置修订计数溢出"))?;
        write_json(&paths.settings(), &update.settings).map_err(internal)?;
        self.shared.core.lock().map_err(internal)?.workspace()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn adapter_input_is_project_relative_and_output_is_batched() {
        let root = tempfile::tempdir().unwrap();
        let paths = ProjectPaths::at(root.path()).unwrap();
        fs::write(root.path().join("bank.nkm"), b"bank").unwrap();
        for mut args in [
            json!({"multi_path":"../bank.nkm"}),
            json!({"multi_path":root.path().join("bank.nkm")}),
            json!({"output_multi_path":"media/bank.nkm"}),
            json!({"output_multi_path":"bank.wav"}),
        ] {
            assert!(adapter_files(paths.clone(), &mut args).is_err());
        }
        let mut args = json!({"multi_path":"bank.nkm","output_multi_path":"new.nkm"});
        let batch = adapter_files(paths.clone(), &mut args).unwrap().unwrap();
        assert_eq!(args["multi_path"], json!(root.path().join("bank.nkm")));
        let file = args["output_multi_path"].as_str().unwrap();
        fs::write(file, b"new").unwrap();
        assert!(!paths.exports().exists());
        let location = batch.receipt(file).unwrap();
        let dir = batch.publish().unwrap();
        assert_eq!(location, format!("{dir}/new.nkm"));
        assert_eq!(fs::read(paths.resolve(&location).unwrap()).unwrap(), b"new");
    }
}
