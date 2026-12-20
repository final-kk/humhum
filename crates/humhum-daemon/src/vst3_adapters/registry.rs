use humhum_schema::{
    ADAPTER_MANIFEST_VERSION, ADAPTER_PROTOCOL_VERSION, Vst3AdapterDiagnostic, Vst3AdapterFormat,
    Vst3AdapterManifest, Vst3PluginKey,
};
use semver::VersionReq;
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone)]
pub struct RegisteredAdapter {
    pub manifest: Vst3AdapterManifest,
    pub package_dir: PathBuf,
    pub entrypoint: PathBuf,
}

#[derive(Debug)]
struct BlockedAdapter {
    class_id: String,
    message: String,
}

#[derive(Debug, Default)]
pub struct AdapterRegistry {
    pub adapters: BTreeMap<String, RegisteredAdapter>,
    pub diagnostics: Vec<Vst3AdapterDiagnostic>,
    blocked: Vec<BlockedAdapter>,
}

impl AdapterRegistry {
    #[must_use]
    pub fn discover(app_root: &Path, extra: &[String]) -> Self {
        let mut registry = Self::default();
        let mut by_id = BTreeMap::<String, Vec<RegisteredAdapter>>::new();
        let mut seen = HashSet::new();
        for root in std::iter::once(app_root.join("adapter")).chain(extra.iter().map(PathBuf::from))
        {
            if !seen.insert(root.clone()) {
                continue;
            }
            let folders = match fs::read_dir(&root) {
                Ok(folders) => folders,
                Err(error) if error.kind() == ErrorKind::NotFound => continue,
                Err(error) => {
                    registry
                        .diagnostics
                        .push(diagnostic(&root, None, error.to_string()));
                    continue;
                }
            };

            for folder in folders {
                let path = match folder {
                    Ok(folder) => folder.path(),
                    Err(error) => {
                        registry
                            .diagnostics
                            .push(diagnostic(&root, None, error.to_string()));
                        continue;
                    }
                };
                if !path.is_dir() {
                    continue;
                }
                let mut manifest = match read_manifest(&path) {
                    Ok(Some(manifest)) => manifest,
                    Ok(None) => continue,
                    Err(error) => {
                        registry.diagnostics.push(diagnostic(&path, None, error));
                        continue;
                    }
                };
                let components = std::mem::take(&mut manifest.components);
                let mut register =
                    |binding: &Vst3AdapterManifest| match register_package(&path, binding) {
                        Ok(package) => by_id.entry(binding.id.clone()).or_default().push(package),
                        Err(error) => registry.block(&path, binding, error),
                    };
                register(&manifest);
                for component in components {
                    register(&Vst3AdapterManifest {
                        manifest_version: manifest.manifest_version,
                        runtime: manifest.runtime.clone(),
                        id: component.id,
                        plugin_match: component.plugin_match,
                        capabilities: component.capabilities,
                        components: vec![],
                    });
                }
            }
        }
        for (id, mut packages) in by_id {
            if packages.len() == 1 {
                registry.adapters.insert(id, packages.remove(0));
            } else {
                packages.sort_by(|a, b| a.package_dir.cmp(&b.package_dir));
                let paths = packages
                    .iter()
                    .map(|pkg| pkg.package_dir.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                for package in packages {
                    registry.block(
                        &package.package_dir,
                        &package.manifest,
                        format!("adapter ID '{id}' is declared by multiple packages: {paths}"),
                    );
                }
            }
        }
        registry.diagnostics.sort_by(|a, b| a.path.cmp(&b.path));
        registry
    }

    fn block(&mut self, path: &Path, manifest: &Vst3AdapterManifest, message: String) {
        let key = Vst3PluginKey {
            format: manifest.plugin_match.format,
            class_id: manifest.plugin_match.class_id.clone(),
        };
        if key.format == Vst3AdapterFormat::Vst3 && key.has_canonical_class_id() {
            self.blocked.push(BlockedAdapter {
                class_id: key.class_id,
                message: message.clone(),
            });
        }
        self.diagnostics
            .push(diagnostic(path, Some(manifest.id.clone()), message));
    }

    pub(crate) fn initializing_parameter_names(&self, class_id: &str) -> Vec<String> {
        let mut packages = self.matching(class_id, None);
        match (packages.next(), packages.next()) {
            (Some(package), None) if self.blocked_match(class_id).is_none() => package
                .manifest
                .plugin_match
                .initializing_parameter_names
                .clone(),
            _ => Vec::new(),
        }
    }

    pub(super) fn binding<'a>(
        &'a self,
        descriptor: &'a humhum_schema::Vst3PluginDescriptor,
    ) -> Result<Option<&'a RegisteredAdapter>, String> {
        let cid = descriptor
            .class_id
            .as_deref()
            .ok_or("instrument has no class ID")?;
        if let Some(error) = self.blocked_match(cid) {
            return Err(format!("matching adapter is unavailable: {error}"));
        }
        let mut packages = self.matching(cid, None);
        let Some(package) = packages.next() else {
            return Ok(None);
        };
        if packages.next().is_some() {
            return Err("multiple adapters match this VST3 installation".into());
        }
        Ok(Some(package))
    }

    pub(super) fn instrument(
        &self,
        descriptor: &humhum_schema::Vst3PluginDescriptor,
    ) -> Result<Option<RegisteredAdapter>, String> {
        let Some(package) = self.binding(descriptor)? else {
            return Ok(None);
        };
        let capabilities = [
            super::dispatch::LIST_INSTRUMENTS,
            super::dispatch::LOAD_INSTRUMENT,
        ]
        .map(|id| {
            package
                .manifest
                .capabilities
                .provides
                .iter()
                .any(|s| s == id)
        });
        if capabilities == [false, false] {
            return Ok(None);
        }
        if capabilities != [true, true] {
            return Err(
                "the matching adapter does not provide instrument listing and loading".into(),
            );
        }
        Ok(Some(package.clone()))
    }

    pub(super) fn blocked_match(&self, class_id: &str) -> Option<&str> {
        self.blocked
            .iter()
            .find(|a| a.class_id == class_id)
            .map(|a| a.message.as_str())
    }

    pub(super) fn matching<'a>(
        &'a self,
        class_id: &'a str,
        capability: Option<&'a str>,
    ) -> impl Iterator<Item = &'a RegisteredAdapter> {
        self.adapters.values().filter(move |a| {
            a.manifest.plugin_match.format == Vst3AdapterFormat::Vst3
                && a.manifest.plugin_match.class_id == class_id
                && capability.is_none_or(|id| {
                    a.manifest
                        .capabilities
                        .provides
                        .iter()
                        .any(|entry| entry == id)
                })
        })
    }
}

