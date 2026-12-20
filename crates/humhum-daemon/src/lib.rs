pub mod config_store;
mod dawproject;
pub mod http;
mod persistence_queue;
mod proposals;
mod scan_capacity;
pub mod service;
mod vocal;
pub mod vst3_adapters;
pub mod vst3_manager;
mod vst3_scan;

use humhum_api::pb::humhum_service_server::HumhumServiceServer;
pub use service::ProjectPreset;
use service::{HumhumGrpcService, SharedDaemonState, convert_meter_frame};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::transport::Server;

#[derive(Debug, Clone)]
pub struct DaemonConfig {
    pub addr: String,
    pub http_addr: Option<String>,
    pub headless: bool,
    pub project_path: Option<PathBuf>,
    pub profiles_dir: Option<PathBuf>,
    pub config_dir: Option<PathBuf>,
    pub app_root: Option<PathBuf>,
    pub preset: ProjectPreset,
}

impl Default for DaemonConfig {
    fn default() -> Self {
        Self {
            addr: humhum_api::DEFAULT_DAEMON_ADDR.to_string(),
            http_addr: None,
            headless: false,
            project_path: None,
            profiles_dir: None,
            config_dir: None,
            app_root: None,
            preset: ProjectPreset::Welcome,
        }
    }
}

pub struct DaemonHandle {
    pub bound_addr: SocketAddr,
    pub bound_http_addr: Option<SocketAddr>,
    pub shared: Arc<SharedDaemonState>,
    shutdown_tx: Option<oneshot::Sender<()>>,
    http_shutdown_tx: Option<oneshot::Sender<()>>,
    server_task: tokio::task::JoinHandle<()>,
    http_task: Option<tokio::task::JoinHandle<()>>,
    telemetry_task: tokio::task::JoinHandle<()>,
    watchdog_task: tokio::task::JoinHandle<()>,
}

impl DaemonHandle {
    pub async fn shutdown(mut self) {
        let _ = self.shared.shutdown_tx.send(true);
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        if let Some(tx) = self.http_shutdown_tx.take() {
            let _ = tx.send(());
        }
        self.telemetry_task.abort();
        self.watchdog_task.abort();
        if tokio::time::timeout(Duration::from_secs(3), &mut self.server_task)
            .await
            .is_err()
        {
            self.server_task.abort();
        }
        if let Some(mut ht) = self.http_task.take()
            && tokio::time::timeout(Duration::from_secs(2), &mut ht)
                .await
                .is_err()
        {
            ht.abort();
        }
        if let Err(error) = self.shared.persistence.shutdown_blocking() {
            tracing::error!(%error, "pending project save failed while shutting down daemon");
        }
        self.shared.vst3.shutdown();
    }
}

fn recover_vst3(shared: &Arc<SharedDaemonState>) -> Result<(), Box<dyn std::error::Error>> {
    let (mut state, version, sample_rate) = {
        let core = shared.core.lock().map_err(|_| "daemon project lock poisoned")?;
        ((*core.store.current_state()).clone(), core.project_version(), core.current_plan.sample_rate)
    };
    state.global.sample_rate = sample_rate;
    let Some(routing) = shared.vst3.prepare_rt_recovery(&state)? else {
        return Ok(());
    };
    let mut core = shared.core.lock().map_err(|_| "daemon project lock poisoned")?;
    if core.project_version() != version || core.current_plan.sample_rate != sample_rate
        || !shared.config.lock().is_ok_and(|config| config.settings().preferences.vst3_auto_recover)
        || *shared.shutdown_tx.borrow()
    {
        return Ok(());
    }
    let service = HumhumGrpcService { shared: Arc::clone(shared) };
    let rev = core.store.revision();
    let (plan, assets) = service.compile_playback(&mut core, &state, rev, &routing, None)?;
    let diff_json = serde_json::to_string(&[humhum_schema::StateDiffEvent {
        kind: "vst3_recovery".into(),
        summary: "VST3 worker recovered".into(),
        affected_track_id: None,
        affected_clip_id: None,
    }])?;
    let pdc_samples = plan.pdc_report.total_latency_samples as u64;
    let track_issues = service::playback_track_issues(&state, &routing, &assets);
    service.audio_swap(Arc::clone(&plan), assets, routing)?;
    core.current_plan = plan;
    core.track_issues = track_issues;
    core.event_sequence += 1;
    let full_state = core.store.current_state();
    let ui_patch = Arc::new(humhum_schema::StatePatch::FullSnapshot {
        state: Box::new((*full_state).clone()),
    });
    let _ = shared.state_tx.send(service::StateNotification::new(
        humhum_api::pb::StateUpdateEvent {
            revision: rev,
            active_branch: core.store.active_branch().into(),
            branches: core.store.branch_names(),
            diff_json,
            state_json: String::new(),
            can_undo: core.store.can_undo(),
            can_redo: core.store.can_redo(),
            pdc_samples,
            summary: "VST3 worker recovered".into(),
            project_version: Some(core.project_version()),
            call_id: String::new(),
            track_issues_json: core.track_issues_json()?,
            state_patch_json: String::new(),
        },
        full_state,
        ui_patch,
    ));
    Ok(())
}

