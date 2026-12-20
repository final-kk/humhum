use super::catalog::Row;
use super::dispatch::instrument_config;
use crate::service::HumhumGrpcService;
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use humhum_schema::Vst3PluginDescriptor;
use humhum_worker_ipc::{StandardInstrumentSelection, Vst3Program};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use tonic::Status;

const MAX_PRESET_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum StandardChoice {
    Program(Vst3Program),
    Preset(FilePreset),
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct FilePreset {
    key: String,
    name: String,
    path: PathBuf,
}

pub(crate) type PresetCatalog = HashMap<String, Vec<FilePreset>>;

pub(crate) fn preset_catalog(app_root: &Path, extra: &[String]) -> PresetCatalog {
    let mut roots: Vec<PathBuf> = [
        dirs::document_dir(),
        dirs::config_dir(),
        std::env::var_os("ProgramData").map(PathBuf::from),
        Some(app_root.to_owned()),
    ]
    .into_iter()
    .flatten()
    .map(|p| p.join("VST3 Presets"))
    .collect();
    roots.extend(extra.iter().map(PathBuf::from));
    let mut catalog: PresetCatalog = HashMap::new();
    let mut visited = HashSet::new();
    for root in roots {
        collect_presets(root, &mut visited, &mut catalog);
    }
    catalog
}

fn collect_presets(root: PathBuf, visited: &mut HashSet<PathBuf>, catalog: &mut PresetCatalog) {
    let mut dirs = vec![root];
    while let Some(dir) = dirs.pop() {
        let Ok(dir) = dir.canonicalize() else {
            continue;
        };
        if !visited.insert(dir.clone()) {
            continue;
        }
        let Ok(children) = fs::read_dir(dir) else {
            continue;
        };
        for entry in children.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() {
                dirs.push(path);
            } else if kind.is_file()
                && path
                    .extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("vstpreset"))
                && let Ok((cid, preset)) = inspect_preset(path)
            {
                catalog.entry(cid).or_default().push(preset);
            }
        }
    }
}

fn inspect_preset(path: PathBuf) -> io::Result<(String, FilePreset)> {
    let mut file = File::open(&path)?;
    let metadata = file.metadata()?;
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "invalid VST3 preset");
    if !(56..=MAX_PRESET_BYTES).contains(&metadata.len()) {
        return Err(invalid());
    }
    let mut header = [0u8; 48];
    file.read_exact(&mut header)?;
    let class_id = &header[8..40];
    let list_offset = u64::from_le_bytes(header[40..48].try_into().unwrap());
    if &header[0..4] != b"VST3"
        || u32::from_le_bytes(header[4..8].try_into().unwrap()) != 1
        || !class_id.iter().all(u8::is_ascii_hexdigit)
        || !(48..=metadata.len() - 8).contains(&list_offset)
    {
        return Err(invalid());
    }
    file.seek(SeekFrom::Start(list_offset))?;
    let mut list = [0u8; 8];
    file.read_exact(&mut list)?;
    let count = u32::from_le_bytes(list[4..8].try_into().unwrap());
    if &list[..4] != b"List"
        || count == 0
        || list_offset + 8 + u64::from(count) * 20 > metadata.len()
    {
        return Err(invalid());
    }
    let mut component = false;
    for _ in 0..count {
        let mut chunk = [0u8; 20];
        file.read_exact(&mut chunk)?;
        let offset = u64::from_le_bytes(chunk[4..12].try_into().unwrap());
        let length = u64::from_le_bytes(chunk[12..20].try_into().unwrap());
        if offset < 48 || offset > list_offset || length > list_offset - offset {
            return Err(invalid());
        }
        component |= &chunk[..4] == b"Comp" && length > 0;
    }
    if !component {
        return Err(invalid());
    }
    let cid = String::from_utf8_lossy(class_id).to_ascii_uppercase();
    let name = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().trim().to_owned())
        .filter(|name| !name.is_empty())
        .ok_or_else(invalid)?;
    let key = file_key(&path, &metadata)?;
    Ok((cid, FilePreset { key, name, path }))
}

fn file_key(path: &Path, metadata: &fs::Metadata) -> io::Result<String> {
    let mut hasher = Sha256::new();
    hasher.update(path.as_os_str().as_encoded_bytes());
    hasher.update(metadata.len().to_le_bytes());
    let modified = metadata.modified()?;
    let (sign, duration) = match modified.duration_since(std::time::UNIX_EPOCH) {
        Ok(duration) => (1u8, duration),
        Err(error) => (0, error.duration()),
    };
    hasher.update([sign]);
    hasher.update(duration.as_nanos().to_le_bytes());
    Ok(URL_SAFE_NO_PAD.encode(hasher.finalize()))
}