fn diagnostic(path: &Path, adapter_id: Option<String>, message: String) -> Vst3AdapterDiagnostic {
    Vst3AdapterDiagnostic {
        path: path.display().to_string(),
        adapter_id,
        message,
    }
}

fn read_manifest(path: &Path) -> Result<Option<Vst3AdapterManifest>, String> {
    let json = path.join("manifest.json");
    let toml = path.join("manifest.toml");
    let manifest: Vst3AdapterManifest = match fs::symlink_metadata(&json) {
        Ok(_) => {
            let content = fs::read_to_string(&json).map_err(|e| format!("manifest.json: {e}"))?;
            serde_json::from_str(&content).map_err(|e| format!("manifest.json: {e}"))?
        }
        Err(error) if error.kind() == ErrorKind::NotFound => match fs::read_to_string(&toml) {
            Ok(content) => toml::from_str(&content).map_err(|e| format!("manifest.toml: {e}"))?,
            Err(error) if error.kind() == ErrorKind::NotFound && !toml.is_symlink() => {
                return Ok(None);
            }
            Err(error) => return Err(format!("manifest.toml: {error}")),
        },
        Err(error) => return Err(format!("manifest.json: {error}")),
    };
    Ok(Some(manifest))
}

fn register_package(
    path: &Path,
    manifest: &Vst3AdapterManifest,
) -> Result<RegisteredAdapter, String> {
    validate_manifest(manifest)?;
    let package_dir = path
        .canonicalize()
        .map_err(|e| format!("adapter directory: {e}"))?;
    let entrypoint_path = Path::new(&manifest.runtime.entrypoint);
    if entrypoint_path.as_os_str().is_empty()
        || entrypoint_path
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err("runtime.entrypoint must be relative to the package".into());
    }
    let entrypoint = package_dir
        .join(entrypoint_path)
        .canonicalize()
        .map_err(|e| format!("runtime.entrypoint: {e}"))?;
    if !entrypoint.starts_with(&package_dir) || !entrypoint.is_file() {
        return Err("runtime.entrypoint must resolve to a file within the package".into());
    }
    Ok(RegisteredAdapter {
        manifest: manifest.clone(),
        package_dir,
        entrypoint,
    })
}