pub async fn start_server(
    config: DaemonConfig,
) -> Result<DaemonHandle, Box<dyn std::error::Error + Send + Sync>> {
    start_server_with_progress(config, None).await
}

pub async fn start_server_with_progress(
    config: DaemonConfig,
    report: Option<&(dyn Fn(humhum_schema::startup::StartupProgress) + Sync)>,
) -> Result<DaemonHandle, Box<dyn std::error::Error + Send + Sync>> {
    let listener = TcpListener::bind(&config.addr).await?;
    let bound_addr = listener.local_addr()?;
    let addr_str = bound_addr.to_string();

    let shared = SharedDaemonState::initialize(
        config.project_path.as_deref(),
        config.profiles_dir.as_deref(),
        config.config_dir.as_deref(),
        config.app_root.as_deref(),
        addr_str,
        config.headless,
        config.preset,
        report,
    )?;

    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();

    // Poll the SPSC telemetry ring independently of retired plug-in shutdown.
    let shared_tel = Arc::clone(&shared);
    let telemetry_task = tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_millis(16));
        loop {
            interval.tick().await;
            if let Some(frame) = shared_tel.audio.poll_latest_telemetry() {
                if let Ok(mut core) = shared_tel.core.lock() {
                    core.is_playing = frame.transport.is_playing;
                    core.playhead_beat = frame.transport.playhead_beat;
                    let cycle = frame.transport.loop_enabled.then(|| core.store.current_state().global.loop_region).flatten();
                    if let Some(pass)=core.automation_pass.as_mut() { pass.observe(frame.transport.playhead_beat,cycle); }
                    core.loop_enabled = frame.transport.loop_enabled;
                }
                let _ = shared_tel.telemetry_tx.send(convert_meter_frame(&frame));
            }
        }
    });

    let shared_reaper = Arc::clone(&shared);
    let mut reaper_shutdown = shared.shutdown_tx.subscribe();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_millis(250));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = reaper_shutdown.changed() => break,
                _ = interval.tick() => {
                    let shared = Arc::clone(&shared_reaper);
                    let _ = tokio::task::spawn_blocking(move || {
                        shared.audio.reclaim_garbage();
                        shared.vst3.reclaim_retired_audio();
                        if shared.vst3.take_needs_plan_refresh() {
                            HumhumGrpcService {
                                shared: Arc::clone(&shared),
                            }
                            .publish_hydrated_vst3_step();
                        }
                    }).await;
                }
            }
        }
    });

    // 1Hz out-of-process VST3 worker crash watchdog & auto-recovery loop
    let shared_wd = Arc::clone(&shared);
    let mut wd_shutdown_rx = shared.shutdown_tx.subscribe();
    let watchdog_task = tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(1));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                changed = wd_shutdown_rx.changed() => {
                    if changed.is_err() || *wd_shutdown_rx.borrow() {
                        break;
                    }
                }
                _ = interval.tick() => {
                    let recovery_enabled = shared_wd.config.lock()
                        .is_ok_and(|config| config.settings().preferences.vst3_auto_recover);
                    if recovery_enabled && shared_wd.vst3.needs_rt_recovery() {
                        let shared_rec = Arc::clone(&shared_wd);
                        let _ = tokio::task::spawn_blocking(move || {
                            if let Err(error) = recover_vst3(&shared_rec) {
                                tracing::warn!(%error, "could not recover VST3 playback");
                            }
                        }).await;
                    }
                }
            }
        }
    });

    let grpc = HumhumGrpcService {
        shared: Arc::clone(&shared),
    };
    grpc.schedule_vocal(None);
    let incoming = TcpListenerStream::new(listener);
    let server_task = tokio::spawn(async move {
        let _ = Server::builder()
            .add_service(HumhumServiceServer::new(grpc))
            .serve_with_incoming_shutdown(incoming, async move {
                let _ = shutdown_rx.await;
            })
            .await;
    });

    let (bound_http_addr, http_shutdown_tx, http_task) =
        if let Some(http_addr) = config.http_addr {
            let http_listener = TcpListener::bind(&http_addr).await?;
            let bound = http_listener.local_addr()?;
            let (htx, hrx) = oneshot::channel::<()>();
            let app = http::router(Arc::clone(&shared));
            let task = tokio::spawn(async move {
                let _ = axum::serve(http_listener, app)
                    .with_graceful_shutdown(async move {
                        let _ = hrx.await;
                    })
                    .await;
            });
            (Some(bound), Some(htx), Some(task))
        } else {
            (None, None, None)
        };

    Ok(DaemonHandle {
        bound_addr,
        bound_http_addr,
        shared,
        shutdown_tx: Some(shutdown_tx),
        http_shutdown_tx,
        server_task,
        http_task,
        telemetry_task,
        watchdog_task,
    })
}
mod media_import;
mod midi_export;
mod midi_recording;
mod project_query;
mod edit_planning;
mod operations;
mod recording;
mod project_media;
mod freeze;
mod automation_write;
