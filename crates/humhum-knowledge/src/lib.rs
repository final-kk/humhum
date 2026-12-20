//! Application-scoped knowledge. Called exclusively on the control plane.
mod model;
mod package;
mod search;
mod store;

use humhum_schema::knowledge::*;
use model::{Encoder, ModelFiles};
use package::Package;
use rusqlite::{Connection, params};
use search::Index;
pub use search::{BoundGroup, Ranking, Sound, SoundMatch};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};
use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Invalid(String),
    #[error("知识库文件错误 {0}")]
    Io(#[from] std::io::Error),
    #[error("知识库数据库错误 {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("知识库数据错误 {0}")]
    Json(#[from] serde_json::Error),
    #[error("无效的知识包 {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("知识 ID 错误 {0}")]
    Uuid(#[from] uuid::Error),
    #[error("知识库字段无效 {0}")]
    Field(#[from] rusqlite::types::FromSqlError),
}
pub type Result<T> = std::result::Result<T, Error>;
fn invalid<T>(reason: impl Into<String>) -> Result<T> {
    Err(Error::Invalid(reason.into()))
}
fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// Iteration order must be immutable for the lifetime of the catalog generation.
pub struct SoundGroup<I> {
    pub generation: Uuid,
    pub selected: bool,
    pub sounds: I,
}

pub struct Library {
    root: PathBuf,
    runtime: PathBuf,
    db: Option<Connection>,
    index: Option<Arc<Index>>,
    generation: u64,
    encoder: Option<Encoder>,
    groups: HashMap<Uuid, search::Offsets>,
}

impl Library {
    pub fn new(paths: &humhum_paths::AppPaths) -> Self {
        let filename = if cfg!(windows) {
            "onnxruntime.dll"
        } else if cfg!(target_os = "macos") {
            "libonnxruntime.dylib"
        } else {
            "libonnxruntime.so"
        };
        Self::at(paths.knowledge(), paths.install.join(filename))
    }

    fn at(root: PathBuf, runtime: PathBuf) -> Self {
        Self {
            root,
            runtime,
            db: None,
            index: None,
            generation: Uuid::new_v4().as_u128() as u64,
            encoder: None,
            groups: HashMap::new(),
        }
    }

    fn model_dir(&self) -> PathBuf {
        self.root.join("e5-small")
    }

    fn database(&self) -> PathBuf {
        self.root.join("knowledge.sqlite")
    }

    fn open(&mut self) -> Result<()> {
        if self.db.is_some() {
            return Ok(());
        }
        std::fs::create_dir_all(&self.root)?;
        humhum_paths::reject_link(&self.root)?;
        let path = self.database();
        if path.try_exists()? {
            humhum_paths::reject_link(&path)?;
        }
        let db = Connection::open(path)?;
        let version: i32 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if !matches!(version, 0 | 1) {
            return invalid("无法识别知识库的表结构版本");
        }
        if version == 0 {
            // 384 f32 values fit below SQLite's index overflow threshold with 8 KiB pages.
            db.pragma_update(None, "page_size", 8192)?;
            db.pragma_update(None, "auto_vacuum", "FULL")?;
        }
        db.pragma_update(None, "cache_size", -32768)?;
        db.execute_batch(include_str!("schema.sql"))?;
        self.db = Some(db);
        Ok(())
    }

    fn connection(&self) -> Result<&Connection> {
        self.db
            .as_ref()
            .ok_or_else(|| Error::Invalid("知识库尚未打开".into()))
    }

    fn snapshot(&mut self) -> Result<Arc<Index>> {
        if let Some(index) = &self.index {
            return Ok(index.clone());
        }
        let index = Arc::new(Index::load(self.connection()?)?);
        self.index = Some(index.clone());
        Ok(index)
    }

    fn changed(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.index = None;
        self.groups.clear();
    }

    fn ensure_encoder(&mut self) -> Result<()> {
        if self.encoder.is_none() && self.model_dir().join("model.json").try_exists()? {
            let files = ModelFiles::read(&self.model_dir())?;
            self.encoder = Some(Encoder::open(&files, &self.runtime)?);
        }
        Ok(())
    }

    /// No database creation or model initialization on an unconfigured search.
    fn active_index(&mut self) -> Result<Option<Arc<Index>>> {
        if self.db.is_none() && !self.database().try_exists()? {
            return Ok(None);
        }
        self.open()?;
        let index = self.snapshot()?;
        Ok((!index.rows.is_empty()).then_some(index))
    }

    pub fn rank_sounds<'a, I: IntoIterator<Item = Sound<'a>>>(
        &mut self,
        query: &str,
        category: Option<&str>,
        groups: impl IntoIterator<Item = SoundGroup<I>>,
    ) -> Result<Option<Ranking>> {
        let Some(index) = self.active_index()? else {
            return Ok(None);
        };
        // Each plugin scan publishes an immutable generation. Resolve opaque keys
        // only once, and retain no references to superseded catalog snapshots.
        let mut current = HashMap::new();
        let mut selected = HashMap::new();
        let mut available = vec![false; index.rows.len()];
        for group in groups {
            let key = group.generation;
            let cached = self.groups.remove(&key);
            if group.selected {
                let offsets = cached.unwrap_or_else(|| {
                    group
                        .sounds
                        .into_iter()
                        .map(|sound| index.linked(sound))
                        .collect::<search::Offsets>()
                });
                for &n in offsets.iter().flatten() {
                    available[n] = true;
                }
                selected.insert(key, offsets.clone());
                current.insert(key, offsets);
            } else if let Some(offsets) = cached {
                current.insert(key, offsets);
            }
        }
        self.groups = current;
        let mut result = self.rank(
            index,
            query,
            search::Filter {
                category,
                available: Some(&available),
                ..Default::default()
            },
        )?;
        if let Some(r) = &mut result {
            r.groups = selected;
        }
        Ok(result)
    }

    fn rank_text(&mut self, args: &SearchKnowledgeArgs) -> Result<Option<Ranking>> {
        let Some(index) = self.active_index()? else {
            return Ok(None);
        };
        self.rank(
            index,
            &args.query,
            search::Filter {
                kind: args.kind.as_deref(),
                role: args.role.as_deref(),
                ..Default::default()
            },
        )
    }

    fn rank(
        &mut self,
        index: Arc<Index>,
        query: &str,
        filter: search::Filter<'_>,
    ) -> Result<Option<Ranking>> {
        if query.len() > 2048 {
            return invalid("知识库检索内容过长");
        }
        let mut vector = None;
        let mut notice = None;
        if !query.trim().is_empty() {
            let encoded = self.ensure_encoder().and_then(|()| {
                self.encoder
                    .as_mut()
                    .map(|encoder| encoder.encode(query.trim(), true))
                    .transpose()
            });
            match encoded {
                Ok(Some(v)) => vector = Some(v),
                Ok(None) => {
                    notice = Some("未安装文本嵌入模型，正在使用 BM25 全文检索。".to_owned())
                }
                Err(e) => notice = Some(format!("嵌入模型不可用，正在使用 BM25 全文检索。{e}")),
            }
        }
        search::rank(
            self.connection()?,
            index,
            self.generation,
            query,
            vector.as_deref(),
            notice,
            filter,
        )
        .map(Some)
    }

    pub fn lookup_sound(&mut self, sound: Sound<'_>) -> Result<KnowledgeResults> {
        if self.db.is_none() && !self.database().try_exists()? {
            return Ok(KnowledgeResults {
                hits: vec![],
                notice: Some("未导入知识包".into()),
            });
        }
        self.open()?;
        let index = self.snapshot()?;
        let Some(n) = index.linked(sound) else {
            return Ok(KnowledgeResults {
                hits: vec![],
                notice: Some("该本机音色没有唯一对应的知识条目".into()),
            });
        };
        let row = &index.rows[n];
        Ok(KnowledgeResults {
            hits: vec![row.hit(index.edited.contains(&row.id))],
            notice: None,
        })
    }

    pub fn search(&mut self, args: &SearchKnowledgeArgs) -> Result<KnowledgeResults> {
        if args.query.trim().is_empty() {
            return invalid("请输入知识检索内容");
        }
        if let Some(ranking) = self.rank_text(args)? {
            ranking.results(args, false, None, 0)
        } else {
            Ok(KnowledgeResults {
                hits: vec![],
                notice: Some("未导入知识包".into()),
            })
        }
    }

    pub fn status(&mut self, sounds: &[Sound<'_>]) -> Result<KnowledgeStatus> {
        self.open()?;
        let index = self.snapshot()?;
        let installed = self.model_dir().join("model.json").try_exists()?;
        let notice = if installed && !self.runtime.is_file() {
            Some(format!("缺少 ONNX Runtime {}", self.runtime.display()))
        } else if !installed && !index.rows.is_empty() {
            Some("未安装嵌入模型，全文搜索可用".into())
        } else {
            None
        };
        Ok(KnowledgeStatus {
            packs: store::manifests(self.connection()?)?,
            edited: index.edited.len(),
            bound: index.bound(sounds).len(),
            sounds: index.rows.iter().filter(|e| e.identity.is_some()).count(),
            manual_bindings: index.manual.len(),
            vectors: index.vector_rows.len(),
            model_installed: installed,
            db_bytes: self.database().metadata()?.len(),
            notice,
        })
    }

    pub fn manage(
        &mut self,
        action: KnowledgeAction,
        sounds: &[Sound<'_>],
    ) -> Result<KnowledgeResponse> {
        use KnowledgeAction as A;
        use KnowledgeResponse as R;
        self.open()?;
        match action {
            A::Status => {}
            A::Preview { path } => {
                let pkg = Package::read(Path::new(&path))?;
                let db = self
                    .db
                    .as_mut()
                    .ok_or_else(|| Error::Invalid("数据库不可用".into()))?;
                return Ok(R::Preview(store::import(
                    db,
                    None,
                    pkg,
                    sounds,
                    Default::default(),
                    self.generation,
                )?));
            }
            A::Import {
                path,
                ticket,
                resolution,
                choices,
            } => {
                let pkg = Package::read(Path::new(&path))?;
                self.ensure_encoder()?;
                let db = self
                    .db
                    .as_mut()
                    .ok_or_else(|| Error::Invalid("数据库不可用".into()))?;
                store::import(
                    db,
                    self.encoder.as_mut(),
                    pkg,
                    sounds,
                    store::Choices {
                        ticket: Some(&ticket),
                        resolution,
                        fields: Some(&choices),
                    },
                    self.generation,
                )?;
                self.changed();
            }
            A::RemovePack { pack, version } => {
                store::remove_pack(
                    self.db
                        .as_mut()
                        .ok_or_else(|| Error::Invalid("数据库不可用".into()))?,
                    &pack,
                    &version,
                )?;
                self.changed();
            }
            A::InstallModel { directory } => {
                let root = Path::new(&directory);
                humhum_paths::require_absolute(root)?;
                let files = ModelFiles::read(root)?;
                let mut encoder = Encoder::open(&files, &self.runtime)?;
                encoder.encode("piano", true)?;
                files.save(&self.model_dir())?;
                store::rebuild_edits(
                    self.db
                        .as_mut()
                        .ok_or_else(|| Error::Invalid("数据库不可用".into()))?,
                    &mut encoder,
                )?;
                self.encoder = Some(encoder);
                self.changed();
            }
            A::RemoveModel => {
                let dir = self.model_dir();
                if dir.try_exists()? {
                    humhum_paths::reject_link(&dir)?;
                    for file in ["model.json", "tokenizer.json", "model.onnx"] {
                        let path = dir.join(file);
                        if path.try_exists()? {
                            humhum_paths::reject_link(&path)?;
                            std::fs::remove_file(path)?;
                        }
                    }
                }
                self.encoder = None;
                self.changed();
            }
            A::Browse {
                args,
                edited_only,
                unbound_only,
                offset,
            } => {
                let results = if let Some(r) = self.rank_text(&args)? {
                    let bound = unbound_only.then(|| r.index.bound(sounds));
                    r.results(&args, edited_only, bound.as_ref(), offset)?
                } else {
                    KnowledgeResults {
                        hits: vec![],
                        notice: None,
                    }
                };
                return Ok(R::Results(results));
            }
            A::Detail { id } => {
                let index = self.snapshot()?;
                return Ok(R::Detail(Box::new(store::detail(
                    self.connection()?,
                    &index,
                    id,
                    sounds,
                )?)));
            }
            A::Edit { id, revision, text } => {
                self.ensure_encoder()?;
                let db = self
                    .db
                    .as_mut()
                    .ok_or_else(|| Error::Invalid("数据库不可用".into()))?;
                store::edit(db, self.encoder.as_mut(), id, &revision, text)?;
                self.changed();
            }
            A::Bind { sound, id } => {
                if let Some(id) = id {
                    let Some(s) = sounds.iter().find(|s| s.id == sound) else {
                        return invalid("本机没有该音色");
                    };
                    let index = self.snapshot()?;
                    let row = index
                        .by_id
                        .get(&id)
                        .map(|&n| &index.rows[n])
                        .ok_or_else(|| Error::Invalid("无效知识 ID".into()))?;
                    if !row
                        .identity
                        .as_ref()
                        .is_some_and(|m| m.class_id == s.class_id && row.kind == s.kind)
                    {
                        return invalid("插件组件或音色类型不一致，不能手动关联");
                    }
                    self.connection()?.execute(
                        "INSERT OR REPLACE INTO bindings(sound,entry_id) VALUES(?,?)",
                        params![sound, id.to_string()],
                    )?;
                } else {
                    self.connection()?
                        .execute("DELETE FROM bindings WHERE sound=?", [sound])?;
                }
                self.changed();
            }
            A::ExportEdits { path } => store::export(self.connection()?, Path::new(&path))?,
        }
        Ok(R::Status(self.status(sounds)?))
    }
}

#[cfg(test)]
mod tests;