fn validate_manifest(manifest: &Vst3AdapterManifest) -> Result<(), String> {
    if manifest.manifest_version != ADAPTER_MANIFEST_VERSION {
        return Err(format!(
            "unsupported manifest_version {}",
            manifest.manifest_version
        ));
    }
    if manifest.runtime.protocol_version != ADAPTER_PROTOCOL_VERSION {
        return Err(format!(
            "unsupported runtime.protocol_version {}",
            manifest.runtime.protocol_version
        ));
    }
    let valid_token =
        |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || b".-_".contains(&byte);
    if manifest.id.is_empty() || !manifest.id.bytes().all(valid_token) {
        return Err("invalid adapter ID".into());
    }
    let key = Vst3PluginKey {
        format: manifest.plugin_match.format,
        class_id: manifest.plugin_match.class_id.clone(),
    };
    if !key.has_canonical_class_id() {
        return Err("match.class_id must be 32 uppercase hexadecimal characters".into());
    }
    let names = &manifest.plugin_match.initializing_parameter_names;
    if names.len() > 16 || names.iter().any(|s| s.trim().is_empty() || s.len() > 128) {
        return Err("invalid match.initializing_parameter_names".into());
    }
    let mut seen = HashSet::new();
    if manifest.capabilities.provides.is_empty() {
        return Err("capabilities.provides is empty".into());
    }
    let namespace = format!("{}/", manifest.id);
    for id in &manifest.capabilities.provides {
        let Some((operation, version)) = id.rsplit_once('@') else {
            return Err(format!("unversioned capability '{id}'"));
        };
        let operation = operation.strip_prefix(&namespace).unwrap_or(operation);
        if operation.is_empty()
            || !operation.bytes().all(valid_token)
            || !version
                .parse::<u32>()
                .is_ok_and(|number| number > 0 && number.to_string() == version)
        {
            return Err(format!("invalid capability ID '{id}'"));
        }
        if !seen.insert(id) {
            return Err(format!("duplicate capability '{id}'"));
        }
    }
    // Validate the declaration itself. Runtime dispatch uses component identity only.
    VersionReq::parse(&manifest.plugin_match.version).map_err(|e| format!("match.version: {e}"))?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;

    const CID: &str = "5653544E694B386B6F6E74616B742038";

    fn package(root: &Path, name: &str, id: &str) -> (PathBuf, Vst3AdapterManifest) {
        let path = root.join("adapter").join(name);
        fs::create_dir_all(path.join("bin")).unwrap();
        fs::write(path.join("bin").join("adapter.exe"), []).unwrap();
        let manifest = serde_json::from_value(serde_json::json!({
            "manifest_version": 1,
            "id": id,
            "match": { "format": "vst3", "class_id": CID, "version": ">=8.14,<9" },
            "runtime": { "kind": "process", "entrypoint": "bin/adapter.exe", "protocol_version": 1 },
            "capabilities": { "provides": ["instrument.list@1"] }
        })).unwrap();
        (path, manifest)
    }

    #[test]
    fn package_binds_components_independently() {
        let root = tempfile::tempdir().unwrap();
        let (path, manifest) = package(root.path(), "family", "one");
        let mut value = serde_json::to_value(manifest).unwrap();
        let other = "5653544E426134626174746572792034";
        value["components"] = serde_json::json!([{
            "id":"two", "match":{"class_id":other,"format":"vst3","version":"^4.3.0",
                "initializing_parameter_names":["Loading"]},
            "capabilities":{"provides":["instrument.list@1","instrument.load@1"]}
        }]);
        fs::write(
            path.join("manifest.json"),
            serde_json::to_vec(&value).unwrap(),
        )
        .unwrap();
        let registry = AdapterRegistry::discover(root.path(), &[]);
        assert!(registry.diagnostics.is_empty());
        let first = registry.matching(CID, None).next().unwrap();
        let second = registry.matching(other, None).next().unwrap();
        assert_eq!(first.entrypoint, second.entrypoint);
        assert_eq!(first.manifest.id, "one");
        assert!(registry.initializing_parameter_names(CID).is_empty());
        assert_eq!(registry.initializing_parameter_names(other), ["Loading"]);
        assert_eq!(second.manifest.id, "two");
        assert_eq!(first.manifest.capabilities.provides.len(), 1);
        assert_eq!(second.manifest.capabilities.provides.len(), 2);
    }

    #[test]
    fn chooses_json_then_toml_and_scans_one_level() {
        let root = tempfile::tempdir().unwrap();
        let (path, mut manifest) = package(root.path(), "有 空格", "toml-only");
        fs::write(
            path.join("manifest.toml"),
            toml::to_string(&manifest).unwrap(),
        )
        .unwrap();
        let (nested_path, nested) = package(root.path(), "outer/inner", "not-visible");
        fs::write(
            nested_path.join("manifest.json"),
            serde_json::to_vec(&nested).unwrap(),
        )
        .unwrap();

        let registry = AdapterRegistry::discover(root.path(), &[]);
        assert_eq!(registry.adapters.keys().collect::<Vec<_>>(), ["toml-only"]);
        assert!(registry.diagnostics.is_empty());
        assert_eq!(registry.matching(CID, Some("instrument.list@1")).count(), 1);
        assert_eq!(registry.matching(CID, Some("other@1")).count(), 0);

        manifest.id = "json-first".into();
        fs::write(
            path.join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        let registry = AdapterRegistry::discover(root.path(), &[]);
        assert_eq!(registry.adapters.keys().collect::<Vec<_>>(), ["json-first"]);

        fs::write(path.join("manifest.json"), "invalid").unwrap();
        let registry = AdapterRegistry::discover(root.path(), &[]);
        assert!(registry.adapters.is_empty());
        assert!(
            registry.diagnostics[0]
                .message
                .starts_with("manifest.json:")
        );
    }

    #[test]
    fn rejects_duplicate_ids_and_escaping_entrypoints() {
        let root = tempfile::tempdir().unwrap();
        for name in ["alpha", "beta"] {
            let (path, manifest) = package(root.path(), name, "duplicate");
            fs::write(
                path.join("manifest.json"),
                serde_json::to_vec(&manifest).unwrap(),
            )
            .unwrap();
        }
        let (path, mut manifest) = package(root.path(), "escape", "escape");
        manifest.runtime.entrypoint = "../alpha/bin/adapter.exe".into();
        fs::write(
            path.join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();

        let (path, manifest) = package(root.path(), "valid", "valid");
        fs::write(
            path.join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();

        let registry = AdapterRegistry::discover(root.path(), &[]);
        assert_eq!(registry.adapters.keys().collect::<Vec<_>>(), ["valid"]);
        assert_eq!(
            registry
                .diagnostics
                .iter()
                .filter(|d| d.adapter_id.as_deref() == Some("duplicate"))
                .count(),
            2
        );
        assert!(
            registry
                .diagnostics
                .iter()
                .any(|d| d.message.contains("must be relative"))
        );
    }
}
