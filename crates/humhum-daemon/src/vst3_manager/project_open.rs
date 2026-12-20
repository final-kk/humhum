use super::{
    PluginLoadFailure, PreparedRt, RtInstance, Vst3OpenOptions, Vst3WorkerManager,
    automated_instances, dormant_plugin_ids, plugin_track, unlinked_plugin,
};
use humhum_schema::{ProjectState, TrackId, Vst3PluginConfig, project_load::ProjectLoadStage};
use serde::Serialize;
use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::num::NonZeroUsize;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

// Kontakt and other samplers can read and allocate heavily while the outgoing project is resident.
const MAX_CONCURRENT_PLUGIN_LOADS: usize = 4;
const TELEMETRY_LOG_SUBDIR: &str = "logs";
const TELEMETRY_LOG_FILE: &str = "vst3_project_load.jsonl";
const TELEMETRY_LOG_ROTATE_FILE: &str = "vst3_project_load.prev.jsonl";
const MAX_TELEMETRY_LOG_BYTES: u64 = 50 * 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
struct PluginOpenTelemetry {
    slot_order: usize,
    instance_id: String,
    track_name: String,
    plugin_name: String,
    is_instrument: bool,
    has_state_blob: bool,
    reused: bool,
    outcome: &'static str,
    start_offset_ms: u64,
    end_offset_ms: u64,
    wall_ms: u64,
    spawn_ms: u64,
    gate_wait_ms: u64,
    heal_lock_ms: u64,
    load_plugin_ms: u64,
    set_state_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
struct ProjectPluginLoadSummary {
    timestamp_epoch_ms: u128,
    project_id: String,
    project_name: String,
    sample_rate: u32,
    #[serde(default)]
    progressive: bool,
    concurrency: usize,
    plugins_total: usize,
    #[serde(default)]
    dormant_count: usize,
    reused_count: usize,
    spawned_count: usize,
    failed_count: usize,
    wall_total_ms: u64,
    batch_heal_lock_ms: u64,
    quarantined_ni_locks: usize,
    blocked_external_ni_locks: usize,
    sum_spawn_ms: u64,
    sum_gate_wait_ms: u64,
    sum_load_plugin_ms: u64,
    sum_set_state_ms: u64,
    sum_plugin_wall_ms: u64,
    plugins: Vec<PluginOpenTelemetry>,
}

impl Vst3WorkerManager {
    #[cfg(test)]
    pub(crate) fn prepare_project_open(
        &self,
        project: &ProjectState,
        report: Option<&(dyn Fn(ProjectLoadStage) + Sync)>,
    ) -> Result<PreparedRt, String> {
        self.prepare_project_open_with_options(
            project,
            Vst3OpenOptions {
                progressive: false,
                lazy_dormant: false,
            },
            &HashSet::new(),
            report,
        )
    }

