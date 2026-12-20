use crate::service::HumhumGrpcService;
use crate::vst3_manager::collect_vst3_configs;
use humhum_api::client::ProjectGuard;
use humhum_api::pb::{ProjectVersion, StateUpdateEvent};
use humhum_schema::vst3_adapter::{
    CallVst3AdapterCapabilityArgs, DescribeVst3AdapterCapabilityArgs,
    ListVst3AdapterCapabilitiesArgs, Vst3AdapterCallReply, Vst3AdapterCapability,
    Vst3AdapterCapabilityDescription, Vst3AdapterCapabilityList, Vst3AdapterEffect,
    Vst3AdapterTarget,
};
use humhum_schema::{
    Command, PluginInstanceId, ProjectState, SoundSource, TrackKind, Vst3AdapterDiagnostic,
    Vst3PluginConfig, Vst3PluginDescriptor,
};
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tonic::Status;

use super::process::{
    AdapterContext, AdapterJob, AdapterProcess, AdapterProcessError, ArtifactScope, EditorFileTask,
    PreparedState, PreparedStateFormat,
};
use super::registry::RegisteredAdapter;

pub(super) const MAX_STATE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_EDITOR_FILE_BYTES: u64 = 1024 * 1024;
pub(super) const LIST_INSTRUMENTS: &str = "instrument.list@1";
pub(super) const LOAD_INSTRUMENT: &str = "instrument.load@1";

pub(super) struct PreparedAdapter {
    pub timing: humhum_schema::vst3_adapter::InstrumentLoadTimings,
    pub target: Vst3AdapterTarget,
    pub snapshot: ProjectRevision,
    pub config: Vst3PluginConfig,
    pub staged: crate::vst3_manager::RtInstance,
    pub replace_instrument: bool,
    pub probe: Option<humhum_schema::vst3_adapter::InstrumentProbe>,
}

pub(super) struct ProjectRevision {
    state: Arc<ProjectState>,
    allow_independent_track: bool,
    version: ProjectVersion,
    call_id: String,
}

impl HumhumGrpcService {
    pub(crate) async fn collect_adapter_capabilities(
        &self,
        args: ListVst3AdapterCapabilitiesArgs,
    ) -> Result<Vst3AdapterCapabilityList, Status> {
        let installation = self.resolve_adapter_target(&args.target)?;
        let candidates = self.adapter_packages(&installation, None)?;
        let context = AdapterContext {
            target: &args.target,
            installation: &installation,
        };
        let mut diagnostics = Vec::new();
        let mut capabilities = BTreeMap::<String, Vec<Vst3AdapterCapability>>::new();
        for package in candidates {
            match AdapterProcess::start(&package, &context).await {
                Ok(mut process) => {
                    for capability in process.capabilities.drain(..) {
                        capabilities
                            .entry(capability.id.clone())
                            .or_default()
                            .push(capability);
                    }
                    process.close().await;
                }
                Err(error) => diagnostics.push(Vst3AdapterDiagnostic {
                    path: package.package_dir.display().to_string(),
                    adapter_id: Some(package.manifest.id),
                    message: error.to_string(),
                }),
            }
        }
        super::discovery::page(args, capabilities, diagnostics)
    }

    pub(crate) async fn read_adapter_capability(
        &self,
        args: DescribeVst3AdapterCapabilityArgs,
    ) -> Result<Vst3AdapterCapabilityDescription, Status> {
        let installation = self.resolve_adapter_target(&args.target)?;
        let package = self.adapter_package(&installation, &args.capability_id)?;
        let context = AdapterContext {
            target: &args.target,
            installation: &installation,
        };
        let mut process = AdapterProcess::start(&package, &context)
            .await
            .map_err(adapter_process_status)?;
        let result = describe(&mut process, &args.target, &args.capability_id).await;
        process.close().await;
        let mut description = result?;
        if args.capability_id == LIST_INSTRUMENTS {
            expose_instrument_result_schema(&mut description.output_schema)?;
        }
        Ok(description)
    }

    pub(crate) async fn execute_adapter_capability(
        &self,
        args: CallVst3AdapterCapabilityArgs,
        guard: Option<ProjectGuard>,
    ) -> Result<Vst3AdapterCallReply, Status> {
        let (result, prepared) = self.prepare_adapter_capability(args, guard).await?;
        let Some(mut prepared) = prepared else {
            return Ok(Vst3AdapterCallReply {
                export_path: None,
                result,
                probe: None,
                revision: None,
                committed_version: None,
                instance_id: None,
            });
        };
        let probe = prepared.probe.take();
        let instance_id = prepared.config.instance_id;
        let version = self.publish_adapter_states(vec![prepared]).await?;
        Ok(Vst3AdapterCallReply {
            export_path: None,
            result,
            probe,
            revision: Some(version.revision),
            committed_version: Some(version.into()),
            instance_id: Some(instance_id),
        })
    }

