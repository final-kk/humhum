use crate::service::SharedDaemonState;
use crate::vst3_adapters::catalog::{PendingLibrary, ScanBatch};
use crate::vst3_adapters::registry::AdapterRegistry;
use crate::vst3_manager::{default_vst3_search_paths, vst3_installation_id};
use humhum_schema::vst3::{SoundScanStatus, SoundScanTask};
use humhum_schema::vst3::{Vst3PluginDescriptor, Vst3ScanItem, Vst3ScanProgress, Vst3ScanStatus};
use humhum_schema::{Vst3ModuleFingerprint, Vst3ScanCache};
use humhum_worker_ipc::{Vst3WorkerProcess, has_vst3_moduleinfo_json};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;
use tokio::task::JoinSet;
use tonic::Status;

const SCAN_DEADLINE: Duration = Duration::from_secs(90);

#[derive(Clone, PartialEq, Eq)]
struct Search {
    config_dir: String,
    configured_paths: Vec<String>,
    include_defaults: bool,
    extra_paths: Vec<String>,
    force: bool,
    refresh_only: bool,
    threads: usize,
    skip_sounds: bool,
    preset_paths: Vec<String>,
    adapter_paths: Vec<String>,
}

pub(crate) struct ScanJob {
    search: Search,
    progress: watch::Sender<Vst3ScanProgress>,
    cancelled: AtomicBool,
    stop: tokio::sync::Notify,
    added: tokio::sync::Notify,
}

impl ScanJob {
    fn new(search: Search, ids: &[String]) -> Self {
        let mut initial = Vst3ScanProgress {
            id: uuid::Uuid::new_v4().to_string(),
            status: if search.refresh_only {
                Vst3ScanStatus::Scanning
            } else {
                Vst3ScanStatus::Enumerating
            },
            total: 0,
            refresh_only: search.refresh_only,
            threads: search.threads,
            sound_tasks: Vec::new(),
            indexed: 0,
            index_total: 0,
            items: Vec::new(),
            error: None,
        };
        add_sounds(&mut initial, ids);
        let (progress, _) = watch::channel(initial);
        Self {
            search,
            progress,
            cancelled: AtomicBool::new(false),
            stop: tokio::sync::Notify::new(),
            added: tokio::sync::Notify::new(),
        }
    }

    pub(crate) fn snapshot(&self) -> Vst3ScanProgress {
        self.progress.borrow().clone()
    }

    pub(crate) fn cancel(&self) -> Vst3ScanProgress {
        self.progress.send_if_modified(|current| {
            if current.status.is_finished() || current.status == Vst3ScanStatus::Cancelling {
                return false;
            }
            self.cancelled.store(true, Ordering::Release);
            self.stop.notify_one();
            current.status = Vst3ScanStatus::Cancelling;
            true
        });
        self.snapshot()
    }

    pub(crate) fn cancel_sound(&self, installation: &str) -> Result<Vst3ScanProgress, Status> {
        let mut found = false;
        self.progress.send_if_modified(|p| {
            let Some(task) = p
                .sound_tasks
                .iter_mut()
                .find(|t| t.installation_id == installation)
            else {
                return false;
            };
            found = true;
            if p.status.is_finished()
                || !matches!(
                    task.status,
                    SoundScanStatus::Queued | SoundScanStatus::Running
                )
            {
                return false;
            }
            task.status = SoundScanStatus::Cancelled;
            p.indexed += 1;
            true
        });
        if !found {
            return Err(Status::not_found("本次扫描没有该插件的音色任务"));
        }
        Ok(self.snapshot())
    }

    // Admission and the empty-queue transition to Complete share the watch lock:
    // an arriving request must either join a live job or create a new one.
    fn try_append(&self, ids: &[String]) -> Result<bool, Status> {
        let mut accepted = Ok(false);
        let changed = self.progress.send_if_modified(|p| {
            if p.status.is_finished() {
                return false;
            }
            if p.status == Vst3ScanStatus::Cancelling {
                accepted = Err(Status::already_exists("正在取消扫描，请等待结束"));
                return false;
            }
            accepted = Ok(true);
            let before = p.sound_tasks.len();
            add_sounds(p, ids);
            before != p.sound_tasks.len()
        });
        if changed {
            self.added.notify_one();
        }
        accepted
    }