    pub(crate) fn prepare_project_open_with_options(
        &self,
        project: &ProjectState,
        options: Vst3OpenOptions,
        engaged_tracks: &HashSet<TrackId>,
        report: Option<&(dyn Fn(ProjectLoadStage) + Sync)>,
    ) -> Result<PreparedRt, String> {
        let batch_started = Instant::now();
        let generation = {
            let mut pending = self
                .pending_rt
                .lock()
                .map_err(|_| "VST3 pending state lock poisoned")?;
            pending.generation = pending.generation.wrapping_add(1);
            pending.project_id = Some(project.id);
            pending.loading.clear();
            pending.dormant.clear();
            pending.queue.clear();
            pending.batch_completed = 0;
            pending.batch_total = 0;
            pending.active_runner = false;
            pending.next_slot_order = 0;
            pending.needs_plan_refresh = false;
            self.hydration_cv.notify_all();
            pending.generation
        };

        let configs = self.playback_configs(project)?;
        let current = self.current_instances()?;
        let automated = automated_instances(project);
        let dormant_ids = dormant_plugin_ids(project, options.lazy_dormant, engaged_tracks);
        let sample_rate = project.global.sample_rate;
        let total = configs.len();
        let concurrency = std::thread::available_parallelism()
            .map_or(1, NonZeroUsize::get)
            .min(MAX_CONCURRENT_PLUGIN_LOADS);

        let find_reusable = |config: &Vst3PluginConfig| -> Option<RtInstance> {
            current
                .iter()
                .find(|instance| {
                    instance.config.instance_id == config.instance_id
                        && instance.matches(config, sample_rate)
                        && instance.process.is_alive()
                        && !instance.process.requires_rt_recovery()
                })
                .cloned()
        };

        let mut immediate_instances = Vec::new();
        let mut immediate_failures = Vec::new();
        let mut immediate_metrics = Vec::new();
        let mut dormant = Vec::new();
        let mut to_spawn: Vec<(usize, Vst3PluginConfig)> = Vec::new();

        for (slot_order, config) in configs.into_iter().enumerate() {
            let id = config.instance_id;
            let track_name = plugin_track(project, id).to_owned();
            let has_state_blob = config.state_blob.is_some();

            if config.plugin_path.is_empty() {
                let message = unlinked_plugin(&config);
                immediate_metrics.push(PluginOpenTelemetry {
                    slot_order,
                    instance_id: id.to_string(),
                    track_name,
                    plugin_name: config.plugin_name.clone(),
                    is_instrument: config.is_instrument,
                    has_state_blob,
                    reused: false,
                    outcome: "failed",
                    start_offset_ms: 0,
                    end_offset_ms: 0,
                    wall_ms: 0,
                    spawn_ms: 0,
                    gate_wait_ms: 0,
                    heal_lock_ms: 0,
                    load_plugin_ms: 0,
                    set_state_ms: 0,
                    error: Some(message.clone()),
                });
                immediate_failures.push(PluginLoadFailure {
                    config: Arc::new(config),
                    message,
                });
            } else if !Path::new(&config.plugin_path).exists() {
                let message = format!(
                    "failed to load VST3 '{}': no VST3 plugins found in path: {}",
                    config.plugin_name, config.plugin_path
                );
                immediate_metrics.push(PluginOpenTelemetry {
                    slot_order,
                    instance_id: id.to_string(),
                    track_name,
                    plugin_name: config.plugin_name.clone(),
                    is_instrument: config.is_instrument,
                    has_state_blob,
                    reused: false,
                    outcome: "failed",
                    start_offset_ms: 0,
                    end_offset_ms: 0,
                    wall_ms: 0,
                    spawn_ms: 0,
                    gate_wait_ms: 0,
                    heal_lock_ms: 0,
                    load_plugin_ms: 0,
                    set_state_ms: 0,
                    error: Some(message.clone()),
                });
                immediate_failures.push(PluginLoadFailure {
                    config: Arc::new(config),
                    message,
                });
            } else if dormant_ids.contains(&id) {
                immediate_metrics.push(PluginOpenTelemetry {
                    slot_order,
                    instance_id: id.to_string(),
                    track_name,
                    plugin_name: config.plugin_name.clone(),
                    is_instrument: config.is_instrument,
                    has_state_blob,
                    reused: false,
                    outcome: "dormant",
                    start_offset_ms: 0,
                    end_offset_ms: 0,
                    wall_ms: 0,
                    spawn_ms: 0,
                    gate_wait_ms: 0,
                    heal_lock_ms: 0,
                    load_plugin_ms: 0,
                    set_state_ms: 0,
                    error: None,
                });
                dormant.push(Arc::new(config));
            } else if let Some(mut existing) = find_reusable(&config) {
                existing.refresh_metadata(automated.contains(&id))?;
                immediate_metrics.push(PluginOpenTelemetry {
                    slot_order,
                    instance_id: id.to_string(),
                    track_name,
                    plugin_name: config.plugin_name.clone(),
                    is_instrument: config.is_instrument,
                    has_state_blob,
                    reused: true,
                    outcome: "reused",
                    start_offset_ms: 0,
                    end_offset_ms: 0,
                    wall_ms: 0,
                    spawn_ms: 0,
                    gate_wait_ms: 0,
                    heal_lock_ms: 0,
                    load_plugin_ms: 0,
                    set_state_ms: 0,
                    error: None,
                });
                immediate_instances.push(existing);
            } else {
                to_spawn.push((slot_order, config));
            }
        }

        let active_total = total.saturating_sub(dormant.len());
        let immediate_done = immediate_instances.len() + immediate_failures.len();

        if options.progressive && !to_spawn.is_empty() {
            if let Some(report) = report {
                report(ProjectLoadStage::PreparingPlugins {
                    completed: immediate_done,
                    total: active_total,
                });
            }
            let loading: Vec<Arc<Vst3PluginConfig>> =
                to_spawn.iter().map(|(_, cfg)| Arc::new(cfg.clone())).collect();
            let hydration_status = {
                let mut pending = self
                    .pending_rt
                    .lock()
                    .map_err(|_| "VST3 pending state lock poisoned")?;
                pending.loading.clone_from(&loading);
                pending.dormant.clone_from(&dormant);
                pending.batch_completed = 0;
                pending.batch_total = to_spawn.len();
                pending.next_slot_order = total;
                for item in to_spawn {
                    pending.queue.push_back(item);
                }
                pending.active_runner = true;
                pending.hydration_status()
            };
            tracing::info!(
                project = %project.name,
                plugins_total = total,
                hydrating_in_background = loading.len(),
                dormant_count = dormant.len(),
                reused_count = immediate_instances.len(),
                immediate_failed = immediate_failures.len(),
                phase1_ms = batch_started.elapsed().as_millis() as u64,
                "staged two-phase progressive VST3 project open"
            );
            return Ok(PreparedRt::with_deferred(
                project.id,
                immediate_instances,
                immediate_failures,
                loading,
                dormant,
                hydration_status,
                Some(generation),
            ));
        }

        let effective_workers = concurrency.min(to_spawn.len());
        let paths_to_spawn = to_spawn.iter().map(|(_, cfg)| cfg.plugin_path.as_str());
        let (batch_heal_lock_ms, quarantined_ni_locks, blocked_external_ni_locks) =
            match humhum_worker_ipc::heal_ni_locks_for_batch(paths_to_spawn)
                .map_err(|error| error.to_string())?
            {
                Some((elapsed, heal_report)) => (
                    elapsed.as_millis() as u64,
                    heal_report.quarantined.len(),
                    heal_report.blocked_external.len(),
                ),
                None => (0, 0, 0),
            };

        tracing::info!(
            project = %project.name,
            workers = effective_workers,
            plugins = total,
            dormant = dormant.len(),
            batch_heal_lock_ms,
            quarantined_ni_locks,
            blocked_external_ni_locks,
            "starting synchronous project VST3 plugin preparation"
        );
        if let Some(report) = report {
            report(ProjectLoadStage::PreparingPlugins {
                completed: immediate_done,
                total: active_total,
            });
        }

        let completed = Mutex::new(immediate_done);
        let results = load_project_jobs(to_spawn, concurrency, |(slot_order, config)| {
            let (result, telemetry) =
                self.load_single_open_job(project, &automated, sample_rate, &batch_started, total, slot_order, config);
            if let Some(report) = report {
                let mut completed = completed.lock().unwrap_or_else(|error| error.into_inner());
                *completed += 1;
                report(ProjectLoadStage::PreparingPlugins {
                    completed: *completed,
                    total: active_total,
                });
            }
            (result, telemetry)
        })?;

        let wall_total_ms = batch_started.elapsed().as_millis() as u64;
        let mut instances = immediate_instances;
        let mut failures = immediate_failures;
        let mut all_metrics = immediate_metrics;
        for (res, metric) in results {
            all_metrics.push(metric);
            match res {
                Ok(inst) => instances.push(inst),
                Err(fail) => failures.push(fail),
            }
        }
        all_metrics.sort_unstable_by_key(|m| m.slot_order);

        if let Ok(mut pending) = self.pending_rt.lock()
            && pending.generation == generation
        {
            pending.dormant.clone_from(&dormant);
            pending.next_slot_order = total;
        }

        self.record_open_summary(
            project,
            sample_rate,
            options.progressive,
            effective_workers,
            total,
            dormant.len(),
            failures.len(),
            wall_total_ms,
            (batch_heal_lock_ms, quarantined_ni_locks, blocked_external_ni_locks),
            all_metrics,
        );

        Ok(PreparedRt::with_deferred(
            project.id,
            instances,
            failures,
            Vec::new(),
            dormant,
            None,
            None,
        ))
    }