impl FilePreset {
    fn stage(&self, scratch: &Path) -> Result<tempfile::NamedTempFile, Status> {
        let stage = || -> io::Result<_> {
            let file = File::open(&self.path)?;
            let before = file.metadata()?;
            if file_key(&self.path, &before)? != self.key {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "preset changed"));
            }
            let mut file = file.take(MAX_PRESET_BYTES + 1);
            let mut staged = tempfile::Builder::new()
                .suffix(".vstpreset")
                .tempfile_in(scratch)?;
            let size = io::copy(&mut file, staged.as_file_mut())?;
            if size != before.len()
                || file_key(&self.path, &file.get_ref().metadata()?)? != self.key
            {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "preset changed"));
            }
            staged.flush()?;
            Ok(staged)
        };
        stage().map_err(|error| {
            Status::failed_precondition(format!(
                "could not read the selected VST3 preset; search again: {error}"
            ))
        })
    }
}

impl StandardChoice {
    pub(super) fn prepare(
        self,
        scratch: &Path,
    ) -> Result<
        (
            StandardInstrumentSelection,
            String,
            Option<String>,
            Option<tempfile::NamedTempFile>,
        ),
        Status,
    > {
        match self {
            Self::Program(program) => Ok((
                StandardInstrumentSelection::Program {
                    param_id: program.param_id,
                    list_id: program.list_id,
                    index: program.index,
                    name: program.name.clone(),
                },
                program.name,
                Some(program.list_name).filter(|name| !name.is_empty()),
                None,
            )),
            Self::Preset(preset) => {
                let staged = preset.stage(scratch)?;
                Ok((
                    StandardInstrumentSelection::Preset {
                        path: staged.path().to_string_lossy().into_owned(),
                    },
                    preset.name,
                    Some("VST3 Presets".into()),
                    Some(staged),
                ))
            }
        }
    }
}

fn category_for(descriptor: &Vst3PluginDescriptor) -> Option<&'static str> {
    descriptor.category.split('|').find_map(|entry| {
        match entry.trim().to_ascii_lowercase().as_str() {
            "drum" | "percussion" => Some("drums"),
            "piano" | "keyboard" | "organ" | "synth" => Some("keys"),
            "bass" => Some("bass"),
            "strings" => Some("strings"),
            "guitar" => Some("guitar"),
            "brass" => Some("brass"),
            "woodwinds" => Some("woodwinds"),
            _ => None,
        }
    })
}

impl HumhumGrpcService {
    pub(super) fn standard_catalog_rows(
        &self,
        descriptor: &Vst3PluginDescriptor,
        presets: &[FilePreset],
        skip_programs: bool,
    ) -> Result<(Vec<Row>, Option<String>), String> {
        let category = category_for(descriptor).map(str::to_owned);
        if !descriptor.is_instrument {
            return Ok((vec![], None));
        }
        let programs = if skip_programs {
            Ok(Vec::new())
        } else {
            self.shared
                .vst3
                .list_standard_programs(&instrument_config(descriptor), &descriptor.version)
        };
        let (programs, warning) = match programs {
            Ok(programs) => (programs, None),
            Err(error) => (
                vec![],
                Some(format!("{} VST3 program list: {error}", descriptor.name)),
            ),
        };
        let programs = programs
            .into_iter()
            .filter(|p| meaningful(&p.name))
            .map(|p| {
                (
                    p.name.clone(),
                    Some(p.list_name.clone()).filter(|name| !name.is_empty()),
                    "vst3_program",
                    StandardChoice::Program(p),
                )
            });
        let files = presets.iter().map(|p| {
            (
                p.name.clone(),
                None,
                "vst3_preset",
                StandardChoice::Preset(p.clone()),
            )
        });
        let rows = programs
            .chain(files)
            .map(|(name, library, kind, choice)| {
                let locator = serde_json::to_value(choice).map_err(|e| e.to_string())?;
                let local_key = format!("{:x}", Sha256::digest(locator.to_string()));
                Ok(Row {
                    local_key,
                    name,
                    library,
                    kind: kind.into(),
                    category: category.clone(),
                    locator,
                    parent: None,
                    keywords: String::new(),
                    ..Default::default()
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok((rows, warning))
    }
}

fn meaningful(name: &str) -> bool {
    let normalized = name.trim().to_ascii_lowercase();
    if matches!(normalized.as_str(), "" | "<disabled>" | "<empty>") {
        return false;
    }
    if let Some((ch, number)) = normalized
        .strip_prefix("program change ")
        .unwrap_or(&normalized)
        .strip_prefix("midi channel ")
        .and_then(|s| s.split_once(" program "))
    {
        return ch.parse::<u32>().is_err() || number.parse::<u32>().is_err();
    }
    true
}

#[test]
fn skips_empty_program_slots() {
    assert!(!meaningful("MIDI channel 0 program 0"));
    assert!(!meaningful("<disabled>"));
    assert!(!meaningful("Program Change MIDI channel 15 program 127"));
    assert!(meaningful("Program Change Piano"));
    assert!(meaningful("Grand Piano"));
}
