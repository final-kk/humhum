use super::{HumhumGrpcService, ProjectGuard};
use humhum_api::pb::{FilePathRequest, ProjectLoadUpdate, ProjectStateResponse, project_load_update::Update};
use humhum_schema::project_load::{ProjectLoadProgress, ProjectLoadStage};
use humhum_state::{ProjectStore, StateError};
use std::path::Path;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tonic::Status;

pub(super) fn read_project(path: &Path, mut report: impl FnMut(ProjectLoadStage)) -> Result<ProjectStore, StateError> {
    report(ProjectLoadStage::ReadingProject);
    let mut last = Instant::now();
    ProjectStore::load_for_playback(path, |completed, total| {
        if completed == 0 || completed == total || last.elapsed() >= Duration::from_millis(100) {
            report(ProjectLoadStage::RestoringHistory { completed, total });
            last = Instant::now();
        }
    })
}

#[derive(Clone)]
pub(crate) struct ProjectLoadReporter {
    started: Instant,
    sender: mpsc::UnboundedSender<Result<ProjectLoadUpdate, Status>>,
}

impl ProjectLoadReporter {
    pub(super) fn new(sender: mpsc::UnboundedSender<Result<ProjectLoadUpdate, Status>>) -> Self {
        Self { started: Instant::now(), sender }
    }

    pub(super) fn report(&self, stage: ProjectLoadStage) {
        let progress = ProjectLoadProgress { elapsed_ms: self.started.elapsed().as_millis() as u64, stage };
        tracing::debug!(elapsed_ms = progress.elapsed_ms, stage = ?progress.stage, "project load progress");
        if let Ok(json) = serde_json::to_string(&progress) {
            let _ = self.sender.send(Ok(ProjectLoadUpdate { update: Some(Update::ProgressJson(json)) }));
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ProjectOpening<'a> {
    pub(super) lease: Option<&'a Arc<std::fs::File>>,
    pub(super) path: &'a str,
    pub(super) progress: Option<&'a ProjectLoadReporter>,
}

impl HumhumGrpcService {
    pub(super) async fn open_project(
        &self,
        request: FilePathRequest,
        guard: Option<ProjectGuard>,
        desktop: bool,
        progress: Option<ProjectLoadReporter>,
    ) -> Result<ProjectStateResponse, Status> {
        self.shared
            .persistence
            .flush()
            .await
            .map_err(Status::internal)?;
        if let Some(progress)=&progress{progress.report(ProjectLoadStage::ReadingProject);}
        let path = humhum_paths::ProjectPaths::open(Path::new(&request.file_path))
            .map_err(|e| Status::invalid_argument(e.to_string()))?
            .root().to_string_lossy().into_owned();
        let lease = {
            let core=self.shared.core.lock().map_err(|_|Status::internal("daemon state poisoned"))?;
            if core.project_path.as_deref()==Some(Path::new(&path)) && core.lab_lease.is_some(){
                core.lab_lease.clone()
            }else{lease(Path::new(&path)).map_err(|e|Status::failed_precondition(e.to_string()))?}
        };
        let disk_path = path.clone();
        let disk_progress = progress.clone();
        let loaded = tokio::task::spawn_blocking(move || {
            super::workspace::load_settings(&humhum_paths::ProjectPaths::at(Path::new(&disk_path))?)?;
            read_project(Path::new(&disk_path), |stage| {
                if !matches!(stage,ProjectLoadStage::ReadingProject) && let Some(progress) = &disk_progress {
                    progress.report(stage);
                }
            })
        })
        .await.map_err(|error| Status::internal(error.to_string()))?
        .map_err(|error| Status::invalid_argument(error.to_string()))?;
        let opening = ProjectOpening { path: &path, progress: progress.as_ref(),lease:lease.as_ref() };
        self.activate_project(opening, loaded, None, guard.as_ref(), desktop).await
    }
}

/// A foreground DAW and a background renderer must not publish two histories to one child.
pub(super) fn lease(root:&Path)->std::io::Result<Option<Arc<std::fs::File>>>{
    let root=root.canonicalize()?;
    if !root.parent().is_some_and(|p|p.join("workspace.humlab").is_file()){return Ok(None)}
    let lock=root.join(".lab-owner");
    if lock.try_exists()?{humhum_paths::reject_link(&lock)?;}
    humhum_paths::instance_lock(&lock).map(Arc::new).map(Some).map_err(|e|std::io::Error::other(format!("实验工程正由另一宿主使用或无法锁定。请先暂停任务并关闭工程。{e}")))
}

use std::sync::Arc;