    pub(super) async fn prepare_adapter_capability(
        &self,
        args: CallVst3AdapterCapabilityArgs,
        guard: Option<ProjectGuard>,
    ) -> Result<(Value, Option<PreparedAdapter>), Status> {
        if !args.arguments.is_object() {
            return Err(Status::invalid_argument("arguments must be a JSON object"));
        }
        let instrument_id = (args.capability_id == LOAD_INSTRUMENT)
            .then(|| {
                args.arguments
                    .get("instrument_id")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .flatten();
        let snapshot = self.adapter_project_revision(&args.target, guard)?;
        let installation = self.resolve_adapter_target(&args.target)?;
        let package = self.adapter_package(&installation, &args.capability_id)?;
        let context = AdapterContext {
            target: &args.target,
            installation: &installation,
        };
        let mut process = AdapterProcess::start(&package, &context)
            .await
            .map_err(adapter_process_status)?;
        let root = if snapshot.is_some() {
            self.require_project()?.temp()
        } else {
            self.shared
                .config
                .lock()
                .map_err(|_| Status::internal("daemon config poisoned"))?
                .locations()
                .temp()
        };
        let workspace = Arc::new(
            humhum_paths::scratch(&root).map_err(|error| Status::internal(error.to_string()))?,
        );
        let invoked = async {
            let description = describe(&mut process, &args.target, &args.capability_id).await?;
            let capability = description.capability;
            if !capability.available {
                return Err(Status::failed_precondition(
                    capability
                        .unavailable_reason
                        .unwrap_or_else(|| "adapter capability is currently unavailable".into()),
                ));
            }
            validate(&description.input_schema, &args.arguments, true)?;
            let mut arguments = args.arguments;
            let selection = if args.capability_id == LOAD_INSTRUMENT {
                let selected = self
                    .indexed_selection(arguments["instrument_id"].as_str().unwrap_or_default())?;
                if selected.row.standard()
                    || selected.descriptor != installation
                    || selected.adapter.as_deref() != Some(&package.manifest.id)
                {
                    return Err(Status::invalid_argument(
                        "instrument_id does not match this installation",
                    ));
                }
                arguments["instrument_id"] = Value::String(selected.row.local_key.clone());
                Some(selected.job())
            } else {
                None
            };
            let mut job = AdapterJob {
                directory: workspace.path().into(),
                input_state_path: None,
                selection,
            };
            let mut current_state_blob = None;
            if let Vst3AdapterTarget::Instance { instance_id } = args.target {
                let service = self.clone();
                let destination = workspace.path().join("input.bin");
                let (path, blob) = tokio::task::spawn_blocking(move || {
                    let byte_len = service
                        .shared
                        .vst3
                        .read_adapter_input_state_to_file(instance_id, &destination)
                        .map_err(Status::failed_precondition)?;
                    if byte_len > MAX_STATE_BYTES {
                        return Err(Status::resource_exhausted(
                            "live plugin state exceeds the job limit",
                        ));
                    }
                    let blob = service
                        .shared
                        .vst3
                        .blob_store()
                        .put_file(&destination)
                        .map_err(|error| Status::internal(error.to_string()))?;
                    Ok::<_, Status>((destination, blob))
                })
                .await
                .map_err(|error| Status::internal(error.to_string()))??;
                job.input_state_path = Some(path);
                current_state_blob = Some(blob);
            }
            let mut result = if process.indexed_list && args.capability_id == LIST_INSTRUMENTS {
                let result = self
                    .shared
                    .instruments
                    .read()
                    .map_err(|_| Status::internal("instrument catalog lock poisoned"))?
                    .indexed_items(&installation, &package.manifest.id, &arguments)?;
                super::process::AdapterProcessReply {
                    result,
                    prepared_state: None,
                    editor_file_task: None,
                }
            } else {
                // Kontakt standalone takes a session-wide Lua mutex with zero wait.
                // Queue only the exclusive prepare call, never VST3 restore or probing.
                static KONTAKT_PREPARE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
                let _lease = if args.capability_id == LOAD_INSTRUMENT
                    && package.manifest.id == "native-instruments.kontakt"
                {
                    Some(KONTAKT_PREPARE.lock().await)
                } else {
                    None
                };
                process
                    .call(&args.capability_id, arguments, &job)
                    .await
                    .map_err(adapter_process_status)?
            };
            if let Some(task) = result.editor_file_task.take() {
                if !result.result.is_null() || result.prepared_state.is_some() {
                    return Err(Status::failed_precondition(
                        "an editor file task cannot also return a result or prepared state",
                    ));
                }
                let Vst3AdapterTarget::Instance { instance_id } = args.target else {
                    return Err(Status::failed_precondition(
                        "an editor file task requires an existing instance",
                    ));
                };
                let initial = snapshot.as_ref().ok_or_else(|| {
                    Status::internal("an editor file task has no project snapshot")
                })?;
                let mut config = collect_vst3_configs(&initial.state)
                    .into_iter()
                    .find(|config| config.instance_id == instance_id)
                    .ok_or_else(|| Status::not_found("target instance disappeared"))?;
                config.plugin_path.clone_from(&installation.path);
                config.class_id.clone_from(&installation.class_id);
                config.state_blob = Some(current_state_blob.ok_or_else(|| {
                    Status::internal("an editor file task has no current instance state")
                })?);
                let expected_version = installation.version.clone();
                let capture = capability.effect == Vst3AdapterEffect::ProjectState;
                let service = self.clone();
                let workspace = Arc::clone(&workspace);
                (result.result, result.prepared_state) = tokio::task::spawn_blocking(move || {
                    service.execute_editor_file_task(
                        &config,
                        &expected_version,
                        workspace.path(),
                        task,
                        capture,
                    )
                })
                .await
                .map_err(|error| {
                    Status::internal(format!("adapter editor task failed: {error}"))
                })??;
            }
            validate(&description.output_schema, &result.result, false)?;
            Ok::<_, Status>((capability.effect, result))
        }
        .await;
        let verifier = if invoked
            .as_ref()
            .is_ok_and(|(_, r)| r.prepared_state.as_ref().is_some_and(|s| s.verify))
        {
            Some(process)
        } else {
            process.close().await;
            None
        };
        let (effect, mut response) = invoked?;
        if effect == Vst3AdapterEffect::ProjectState {
            let capability_id = args.capability_id;
            let workspace = workspace
                .path()
                .canonicalize()
                .map_err(|error| Status::internal(error.to_string()))?;
            let prepared = response.prepared_state.take().ok_or_else(|| {
                Status::failed_precondition("adapter returned no prepared plugin state")
            })?;
            let snapshot = snapshot.ok_or_else(|| {
                Status::invalid_argument(
                    "project-state capability requires a track or instance target",
                )
            })?;
            let instrument_selection = response
                .result
                .get("name")
                .and_then(Value::as_str)
                .zip(instrument_id)
                .map(
                    |(name, instrument_id)| humhum_schema::project::Vst3InstrumentSelection {
                        instrument_id,
                        name: name.to_owned(),
                    },
                );
            let service = self.clone();
            let verify = verifier.is_some();
            let (config, staged, staging_ms, target, snapshot, package, installation, workspace) =
                tokio::task::spawn_blocking(move || {
                    let mut config = service.prepare_adapter_config(
                        &args.target,
                        &snapshot,
                        &package,
                        &installation,
                        &workspace,
                        prepared,
                    )?;
                    if instrument_selection.is_some() {
                        config.instrument_selection = instrument_selection;
                    }
                    let started=std::time::Instant::now();
                    let staged = service
                        .shared
                        .vst3
                        .stage_adapter_state(&config, &installation.version)
                        .map_err(Status::failed_precondition)?;
                    if verify {
                        staged
                            .capture_verification_state(&workspace.join("restored.bin"))
                            .map_err(Status::failed_precondition)?;
                    }
                    Ok::<_, Status>((
                        config,
                        staged,
                        started.elapsed().as_millis() as u64,
                        args.target,
                        snapshot,
                        package,
                        installation,
                        workspace,
                    ))
                })
                .await
                .map_err(|e| Status::internal(format!("adapter staging failed: {e}")))??;
            if let Some(mut verifier) = verifier {
                let verification = verifier
                    .verify(
                        &workspace,
                        response.result["name"].as_str().unwrap_or_default(),
                    )
                    .await;
                verifier.close().await;
                verification.map_err(adapter_process_status)?;
            }
            let service = self.clone();
            let prepared = tokio::task::spawn_blocking(move || {
                let current_installation = service.resolve_adapter_target(&target)?;
                let current_package =
                    service.adapter_package(&current_installation, &capability_id)?;
                if current_installation != installation
                    || current_package.manifest != package.manifest
                    || current_package.entrypoint != package.entrypoint
                {
                    return Err(Status::aborted(
                        "adapter or installation changed during state preparation",
                    ));
                }
                let started=std::time::Instant::now();
                let probe = (capability_id == LOAD_INSTRUMENT && installation.is_instrument)
                    .then(|| service.shared.vst3.probe_instrument(&config, &installation.version));
                Ok(PreparedAdapter {
                    timing:humhum_schema::vst3_adapter::InstrumentLoadTimings{staging_ms,probe_ms:started.elapsed().as_millis() as u64,..Default::default()},
                    probe,
                    target,
                    snapshot,
                    config,
                    staged,
                    replace_instrument: capability_id == LOAD_INSTRUMENT,
                })
            })
            .await
            .map_err(|error| Status::internal(format!("adapter state task failed: {error}")))??;
            return Ok((response.result, Some(prepared)));
        }
        if response.prepared_state.is_some() {
            return Err(Status::internal(
                "adapter returned a state change for a capability without a project-state effect",
            ));
        }
        if args.capability_id == LIST_INSTRUMENTS {
            expose_instrument_result(&mut response.result, &package, &installation)?;
        }
        Ok((response.result, None))
    }

    fn execute_editor_file_task(
        &self,
        config: &Vst3PluginConfig,
        expected_version: &str,
        workspace: &Path,
        task: EditorFileTask,
        capture: bool,
    ) -> Result<(Value, Option<PreparedState>), Status> {
        let root = workspace
            .canonicalize()
            .map_err(|error| Status::internal(error.to_string()))?;
        let file = editor_job_path(workspace, &root, &task.relative_path)?;
        let receipt_path = editor_job_path(workspace, &root, &task.receipt_path)?;
        match std::fs::symlink_metadata(&receipt_path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            _ => {
                return Err(Status::failed_precondition(
                    "editor task receipt path is not vacant",
                ));
            }
        }
        verify_editor_artifact(&root, &file)?;
        let child = self
            .shared
            .vst3
            .run_adapter_editor_file(config, expected_version, &file)
            .map_err(Status::failed_precondition)?;
        let deadline = Instant::now() + Duration::from_secs(3);
        while !receipt_path.exists() {
            if !child.is_alive() {
                return Err(Status::failed_precondition(
                    "the editor Worker exited before producing a receipt",
                ));
            }
            if Instant::now() >= deadline {
                return Err(Status::deadline_exceeded(
                    "the plugin did not produce an editor task receipt",
                ));
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        verify_editor_artifact(&root, &receipt_path)?;
        let receipt: Value =
            serde_json::from_slice(&read_adapter_file(&receipt_path, MAX_EDITOR_FILE_BYTES)?)
                .map_err(|error| {
                    Status::failed_precondition(format!("invalid editor task receipt: {error}"))
                })?;
        let result = match (receipt.get("result"), receipt.get("error")) {
            (Some(result), None) => result.clone(),
            (None, Some(Value::String(error))) => return Err(Status::failed_precondition(error)),
            _ => {
                return Err(Status::failed_precondition(
                    "invalid editor task receipt fields",
                ));
            }
        };
        let prepared = if capture {
            let artifact = tempfile::Builder::new()
                .suffix(".bin")
                .tempfile_in(workspace)
                .map_err(|error| Status::internal(error.to_string()))?;
            let (_, path) = artifact
                .keep()
                .map_err(|error| Status::internal(error.to_string()))?;
            let state = child
                .get_state_chunk_to_file(0, &path)
                .map_err(|error| Status::failed_precondition(error.to_string()))?;
            if state.byte_len == 0 || state.byte_len > MAX_STATE_BYTES {
                let _ = std::fs::remove_file(&path);
                return Err(Status::failed_precondition(
                    "captured editor state is empty or exceeds the state limit",
                ));
            }
            Some(PreparedState {
                scope: ArtifactScope::Job,
                class_id: config
                    .class_id
                    .clone()
                    .ok_or_else(|| Status::internal("missing VST3 class ID"))?,
                plugin_version: expected_version.into(),
                relative_path: path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .ok_or_else(|| Status::internal("invalid captured editor state path"))?
                    .into(),
                format: PreparedStateFormat::Vst3State,
                verify: false,
            })
        } else {
            None
        };
        Ok((result, prepared))
    }

    pub(super) fn adapter_project_revision(
        &self,
        target: &Vst3AdapterTarget,
        guard: Option<ProjectGuard>,
    ) -> Result<Option<ProjectRevision>, Status> {
        let core = self
            .shared
            .core
            .lock()
            .map_err(|_| Status::internal("daemon state poisoned"))?;
        core.check_guard(guard.as_ref())?;
        if matches!(target, Vst3AdapterTarget::Installation { .. }) {
            return Ok(None);
        }
        Ok(Some(ProjectRevision {
            state: core.store.current_state(),
            allow_independent_track: guard.as_ref().is_some_and(|g| !g.exact),
            version: core.project_version(),
            call_id: guard.map_or_else(String::new, |guard| guard.call_id),
        }))
    }

    fn prepare_adapter_config(
        &self,
        target: &Vst3AdapterTarget,
        snapshot: &ProjectRevision,
        package: &RegisteredAdapter,
        installation: &Vst3PluginDescriptor,
        workspace: &Path,
        prepared: PreparedState,
    ) -> Result<Vst3PluginConfig, Status> {
        if installation.class_id.as_ref() != Some(&prepared.class_id)
            || installation.version != prepared.plugin_version
        {
            return Err(Status::failed_precondition(
                "prepared state does not match the selected component installation",
            ));
        }
        let artifact_root = match prepared.scope {
            ArtifactScope::Package => &package.package_dir,
            ArtifactScope::Job => workspace,
        };
        let artifact = || read_prepared_state(artifact_root, &prepared.relative_path);
        let mut config = match target {
            Vst3AdapterTarget::Instance { instance_id } => collect_vst3_configs(&snapshot.state)
                .into_iter()
                .find(|cfg| cfg.instance_id == *instance_id)
                .ok_or_else(|| Status::not_found("target instance disappeared"))?,
            Vst3AdapterTarget::Track { .. } if installation.is_instrument => {
                instrument_config(installation)
            }
            _ => {
                return Err(Status::failed_precondition(
                    "selected component cannot be assigned to an instrument track",
                ));
            }
        };
        config.plugin_path.clone_from(&installation.path);
        config.class_id = Some(prepared.class_id);
        config.state_blob = Some(match prepared.format {
            PreparedStateFormat::Vst3State => self
                .shared
                .vst3
                .blob_store()
                .put(artifact()?)
                .map_err(|error| Status::internal(error.to_string()))?,
            PreparedStateFormat::StartupFile { source } => {
                if prepared.scope != ArtifactScope::Job
                    || !matches!(target, Vst3AdapterTarget::Track { .. })
                    || !source.is_absolute()
                    || source
                        .components()
                        .any(|c| matches!(c, Component::ParentDir))
                {
                    return Err(Status::failed_precondition(
                        "startup files require a track, a job artifact, and an absolute source path",
                    ));
                }
                let isolated = humhum_paths::scratch(workspace)
                    .map_err(|error| Status::internal(error.to_string()))?;
                let filename = source.file_name().ok_or_else(|| {
                    Status::failed_precondition("startup file source has no file name")
                })?;
                let substitute = isolated.path().join(filename);
                std::fs::write(&substitute, artifact()?)
                    .map_err(|error| Status::internal(error.to_string()))?;
                self.shared
                    .vst3
                    .capture_adapter_startup_state(
                        &config,
                        &installation.version,
                        &source,
                        &substitute,
                    )
                    .map_err(Status::failed_precondition)?
            }
        });
        Ok(config)
    }

    pub(super) async fn publish_adapter_states(
        &self,
        changes: Vec<PreparedAdapter>,
    ) -> Result<ProjectVersion, Status> {
        let service = self.clone();
        tokio::task::spawn_blocking(move || {
            let _edit = service.shared.project_edits.blocking_lock();
            service.commit_adapter_states(changes)
        })
        .await
        .map_err(|error| Status::internal(error.to_string()))?
    }

    fn commit_adapter_states(
        &self,
        changes: Vec<PreparedAdapter>,
    ) -> Result<ProjectVersion, Status> {
        let call_id = changes
            .first()
            .ok_or_else(|| Status::invalid_argument("missing prepared state"))?
            .snapshot
            .call_id
            .clone();
        let mut commands = Vec::new();
        let mut instances = Vec::new();
        let mut core = self
            .shared
            .core
            .lock()
            .map_err(|_| Status::internal("daemon state poisoned"))?;
        let current = core.store.current_state();
        for PreparedAdapter {
            target,
            snapshot,
            mut config,
            staged,
            replace_instrument,
            ..
        } in changes
        {
            config.reported_latency_samples = staged.latency_samples();
            config.plugin_path.clear();
            let now = core.project_version();
            if snapshot.version != now || !Arc::ptr_eq(&snapshot.state, &current) {
                // A concurrent instrument load can finish first. Only rebase unreviewed,
                // track-local replacements whose destination still matches the original.
                let independent = matches!(&target, Vst3AdapterTarget::Track { track_id, .. }
                    if replace_instrument && snapshot.allow_independent_track
                        && snapshot.version.session_id == now.session_id && snapshot.version.branch == now.branch
                        && current.id == snapshot.state.id && current.global == snapshot.state.global
                        && snapshot.state.tracks.iter().find(|t| t.id == *track_id)
                            .is_some_and(|original| current.tracks.iter().any(|t| t == original)));
                if !independent {
                    return Err(Status::aborted("active project changed while preparing adapter state"));
                }
            }
            let command = match target {
                Vst3AdapterTarget::Instance { instance_id } => Command::UpdateVst3StateBlob {
                    instance_id,
                    state_blob: config
                        .state_blob
                        .ok_or_else(|| Status::internal("prepared state missing"))?,
                    reported_latency_samples: config.reported_latency_samples,
                },
                Vst3AdapterTarget::Track { track_id, .. } => {
                    let source = Command::SetTrackSource {
                        track_id,
                        source: SoundSource::ExternalVst3(config),
                    };
                    if replace_instrument {
                        Command::Batch {
                            commands: vec![
                                source,
                                Command::SetTrackProfile {
                                    track_id,
                                    profile_id: Some(
                                        humhum_schema::vst3_adapter::UNMAPPED_VST3_PROFILE_ID
                                            .into(),
                                    ),
                                },
                            ],
                        }
                    } else {
                        source
                    }
                }
                _ => {
                    return Err(Status::invalid_argument(
                        "project mutation requires a track or instance",
                    ));
                }
            };
            match command {
                Command::Batch { commands: group } => commands.extend(group),
                other => commands.push(other),
            }
            instances.push(staged);
        }
        let command = Command::Batch { commands };
        let mut candidate = core.store.clone();
        let update = candidate
            .apply_command(command)
            .map_err(|error| Status::failed_precondition(error.to_string()))?;
        let mut render_state = update.state.as_ref().clone();
        render_state.global.sample_rate = core.current_plan.sample_rate;
        let routing = self
            .shared
            .vst3
            .prepare_rt_group(&render_state, instances)
            .map_err(Status::failed_precondition)?;
        let (plan, assets) =
            self.compile_playback(&mut core, &render_state, update.revision, &routing, None)?;
        let track_issues = crate::service::playback_track_issues(&render_state, &routing, &assets);
        let full_state = Arc::clone(&update.state);
        let ui_patch = Arc::new(humhum_schema::StatePatch::FullSnapshot {
            state: Box::new((*full_state).clone()),
        });
        let mut event = StateUpdateEvent {
            revision: update.revision,
            active_branch: update.active_branch,
            branches: candidate.branch_names(),
            diff_json: serde_json::to_string(&update.diffs)
                .map_err(|error| Status::internal(error.to_string()))?,
            state_json: String::new(),
            can_undo: candidate.can_undo(),
            can_redo: candidate.can_redo(),
            pdc_samples: plan.pdc_report.total_latency_samples as u64,
            summary: update.diffs.first().map_or_else(
                || "Adapter updated plugin state".into(),
                |diff| diff.summary.clone(),
            ),
            project_version: None,
            call_id,
            track_issues_json: serde_json::to_string(&track_issues)
                .map_err(|error| Status::internal(error.to_string()))?,
            state_patch_json: String::new(),
        };
        self.audio_swap(Arc::clone(&plan), assets, routing)?;
        core.store = candidate;
        core.event_sequence += 1;
        let version = core.project_version();
        event.project_version = Some(version.clone());
        core.current_plan = plan;
        core.track_issues = track_issues;
        self.record_edit_locked(&mut core, !event.call_id.is_empty())?;
        let _ = self
            .shared
            .state_tx
            .send(crate::service::StateNotification::new(
                event, full_state, ui_patch,
            ));
        Ok(version)
    }

    pub(super) fn resolve_adapter_target(
        &self,
        target: &Vst3AdapterTarget,
    ) -> Result<Vst3PluginDescriptor, Status> {
        let catalog = self.shared.vst3.list_plugins();
        let mut matching = match target {
            Vst3AdapterTarget::Instance { instance_id } => {
                let core = self
                    .shared
                    .core
                    .lock()
                    .map_err(|_| Status::internal("daemon state poisoned"))?;
                let state = core.store.current_state();
                let cfg = collect_vst3_configs(&state)
                    .into_iter()
                    .find(|cfg| cfg.instance_id == *instance_id)
                    .ok_or_else(|| {
                        Status::not_found("VST3 instance is missing from the active project")
                    })?;
                let cfg=self.shared.vst3.resolve_plugin_config(cfg);
                catalog
                    .into_iter()
                    .filter(|plugin| {
                        plugin.path == cfg.plugin_path
                            && cfg
                                .class_id
                                .as_ref()
                                .map_or(plugin.plugin_id == cfg.plugin_id, |class_id| {
                                    plugin.class_id.as_ref() == Some(class_id)
                                })
                    })
                    .collect::<Vec<_>>()
            }
            Vst3AdapterTarget::Installation { plugin_id }
            | Vst3AdapterTarget::Track { plugin_id, .. } => {
                if let Vst3AdapterTarget::Track { track_id, .. } = target {
                    let core = self
                        .shared
                        .core
                        .lock()
                        .map_err(|_| Status::internal("daemon state poisoned"))?;
                    let state = core.store.current_state();
                    let track = state
                        .tracks
                        .iter()
                        .find(|track| track.id == *track_id)
                        .ok_or_else(|| {
                            Status::not_found("track is missing from the active project")
                        })?;
                    if track.kind != TrackKind::Instrument {
                        return Err(Status::failed_precondition(
                            "VST3 adapter requires an instrument track",
                        ));
                    }
                }
                catalog
                    .into_iter()
                    .filter(|plugin| plugin.catalog_id() == *plugin_id)
                    .collect()
            }
        };
        if matching.len() > 1 {
            return Err(Status::failed_precondition(
                "ambiguous catalog ID for VST3 installation",
            ));
        }
        matching.pop().ok_or_else(|| {
            Status::not_found("no scanned installation matches the target; run scan_vst3_plugins")
        })
    }

    pub(super) fn adapter_packages(
        &self,
        plugin: &Vst3PluginDescriptor,
        capability_id: Option<&str>,
    ) -> Result<Vec<RegisteredAdapter>, Status> {
        let class_id = plugin.class_id.as_deref().ok_or_else(|| {
            Status::failed_precondition("selected installation requires a CID-aware scan")
        })?;
        let registry = self
            .shared
            .vst3
            .adapters
            .read()
            .map_err(|_| Status::internal("VST3 adapter registry lock poisoned"))?;
        Ok(registry
            .matching(class_id, capability_id)
            .cloned()
            .collect())
    }

    fn adapter_package(
        &self,
        plugin: &Vst3PluginDescriptor,
        capability_id: &str,
    ) -> Result<RegisteredAdapter, Status> {
        if matches!(capability_id, LIST_INSTRUMENTS | LOAD_INSTRUMENT) {
            return self.instrument_adapter(plugin)?.ok_or_else(|| {
                Status::not_found("no compatible adapter provides this capability")
            });
        }
        let mut matches = self.adapter_packages(plugin, Some(capability_id))?;
        if matches.len() > 1 {
            return Err(Status::failed_precondition(
                "multiple compatible adapters provide this capability",
            ));
        }
        matches
            .pop()
            .ok_or_else(|| Status::not_found("no compatible adapter provides this capability"))
    }
}

pub(super) fn instrument_config(installation: &Vst3PluginDescriptor) -> Vst3PluginConfig {
    Vst3PluginConfig {
        instance_id: PluginInstanceId::new(),
        plugin_id: installation.plugin_id.clone(),
        installation_id: installation.installation_id.clone().unwrap_or_default(),
        plugin_path: installation.path.clone(),
        class_id: installation.class_id.clone(),
        plugin_name: installation.name.clone(),
        vendor: installation.vendor.clone(),
        is_instrument: true,
        reported_latency_samples: 0,
        state_blob: None,
        instrument_selection: None,
    }
}

async fn describe(
    process: &mut AdapterProcess,
    target: &Vst3AdapterTarget,
    capability_id: &str,
) -> Result<Vst3AdapterCapabilityDescription, Status> {
    let declared = process
        .capabilities
        .iter()
        .find(|item| item.id == capability_id && item.targets.contains(&target.kind()))
        .cloned()
        .ok_or_else(|| Status::failed_precondition("capability does not apply to this target"))?;
    let description = process
        .describe(capability_id)
        .await
        .map_err(adapter_process_status)?;
    if description.capability != declared {
        return Err(Status::internal(
            "adapter description differs from the handshake",
        ));
    }
    Ok(description)
}

fn read_prepared_state(package: &Path, relative: &str) -> Result<Vec<u8>, Status> {
    let path = Path::new(relative);
    if path.as_os_str().is_empty()
        || path
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(Status::failed_precondition(
            "prepared state must use a relative artifact path",
        ));
    }
    let path = package
        .join(path)
        .canonicalize()
        .map_err(|error| Status::failed_precondition(format!("prepared state path: {error}")))?;
    if !path.starts_with(package) || !path.is_file() {
        return Err(Status::failed_precondition(
            "prepared state must resolve within the declared artifact root",
        ));
    }
    let mut state = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(MAX_STATE_BYTES + 1).read_to_end(&mut state))
        .map_err(|error| {
            Status::failed_precondition(format!("prepared state read failed: {error}"))
        })?;
    if state.is_empty() || state.len() as u64 > MAX_STATE_BYTES {
        return Err(Status::failed_precondition(
            "prepared state is empty or exceeds the state limit",
        ));
    }
    Ok(state)
}

fn editor_job_path(workspace: &Path, root: &Path, relative: &str) -> Result<PathBuf, Status> {
    let path = Path::new(relative);
    if relative.is_empty()
        || relative.contains(':')
        || path
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err(Status::failed_precondition(
            "editor tasks require relative job paths",
        ));
    }
    let file = workspace.join(path);
    let parent = file.parent().and_then(|path| path.canonicalize().ok());
    if !parent.is_some_and(|path| path.starts_with(root)) {
        return Err(Status::failed_precondition(
            "editor task path escapes its job directory",
        ));
    }
    Ok(file)
}

fn verify_editor_artifact(root: &Path, file: &Path) -> Result<(), Status> {
    let resolved = file
        .canonicalize()
        .map_err(|error| Status::failed_precondition(format!("editor artifact path: {error}")))?;
    let metadata = std::fs::metadata(&resolved).map_err(|error| {
        Status::failed_precondition(format!("editor artifact metadata: {error}"))
    })?;
    if !resolved.starts_with(root)
        || !metadata.is_file()
        || metadata.len() == 0
        || metadata.len() > MAX_EDITOR_FILE_BYTES
    {
        return Err(Status::failed_precondition(
            "editor artifact must be a bounded file within its job directory",
        ));
    }
    Ok(())
}

fn read_adapter_file(path: &Path, limit: u64) -> Result<Vec<u8>, Status> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(limit + 1).read_to_end(&mut bytes))
        .map_err(|error| Status::failed_precondition(format!("read adapter artifact: {error}")))?;
    if bytes.is_empty() || bytes.len() as u64 > limit {
        return Err(Status::failed_precondition(
            "adapter artifact is empty or exceeds its limit",
        ));
    }
    Ok(bytes)
}

