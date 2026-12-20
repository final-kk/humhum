use super::catalog::{Catalog, normalize};
use super::dispatch::{LOAD_INSTRUMENT, PreparedAdapter, instrument_config};
use super::registry::RegisteredAdapter;
use super::standard::StandardChoice;
use crate::service::HumhumGrpcService;
use humhum_api::client::ProjectGuard;
use humhum_schema::vst3_adapter::{
    CallVst3AdapterCapabilityArgs, InstrumentLoadReply, InstrumentSearchHit, InstrumentSearchReply,
    LoadInstrumentArgs, SearchInstrumentsArgs, Vst3AdapterTarget,
};
use humhum_schema::{Vst3AdapterDiagnostic, Vst3PluginDescriptor};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tonic::Status;


#[cfg(windows)]
fn available_memory_mib() -> Option<u64> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: plain integer fields, correctly sized writable buffer valid for this call.
    unsafe {
        let mut status: MEMORYSTATUSEX = std::mem::zeroed();
        status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        (GlobalMemoryStatusEx(&mut status) != 0).then_some(status.ullAvailPhys >> 20)
    }
}
#[cfg(not(windows))]
fn available_memory_mib() -> Option<u64> {
    None
}

fn load_budget(mib: Option<u64>) -> usize {
    // Reserve 2 GiB for the host, estimate 2.5 GiB per concurrent restore + isolated probe.
    let memory = mib.map_or(4, |m| m.saturating_sub(2048) / 2560).clamp(1, 4);
    std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(memory as usize)
}
type InstrumentDetails = (
    LoadInstrumentArgs,
    String,
    Option<String>,
    Option<String>,
    humhum_schema::PluginInstanceId,
);

struct InstrumentScope {
    plugin: String,
    exact: bool,
    by_plugin: bool,
}

impl InstrumentScope {
    fn new(state: &Catalog, args: &SearchInstrumentsArgs) -> Self {
        let raw = args.query.as_deref().unwrap_or_default().trim();
        let filter = args.plugin.as_deref().unwrap_or_default().trim();
        let by_plugin = !raw.is_empty()
            && filter.is_empty()
            && state.libraries.values().any(|lib| {
                lib.descriptor.is_instrument && lib.descriptor.name.eq_ignore_ascii_case(raw)
            });
        let plugin = if by_plugin { raw } else { filter }.to_lowercase();
        let exact = !plugin.is_empty()
            && state
                .libraries
                .values()
                .any(|lib| lib.descriptor.name.to_lowercase() == plugin);
        Self {
            plugin,
            exact,
            by_plugin,
        }
    }

    fn includes(&self, desc: &Vst3PluginDescriptor) -> bool {
        // Effect presets only participate when that effect was requested.
        if self.plugin.is_empty() {
            return desc.is_instrument;
        }
        if self.plugin == desc.catalog_id() {
            return true;
        }
        let name = desc.name.to_lowercase();
        if self.exact || !desc.is_instrument {
            self.plugin == name
        } else {
            name.contains(&self.plugin)
        }
    }
}

impl super::catalog::Library {
    fn sounds(&self) -> impl Iterator<Item = humhum_knowledge::Sound<'_>> {
        let class_id = self.descriptor.class_id.as_deref().unwrap_or_default();
        self.rows
            .iter()
            .map(move |(id, row)| humhum_knowledge::Sound {
                id,
                class_id,
                kind: &row.kind,
                key: &row.local_key,
            })
    }
}

