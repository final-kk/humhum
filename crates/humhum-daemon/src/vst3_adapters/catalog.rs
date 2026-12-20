use super::process::{AdapterContext, AdapterProcess};
use super::registry::{AdapterRegistry, RegisteredAdapter};
use super::standard::PresetCatalog;
use crate::service::HumhumGrpcService;
use humhum_schema::{Vst3PluginDescriptor, vst3::CatalogSummary, vst3_adapter::Vst3AdapterTarget};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    sync::Arc,
};
use tonic::Status;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(super) struct Row {
    pub local_key: String,
    pub name: String,
    pub library: Option<String>,
    pub kind: String,
    pub category: Option<String>,
    pub parent: Option<String>,
    pub keywords: String,
    pub locator: Value,
    #[serde(skip)]
    pub label: String,
    #[serde(skip)]
    pub normalized_category: String,
    #[serde(skip)]
    pub text: String,
}

impl Row {
    pub(super) fn standard(&self) -> bool {
        matches!(self.kind.as_str(), "vst3_program" | "vst3_preset")
    }
}

#[derive(Serialize, Deserialize)]
struct FileIndex {
    descriptor: Vst3PluginDescriptor,
    adapter: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    skipped: Option<usize>,
    rows: Vec<Row>,
    notice: Option<String>,
    warning: Option<String>,
}

struct PackageArea {
    dir: tempfile::TempDir,
    ready: tokio::sync::OnceCell<Result<(), String>>,
}

impl PackageArea {
    async fn prepare(
        &self,
        batch: &ScanBatch,
        initialize: impl AsyncFnOnce(&Path, usize) -> Result<(), String>,
    ) -> Result<(), String> {
        self.ready
            .get_or_init(|| async {
                let quota = batch.acquire(batch.threads).await?;
                initialize(self.dir.path(), quota.num_permits()).await
            })
            .await
            .clone()
    }

    fn new(temp: &Path) -> Result<Self, String> {
        Ok(Self {
            dir: humhum_paths::scratch(temp).map_err(|e| e.to_string())?,
            ready: tokio::sync::OnceCell::new(),
        })
    }
}

pub(crate) struct ScanBatch {
    presets: Arc<PresetCatalog>,
    packages: std::sync::Mutex<BTreeMap<PathBuf, Arc<PackageArea>>>,
    slots: tokio::sync::Semaphore,
    threads: usize,
}

impl ScanBatch {
    pub(crate) fn new(presets: PresetCatalog, threads: usize) -> Self {
        Self {
            presets: Arc::new(presets),
            packages: Default::default(),
            slots: tokio::sync::Semaphore::new(threads),
            threads,
        }
    }

    fn package_area(&self, package: &Path, temp: &Path) -> Result<Arc<PackageArea>, String> {
        let mut areas = self
            .packages
            .lock()
            .map_err(|_| "scan workspace lock poisoned")?;
        match areas.entry(package.to_owned()) {
            std::collections::btree_map::Entry::Occupied(e) => Ok(e.get().clone()),
            std::collections::btree_map::Entry::Vacant(e) => {
                Ok(e.insert(Arc::new(PackageArea::new(temp)?)).clone())
            }
        }
    }

    // Reserve a task's whole share at once. The semaphore serves requests in
    // FIFO order, so a run of short scans cannot leave a large library with
    // just one worker for the rest of the batch.
    async fn acquire(&self, requested: usize) -> Result<tokio::sync::SemaphorePermit<'_>, String> {
        let slots =
            u32::try_from(requested.clamp(1, self.threads)).map_err(|_| "invalid scan budget")?;
        self.slots
            .acquire_many(slots)
            .await
            .map_err(|e| e.to_string())
    }
}

pub(crate) struct PendingLibrary {
    library: Arc<Library>,
    file: tempfile::NamedTempFile,
    path: PathBuf,
}
impl PendingLibrary {
    pub(crate) fn publish(self) -> Result<Arc<Library>, String> {
        self.file
            .persist(self.path)
            .map_err(|e| e.error.to_string())?;
        Ok(self.library)
    }
}