fn expose_instrument_result_schema(schema: &mut Value) -> Result<(), Status> {
    let item = schema
        .pointer_mut("/properties/items/items")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| Status::internal("instrument.list result schema must describe items"))?;
    if let Some(properties) = item.get_mut("properties").and_then(Value::as_object_mut) {
        for (wire, published) in [
            ("local_key", "instrument_id"),
            ("parent_instrument_key", "parent_instrument_id"),
        ] {
            if let Some(property_schema) = properties.remove(wire) {
                properties.insert(published.into(), property_schema);
            }
        }
    }
    if let Some(required) = item.get_mut("required").and_then(Value::as_array_mut) {
        for field in required {
            if field.as_str() == Some("local_key") {
                *field = Value::String("instrument_id".into());
            } else if field.as_str() == Some("parent_instrument_key") {
                *field = Value::String("parent_instrument_id".into());
            }
        }
    }
    Ok(())
}

fn expose_instrument_result(
    value: &mut Value,
    package: &RegisteredAdapter,
    plugin: &Vst3PluginDescriptor,
) -> Result<(), Status> {
    let installation = plugin
        .installation_id
        .as_deref()
        .ok_or_else(|| Status::internal("missing installation ID"))?;
    let items = value
        .get_mut("items")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| Status::internal("instrument.list result lacks items"))?;
    for item in items {
        let item = item
            .as_object_mut()
            .ok_or_else(|| Status::internal("invalid instrument.list item"))?;
        let key = item
            .remove("local_key")
            .and_then(|value| value.as_str().map(str::to_owned))
            .ok_or_else(|| Status::internal("instrument.list item lacks local key"))?;
        for (key, field) in [
            (Some(key), "instrument_id"),
            (
                item.remove("parent_instrument_key")
                    .and_then(|value| value.as_str().map(str::to_owned)),
                "parent_instrument_id",
            ),
        ] {
            if let Some(key) = key {
                item.insert(
                    field.into(),
                    super::catalog::short_id(installation, &package.manifest.id, &key).into(),
                );
            }
        }
    }
    Ok(())
}

fn validate(schema: &Value, value: &Value, input: bool) -> Result<(), Status> {
    let validator = jsonschema::validator_for(schema)
        .map_err(|error| Status::internal(format!("invalid adapter Schema: {error}")))?;
    validator.validate(value).map_err(|error| {
        if input {
            Status::invalid_argument(format!("adapter argument validation: {error}"))
        } else {
            Status::internal(format!("adapter result validation: {error}"))
        }
    })
}

fn adapter_process_status(error: AdapterProcessError) -> Status {
    match error {
        AdapterProcessError::Timeout(_) => Status::deadline_exceeded(error.to_string()),
        AdapterProcessError::Remote { .. } => Status::failed_precondition(error.to_string()),
        _ => Status::internal(error.to_string()),
    }
}