impl Catalog {
    pub(crate) fn sound_for_knowledge(&self, id: &str) -> Option<humhum_knowledge::Sound<'_>> {
        self.libraries.values().find_map(|lib| {
            let (id, row) = lib.rows.get_key_value(id)?;
            Some(humhum_knowledge::Sound {
                id,
                class_id: lib.descriptor.class_id.as_deref()?,
                kind: &row.kind,
                key: &row.local_key,
            })
        })
    }

    pub(crate) fn knowledge_sounds(&self) -> Vec<humhum_knowledge::Sound<'_>> {
        self.libraries
            .values()
            .flat_map(|lib| lib.sounds())
            .collect()
    }

    #[cfg(test)]
    pub(super) fn search(
        &self,
        args: SearchInstrumentsArgs,
    ) -> Result<InstrumentSearchReply, Status> {
        self.search_ranked(args, None)
    }

    fn search_ranked(
        &self,
        args: SearchInstrumentsArgs,
        ranking: Option<&humhum_knowledge::Ranking>,
    ) -> Result<InstrumentSearchReply, Status> {
        let limit = usize::from(args.limit.unwrap_or(10));
        if !(1..=100).contains(&limit) {
            return Err(Status::invalid_argument("limit must be between 1 and 100"));
        }
        let raw = args.query.as_deref().unwrap_or_default().trim();
        let scope = InstrumentScope::new(self, &args);
        let query = if scope.by_plugin {
            String::new()
        } else {
            normalize(raw)
        };
        let category = normalize(args.category.as_deref().unwrap_or_default());
        let plugin = &scope.plugin;
        let mut fingerprint = Sha256::new();
        fingerprint.update(format!("{query}|{category}|{plugin}"));
        let mut diagnostics = vec![];
        let mut hits = vec![];
        if let Some(r) = ranking {
            fingerprint.update(r.generation.to_le_bytes());
            fingerprint.update(raw.as_bytes());
            if let Some(message) = &r.notice {
                diagnostics.push(Vst3AdapterDiagnostic {
                    adapter_id: None,
                    path: String::new(),
                    message: message.clone(),
                });
            }
        }
        for (installation, lib) in &self.libraries {
            let desc = &lib.descriptor;
            if !scope.includes(desc) {
                continue;
            }
            fingerprint.update(lib.generation.as_bytes());
            let targeted =
                !plugin.is_empty() || (!query.is_empty() && normalize(&desc.name).contains(&query));
            if let Some(message) = self
                .warnings
                .get(installation)
                .or_else(|| {
                    // A single broken preset should not add its file paths to
                    // unrelated agent searches. Retain full scan diagnostics.
                    lib.summary.warning.as_ref().filter(|message| {
                        targeted
                            || lib.rows.is_empty()
                            || (!query.is_empty() && normalize(message).contains(&query))
                    })
                })
                .or_else(|| lib.summary.notice.as_ref().filter(|_| targeted))
            {
                diagnostics.push(Vst3AdapterDiagnostic {
                    adapter_id: lib.summary.adapter.clone(),
                    path: desc.name.clone(),
                    message: message.clone(),
                });
            } else if lib.rows.is_empty() && targeted {
                let reason = if lib.summary.adapter.is_none() {
                    "没有对应适配器，标准 VST3 目录中没有可用音色"
                } else {
                    "音色目录为空，请检查已安装的音色库"
                };
                diagnostics.push(Vst3AdapterDiagnostic {
                    adapter_id: lib.summary.adapter.clone(),
                    path: desc.name.clone(),
                    message: format!("{} {reason}", desc.name),
                });
            }
            let group = ranking.and_then(|r| r.group(lib.generation));
            for (position, (id, row)) in lib.rows.iter().enumerate() {
                let knowledge = group.as_ref().and_then(|g| g.get(position));
                let learned = knowledge.as_ref().map(|m| m.category).unwrap_or_default();
                let learned_category = match learned {
                    "strings" => "string",
                    "drums" => "drum",
                    "winds" => "winds",
                    "" => &row.normalized_category,
                    other => other,
                };
                if !category.is_empty() && learned_category != category {
                    continue;
                }
                let mut score = if row.kind == "instrument" { 5 } else { 0 };
                if row.label == query {
                    score += 40;
                }
                let matched = query.split_whitespace().all(|word| {
                    if row.label.split_whitespace().any(|w| w == word) {
                        score += 12;
                    } else if row.label.contains(word) {
                        score += 6;
                    } else if !row.text.contains(word) {
                        return false;
                    }
                    true
                });
                let relevance = if query.is_empty() {
                    0
                } else {
                    knowledge.map_or(0, |m| m.score)
                };
                if relevance < 0 && !raw.eq_ignore_ascii_case(&row.name) {
                    continue;
                }
                if matched || relevance > 0 {
                    let mut combined = if matched { score * 25 } else { 0 };
                    if matched && row.label == query && raw.eq_ignore_ascii_case(&row.name) {
                        combined += 20_000;
                    }
                    if query.is_empty()
                        && !category.is_empty()
                        && row.kind == "instrument"
                        && row
                            .library
                            .as_ref()
                            .is_some_and(|s| s.eq_ignore_ascii_case(&row.name))
                    {
                        combined += 200;
                    }
                    if !query.is_empty() && query == learned_category {
                        combined += 650;
                    }
                    if !query.is_empty()
                        && row.kind == "instrument"
                        && row.label.split_whitespace().any(|part| part == query)
                    {
                        combined += 100;
                    }
                    hits.push((
                        std::cmp::Reverse(combined + relevance),
                        &row.label,
                        id,
                        row,
                        desc,
                    ));
                }
            }
        }
        for (id, message) in &self.warnings {
            if !self.libraries.contains_key(id) {
                diagnostics.push(Vst3AdapterDiagnostic {
                    adapter_id: None,
                    path: String::new(),
                    message: message.clone(),
                });
            }
        }
        let token = format!("{:.16}", format!("{:x}", fingerprint.finalize()));
        let offset = if let Some(cursor) = args.cursor {
            cursor
                .split_once('.')
                .filter(|(key, _)| *key == token)
                .and_then(|(_, page)| page.parse::<usize>().ok())
                .filter(|n| *n > 0 && *n < hits.len())
                .ok_or_else(|| {
                    Status::invalid_argument("stale cursor or different instrument query")
                })?
        } else {
            0
        };
        hits.sort_unstable_by(|a, b| (&a.0, a.1, a.2).cmp(&(&b.0, b.1, b.2)));
        let total = hits.len();
        let next_cursor = (offset + limit < total).then(|| format!("{token}.{}", offset + limit));
        let instruments = hits
            .into_iter()
            .skip(offset)
            .take(limit)
            .map(|(_, _, id, row, desc)| InstrumentSearchHit {
                id: id.clone(),
                plugin: desc.name.clone(),
                name: row.name.clone(),
                library: row
                    .library
                    .clone()
                    .filter(|lib| !lib.is_empty() && *lib != row.name && *lib != desc.name),
            })
            .collect();
        Ok(InstrumentSearchReply {
            instruments,
            diagnostics,
            next_cursor,
            total,
        })
    }
}