pub(crate) struct Library {
    pub descriptor: Vst3PluginDescriptor,
    pub summary: CatalogSummary,
    pub(super) rows: BTreeMap<String, Row>,
    pub generation: uuid::Uuid,
}

#[derive(Clone, Default)]
pub(crate) struct Catalog {
    pub libraries: BTreeMap<String, Arc<Library>>,
    pub warnings: BTreeMap<String, String>,
}

pub(super) fn short_id(installation: &str, adapter: &str, key: &str) -> String {
    let digest = Sha256::digest(format!("{installation}\0{adapter}\0{key}"));
    format!("i_{:.20}", format!("{digest:x}"))
}

pub(super) fn normalize(text: &str) -> String {
    let mut text = text.to_lowercase();
    for (from, to) in [
        ("电贝斯", "bass"),
        ("电吉他", "guitar"),
        ("爵士鼓", "jazz drum"),
        ("低音提琴", "upright bass"),
        ("立式贝斯", "upright bass"),
        ("大提琴", "cello"),
        ("小提琴", "violin"),
        ("中提琴", "viola"),
        ("弦乐组", "string"),
        ("弦乐", "string"),
        ("贝斯", "bass"),
        ("鼓组", "drum"),
        ("鼓", "drum"),
        ("钢琴", "piano"),
        ("吉他", "guitar"),
        ("合成器", "synth"),
        ("键盘", "keys"),
        ("铜管", "brass"),
        ("木管", "woodwind"),
    ] {
        if text.contains(from) {
            text = text.replace(from, &format!(" {to} "));
        }
    }
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(|s| match s {
            "celli" | "cellos" => "cello",
            "violins" => "violin",
            "violas" => "viola",
            "strings" => "string",
            "drums" => "drum",
            "kits" => "kit",
            "basses" => "bass",
            "pianos" => "piano",
            "guitars" => "guitar",
            _ => s,
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn cache_file(root: &Path, id: &str) -> Result<PathBuf, String> {
    if id.len() != 64 || !id.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err("invalid installation fingerprint".into());
    }
    let dir = root.join("instruments");
    let path = dir.join(format!("{id}.json"));
    for p in [root, dir.as_path(), path.as_path()] {
        if p.try_exists().map_err(|e| e.to_string())? {
            humhum_paths::reject_link(p).map_err(|e| e.to_string())?;
        }
    }
    Ok(path)
}

impl FileIndex {
    fn build(self) -> Result<Library, String> {
        let installation = self
            .descriptor
            .installation_id
            .as_deref()
            .ok_or("missing installation ID")?;
        let mut summary = CatalogSummary {
            adapter: self.adapter,
            skipped: self.skipped,
            notice: self.notice,
            warning: self.warning,
            ..Default::default()
        };
        let namespace = summary.adapter.as_deref().unwrap_or("");
        let mut rows = BTreeMap::new();
        for mut row in self.rows {
            if row.local_key.is_empty() || row.name.trim().is_empty() {
                return Err("invalid catalog entry".into());
            }
            let id = short_id(
                installation,
                if row.standard() { "" } else { namespace },
                &row.local_key,
            );
            row.label = normalize(&row.name);
            row.normalized_category = normalize(row.category.as_deref().unwrap_or_default());
            row.text = normalize(&format!(
                "{} {} {} {} {} {}",
                row.name,
                row.library.as_deref().unwrap_or(""),
                row.category.as_deref().unwrap_or(""),
                row.keywords,
                self.descriptor.name,
                self.descriptor.vendor
            ));
            if row.kind == "instrument" {
                summary.instruments += 1;
            } else {
                summary.presets += 1;
            }
            if rows.insert(id, row).is_some() {
                return Err("duplicate instrument ID in catalog".into());
            }
        }
        for row in rows.values() {
            if let Some(key) = &row.parent
                && !rows.contains_key(&short_id(installation, namespace, key))
            {
                return Err("unresolved snapshot parent".into());
            }
        }
        Ok(Library {
            descriptor: self.descriptor,
            summary,
            rows,
            generation: uuid::Uuid::new_v4(),
        })
    }
}

impl Catalog {
    pub(crate) fn restore(
        root: &Path,
        plugins: &[Vst3PluginDescriptor],
        registry: &AdapterRegistry,
    ) -> Self {
        let mut result = Self::default();
        for plugin in plugins {
            let Some(id) = &plugin.installation_id else {
                continue;
            };
            let read = || -> Result<Option<Library>, String> {
                let Some(file) = humhum_paths::read_json::<FileIndex>(&cache_file(root, id)?)
                    .map_err(|e| e.to_string())?
                else {
                    return Ok(None);
                };
                let adapter = registry.instrument(plugin)?.map(|a| a.manifest.id);
                if file.descriptor != *plugin || file.adapter != adapter {
                    return Err("Plugin or adapter changed. Refresh sounds.".into());
                }
                file.build().map(Some)
            };
            match read() {
                Ok(Some(library)) => {
                    result.libraries.insert(id.clone(), Arc::new(library));
                }
                Err(e) => {
                    result.warnings.insert(id.clone(), e);
                }
                Ok(None) => {}
            }
        }
        result
    }

    // Reuse the installation's scan, including any filtering based on
    // components available in a disposable probe instance.
    pub(super) fn indexed_items(
        &self,
        plugin: &Vst3PluginDescriptor,
        adapter: &str,
        args: &Value,
    ) -> Result<Value, Status> {
        let library = plugin
            .installation_id
            .as_ref()
            .and_then(|id| self.libraries.get(id))
            .filter(|lib| {
                lib.descriptor == *plugin && lib.summary.adapter.as_deref() == Some(adapter)
            })
            .ok_or_else(|| {
                Status::failed_precondition("refresh plug-in sounds before listing presets")
            })?;
        let query = normalize(args["query"].as_str().unwrap_or_default());
        let offset = args["offset"].as_u64().unwrap_or(0) as usize;
        let limit = args["limit"].as_u64().unwrap_or(20).clamp(1, 200) as usize;
        let mut rows = library
            .rows
            .values()
            .filter(|row| {
                !row.standard() && query.split_whitespace().all(|word| row.text.contains(word))
            })
            .collect::<Vec<_>>();
        rows.sort_by(|a, b| a.label.cmp(&b.label));
        let total = rows.len();
        let items = rows
            .into_iter()
            .skip(offset)
            .take(limit)
            .map(|row| {
                json!({
                    "local_key":row.local_key,"name":row.name,"library":row.library,"kind":row.kind
                })
            })
            .collect::<Vec<_>>();
        let diagnostics = library
            .summary
            .warning
            .iter()
            .chain(&library.summary.notice)
            .collect::<Vec<_>>();
        Ok(json!({"items":items,"total":total,"diagnostics":diagnostics}))
    }

    pub(crate) fn describe(
        &self,
        descriptor: Vst3PluginDescriptor,
        registry: &AdapterRegistry,
    ) -> humhum_schema::vst3::CatalogPlugin {
        let (adapter_id, adapter_error, sounds) = match registry.binding(&descriptor) {
            Ok(Some(binding)) => {
                let id = Some(binding.manifest.id.clone());
                match registry.instrument(&descriptor) {
                    Ok(package) => (id, None, descriptor.is_instrument || package.is_some()),
                    Err(error) => (id, Some(error), false),
                }
            }
            Ok(None) => (None, None, descriptor.is_instrument),
            Err(error) => (None, Some(error), false),
        };
        let installation = descriptor.installation_id.as_ref();
        humhum_schema::vst3::CatalogPlugin {
            catalog_id: descriptor.catalog_id(),
            can_refresh_sounds: sounds && installation.is_some(),
            scan_error: installation.and_then(|id| self.warnings.get(id)).cloned(),
            catalog: self.summary(&descriptor),
            descriptor,
            adapter_id,
            adapter_error,
        }
    }

    pub(crate) fn summary(&self, plugin: &Vst3PluginDescriptor) -> Option<CatalogSummary> {
        self.libraries
            .get(plugin.installation_id.as_deref()?)
            .filter(|lib| lib.descriptor == *plugin)
            .map(|lib| lib.summary.clone())
    }
}

pub(super) struct Selection {
    pub descriptor: Vst3PluginDescriptor,
    pub adapter: Option<String>,
    pub row: Row,
    parent: Option<Value>,
}
impl Selection {
    pub fn job(&self) -> Value {
        json!({"name":self.row.name,"library":self.row.library,"locator":self.row.locator,"parent":self.parent})
    }
}

impl HumhumGrpcService {
    pub(super) fn indexed_selection(&self, id: &str) -> Result<Selection, Status> {
        let catalog = self
            .shared
            .instruments
            .read()
            .map_err(|_| Status::internal("instrument catalog lock poisoned"))?;
        let mut hits = catalog
            .libraries
            .iter()
            .filter_map(|(installation, lib)| lib.rows.get(id).map(|row| (installation, lib, row)));
        let (installation, lib, row) = hits.next().ok_or_else(|| {
            Status::not_found("Unknown sound ID. Refresh the instrument catalog and search again.")
        })?;
        if hits.next().is_some() {
            return Err(Status::failed_precondition("ambiguous instrument ID"));
        }
        let adapter = lib.summary.adapter.clone();
        let parent = row
            .parent
            .as_ref()
            .and_then(|key| {
                lib.rows.get(&short_id(
                    installation,
                    adapter.as_deref().unwrap_or(""),
                    key,
                ))
            })
            .map(|r| json!({"local_key":r.local_key,"locator":r.locator}));
        Ok(Selection {
            descriptor: lib.descriptor.clone(),
            adapter,
            row: row.clone(),
            parent,
        })
    }

    pub(crate) async fn scan_library(
        &self,
        plugin: Vst3PluginDescriptor,
        batch: Arc<ScanBatch>,
    ) -> Result<PendingLibrary, String> {
        let (root, temp) = {
            let config = self
                .shared
                .config
                .lock()
                .map_err(|_| "daemon config poisoned")?;
            (config.locations().cache(), config.locations().temp())
        };
        let id = plugin
            .installation_id
            .as_deref()
            .ok_or("missing plugin installation ID")?;
        let path = cache_file(&root, id)?;
        let package = self
            .instrument_adapter(&plugin)
            .map_err(|s| s.message().to_owned())?;
        let adapter = package.as_ref().map(|p| p.manifest.id.clone());
        let ScanOutput {
            mut rows,
            mut warning,
            skipped,
            skip_programs,
            notice,
        } = if let Some(package) = package {
            bulk(&plugin, &package, &temp, &batch).await?
        } else {
            ScanOutput::default()
        };
        let service = self.clone();
        let _slot = batch.acquire(1).await?;
        let presets = batch.presets.clone();
        let descriptor = plugin.clone();
        let (standard, program_error) = tokio::task::spawn_blocking(move || {
            let cid = descriptor.class_id.as_deref().ok_or("missing class ID")?;
            service.standard_catalog_rows(
                &descriptor,
                presets.get(cid).map_or(&[], Vec::as_slice),
                skip_programs,
            )
        })
        .await
        .map_err(|e| e.to_string())??;
        rows.extend(standard);
        if let Some(error) = program_error {
            if rows.is_empty() {
                return Err(error);
            }
            warning = Some(match warning {
                Some(w) => format!("{w}. {error}"),
                None => error,
            });
        }
        let file = FileIndex {
            descriptor: plugin,
            adapter,
            skipped,
            rows,
            warning,
            notice,
        };
        tokio::task::spawn_blocking(move || {
            let data = serde_json::to_vec(&file).map_err(|e| e.to_string())?;
            let library = file.build()?;
            let dir = root.join("instruments");
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let mut file = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
            file.write_all(&data).map_err(|e| e.to_string())?;
            file.as_file().sync_all().map_err(|e| e.to_string())?;
            Ok(PendingLibrary {
                library: Arc::new(library),
                file,
                path,
            })
        })
        .await
        .map_err(|e| e.to_string())?
    }
}

#[derive(Default)]
struct ScanOutput {
    rows: Vec<Row>,
    skipped: Option<usize>,
    warning: Option<String>,
    notice: Option<String>,
    skip_programs: bool,
}

// The adapter can request a single state round trip in a disposable worker
// to discover optional plug-in components. No project or audio slot is used.
async fn scan_probe(
    process: &mut AdapterProcess,
    plugin: &Vst3PluginDescriptor,
    directory: &Path,
    shared: &Path,
    threads: usize,
) -> Result<(), String> {
    use super::dispatch::MAX_STATE_BYTES;
    let plugin = plugin.clone();
    let input = directory.join("input.bin");
    let worker = tokio::task::spawn_blocking(move || {
        let worker = humhum_worker_ipc::Vst3WorkerProcess::spawn_single_slot(48_000)
            .map_err(|e| e.to_string())?;
        let info = worker
            .load_plugin_with_class_id(0, plugin.path, None, plugin.class_id.clone(), true)
            .map_err(|e| e.to_string())?;
        if Some(info.class_id) != plugin.class_id || info.version != plugin.version {
            return Err("VST3 installation changed during instrument scan".to_owned());
        }
        let state = worker
            .get_state_chunk_to_file(0, &input)
            .map_err(|e| e.to_string())?;
        if !(1..=MAX_STATE_BYTES).contains(&state.byte_len) {
            return Err("invalid initial instrument probe state".to_owned());
        }
        Ok(worker)
    })
    .await
    .map_err(|e| e.to_string())??;
    if !process
        .prepare_scan_probe(directory, shared, threads)
        .await
        .map_err(|e| e.to_string())?
    {
        return Ok(());
    }
    let file = directory.join("probe.bin");
    let restored = directory.join("restored.bin");
    tokio::task::spawn_blocking(move || {
        humhum_paths::reject_link(&file).map_err(|e| e.to_string())?;
        let meta = std::fs::metadata(&file).map_err(|e| e.to_string())?;
        if !meta.is_file() || !(1..=MAX_STATE_BYTES).contains(&meta.len()) {
            return Err("invalid instrument scan probe".to_owned());
        }
        worker
            .set_state_file_checked(0, &file)
            .map_err(|e| e.to_string())?;
        std::fs::File::create_new(&restored).map_err(|e| e.to_string())?;
        let state = worker
            .get_state_chunk_to_file(0, &restored)
            .map_err(|e| e.to_string())?;
        if !(1..=MAX_STATE_BYTES).contains(&state.byte_len) {
            return Err("invalid restored instrument probe state".to_owned());
        }
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

async fn bulk(
    plugin: &Vst3PluginDescriptor,
    package: &RegisteredAdapter,
    temp: &Path,
    batch: &ScanBatch,
) -> Result<ScanOutput, String> {
    let workspace = humhum_paths::scratch(temp).map_err(|e| e.to_string())?;
    let target = Vst3AdapterTarget::Installation {
        plugin_id: plugin.catalog_id(),
    };
    let mut process = AdapterProcess::start(
        package,
        &AdapterContext {
            target: &target,
            installation: plugin,
        },
    )
    .await
    .map_err(|e| e.to_string())?;
    let receipt = async {
        // Only cooperating adapters may see the same directory across processes.
        let area = if process.shared_scan_inventory {
            let area = batch.package_area(&package.package_dir, temp)?;
            area.prepare(batch, async |path, threads| {
                process
                    .prepare_inventory(path, threads)
                    .await
                    .map_err(|e| e.to_string())
            })
            .await?;
            area
        } else {
            Arc::new(PackageArea::new(temp)?)
        };
        // Keep room for at least two independent validators when possible.
        let requested = if process.parallel_scan {
            (batch.threads / 2).max(1)
        } else {
            1
        };
        let quota = batch.acquire(requested).await?;
        let threads = quota.num_permits();
        let shared = area.dir.path();
        if process.scan_probe {
            scan_probe(&mut process, plugin, workspace.path(), shared, threads).await?;
        }
        process
            .scan(workspace.path(), shared, threads)
            .await
            .map_err(|e| e.to_string())
    }
    .await;
    process.close().await;
    let receipt = receipt?;
    tokio::task::spawn_blocking(move || {
        let path = workspace.path().join("catalog.jsonl");
        humhum_paths::reject_link(&path).map_err(|e| e.to_string())?;
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let meta = file.metadata().map_err(|e| e.to_string())?;
        if !meta.is_file() || meta.len() > 256 * 1024 * 1024 {
            return Err("invalid instrument scan output".into());
        }
        let rows = BufReader::new(file)
            .lines()
            .map(|line| {
                serde_json::from_str::<Row>(&line.map_err(|e| e.to_string())?)
                    .map_err(|e| e.to_string())
            })
            .collect::<Result<Vec<_>, String>>()?;
        if rows.iter().any(Row::standard) {
            return Err("adapter used reserved VST3 catalog kind".into());
        }
        if rows.len() != receipt.count {
            return Err("incomplete instrument scan output".into());
        }
        let warning = (!receipt.diagnostics.is_empty()).then(|| receipt.diagnostics.join("; "));
        if rows.is_empty()
            && let Some(error) = warning
        {
            return Err(error);
        }
        Ok(ScanOutput {
            rows,
            skipped: (receipt.skipped > 0).then_some(receipt.skipped),
            warning,
            notice: receipt.notice,
            skip_programs: receipt.skip_programs,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}
#[cfg(test)]
mod tests {
    use super::*;
    use humhum_schema::vst3_adapter::SearchInstrumentsArgs;

    #[tokio::test]
    async fn shared_inventory_is_prepared_once_per_batch_and_per_package() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let root = tempfile::tempdir().unwrap();
        let calls = AtomicUsize::new(0);
        let init = async |dir: &Path, threads: usize| {
            assert!(dir.is_dir());
            assert_eq!(threads, 3);
            calls.fetch_add(1, Ordering::Relaxed);
            tokio::task::yield_now().await;
            Ok(())
        };
        let batch = ScanBatch::new(PresetCatalog::default(), 3);
        let path = root.path().join("demo");
        let first = batch.package_area(&path, root.path()).unwrap();
        let second = batch.package_area(&path, root.path()).unwrap();
        let (a, b) = tokio::join!(first.prepare(&batch, init), second.prepare(&batch, init));
        a.unwrap();
        b.unwrap();
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        let third = batch
            .package_area(&root.path().join("other"), root.path())
            .unwrap();
        assert_ne!(first.dir.path(), third.dir.path());
        third.prepare(&batch, init).await.unwrap();
        let next = ScanBatch::new(PresetCatalog::default(), 3);
        let new = next.package_area(&path, root.path()).unwrap();
        assert_ne!(first.dir.path(), new.dir.path());
        new.prepare(&next, init).await.unwrap();
        assert_eq!(calls.into_inner(), 3);
    }

    #[tokio::test]
    async fn failed_preparation_isolated_and_internal_work_cannot_multiply_the_budget() {
        let root = tempfile::tempdir().unwrap();
        let batch = ScanBatch::new(PresetCatalog::default(), 4);
        let area = batch
            .package_area(&root.path().join("a"), root.path())
            .unwrap();
        let a = batch.acquire(3).await.unwrap();
        let b = batch.acquire(1).await.unwrap();
        assert_eq!(a.num_permits() + b.num_permits(), 4);
        assert!(batch.slots.try_acquire().is_err());
        drop((a, b));
        let failed = area
            .prepare(&batch, async |_, _| Err("missing drive".into()))
            .await;
        assert_eq!(failed.unwrap_err(), "missing drive");
        assert!(area.prepare(&batch, async |_, _| Ok(())).await.is_err());
        let other = batch
            .package_area(&root.path().join("b"), root.path())
            .unwrap();
        other.prepare(&batch, async |_, _| Ok(())).await.unwrap();
        assert_eq!(batch.slots.available_permits(), 4);
    }

    #[test]
    fn effect_refresh_depends_on_live_adapter_capabilities_even_with_no_index() {
        let root = tempfile::tempdir().unwrap();
        let package = root.path().join("adapter").join("any-package");
        std::fs::create_dir_all(&package).unwrap();
        std::fs::write(package.join("effect.exe"), []).unwrap();
        let mut effect = plugin();
        effect.is_instrument = false;
        let manifest = json!({
            "manifest_version":1,"id":"test.synthfx",
            "match":{"format":"vst3","class_id":effect.class_id,"version":"^1.0.0"},
            "runtime":{"kind":"process","entrypoint":"effect.exe","protocol_version":1},
            "capabilities":{"provides":["instrument.list@1","instrument.load@1"]}
        });
        std::fs::write(package.join("manifest.json"), manifest.to_string()).unwrap();
        let mut catalog = Catalog::default();
        let unsupported = catalog.describe(effect.clone(), &AdapterRegistry::default());
        assert!(!unsupported.can_refresh_sounds);
        assert!(unsupported.adapter_id.is_none() && unsupported.adapter_error.is_none());
        let registry = AdapterRegistry::discover(root.path(), &[]);
        let available = catalog.describe(effect.clone(), &registry);
        assert_eq!(available.adapter_id.as_deref(), Some("test.synthfx"));
        assert!(available.can_refresh_sounds && available.catalog.is_none());
        let mut data = fixture(1);
        data.descriptor = effect.clone();
        data.adapter = Some("test.synthfx".into());
        data.warning = Some("missing sample".into());
        data.skipped = Some(1);
        let id = effect.installation_id.clone().unwrap();
        catalog
            .libraries
            .insert(id.clone(), Arc::new(data.build().unwrap()));
        catalog.warnings.insert(id, "refresh failed".into());
        let stale = catalog.describe(effect, &registry);
        assert_eq!(stale.scan_error.as_deref(), Some("refresh failed"));
        let old = stale.catalog.unwrap();
        assert_eq!(old.instruments, 1);
        assert_eq!(old.skipped, Some(1));
        assert_eq!(old.warning.as_deref(), Some("missing sample"));
    }

    fn plugin() -> Vst3PluginDescriptor {
        Vst3PluginDescriptor {
            plugin_id: "fixture".into(),
            plugin_uid: "1".into(),
            class_id: Some("A".repeat(32)),
            installation_id: Some("a".repeat(64)),
            name: "Sampler".into(),
            vendor: "Fixture".into(),
            version: "10.0.0".into(),
            category: "Instrument".into(),
            path: "fixture.vst3".into(),
            is_instrument: true,
            num_inputs: 0,
            num_outputs: 2,
        }
    }

    fn fixture(count: usize) -> FileIndex {
        let rows = (0..count)
            .map(|index| Row {
                local_key: index.to_string(),
                name: format!("Prime Bass {index:05}"),
                kind: "instrument".into(),
                category: Some("bass".into()),
                library: Some("Session Bassist".into()),
                ..Default::default()
            })
            .collect();
        FileIndex {
            descriptor: plugin(),
            rows,
            adapter: None,
            skipped: None,
            notice: None,
            warning: None,
        }
    }

    fn query(value: Value) -> SearchInstrumentsArgs {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn partial_scan_warnings_stay_with_the_affected_search_and_cached_list() {
        let mut data = fixture(3);
        data.adapter = Some("fixture".into());
        data.warning = Some("Broken Kit: missing snare.wav".into());
        data.rows[2].kind = "vst3_program".into();
        let mut catalog = Catalog::default();
        catalog
            .libraries
            .insert("a".repeat(64), Arc::new(data.build().unwrap()));
        let result = catalog.search(query(json!({"query":"bass"}))).unwrap();
        assert!(result.diagnostics.is_empty());
        assert_eq!(result.total, 3);
        for args in [json!({"plugin":"Sampler"}), json!({"query":"Broken Kit"})] {
            let result = catalog.search(query(args)).unwrap();
            assert_eq!(result.diagnostics.len(), 1);
            assert!(result.diagnostics[0].message.contains("snare.wav"));
        }
        let list = catalog
            .indexed_items(
                &plugin(),
                "fixture",
                &json!({"query":"电贝斯","offset":1,"limit":1}),
            )
            .unwrap();
        assert_eq!(list["total"], 2);
        assert_eq!(list["items"][0]["name"], "Prime Bass 00001");
        assert_eq!(list["diagnostics"][0], "Broken Kit: missing snare.wav");
        assert!(
            catalog
                .indexed_items(&plugin(), "other", &json!({}))
                .is_err()
        );
    }

    #[test]
    fn effect_presets_require_an_explicit_component() {
        let mut fx = fixture(1);
        fx.descriptor.is_instrument = false;
        fx.descriptor.name = "Test FX".into();
        fx.rows[0].kind = "preset".into();
        let plugin_id = fx.descriptor.catalog_id();
        let mut catalog = Catalog::default();
        catalog
            .libraries
            .insert("a".repeat(64), Arc::new(fx.build().unwrap()));
        for plugin in ["", "Test", "FX"] {
            assert_eq!(
                catalog
                    .search(query(json!({"plugin":plugin})))
                    .unwrap()
                    .total,
                0
            );
        }
        for plugin in ["test fx", &plugin_id] {
            assert_eq!(
                catalog
                    .search(query(json!({"plugin":plugin})))
                    .unwrap()
                    .total,
                1
            );
        }
    }

    #[test]
    fn search_binds_cursor_to_query_and_index_across_refresh() {
        let temp = tempfile::tempdir().unwrap();
        let id = "a".repeat(64);
        let file = cache_file(temp.path(), &id).unwrap();
        humhum_paths::write_json(&file, &fixture(3)).unwrap();
        let restore = || Catalog::restore(temp.path(), &[plugin()], &AdapterRegistry::default());
        let catalog = restore();
        let mut request = json!({"query":"电贝斯","plugin":plugin().catalog_id(),"limit":1});
        let page = catalog.search(query(request.clone())).unwrap();
        assert_eq!(page.total, 3);
        assert_eq!(page.instruments[0].name, "Prime Bass 00000");
        request["cursor"] = json!(page.next_cursor.unwrap());
        let next = catalog.search(query(request.clone())).unwrap();
        assert_ne!(next.instruments[0].id, page.instruments[0].id);
        assert!(restore().search(query(request.clone())).is_err());
        request["query"] = json!("piano");
        assert!(catalog.search(query(request)).is_err());
        assert_eq!(
            catalog
                .search(query(json!({"plugin":"other"})))
                .unwrap()
                .total,
            0
        );
        assert_eq!(
            catalog
                .search(query(json!({"category":"bass","query":"prime"})))
                .unwrap()
                .total,
            3
        );
        assert_eq!(
            restore()
                .search(query(json!({"query":"bass"})))
                .unwrap()
                .instruments[0]
                .id,
            page.instruments[0].id
        );
        std::fs::write(file, b"{").unwrap();
        assert!(!restore().warnings.is_empty());
    }

    #[test]
    fn rejects_duplicate_keys_and_unresolved_parents() {
        let mut file = fixture(2);
        file.rows[1].local_key = "0".into();
        assert!(file.build().is_err());
        let mut file = fixture(1);
        file.rows[0].parent = Some("missing".into());
        assert!(file.build().is_err());
    }

    #[test]
    fn large_catalog_in_memory_search() {
        let mut catalog = Catalog::default();
        catalog
            .libraries
            .insert("a".repeat(64), Arc::new(fixture(15493).build().unwrap()));
        let start = std::time::Instant::now();
        let page = catalog
            .search(query(json!({"query":"贝斯","category":"bass"})))
            .unwrap();
        eprintln!("15493 rows, search elapsed {:?}", start.elapsed());
        assert_eq!(page.total, 15493);
        assert_eq!(page.instruments.len(), 10);
    }
}