    pub(crate) fn run_background_hydration(
        &self,
        generation: u64,
        project: Arc<ProjectState>,
        is_cancelled: impl Fn() -> bool + Sync,
        on_step: impl Fn() + Sync,
    ) {
        let batch_started = Instant::now();
        let sample_rate = project.global.sample_rate;
        let automated = automated_instances(&project);
        let concurrency = std::thread::available_parallelism()
            .map_or(1, NonZeroUsize::get)
            .min(MAX_CONCURRENT_PLUGIN_LOADS);
        let metrics = Mutex::new(Vec::<PluginOpenTelemetry>::new());
        let mut total_heal_ms = 0_u64;
        let mut total_quarantined = 0_usize;
        let mut total_blocked_ext = 0_usize;
        let mut peak_workers = 0_usize;

        loop {
            if is_cancelled() {
                break;
            }
            let queued_paths: Vec<String> = {
                let Ok(mut pending) = self.pending_rt.lock() else {
                    return;
                };
                if pending.generation != generation {
                    return;
                }
                if pending.queue.is_empty() {
                    pending.active_runner = false;
                    pending.loading.clear();
                    pending.batch_completed = 0;
                    pending.batch_total = 0;
                    self.hydration_cv.notify_all();
                    break;
                }
                pending
                    .queue
                    .iter()
                    .map(|(_, cfg)| cfg.plugin_path.clone())
                    .collect()
            };

            let wave_workers = concurrency.min(queued_paths.len()).max(1);
            peak_workers = peak_workers.max(wave_workers);
            if let Ok(Some((elapsed, heal_report))) =
                humhum_worker_ipc::heal_ni_locks_for_batch(queued_paths.iter().map(String::as_str))
            {
                total_heal_ms = total_heal_ms.saturating_add(elapsed.as_millis() as u64);
                total_quarantined += heal_report.quarantined.len();
                total_blocked_ext += heal_report.blocked_external.len();
            }

            let worker_fn = || {
                loop {
                    if is_cancelled() {
                        return;
                    }
                    let next_job = {
                        let Ok(mut pending) = self.pending_rt.lock() else {
                            return;
                        };
                        if pending.generation != generation {
                            return;
                        }
                        pending.queue.pop_front().map(|job| (job, pending.batch_total))
                    };
                    let Some(((slot_order, config), batch_total)) = next_job else {
                        return;
                    };
                    let id = config.instance_id;
                    let (result, telemetry) = self.load_single_open_job(
                        &project,
                        &automated,
                        sample_rate,
                        &batch_started,
                        batch_total,
                        slot_order,
                        config,
                    );

                    let mut stale_to_shutdown: Option<RtInstance> = None;
                    let mut accepted = false;
                    if let Ok(mut current) = self.rt_instances.lock()
                        && let Ok(mut pending) = self.pending_rt.lock()
                    {
                        if pending.generation != generation || is_cancelled() {
                            if let Ok(inst) = result {
                                stale_to_shutdown = Some(inst);
                            }
                        } else {
                            accepted = true;
                            pending.loading.retain(|cfg| cfg.instance_id != id);
                            pending.batch_completed = pending.batch_completed.saturating_add(1);
                            match result {
                                Ok(inst) => {
                                    if let Some(existing) = current
                                        .iter_mut()
                                        .find(|existing| existing.config.instance_id == id)
                                    {
                                        stale_to_shutdown = Some(std::mem::replace(existing, inst));
                                    } else {
                                        current.push(inst);
                                    }
                                }
                                Err(failure) => {
                                    if let Ok(mut failures) = self.failures.lock() {
                                        if failures.project_id != Some(project.id) {
                                            failures.project_id = Some(project.id);
                                            failures.plugins.clear();
                                        }
                                        failures.plugins.retain(|f| f.config.instance_id != id);
                                        failures.plugins.push(failure);
                                    }
                                }
                            }
                            self.hydration_cv.notify_all();
                        }
                    }

                    if let Some(stale) = stale_to_shutdown {
                        stale.process.shutdown();
                    }
                    if !accepted {
                        return;
                    }
                    if let Ok(mut list) = metrics.lock() {
                        list.push(telemetry);
                    }
                    on_step();
                }
            };

            if wave_workers > 1 {
                std::thread::scope(|scope| {
                    for _ in 1..wave_workers {
                        let _ = std::thread::Builder::new()
                            .name("humhum-vst3-hydrate".into())
                            .spawn_scoped(scope, worker_fn);
                    }
                    worker_fn();
                });
            } else {
                worker_fn();
            }
        }

        if is_cancelled() {
            return;
        }
        on_step();

        let mut collected = metrics.into_inner().unwrap_or_default();
        if collected.is_empty() {
            return;
        }
        collected.sort_unstable_by_key(|m| m.slot_order);
        let wall_total_ms = batch_started.elapsed().as_millis() as u64;
        let dormant_count = self
            .pending_rt
            .lock()
            .map_or(0, |p| if p.generation == generation { p.dormant.len() } else { 0 });
        let failed_count = collected.iter().filter(|m| m.outcome == "failed").count();
        let plugins_total = collected.len() + dormant_count;
        self.record_open_summary(
            &project,
            sample_rate,
            true,
            peak_workers,
            plugins_total,
            dormant_count,
            failed_count,
            wall_total_ms,
            (total_heal_ms, total_quarantined, total_blocked_ext),
            collected,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn load_single_open_job(
        &self,
        project: &ProjectState,
        automated: &HashSet<humhum_schema::PluginInstanceId>,
        sample_rate: u32,
        batch_started: &Instant,
        total: usize,
        slot_order: usize,
        config: Vst3PluginConfig,
    ) -> (Result<RtInstance, PluginLoadFailure>, PluginOpenTelemetry) {
        let start_offset_ms = batch_started.elapsed().as_millis() as u64;
        let config = Arc::new(config);
        let id = config.instance_id;
        let track_name = plugin_track(project, id).to_owned();
        let has_state_blob = config.state_blob.is_some();

        let spawn_ms;
        let mut gate_wait_ms = 0_u64;
        let mut heal_lock_ms = 0_u64;
        let mut load_plugin_ms = 0_u64;
        let mut set_state_ms = 0_u64;

        let instance_res = match self.start_instance_timed(config.as_ref().clone(), sample_rate) {
            Ok((started, timings)) => {
                spawn_ms = timings.spawn_ms;
                gate_wait_ms = timings.load.gate_wait_ms;
                heal_lock_ms = timings.load.heal_lock_ms;
                load_plugin_ms = timings.load.load_plugin_ms;
                set_state_ms = timings.load.set_state_ms;
                Ok(started)
            }
            Err((err, elapsed_spawn_ms)) => {
                spawn_ms = elapsed_spawn_ms;
                Err(err)
            }
        };

        let result = instance_res.and_then(|mut instance| {
            instance.refresh_metadata(automated.contains(&id))?;
            Ok(instance)
        });

        let end_offset_ms = batch_started.elapsed().as_millis() as u64;
        let wall_ms = end_offset_ms.saturating_sub(start_offset_ms);
        let (outcome, error_msg) = match &result {
            Ok(_) => ("loaded", None),
            Err(msg) => ("failed", Some(msg.clone())),
        };

        tracing::info!(
            slot = slot_order,
            total,
            track = %track_name,
            plugin = %config.plugin_name,
            %id,
            outcome,
            has_state_blob,
            start_offset_ms,
            end_offset_ms,
            wall_ms,
            spawn_ms,
            gate_wait_ms,
            heal_lock_ms,
            load_plugin_ms,
            set_state_ms,
            error = error_msg.as_deref().unwrap_or(""),
            "VST3 project open plugin timing"
        );

        let telemetry = PluginOpenTelemetry {
            slot_order,
            instance_id: id.to_string(),
            track_name,
            plugin_name: config.plugin_name.clone(),
            is_instrument: config.is_instrument,
            has_state_blob,
            reused: false,
            outcome,
            start_offset_ms,
            end_offset_ms,
            wall_ms,
            spawn_ms,
            gate_wait_ms,
            heal_lock_ms,
            load_plugin_ms,
            set_state_ms,
            error: error_msg,
        };
        (
            result.map_err(|message| PluginLoadFailure { config, message }),
            telemetry,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn record_open_summary(
        &self,
        project: &ProjectState,
        sample_rate: u32,
        progressive: bool,
        concurrency: usize,
        plugins_total: usize,
        dormant_count: usize,
        failed_count: usize,
        wall_total_ms: u64,
        (batch_heal_lock_ms, quarantined_ni_locks, blocked_external_ni_locks): (u64, usize, usize),
        plugin_metrics: Vec<PluginOpenTelemetry>,
    ) {
        let mut reused_count = 0_usize;
        let mut spawned_count = 0_usize;
        let mut sum_spawn_ms = 0_u64;
        let mut sum_gate_wait_ms = 0_u64;
        let mut sum_load_plugin_ms = 0_u64;
        let mut sum_set_state_ms = 0_u64;
        let mut sum_plugin_wall_ms = 0_u64;

        for metric in &plugin_metrics {
            if metric.reused {
                reused_count += 1;
            } else if metric.outcome == "loaded" {
                spawned_count += 1;
            }
            sum_spawn_ms = sum_spawn_ms.saturating_add(metric.spawn_ms);
            sum_gate_wait_ms = sum_gate_wait_ms.saturating_add(metric.gate_wait_ms);
            sum_load_plugin_ms = sum_load_plugin_ms.saturating_add(metric.load_plugin_ms);
            sum_set_state_ms = sum_set_state_ms.saturating_add(metric.set_state_ms);
            sum_plugin_wall_ms = sum_plugin_wall_ms.saturating_add(metric.wall_ms);
        }

        let summary = ProjectPluginLoadSummary {
            timestamp_epoch_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_millis()),
            project_id: project.id.to_string(),
            project_name: project.name.clone(),
            sample_rate,
            progressive,
            concurrency,
            plugins_total,
            dormant_count,
            reused_count,
            spawned_count,
            failed_count,
            wall_total_ms,
            batch_heal_lock_ms,
            quarantined_ni_locks,
            blocked_external_ni_locks,
            sum_spawn_ms,
            sum_gate_wait_ms,
            sum_load_plugin_ms,
            sum_set_state_ms,
            sum_plugin_wall_ms,
            plugins: plugin_metrics,
        };

        tracing::info!(
            project = %summary.project_name,
            progressive = summary.progressive,
            plugins_total = summary.plugins_total,
            dormant_count = summary.dormant_count,
            concurrency = summary.concurrency,
            reused_count = summary.reused_count,
            spawned_count = summary.spawned_count,
            failed_count = summary.failed_count,
            wall_total_ms = summary.wall_total_ms,
            batch_heal_lock_ms = summary.batch_heal_lock_ms,
            sum_spawn_ms = summary.sum_spawn_ms,
            sum_gate_wait_ms = summary.sum_gate_wait_ms,
            sum_load_plugin_ms = summary.sum_load_plugin_ms,
            sum_set_state_ms = summary.sum_set_state_ms,
            sum_plugin_wall_ms = summary.sum_plugin_wall_ms,
            "completed project VST3 plugin preparation"
        );

        if let Some(config_dir) = self.telemetry_log_dir()
            && let Err(error) = append_telemetry_jsonl(&config_dir, &summary)
        {
            tracing::debug!(%error, "could not write VST3 project load telemetry JSONL");
        }
    }
}

fn append_telemetry_jsonl(
    config_dir: &Path,
    summary: &ProjectPluginLoadSummary,
) -> std::io::Result<()> {
    let logs_dir = config_dir.join(TELEMETRY_LOG_SUBDIR);
    fs::create_dir_all(&logs_dir)?;
    let log_path = logs_dir.join(TELEMETRY_LOG_FILE);
    let mut line = serde_json::to_vec(summary).map_err(std::io::Error::other)?;
    line.push(b'\n');
    if line.len() as u64 > MAX_TELEMETRY_LOG_BYTES {return Err(std::io::Error::other("telemetry record exceeds file limit"))}
    if log_path.try_exists()? && fs::metadata(&log_path)?.len()+line.len() as u64 > MAX_TELEMETRY_LOG_BYTES {
        let rotated = logs_dir.join(TELEMETRY_LOG_ROTATE_FILE);
        fs::rename(&log_path, &rotated)?;
    }
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)?;
    file.write_all(&line)
}

fn load_project_jobs<J: Send, T: Send>(
    jobs: Vec<J>,
    concurrency: usize,
    load: impl Fn(J) -> T + Sync,
) -> Result<Vec<T>, String> {
    let workers = concurrency.min(jobs.len());
    let pending = Mutex::new(jobs.into_iter().enumerate());
    let run = || -> Result<Vec<(usize, T)>, String> {
        let mut loaded = Vec::new();
        loop {
            let job = pending.lock().map_err(|_| "VST3 project load queue poisoned")?.next();
            let Some((index, job)) = job else { return Ok(loaded); };
            loaded.push((index, load(job)));
        }
    };

    let mut loaded = if workers > 1 {
        std::thread::scope(|scope| {
            let threads = (1..workers).map(|_| {
                std::thread::Builder::new().name("humhum-plugin-open".into())
                    .spawn_scoped(scope, run).map_err(|error| error.to_string())
            }).collect::<Result<Vec<_>, _>>()?;
            let local = run();
            let remote: Vec<_> = threads.into_iter().map(|worker| worker.join()).collect();
            let mut loaded = local?;
            for result in remote {
                loaded.extend(result.map_err(|_| "VST3 project load thread panicked")??);
            }
            Ok::<_, String>(loaded)
        })?
    } else {
        run()?
    };
    loaded.sort_unstable_by_key(|(index, _)| *index);
    Ok(loaded.into_iter().map(|(_, result)| result).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Condvar;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    #[test]
    fn project_load_uses_four_workers_and_preserves_slot_order_across_failures() {
        let active = AtomicUsize::new(0);
        let peak = AtomicUsize::new(0);
        let started = Mutex::new(0);
        let gate = Condvar::new();
        let loaded = load_project_jobs((0..7).collect(), 4, |index| {
            let active_now = active.fetch_add(1, Ordering::SeqCst) + 1;
            peak.fetch_max(active_now, Ordering::SeqCst);
            if index < 4 {
                let mut started = started.lock().unwrap();
                *started += 1;
                gate.notify_all();
                let (started, _) = gate
                    .wait_timeout_while(started, Duration::from_secs(3), |started| *started < 4)
                    .unwrap();
                assert_eq!(*started, 4);
            }
            active.fetch_sub(1, Ordering::SeqCst);
            if index == 1 { Err("plugin failed") } else { Ok(index) }
        })
        .unwrap();
        assert_eq!(peak.load(Ordering::SeqCst), 4);
        assert_eq!(
            loaded,
            [
                Ok(0),
                Err("plugin failed"),
                Ok(2),
                Ok(3),
                Ok(4),
                Ok(5),
                Ok(6)
            ]
        );
    }

    #[test]
    fn telemetry_jsonl_persists_segmented_plugin_metrics() {
        let dir = tempfile::tempdir().unwrap();
        let summary = ProjectPluginLoadSummary {
            timestamp_epoch_ms: 1_700_000_000_000,
            project_id: "00000000-0000-0000-0000-000000000001".into(),
            project_name: "Stay With Me".into(),
            sample_rate: 48_000,
            progressive: true,
            concurrency: 4,
            plugins_total: 1,
            dormant_count: 0,
            reused_count: 0,
            spawned_count: 1,
            failed_count: 0,
            wall_total_ms: 1450,
            batch_heal_lock_ms: 12,
            quarantined_ni_locks: 0,
            blocked_external_ni_locks: 0,
            sum_spawn_ms: 35,
            sum_gate_wait_ms: 5,
            sum_load_plugin_ms: 210,
            sum_set_state_ms: 1190,
            sum_plugin_wall_ms: 1440,
            plugins: vec![PluginOpenTelemetry {
                slot_order: 0,
                instance_id: "00000000-0000-0000-0000-000000000002".into(),
                track_name: "Strings".into(),
                plugin_name: "Kontakt 8".into(),
                is_instrument: true,
                has_state_blob: true,
                reused: false,
                outcome: "loaded",
                start_offset_ms: 12,
                end_offset_ms: 1452,
                wall_ms: 1440,
                spawn_ms: 35,
                gate_wait_ms: 5,
                heal_lock_ms: 0,
                load_plugin_ms: 210,
                set_state_ms: 1190,
                error: None,
            }],
        };
        append_telemetry_jsonl(dir.path(), &summary).unwrap();
        let path = dir
            .path()
            .join(TELEMETRY_LOG_SUBDIR)
            .join(TELEMETRY_LOG_FILE);
        let content = fs::read_to_string(path).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(content.trim()).unwrap();
        assert_eq!(parsed["project_name"], "Stay With Me");
        assert_eq!(parsed["wall_total_ms"], 1450);
        assert_eq!(parsed["batch_heal_lock_ms"], 12);
        assert_eq!(parsed["plugins"][0]["spawn_ms"], 35);
        assert_eq!(parsed["plugins"][0]["gate_wait_ms"], 5);
        assert_eq!(parsed["plugins"][0]["load_plugin_ms"], 210);
        assert_eq!(parsed["plugins"][0]["set_state_ms"], 1190);
    }
}