impl HumhumGrpcService {
    pub(crate) async fn search_adapter_instruments(
        &self,
        args: SearchInstrumentsArgs,
    ) -> Result<InstrumentSearchReply, Status> {
        let state = self
            .shared
            .instruments
            .read()
            .map_err(|_| Status::internal("instrument catalog lock poisoned"))?
            .clone();
        let empty = state.libraries.is_empty();
        let shared = self.shared.clone();
        let mut result = tokio::task::spawn_blocking(move || {
            let raw = args.query.as_deref().unwrap_or_default().trim();
            let scope = InstrumentScope::new(&state, &args);
            let normalized = normalize(args.category.as_deref().unwrap_or_default());
            let category = match normalized.as_str() {
                "" => None,
                "string" => Some("strings"),
                "drum" => Some("drums"),
                other => Some(other),
            };
            let ranked = shared
                .knowledge
                .lock()
                .map_err(|_| Status::internal("knowledge lock poisoned"))?
                .rank_sounds(
                    if scope.by_plugin { "" } else { raw },
                    category,
                    state
                        .libraries
                        .values()
                        .map(|lib| humhum_knowledge::SoundGroup {
                            generation: lib.generation,
                            selected: scope.includes(&lib.descriptor),
                            sounds: lib.sounds(),
                        }),
                );
            match ranked {
                Ok(ranking) => state.search_ranked(args, ranking.as_ref()),
                Err(error) => {
                    let mut result = state.search_ranked(args, None)?;
                    result.diagnostics.push(Vst3AdapterDiagnostic {
                        adapter_id: None,
                        path: String::new(),
                        message: format!("知识库检索不可用，仅按本机目录匹配。{error}"),
                    });
                    Ok(result)
                }
            }
        })
        .await
        .map_err(|e| Status::internal(e.to_string()))??;
        if let Some(progress) = self.shared.vst3_scans.active()? {
            result.diagnostics.push(Vst3AdapterDiagnostic {
                adapter_id: None,
                path: String::new(),
                message: format!(
                    "正在扫描插件与乐器 ({}/{})",
                    progress.indexed, progress.index_total
                ),
            });
        } else if empty && result.diagnostics.is_empty() {
            result.diagnostics.push(Vst3AdapterDiagnostic {
                adapter_id: None,
                path: String::new(),
                message: "尚无音色索引，请在设置中启用音色扫描并运行 scan_vst3_plugins".into(),
            });
        }
        Ok(result)
    }