    pub(crate) async fn finish(&self) -> Vst3ScanProgress {
        let mut rx = self.progress.subscribe();
        loop {
            let snapshot = rx.borrow_and_update().clone();
            if snapshot.status.is_finished() {
                return snapshot;
            }
            if rx.changed().await.is_err() {
                return snapshot;
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct ScanJobs {
    jobs: Mutex<VecDeque<Arc<ScanJob>>>,
}

impl ScanJobs {
    pub(crate) fn start(
        &self,
        shared: &Arc<SharedDaemonState>,
        request: humhum_api::pb::ScanVst3Request,
    ) -> Result<Arc<ScanJob>, Status> {
        let config = shared
            .config
            .lock()
            .map_err(|_| Status::internal("daemon config poisoned"))?;
        let snapshot = config.snapshot();
        let search = Search {
            config_dir: snapshot.active_config_dir,
            configured_paths: snapshot.settings.paths.vst3_search_paths,
            include_defaults: snapshot.settings.paths.include_default_vst3_paths,
            extra_paths: request.search_paths,
            force: request.force,
            refresh_only: !request.refresh_installations.is_empty(),
            threads: snapshot
                .settings
                .preferences
                .vst3_scan_threads
                .effective(snapshot.vst3_scan_cores.unwrap_or(1)),
            skip_sounds: snapshot.settings.paths.skip_instrument_scan,
            preset_paths: snapshot.settings.paths.vst3_preset_search_paths,
            adapter_paths: snapshot.settings.paths.adapter_search_paths,
        };
        drop(config);
        let ids = request.refresh_installations;
        if search.refresh_only {
            if search.force || !search.extra_paths.is_empty() {
                return Err(Status::invalid_argument(
                    "刷新音色不能同时更改扫描目录或强制重扫插件",
                ));
            }
            let available: HashSet<_> = sound_plugins(shared)
                .into_iter()
                .filter_map(|p| p.installation_id)
                .collect();
            if ids.iter().any(|id| !available.contains(id)) {
                return Err(Status::invalid_argument(
                    "找不到可刷新音色的指定插件，请重新扫描 VST3",
                ));
            }
        }
        let mut jobs = self
            .jobs
            .lock()
            .map_err(|_| Status::internal("VST3 scan registry poisoned"))?;
        if let Some(job) = jobs.back()
            && !job.progress.borrow().status.is_finished()
        {
            if job.search != search {
                return Err(Status::already_exists(
                    "正在进行其他 VST3 扫描，请等待或取消当前扫描",
                ));
            }
            if !search.refresh_only || job.try_append(&ids)? {
                return Ok(Arc::clone(job));
            }
        }
        let job = Arc::new(ScanJob::new(search, &ids));
        if jobs.len() >= 8 {
            jobs.pop_front();
        }
        jobs.push_back(Arc::clone(&job));
        tokio::spawn(run_scan(Arc::clone(shared), Arc::clone(&job)));
        Ok(job)
    }

    pub(crate) fn get(&self, id: &str) -> Result<Arc<ScanJob>, Status> {
        self.jobs
            .lock()
            .map_err(|_| Status::internal("VST3 scan registry poisoned"))?
            .iter()
            .find(|job| job.progress.borrow().id == id)
            .cloned()
            .ok_or_else(|| Status::not_found("VST3 scan job was not found"))
    }

    pub(crate) fn active(&self) -> Result<Option<Vst3ScanProgress>, Status> {
        let jobs = self
            .jobs
            .lock()
            .map_err(|_| Status::internal("VST3 scan registry poisoned"))?;
        Ok(jobs.back().and_then(|job| {
            let progress = job.progress.borrow();
            (!progress.status.is_finished()).then(|| progress.clone())
        }))
    }
}

fn roots(search: &Search) -> Vec<String> {
    let mut roots = if search.include_defaults {
        default_vst3_search_paths()
    } else {
        Vec::new()
    };
    for path in search.configured_paths.iter().chain(&search.extra_paths) {
        let path = path.trim().trim_matches(['"', '\'']).trim();
        if !path.is_empty() && !roots.iter().any(|root| root.eq_ignore_ascii_case(path)) {
            roots.push(path.into());
        }
    }
    roots
}

fn enumerate(
    path: PathBuf,
    seen: &mut HashSet<PathBuf>,
    files: &mut Vec<PathBuf>,
    failures: &mut Vec<Vst3ScanItem>,
    cancelled: &AtomicBool,
) -> std::io::Result<()> {
    if cancelled.load(Ordering::Acquire) {
        return Ok(());
    }
    if !seen.insert(path.canonicalize()?) {
        return Ok(());
    }
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("vst3"))
    {
        files.push(path);
    } else if path.is_dir() {
        for entry in std::fs::read_dir(&path)? {
            if cancelled.load(Ordering::Acquire) {
                break;
            }
            match entry {
                Ok(entry) => {
                    let path = entry.path();
                    if let Err(error) = enumerate(path.clone(), seen, files, failures, cancelled) {
                        failures.push(failed(&path, error.to_string()));
                    }
                }
                Err(error) => failures.push(failed(&path, error.to_string())),
            }
        }
    }
    Ok(())
}

fn failed(path: &Path, error: String) -> Vst3ScanItem {
    Vst3ScanItem {
        path: path.to_string_lossy().into_owned(),
        plugins: Vec::new(),
        error: Some(error),
    }
}

pub(crate) fn scan_file(path: PathBuf, cancelled: &AtomicBool) -> Vst3ScanItem {
    let label = path.to_string_lossy().into_owned();
    match Vst3WorkerProcess::scan_file(label.clone(), SCAN_DEADLINE, cancelled) {
        Ok(mut plugins) if !plugins.is_empty() => {
            for plugin in &mut plugins {
                plugin.installation_id = plugin
                    .class_id
                    .as_deref()
                    .and_then(|cid| vst3_installation_id(Path::new(&plugin.path), cid));
            }
            Vst3ScanItem {
                path: label,
                plugins,
                error: None,
            }
        }
        Ok(_) => failed(&path, "no VST3 components found in this file".into()),
        Err(error) => failed(&path, error.to_string()),
    }
}

struct ScanQueue {
    metadata: VecDeque<PathBuf>,
    monolithic: VecDeque<PathBuf>,
    running_metadata: usize,
    running_monolithic: bool,
}

impl ScanQueue {
    fn from_paths(paths: impl IntoIterator<Item = PathBuf>) -> Self {
        let (metadata, monolithic) = partition_scan_paths(paths);
        Self {
            metadata,
            monolithic,
            running_metadata: 0,
            running_monolithic: false,
        }
    }

    fn pop_ready(&mut self, limit: usize) -> Option<(bool, PathBuf)> {
        if self.running_metadata + usize::from(self.running_monolithic) >= limit {
            return None;
        }
        if !self.running_monolithic
            && let Some(path) = self.monolithic.pop_front()
        {
            self.running_monolithic = true;
            return Some((true, path));
        }
        if let Some(path) = self.metadata.pop_front() {
            self.running_metadata += 1;
            return Some((false, path));
        }
        None
    }

    fn mark_finished(&mut self, is_monolithic: bool) {
        if is_monolithic {
            self.running_monolithic = false;
        } else {
            self.running_metadata = self.running_metadata.saturating_sub(1);
        }
    }
}

fn partition_scan_paths(
    paths: impl IntoIterator<Item = PathBuf>,
) -> (VecDeque<PathBuf>, VecDeque<PathBuf>) {
    let mut metadata = VecDeque::new();
    let mut monolithic = VecDeque::new();
    for path in paths {
        if has_vst3_moduleinfo_json(&path) {
            metadata.push_back(path);
        } else {
            monolithic.push_back(path);
        }
    }
    (metadata, monolithic)
}

fn normalized_module_key(path: &Path) -> String {
    let resolved = std::fs::canonicalize(path)
        .or_else(|_| std::path::absolute(path))
        .unwrap_or_else(|_| path.to_path_buf());
    let text = resolved.to_string_lossy();
    let stripped = text.strip_prefix(r"\\?\").unwrap_or(&text);
    if cfg!(windows) {
        stripped.replace('/', "\\").to_ascii_lowercase()
    } else {
        stripped.to_owned()
    }
}

fn file_fingerprint(path: &Path) -> Option<Vst3ModuleFingerprint> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let modified = meta.modified().ok()?;
    let since_epoch = modified.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(Vst3ModuleFingerprint {
        path: normalized_module_key(path),
        modified_epoch_secs: since_epoch.as_secs(),
        modified_subsec_nanos: since_epoch.subsec_nanos(),
        file_size: meta.len(),
    })
}

fn reusable_cached_plugins(
    path: &Path,
    cache: &Vst3ScanCache,
) -> Option<(Vst3ModuleFingerprint, Vec<Vst3PluginDescriptor>)> {
    let fingerprint = file_fingerprint(path)?;
    if !cache.module_fingerprints.contains(&fingerprint) {
        return None;
    }
    let matched: Vec<_> = cache
        .plugins
        .iter()
        .filter(|plugin| normalized_module_key(Path::new(&plugin.path)) == fingerprint.path)
        .cloned()
        .collect();
    if matched.is_empty()
        || matched
            .iter()
            .any(|plugin| plugin.class_id.is_none() || plugin.installation_id.is_none())
    {
        return None;
    }
    Some((fingerprint, matched))
}

async fn run_scan(shared: Arc<SharedDaemonState>, job: Arc<ScanJob>) {
    if job.search.refresh_only {
        finish_index(shared, job).await;
        return;
    }
    let search = job.search.clone();
    let cached_snapshot = shared
        .config
        .lock()
        .map(|config| config.vst3_cache().clone())
        .unwrap_or_default();
    let enumeration_job = Arc::clone(&job);
    let result = tokio::task::spawn_blocking(move || {
        let roots = roots(&search);
        let (mut files, mut failures, mut seen) = (Vec::new(), Vec::new(), HashSet::new());
        for root in &roots {
            let path = Path::new(root);
            if let Err(error) = std::path::absolute(path).and_then(|path| {
                enumerate(
                    path,
                    &mut seen,
                    &mut files,
                    &mut failures,
                    &enumeration_job.cancelled,
                )
            }) {
                failures.push(failed(path, error.to_string()));
            }
        }
        files.sort_unstable();
        let mut reused_items = Vec::new();
        let mut reused_fingerprints = HashMap::new();
        let mut to_scan = Vec::new();
        for file in files {
            if !search.force
                && let Some((fp, plugins)) = reusable_cached_plugins(&file, &cached_snapshot)
            {
                reused_fingerprints.insert(fp.path.clone(), fp);
                reused_items.push(Vst3ScanItem {
                    path: file.to_string_lossy().into_owned(),
                    plugins,
                    error: None,
                });
            } else {
                to_scan.push(file);
            }
        }
        (roots, to_scan, reused_items, reused_fingerprints, failures)
    })
    .await;
    let (roots, to_scan, reused_items, reused_fingerprints, failures) = match result {
        Ok(result) => result,
        Err(error) => {
            job.progress
                .send_modify(|p| finish_error(p, error.to_string()));
            return;
        }
    };
    let total_files = reused_items.len() + to_scan.len() + failures.len();
    let reused_plugins: Vec<_> = reused_items
        .iter()
        .flat_map(|item| item.plugins.iter().cloned())
        .collect();
    if !reused_plugins.is_empty() {
        shared.vst3.merge_discovered_plugins(&reused_plugins);
    }
    let mut queue = ScanQueue::from_paths(to_scan);
    job.progress.send_modify(|p| {
        p.total = total_files;
        p.items = failures;
        p.items.extend(reused_items);
        if p.status != Vst3ScanStatus::Cancelling {
            p.status = Vst3ScanStatus::Scanning;
        }
    });

    let mut running = JoinSet::new();
    let mut shutdown = shared.shutdown_tx.subscribe();
    let mut shutting_down = *shutdown.borrow();
    if shutting_down {
        job.cancel();
    }
    let mut task_error = None;
    loop {
        let can_launch = !shutting_down
            && task_error.is_none()
            && job.progress.borrow().status != Vst3ScanStatus::Cancelling;
        if can_launch {
            while let Some((is_monolithic, path)) = queue.pop_ready(job.search.threads) {
                let job = Arc::clone(&job);
                running.spawn_blocking(move || (is_monolithic, scan_file(path, &job.cancelled)));
            }
        }
        if running.is_empty() {
            break;
        }
        tokio::select! {
            _ = shutdown.changed(), if !shutting_down => {
                shutting_down = true;
                job.cancel();
            }
            result = running.join_next() => match result {
                Some(Ok((is_monolithic, item))) => {
                    queue.mark_finished(is_monolithic);
                    if job.progress.borrow().status != Vst3ScanStatus::Cancelling
                        && !item.plugins.is_empty()
                    {
                        shared.vst3.merge_discovered_plugins(&item.plugins);
                    }
                    job.progress.send_if_modified(|p| {
                        if p.status == Vst3ScanStatus::Cancelling {
                            return false;
                        }
                        p.items.push(item);
                        true
                    });
                }
                Some(Err(error)) => task_error = Some(error.to_string()),
                None => break,
            }
        }
    }
    let final_job = Arc::clone(&job);
    let for_index = shared.clone();
    if let Err(error) = tokio::task::spawn_blocking(move || {
        final_job.progress.send_modify(|p| {
            let result = if shutting_down || p.status == Vst3ScanStatus::Cancelling {
                p.status = Vst3ScanStatus::Cancelled;
                return;
            } else if let Some(error) = task_error {
                Err(error)
            } else {
                commit(&shared, &final_job.search, roots, p, &reused_fingerprints)
            };
            match result {
                Ok(()) => p.status = Vst3ScanStatus::Scanning,
                Err(error) => finish_error(p, error),
            }
        });
    })
    .await
    {
        job.progress
            .send_modify(|p| finish_error(p, error.to_string()));
    }
    if !job.snapshot().status.is_finished() {
        finish_index(for_index, job).await;
    }
}

async fn finish_index(shared: Arc<SharedDaemonState>, job: Arc<ScanJob>) {
    let mut shutdown = shared.shutdown_tx.subscribe();
    if *shutdown.borrow() {
        job.cancel();
    }
    let result = tokio::select! {
        biased;
        _=job.stop.notified()=>Err("scan cancelled".into()),
        _=shutdown.changed()=>{job.cancel();Err("daemon shutting down".into())}
        result=index_sounds(shared,&job)=>result,
    };
    job.progress.send_modify(|p| {
        if p.status.is_finished() {
            return;
        }
        if p.status == Vst3ScanStatus::Cancelling {
            p.status = Vst3ScanStatus::Cancelled;
        } else if let Err(error) = result {
            finish_error(p, error);
        } else {
            p.status = Vst3ScanStatus::Complete;
        }
        for task in &mut p.sound_tasks {
            if matches!(
                task.status,
                SoundScanStatus::Running | SoundScanStatus::Queued
            ) {
                task.status = SoundScanStatus::Cancelled;
            }
        }
    });
}

fn sound_plugins(shared: &Arc<SharedDaemonState>) -> Vec<Vst3PluginDescriptor> {
    let service = crate::service::HumhumGrpcService {
        shared: shared.clone(),
    };
    shared
        .vst3
        .list_plugins()
        .into_iter()
        .filter(|p| p.is_instrument || !matches!(service.instrument_adapter(p), Ok(None)))
        .collect()
}

fn add_sounds(progress: &mut Vst3ScanProgress, ids: &[String]) {
    let mut seen: HashSet<_> = progress
        .sound_tasks
        .iter()
        .map(|t| t.installation_id.clone())
        .collect();
    for id in ids {
        if seen.insert(id.clone()) {
            progress.sound_tasks.push(SoundScanTask {
                installation_id: id.clone(),
                status: SoundScanStatus::Queued,
            });
        }
    }
    progress.index_total = progress.sound_tasks.len();
}

fn claim_tasks(p: &mut Vst3ScanProgress, active: usize) -> Vec<(usize, String)> {
    if p.status != Vst3ScanStatus::Scanning {
        return Vec::new();
    }
    let mut claimed = Vec::new();
    for (idx, task) in p.sound_tasks.iter_mut().enumerate() {
        if active + claimed.len() >= p.threads {
            break;
        }
        if task.status == SoundScanStatus::Queued {
            task.status = SoundScanStatus::Running;
            claimed.push((idx, task.installation_id.clone()));
        }
    }
    if active == 0 && claimed.is_empty() {
        p.status = if !p.sound_tasks.is_empty()
            && p.sound_tasks
                .iter()
                .all(|t| t.status == SoundScanStatus::Cancelled)
        {
            Vst3ScanStatus::Cancelled
        } else {
            Vst3ScanStatus::Complete
        };
    }
    claimed
}

async fn index_sounds(shared: Arc<SharedDaemonState>, job: &ScanJob) -> Result<(), String> {
    let mut plugins = HashMap::new();
    let mut order = Vec::new();
    for plugin in sound_plugins(&shared) {
        let Some(id) = &plugin.installation_id else {
            if !job.search.refresh_only {
                job.progress.send_modify(|p| {
                    p.items.push(failed(
                        Path::new(&plugin.path),
                        format!("{} 缺少安装标识，请全部重扫", plugin.name),
                    ))
                });
            }
            continue;
        };
        order.push(id.clone());
        plugins.insert(id.clone(), plugin);
    }
    if !job.search.refresh_only {
        {
            let mut catalog = shared
                .instruments
                .write()
                .map_err(|_| "instrument index poisoned")?;
            catalog
                .libraries
                .retain(|id, lib| plugins.get(id) == Some(&lib.descriptor));
            catalog.warnings.retain(|id, _| plugins.contains_key(id));
        }
        if job.search.skip_sounds {
            return Ok(());
        }
        job.progress.send_modify(|p| add_sounds(p, &order));
    }
    let app = shared.app_root.clone();
    let paths = job.search.preset_paths.clone();
    let presets = tokio::task::spawn_blocking(move || {
        crate::vst3_adapters::standard::preset_catalog(&app, &paths)
    })
    .await
    .map_err(|e| e.to_string())?;
    let batch = Arc::new(ScanBatch::new(presets, job.search.threads));
    let mut running = JoinSet::new();
    loop {
        let mut claimed = Vec::new();
        job.progress.send_if_modified(|p| {
            let old = p.status.clone();
            claimed = claim_tasks(p, running.len());
            !claimed.is_empty() || old != p.status
        });
        for (index, id) in claimed {
            let plugin = plugins
                .get(&id)
                .ok_or("扫描中的插件已发生变化，请重新扫描")?
                .clone();
            let mut progress = job.progress.subscribe();
            let service = crate::service::HumhumGrpcService {
                shared: shared.clone(),
            };
            let batch = batch.clone();
            running.spawn(async move {
                // Tasks are only appended. This index cannot refer to a different installation.
                let result = tokio::select! {
                    biased;
                    _ = progress.wait_for(|p| p.sound_tasks[index].status == SoundScanStatus::Cancelled) => None,
                    result = service.scan_library(plugin.clone(), batch) => Some(result),
                };
                (index, plugin, result)
            });
        }
        if running.is_empty() {
            break;
        }
        tokio::select! {
            _ = job.added.notified() => continue,
            next = running.join_next() => {
                let Some(done) = next else {continue;};
                let (index, plugin, result) = done.map_err(|e| e.to_string())?;
                if let Some(result) = result {
                    publish_sound(&shared, job, index, &plugin, result)?;
                }
            }
        }
    }
    Ok(())
}

fn publish_sound(
    shared: &SharedDaemonState,
    job: &ScanJob,
    index: usize,
    plugin: &Vst3PluginDescriptor,
    result: Result<PendingLibrary, String>,
) -> Result<(), String> {
    let config = shared.config.lock().map_err(|_| "daemon config poisoned")?;
    let paths = &config.settings().paths;
    if config.locations().data.to_string_lossy() != job.search.config_dir
        || paths.vst3_preset_search_paths != job.search.preset_paths
        || paths.adapter_search_paths != job.search.adapter_paths
        || paths.vst3_search_paths != job.search.configured_paths
        || paths.include_default_vst3_paths != job.search.include_defaults
    {
        return Err("扫描期间资源路径已改变，请重新扫描".into());
    }
    let mut catalog = shared
        .instruments
        .write()
        .map_err(|_| "instrument index poisoned")?;
    // Commit is atomic with respect to an individual cancellation. A failed
    // refresh only replaces the diagnostic, never a usable prior catalog.
    job.progress.send_if_modified(|p| {
        let task = &mut p.sound_tasks[index];
        if task.status != SoundScanStatus::Running || p.status != Vst3ScanStatus::Scanning {
            return false;
        }
        let id = task.installation_id.clone();
        match result.and_then(|pending| pending.publish()) {
            Ok(lib) => {
                catalog.warnings.remove(&id);
                catalog.libraries.insert(id, lib);
                task.status = SoundScanStatus::Complete;
            }
            Err(e) => {
                let message = format!("{} 音色扫描失败：{e}", plugin.name);
                catalog.warnings.insert(id, message.clone());
                task.status = SoundScanStatus::Failed;
                p.items.push(failed(Path::new(&plugin.path), message));
            }
        }
        p.indexed += 1;
        true
    });
    Ok(())
}

fn commit(
    shared: &SharedDaemonState,
    search: &Search,
    paths: Vec<String>,
    progress: &Vst3ScanProgress,
    reused_fingerprints: &HashMap<String, Vst3ModuleFingerprint>,
) -> Result<(), String> {
    let mut plugins: Vec<_> = progress
        .items
        .iter()
        .flat_map(|item| item.plugins.iter().cloned())
        .collect();
    if plugins.is_empty() && progress.items.iter().any(|item| item.error.is_some()) {
        return Err("no VST3 plugins could be scanned".into());
    }
    let mut fingerprints_by_path = HashMap::new();
    for item in &progress.items {
        if item.error.is_some() || item.plugins.is_empty() {
            continue;
        }
        let path = Path::new(&item.path);
        let key = normalized_module_key(path);
        if let Some(fp) = reused_fingerprints
            .get(&key)
            .cloned()
            .or_else(|| file_fingerprint(path))
        {
            fingerprints_by_path.insert(fp.path.clone(), fp);
        }
    }
    let mut module_fingerprints: Vec<_> = fingerprints_by_path.into_values().collect();
    module_fingerprints.sort_by(|a, b| a.path.cmp(&b.path));
    plugins
        .sort_by_cached_key(|plugin| (plugin.name.to_lowercase(), plugin.installation_id.clone()));
    let roots = shared
        .config
        .lock()
        .map_err(|_| "daemon config poisoned")?
        .settings()
        .paths
        .adapter_search_paths
        .clone();
    let registry = AdapterRegistry::discover(&shared.app_root, &roots);
    let mut config = shared.config.lock().map_err(|_| "daemon config poisoned")?;
    let current = config.snapshot();
    if current.settings.paths.adapter_search_paths != roots
        || roots != search.adapter_paths
        || current.active_config_dir != search.config_dir
        || current.settings.paths.vst3_search_paths != search.configured_paths
        || current.settings.paths.include_default_vst3_paths != search.include_defaults
    {
        return Err("VST3 scan paths or configuration directory changed during the scan".into());
    }
    let mut adapters = shared
        .vst3
        .adapters
        .write()
        .map_err(|_| "VST3 adapter registry lock poisoned")?;
    config.save_vst3_cache_with_fingerprints(plugins.clone(), paths, module_fingerprints)?;
    shared.vst3.set_cached_catalog(plugins);
    config
        .save_adapter_index(&registry)
        .map_err(|e| e.to_string())?;
    *adapters = registry;
    Ok(())
}

fn finish_error(progress: &mut Vst3ScanProgress, error: String) {
    if progress.status == Vst3ScanStatus::Cancelling {
        progress.status = Vst3ScanStatus::Cancelled;
    } else {
        progress.status = Vst3ScanStatus::Failed;
        progress.error = Some(error);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refresh(threads: usize, names: &[&str]) -> ScanJob {
        ScanJob::new(
            Search {
                config_dir: String::new(),
                configured_paths: vec![],
                include_defaults: false,
                extra_paths: vec![],
                force: false,
                refresh_only: true,
                threads,
                skip_sounds: false,
                preset_paths: vec![],
                adapter_paths: vec![],
            },
            &names.iter().map(|id| (*id).to_owned()).collect::<Vec<_>>(),
        )
    }

    #[test]
    fn reconnecting_finds_the_same_live_queue_until_it_finishes() {
        let registry = ScanJobs::default();
        assert!(registry.active().unwrap().is_none());
        let job = Arc::new(refresh(2, &["a", "b"]));
        registry.jobs.lock().unwrap().push_back(job.clone());
        let first = registry.active().unwrap().unwrap();
        assert!(job.try_append(&["c".into()]).unwrap());
        job.cancel_sound("a").unwrap();
        let resumed = registry.active().unwrap().unwrap();
        assert_eq!(resumed.id, first.id);
        assert_eq!((resumed.indexed, resumed.index_total), (1, 3));
        assert_eq!(resumed.sound_tasks[0].status, SoundScanStatus::Cancelled);
        job.cancel();
        assert_eq!(
            registry.active().unwrap().unwrap().status,
            Vst3ScanStatus::Cancelling
        );
        job.progress
            .send_modify(|p| p.status = Vst3ScanStatus::Cancelled);
        assert!(registry.active().unwrap().is_none());
        assert_eq!(
            registry.get(&first.id).unwrap().snapshot().status,
            Vst3ScanStatus::Cancelled
        );
    }

    #[test]
    fn appending_deduplicates_without_losing_queued_or_running_cancellations() {
        let job = refresh(2, &["a", "b", "b"]);
        job.progress
            .send_modify(|p| assert_eq!(claim_tasks(p, 0).len(), 2));
        assert!(
            job.try_append(&["b".into(), "c".into(), "a".into(), "d".into()])
                .unwrap()
        );
        let before = job.snapshot();
        assert_eq!(before.index_total, 4);
        assert_eq!(before.sound_tasks[0].status, SoundScanStatus::Running);
        assert_eq!(before.sound_tasks[2].status, SoundScanStatus::Queued);
        assert!(job.cancel_sound("unknown").is_err());
        job.cancel_sound("a").unwrap();
        job.cancel_sound("a").unwrap();
        job.cancel_sound("d").unwrap();
        job.progress.send_modify(|p| {
            assert_eq!(p.indexed, 2);
            assert_eq!(claim_tasks(p, 1), vec![(2, "c".into())]);
            p.sound_tasks[1].status = SoundScanStatus::Complete;
            p.sound_tasks[2].status = SoundScanStatus::Complete;
            p.indexed += 2;
            assert!(claim_tasks(p, 0).is_empty());
            assert_eq!(p.status, Vst3ScanStatus::Complete);
        });
        assert!(!job.try_append(&["e".into()]).unwrap());
        assert_eq!(job.snapshot().index_total, 4);
    }

    #[test]
    fn finalizing_the_last_cancelled_task_closes_admission() {
        let job = refresh(1, &["a", "b"]);
        job.progress
            .send_modify(|p| assert_eq!(claim_tasks(p, 0).len(), 1));
        job.cancel_sound("a").unwrap();
        job.cancel_sound("b").unwrap();
        job.progress.send_modify(|p| {
            assert!(claim_tasks(p, 0).is_empty());
        });
        assert_eq!(job.snapshot().status, Vst3ScanStatus::Cancelled);
        assert!(!job.try_append(&["c".into()]).unwrap());
        let stopping = refresh(1, &["only"]);
        stopping.cancel();
        assert!(stopping.try_append(&["added".into()]).is_err());
    }

    #[test]
    fn overlapping_roots_deduplicate_vst3_packages_without_descending_into_them() {
        let root = tempfile::tempdir().unwrap();
        let bundle = root.path().join("Test.VST3");
        std::fs::create_dir(&bundle).unwrap();
        std::fs::write(bundle.join("private.vst3"), []).unwrap();
        let loose = root.path().join("loose.vst3");
        std::fs::write(&loose, []).unwrap();
        let (mut seen, mut files, mut failures) = (HashSet::new(), Vec::new(), Vec::new());
        let cancelled = AtomicBool::new(false);
        for path in [root.path().to_owned(), bundle.clone(), loose.clone()] {
            enumerate(path, &mut seen, &mut files, &mut failures, &cancelled).unwrap();
        }
        assert!(failures.is_empty());
        assert_eq!(files.len(), 2);
        assert!(files.contains(&bundle));
        assert!(files.contains(&loose));
    }

    #[test]
    fn scan_queue_serializes_monolithic_modules_while_allowing_concurrent_moduleinfo_bundles() {
        let root = tempfile::tempdir().unwrap();
        let modern_a = root.path().join("ModernA.vst3");
        let modern_b = root.path().join("ModernB.vst3");
        for bundle in [&modern_a, &modern_b] {
            let res = bundle.join("Contents").join("Resources");
            std::fs::create_dir_all(&res).unwrap();
            std::fs::write(res.join("moduleinfo.json"), "{}").unwrap();
        }
        let mono_a = root.path().join("Kontakt 8.vst3");
        let mono_b = root.path().join("Komplete Kontrol.vst3");
        std::fs::write(&mono_a, b"kontakt").unwrap();
        std::fs::write(&mono_b, b"kk").unwrap();

        let mut queue = ScanQueue::from_paths(vec![
            mono_a.clone(),
            modern_a.clone(),
            mono_b.clone(),
            modern_b.clone(),
        ]);

        assert_eq!(queue.pop_ready(1), Some((true, mono_a)));
        assert_eq!(queue.pop_ready(1), None);
        // While a monolithic module is running, the second monolithic module must stay queued,
        // while metadata-only moduleinfo bundles can still launch concurrently.
        assert_eq!(queue.pop_ready(3), Some((false, modern_a)));
        assert_eq!(queue.pop_ready(3), Some((false, modern_b)));
        assert_eq!(queue.pop_ready(3), None);

        queue.mark_finished(true);
        assert_eq!(queue.pop_ready(3), Some((true, mono_b)));
        queue.mark_finished(true);
        queue.mark_finished(false);
        queue.mark_finished(false);
        assert_eq!(queue.pop_ready(3), None);
    }

    #[test]
    fn fingerprint_reuses_unchanged_module_and_invalidates_on_change() {
        let root = tempfile::tempdir().unwrap();
        let plugin_file = root.path().join("Kontakt 8.vst3");
        std::fs::write(&plugin_file, b"v8.14.1").unwrap();
        let fp = file_fingerprint(&plugin_file).unwrap();

        let descriptor = Vst3PluginDescriptor {
            plugin_id: "id-kontakt".into(),
            plugin_uid: "uid-kontakt".into(),
            class_id: Some("5653544E694B386B6F6E74616B742038".into()),
            installation_id: Some("inst-1".into()),
            name: "Kontakt 8".into(),
            vendor: "Native Instruments".into(),
            category: "Instrument|Synth".into(),
            version: "8.14.1".into(),
            path: plugin_file.to_string_lossy().into_owned(),
            is_instrument: true,
            num_inputs: 0,
            num_outputs: 64,
        };
        let cache = Vst3ScanCache {
            plugins: vec![descriptor.clone()],
            scanned_paths: vec![root.path().to_string_lossy().into_owned()],
            last_scanned_epoch_secs: Some(1_700_000_000),
            module_fingerprints: vec![fp.clone()],
        };

        let (reused_fp, reused) = reusable_cached_plugins(&plugin_file, &cache).unwrap();
        assert_eq!(reused_fp, fp);
        assert_eq!(reused, vec![descriptor]);

        // Modifying the binary invalidates the cached fingerprint.
        std::fs::write(&plugin_file, b"v8.14.2-updated").unwrap();
        assert!(reusable_cached_plugins(&plugin_file, &cache).is_none());
    }
}
