use crate::{Result, err};
use humhum_paths::{ProjectPaths, reject_link, write_json};
use humhum_schema::{
    Command, ProjectState,
    composition::{CompositionModel, IntentStrategy},
    history::HistoryTarget,
    lab::Source,
};
use humhum_state::{ProjectStore, validate_project};
use std::{
    fs,
    path::{Path, PathBuf},
};
use uuid::Uuid;

pub fn name(s: &str) -> Result<()> {
    humhum_paths::validate_name(s).map_err(err)
}
pub fn fresh(parent: &Path, folder: &str) -> Result<PathBuf> {
    name(folder)?;
    humhum_paths::require_absolute(parent).map_err(err)?;
    for path in parent.ancestors() {
        if path.join(humhum_paths::ENTRY).try_exists().map_err(err)? {
            return Err("工程目录内不能嵌套新工程".into());
        }
    }
    fs::create_dir_all(parent).map_err(err)?;
    for path in parent.canonicalize().map_err(err)?.ancestors() {
        if path.join(humhum_paths::ENTRY).try_exists().map_err(err)? {
            return Err("不能在工程内部创建副本".into());
        }
    }
    let dst = humhum_paths::resolve_under(parent, folder).map_err(err)?;
    if dst.try_exists().map_err(err)? {
        return Err(format!("目标已存在 {}", dst.display()));
    }
    Ok(dst)
}

pub struct Base {
    pub source: Source,
    pub state: std::sync::Arc<ProjectState>,
    blobs: humhum_state::BlobStore,
}
impl Base {
    pub fn open(root: &Path, commit: Option<&str>) -> Result<Self> {
        let paths = ProjectPaths::open(root).map_err(err)?;
        reject_link(paths.root()).map_err(err)?;
        let store = ProjectStore::load_from_dir(paths.root()).map_err(err)?;
        Self::from_store(&store, commit)
    }
    pub fn from_store(store: &ProjectStore, commit: Option<&str>) -> Result<Self> {
        let (commit, state) = if let Some(hash) = commit {
            store
                .historical_state(&HistoryTarget::Commit { hash: hash.into() })
                .map_err(err)?
        } else {
            (store.head_commit().into(), store.current_state())
        };
        Ok(Self {
            source: Source {
                project: state.id,
                name: state.name.clone(),
                commit,
            },
            state,
            blobs: store.blobs().clone(),
        })
    }
    /// A fork starts a fresh history; the source snapshot is never modified.
    pub fn fork(
        &self,
        parent: &Path,
        folder: &str,
        target: Option<(CompositionModel, IntentStrategy)>,
        normalize: bool,
    ) -> Result<Source> {
        let mut next = if normalize {
            humhum_music::diff::editable(&self.state).into_owned()
        } else {
            (*self.state).clone()
        };
        if normalize {
            next.global.composition = None;
        }
        if humhum_music::diff::performance(&self.state) != humhum_music::diff::performance(&next) {
            return Err("固化后的实际音符发生变化，已取消转换".into());
        }
        next.id = Uuid::new_v4();
        next.name = folder.into();
        validate_project(&next).map_err(err)?;
        let mut store = ProjectStore::with_blobs(next, self.blobs.clone());
        if let Some((model, intent)) = target {
            store = organized(store, model, intent)?;
        }
        publish(parent, folder, store, Some(&self.source))
    }
}
pub fn publish(
    parent: &Path,
    folder: &str,
    store: ProjectStore,
    source: Option<&Source>,
) -> Result<Source> {
    let dst = fresh(parent, folder)?;
    let stage = tempfile::Builder::new()
        .prefix(".worktree-")
        .tempdir_in(parent)
        .map_err(err)?;
    validate_project(&store.current_state()).map_err(err)?;
    store.save_to_dir(stage.path()).map_err(err)?;
    let saved = ProjectStore::load_from_dir(stage.path()).map_err(err)?;
    if store.head_commit() != saved.head_commit()
        || humhum_music::diff::performance(&store.current_state())
            != humhum_music::diff::performance(&saved.current_state())
    {
        return Err("新工程重新打开时内容不同".into());
    }
    if let Some(origin) = source {
        write_json(&stage.path().join("origin.json"), origin).map_err(err)?;
    }
    humhum_paths::publish_directory(stage.path(), &dst).map_err(err)?;
    Ok(Source {
        project: saved.current_state().id,
        name: folder.into(),
        commit: saved.head_commit().into(),
    })
}

// Bind the route to the first restorable commit. Undoing the first musical edit must
// not leave a trial in a different research condition.
pub fn organized(
    mut store: ProjectStore,
    model: CompositionModel,
    intent: IntentStrategy,
) -> Result<ProjectStore> {
    store
        .apply_command(Command::StartComposition { model, intent })
        .map_err(err)?;
    Ok(ProjectStore::with_blobs(
        (*store.current_state()).clone(),
        store.blobs().clone(),
    ))
}