    pub(crate) fn instrument_adapter(
        &self,
        descriptor: &Vst3PluginDescriptor,
    ) -> Result<Option<RegisteredAdapter>, Status> {
        self.shared
            .vst3
            .adapters
            .read()
            .map_err(|_| Status::internal("adapter registry lock poisoned"))?
            .instrument(descriptor)
            .map_err(Status::failed_precondition)
    }

    pub(crate) async fn load_adapter_instruments(
        &self,
        assignments: Vec<LoadInstrumentArgs>,
        guard: Option<ProjectGuard>,
    ) -> Result<Vec<InstrumentLoadReply>, Status> {
        let mut tracks = std::collections::HashSet::new();
        if assignments.is_empty() || assignments.iter().any(|a| !tracks.insert(a.track_id)) {
            return Err(Status::invalid_argument(
                "Provide one assignment per distinct track",
            ));
        }
        let batch = std::time::Instant::now();
        let grouped = assignments.len() > 1;
        let mut pending = assignments.into_iter().enumerate();
        let mut jobs = tokio::task::JoinSet::new();
        let mut rows = Vec::new();
        loop {
            let available_mib = available_memory_mib();
            let concurrency = load_budget(available_mib);
            while jobs.len() < concurrency {
                let Some((i, args)) = pending.next() else {
                    break;
                };
                let service = self.clone();
                let guard = guard.clone();
                jobs.spawn(async move {
                    let started = std::time::Instant::now();
                    let track = args.track_id;
                    service
                        .prepare_instrument(args, guard)
                        .await
                        .map(|(mut prepared, info)| {
                            let t = &mut prepared.timing;
                            t.concurrency = concurrency;
                            t.available_mib = available_mib;
                            t.queue_ms = started.duration_since(batch).as_millis() as u64;
                            t.preparation_ms =
                                (started.elapsed().as_millis() as u64).saturating_sub(t.staging_ms + t.probe_ms);
                            (i, (prepared, info))
                        })
                        .map_err(|e| {
                            if grouped {
                                Status::new(e.code(), format!("Track {track}: {}", e.message()))
                            } else {
                                e
                            }
                        })
                });
            }
            let Some(row) = jobs.join_next().await else {
                break;
            };
            rows.push(row.map_err(|e| Status::internal(e.to_string()))??);
        }
        rows.sort_by_key(|r| r.0);
        let (changes, details): (Vec<_>, Vec<_>) = rows
            .into_iter()
            .map(|(_, (mut prepared, info))| {
                let probe = prepared.probe.take();
                let timing = prepared.timing.clone();
                (prepared, (info, probe, timing))
            })
            .unzip();
        let publish = std::time::Instant::now();
        let version = self.publish_adapter_states(changes).await?;
        Ok(details
            .into_iter()
            .map(
                |((args, plugin_name, name, library, instance_id), probe, timing)| InstrumentLoadReply {
                    timing: humhum_schema::vst3_adapter::InstrumentLoadTimings {
                        publish_ms: publish.elapsed().as_millis() as u64,
                        total_ms: batch.elapsed().as_millis() as u64,
                        ..timing
                    },
                    probe,
                    track_id: args.track_id,
                    instrument_id: args.instrument_id,
                    plugin_name,
                    name,
                    library,
                    instance_id,
                    revision: version.revision,
                    committed_version: version.clone().into(),
                    profile_id: None,
                },
            )
            .collect())
    }

