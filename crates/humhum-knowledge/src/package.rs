use crate::{
    Error, Result, hash, invalid,
    model::{DIM, ModelInfo},
};
use humhum_schema::knowledge::{KnowledgeHit, KnowledgePack, KnowledgeText};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, fs::File, io::Read, path::Path};
use uuid::Uuid;
use zip::ZipArchive;

const MAX_ENTRIES: usize = 250_000;
const MAX_RECORD: usize = 32768;
const MAX_TEXT: u64 = 192 * 1024 * 1024;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Manifest {
    pub schema_version: u32,
    pub id: String,
    pub version: String,
    pub entries: usize,
    pub embedding: ModelInfo,
    entries_sha256: String,
    vectors_sha256: String,
}

impl Manifest {
    pub fn summary(&self) -> KnowledgePack {
        KnowledgePack {
            id: self.id.clone(),
            version: self.version.clone(),
            entries: self.entries,
            model: self.embedding.name.clone(),
            revision: self.embedding.revision.clone(),
            dimensions: self.embedding.dimensions,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Identity {
    pub class_id: String,
    pub root: String,
    pub relative: String,
    pub keys: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub(crate) struct Record {
    pub id: Uuid,
    pub kind: String,
    pub source: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub library: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub plugin: String,
    #[serde(default, rename = "match", skip_serializing_if = "Option::is_none")]
    pub identity: Option<Identity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vendor_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_hint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<Uuid>,
    #[serde(flatten)]
    pub text: KnowledgeText,
}

pub(crate) fn validate_text(t: &KnowledgeText) -> Result<()> {
    if t.title.trim().is_empty()
        || t.title.len() > 512
        || t.description.len() > 8192
        || t.category.len() > 128
        || [&t.tags, &t.aliases, &t.roles]
            .iter()
            .any(|xs| xs.len() > 128 || xs.iter().any(|s| s.trim().is_empty() || s.len() > 512))
        || serde_json::to_vec(t)?.len() > MAX_RECORD
    {
        return invalid("标题、分类、标签或描述超出限制");
    }
    Ok(())
}

impl Record {
    pub fn passage(&self) -> String {
        let t = &self.text;
        [
            t.title.as_str(),
            &self.library,
            &t.category,
            &t.aliases.join(" "),
            &t.tags.join(" "),
            &t.roles.join(" "),
            &t.description,
            &self.plugin,
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(". ")
    }

    pub fn hit(&self, edited: bool) -> KnowledgeHit {
        KnowledgeHit {
            id: self.id,
            title: self.text.title.clone(),
            kind: self.kind.clone(),
            plugin: self.plugin.clone(),
            library: self.library.clone(),
            source: self.source.clone(),
            category: self.text.category.clone(),
            tags: self.text.tags.clone(),
            roles: self.text.roles.clone(),
            description: self.text.description.clone(),
            profile_hint: self.profile_hint.clone(),
            edited,
        }
    }
}

pub(crate) struct Package {
    pub manifest: Manifest,
    pub rows: Vec<Record>,
    pub vectors: Vec<u8>,
    pub digest: String,
}

fn section(archive: &mut ZipArchive<File>, name: &str, max: u64) -> Result<Vec<u8>> {
    let file = archive.by_name(name)?;
    if !file.is_file() || file.size() > max || file.is_symlink() || file.encrypted() {
        return invalid(format!("知识包文件无效 {name}"));
    }
    let mut bytes = Vec::new();
    file.take(max + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max {
        return invalid(format!("知识包文件过大 {name}"));
    }
    Ok(bytes)
}

pub(crate) fn decode_vector(bytes: &[u8], dest: &mut Vec<f32>) -> Result<()> {
    if bytes.len() != DIM * 4 {
        return invalid("向量长度与模型不匹配");
    }
    let start = dest.len();
    dest.extend(
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])),
    );
    let norm: f32 = dest[start..].iter().map(|x| x * x).sum();
    if !(0.99..=1.01).contains(&norm) {
        return invalid("知识包包含非有限或未归一化的向量");
    }
    Ok(())
}

impl Package {
    pub fn read(path: &Path) -> Result<Self> {
        humhum_paths::require_absolute(path)?;
        let file = File::open(path)?;
        if file.metadata()?.len() > 640 * 1024 * 1024 {
            return invalid("知识包超过 640 MiB");
        }
        // Read named data streams only. No archive paths or third-party SQL reach the filesystem.
        let mut archive = ZipArchive::new(file)?;
        if archive.len() != 3 {
            return invalid("HKB 仅接受清单、条目和向量");
        }
        let bytes = section(&mut archive, "manifest.json", 16_384)?;
        let manifest: Manifest = serde_json::from_slice(&bytes)?;
        if manifest.schema_version != 1
            || !(1..=MAX_ENTRIES).contains(&manifest.entries)
            || manifest.id.is_empty()
            || manifest.id.len() > 128
            || !manifest
                .id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
            || semver::Version::parse(&manifest.version).is_err()
        {
            return invalid("知识库格式、条目数量、包名或版本无效");
        }
        manifest.embedding.validate()?;
        let entries = section(&mut archive, "entries.jsonl", MAX_TEXT)?;
        let len = manifest.entries * DIM * 4;
        let vectors = section(&mut archive, "vectors.bin", len as u64)?;
        if vectors.len() != len
            || hash(&entries) != manifest.entries_sha256
            || hash(&vectors) != manifest.vectors_sha256
        {
            return invalid("知识包内容指纹与清单不一致");
        }
        let mut tmp = Vec::with_capacity(DIM);
        for vector in vectors.as_chunks::<{ DIM * 4 }>().0 {
            tmp.clear();
            decode_vector(vector, &mut tmp)?;
        }
        let mut rows = Vec::with_capacity(manifest.entries);
        let mut unique = HashSet::new();
        let mut keys = HashSet::new();
        let mut instruments = HashSet::new();
        for line in std::str::from_utf8(&entries)
            .map_err(|e| Error::Invalid(e.to_string()))?
            .lines()
        {
            if line.len() > MAX_RECORD || rows.len() >= manifest.entries {
                return invalid("条目长度或数量超出清单限制");
            }
            let row: Record = serde_json::from_str(line)?;
            validate_text(&row.text)?;
            if row.id.is_nil()
                || !unique.insert(row.id)
                || row.source.trim().is_empty()
                || row.source.len() > 512
                || !matches!(
                    row.kind.as_str(),
                    "guide" | "plugin" | "instrument" | "preset" | "snapshot"
                )
            {
                return invalid(format!("知识条目无效或重复 {}", row.id));
            }
            if row.kind == "instrument" {
                instruments.insert(row.id);
            }
            if let Some(m) = &row.identity
                && (!matches!(row.kind.as_str(), "instrument" | "snapshot" | "preset")
                    || m.class_id.len() != 32
                    || !m.class_id.bytes().all(|b| b.is_ascii_hexdigit())
                    || m.keys.is_empty()
                    || m.keys.len() > 16
                    || m.relative.starts_with(['/', '\\'])
                    || m.relative.contains(':')
                    || m.relative.split(['/', '\\']).any(|s| s == "..")
                    || m.keys.iter().any(|k| {
                        k.is_empty()
                            || k.len() > 512
                            || !keys.insert((m.class_id.clone(), row.kind.clone(), k.clone()))
                    }))
            {
                return invalid(format!("音色标识无效或重复 {}", row.id));
            }
            rows.push(row);
        }
        if rows.len() != manifest.entries
            || rows
                .iter()
                .any(|r| r.parent.is_some_and(|p| !instruments.contains(&p)))
        {
            return invalid("知识条目数量错误或父乐器缺失");
        }
        Ok(Self {
            manifest,
            rows,
            vectors,
            digest: hash(&bytes),
        })
    }
}