    async fn prepare_instrument(
        &self,
        args: LoadInstrumentArgs,
        guard: Option<ProjectGuard>,
    ) -> Result<(PreparedAdapter, InstrumentDetails), Status> {
        let selected = self.indexed_selection(&args.instrument_id)?;
        if !selected.descriptor.is_instrument {
            return Err(Status::invalid_argument(
                "Use instrument.load@1 on the effect instance for an effect preset",
            ));
        }
        let target = Vst3AdapterTarget::Track {
            track_id: args.track_id,
            plugin_id: selected.descriptor.catalog_id(),
        };
        let installation = self.resolve_adapter_target(&target)?;
        if installation != selected.descriptor
            || self
                .instrument_adapter(&installation)?
                .map(|p| p.manifest.id)
                != selected.adapter
        {
            return Err(Status::failed_precondition(
                "instrument installation changed, refresh sounds",
            ));
        }
        if selected.row.standard() {
            let choice = serde_json::from_value(selected.row.locator)
                .map_err(|e| Status::failed_precondition(format!("invalid preset index: {e}")))?;
            return self
                .load_standard_instrument(args, choice, target, installation, guard)
                .await;
        }
        let (result, prepared) = self
            .prepare_adapter_capability(
                CallVst3AdapterCapabilityArgs {
                    target,
                    capability_id: LOAD_INSTRUMENT.into(),
                    arguments: json!({"instrument_id": args.instrument_id}),
                },
                guard,
            )
            .await?;
        let field = |name: &str| result.get(name).and_then(Value::as_str).map(str::to_owned);
        let prepared =
            prepared.ok_or_else(|| Status::internal("adapter did not prepare an instrument"))?;
        let instance_id = prepared.config.instance_id;
        Ok((
            prepared,
            (
                args,
                installation.name,
                field("name"),
                field("library"),
                instance_id,
            ),
        ))
    }

    async fn load_standard_instrument(
        &self,
        args: LoadInstrumentArgs,
        choice: StandardChoice,
        target: Vst3AdapterTarget,
        installation: Vst3PluginDescriptor,
        guard: Option<ProjectGuard>,
    ) -> Result<(PreparedAdapter, InstrumentDetails), Status> {
        let snapshot = self
            .adapter_project_revision(&target, guard)?
            .ok_or_else(|| Status::internal("missing standard instrument target revision"))?;
        let service = self.clone();
        tokio::task::spawn_blocking(move || {
            let scratch = humhum_paths::scratch(&service.require_project()?.temp())
                .map_err(|e| Status::internal(e.to_string()))?;
            let (selection, name, library, _staged_preset) = choice.prepare(scratch.path())?;
            let mut config = instrument_config(&installation);
            let (hash, probe,probe_ms) = service
                    .shared
                    .vst3
                    .capture_standard_instrument(&config, &installation.version, selection)
                    .map_err(Status::failed_precondition)?;
            config.state_blob = Some(hash);
            config.instrument_selection = Some(humhum_schema::project::Vst3InstrumentSelection {
                instrument_id: args.instrument_id.clone(),
                name: name.clone(),
            });
            let started=std::time::Instant::now();
            let staged = service
                .shared
                .vst3
                .stage_adapter_state(&config, &installation.version)
                .map_err(Status::failed_precondition)?;
            if service.resolve_adapter_target(&target)? != installation
                || !service
                    .indexed_selection(&args.instrument_id)?
                    .row
                    .standard()
            {
                return Err(Status::aborted(
                    "instrument source changed during preparation; search again",
                ));
            }
            let instance_id = config.instance_id;
            Ok((
                PreparedAdapter {
                    timing:humhum_schema::vst3_adapter::InstrumentLoadTimings{probe_ms,staging_ms:started.elapsed().as_millis() as u64,..Default::default()},
                    probe: Some(probe),
                    target,
                    snapshot,
                    config,
                    staged,
                    replace_instrument: true,
                },
                (args, installation.name, Some(name), library, instance_id),
            ))
        })
        .await
        .map_err(|error| Status::internal(format!("standard VST3 state task failed: {error}")))?
    }
}
