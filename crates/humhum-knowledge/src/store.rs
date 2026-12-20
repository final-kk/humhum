use crate::{
    Error, Result, hash, invalid,
    model::{DIM, Encoder, MODEL_SHA},
    package::{Manifest, Package, Record, validate_text},
    search::{Index, Sound, fts_text},
};
use humhum_schema::knowledge::*;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use uuid::Uuid;

fn effective_text(text: &KnowledgeText) -> Result<Value> {
    let mut value = serde_json::to_value(text)?;
    for k in ["aliases", "tags", "roles"] {
        if value.get(k).is_none() {
            value[k] = Value::Array(vec![]);
        }
    }
    for k in ["category", "description"] {
        if value.get(k).is_none() {
            value[k] = Value::String(String::new());
        }
    }
    Ok(value)
}

fn merge(
    base: &KnowledgeText,
    local: &KnowledgeText,
    incoming: &KnowledgeText,
    id: Uuid,
    conflicts: &mut Vec<FieldConflict>,
    choices: &Choices<'_>,
) -> Result<KnowledgeText> {
    let base = effective_text(base)?;
    let local = effective_text(local)?;
    let mut new = effective_text(incoming)?;
    for k in [
        "title",
        "category",
        "aliases",
        "tags",
        "roles",
        "description",
    ] {
        if local[k] == base[k] || local[k] == new[k] {
            continue;
        }
        if new[k] != base[k] {
            conflicts.push(FieldConflict {
                id,
                title: incoming.title.clone(),
                field: k.into(),
                base: base[k].clone(),
                local: local[k].clone(),
                incoming: new[k].clone(),
            });
            if choices.get(id, k)? == Resolution::Incoming {
                continue;
            }
        }
        new[k] = local[k].clone();
    }
    Ok(serde_json::from_value(new)?)
}

#[derive(Default)]
pub(crate) struct Choices<'a> {
    pub ticket: Option<&'a str>,
    pub resolution: Option<Resolution>,
    pub fields: Option<&'a BTreeMap<String, Resolution>>,
}
impl Choices<'_> {
    fn get(&self, id: Uuid, k: &str) -> Result<Resolution> {
        if self.ticket.is_none() {
            return Ok(Resolution::Local);
        }
        self.fields
            .and_then(|m| m.get(&format!("{id}.{k}")).copied())
            .or(self.resolution)
            .ok_or_else(|| Error::Invalid("请先处理全部冲突".into()))
    }
}

pub(crate) fn index_text(db: &Connection, docid: i64, r: &Record) -> Result<()> {
    let t = &r.text;
    db.prepare_cached("INSERT INTO words(rowid,title,aliases,tags,library,description,roles) VALUES(?,?,?,?,?,?,?)")?
        .execute(params![docid,fts_text(&t.title),fts_text(&t.aliases.join(" ")),
            fts_text(&format!("{} {}",t.category,t.tags.join(" "))),
            fts_text(&format!("{} {}",r.library,r.plugin)),fts_text(&t.description),fts_text(&t.roles.join(" "))])?;
    Ok(())
}

fn overlay(db: &Connection, record: &Record, encoder: Option<&mut Encoder>) -> Result<()> {
    let data = encoder
        .map(|e| e.encode(&record.passage(), false))
        .transpose()?
        .map(|v| {
            v.into_iter()
                .flat_map(f32::to_le_bytes)
                .collect::<Vec<u8>>()
        });
    db.execute(
        "INSERT OR REPLACE INTO overrides(id,current,vector) VALUES(?,?,?)",
        params![
            record.id.to_string(),
            serde_json::to_string(&record.text)?,
            data
        ],
    )?;
    Ok(())
}

pub(crate) fn rebuild_edits(db: &mut Connection, encoder: &mut Encoder) -> Result<()> {
    let tx = db.transaction()?;
    {
        let mut stmt=tx.prepare("SELECT e.original,o.current FROM entries e JOIN overrides o USING(id) WHERE o.vector IS NULL")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let mut item: Record = serde_json::from_str(row.get_ref(0)?.as_str()?)?;
            item.text = serde_json::from_str(row.get_ref(1)?.as_str()?)?;
            let data: Vec<u8> = encoder
                .encode(&item.passage(), false)?
                .into_iter()
                .flat_map(f32::to_le_bytes)
                .collect();
            tx.execute(
                "UPDATE overrides SET vector=? WHERE id=?",
                params![data, item.id.to_string()],
            )?;
        }
    }
    tx.commit()?;
    Ok(())
}

pub(crate) fn manifests(db: &Connection) -> Result<Vec<KnowledgePack>> {
    let mut stmt = db.prepare("SELECT manifest FROM packs ORDER BY id")?;
    stmt.query_map([], |row| row.get::<_, String>(0))?
        .map(|s| Ok(serde_json::from_str::<Manifest>(&s?)?.summary()))
        .collect()
}

fn remove_entry(db: &Connection, docid: i64) -> Result<()> {
    db.prepare_cached("DELETE FROM words WHERE rowid=?")?
        .execute([docid])?;
    db.prepare_cached("DELETE FROM entries WHERE docid=?")?
        .execute([docid])?;
    Ok(())
}

pub(crate) fn remove_pack(db: &mut Connection, pack: &str, version: &str) -> Result<()> {
    let tx = db.transaction()?;
    let changed: i64 = tx.query_row(
        "SELECT COUNT(*) FROM overrides JOIN entries USING(id) WHERE pack_id=?",
        [pack],
        |r| r.get(0),
    )?;
    if changed > 0 {
        return invalid("知识包含本地修改，请导出贡献并恢复原版后再卸载");
    }
    tx.execute(
        "DELETE FROM words WHERE rowid IN (SELECT docid FROM entries WHERE pack_id=?)",
        [pack],
    )?;
    if tx.execute(
        "DELETE FROM packs WHERE id=? AND version=?",
        params![pack, version],
    )? != 1
    {
        return invalid("知识包版本已变化，请刷新");
    }
    tx.commit()?;
    Ok(())
}

pub(crate) fn detail(
    db: &Connection,
    index: &Index,
    id: Uuid,
    sounds: &[Sound<'_>],
) -> Result<KnowledgeDetail> {
    let &n = index
        .by_id
        .get(&id)
        .ok_or_else(|| Error::Invalid("找不到知识条目".into()))?;
    let r = &index.rows[n];
    let (json,pack,version,retired):(String,String,String,bool)=db.query_row(
        "SELECT e.original,e.pack_id,p.version,e.retired FROM entries e JOIN packs p ON p.id=e.pack_id WHERE e.id=?",
        [id.to_string()],|row|Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?)))?;
    let original = serde_json::from_str::<Record>(&json)?.text;
    let revision = hash(&serde_json::to_vec(&(&json, &r.text))?);
    let sounds = sounds
        .iter()
        .filter(|s| index.linked(**s) == Some(n))
        .map(|s| s.id.to_owned())
        .collect();
    let manual = index
        .manual
        .iter()
        .filter(|&(_, v)| *v == id)
        .map(|(k, _)| k.clone())
        .collect();
    let observed_version = r.observed_version.clone().or_else(|| {
        let cid = &r.identity.as_ref()?.class_id;
        index
            .rows
            .iter()
            .find(|x| x.class_id.as_ref() == Some(cid))?
            .observed_version
            .clone()
    });
    Ok(KnowledgeDetail {
        hit: r.hit(index.edited.contains(&id)),
        retired,
        original,
        current: r.text.clone(),
        pack,
        version,
        observed_version,
        library_version: r.library_version.clone(),
        vendor_id: r.vendor_id.clone(),
        parent: r.parent,
        sounds,
        manual,
        revision,
    })
}

pub(crate) fn edit(
    db: &mut Connection,
    encoder: Option<&mut Encoder>,
    id: Uuid,
    revision: &str,
    text: KnowledgeText,
) -> Result<()> {
    validate_text(&text)?;
    let tx = db.transaction()?;
    let key = id.to_string();
    let (docid,json,current,retired):(i64,String,Option<String>,bool)=tx.query_row(
        "SELECT e.docid,e.original,o.current,e.retired FROM entries e LEFT JOIN overrides o USING(id) WHERE e.id=?",
        [&key],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?;
    let mut row: Record = serde_json::from_str(&json)?;
    let prev = if let Some(s) = current {
        serde_json::from_str(&s)?
    } else {
        row.text.clone()
    };
    if hash(&serde_json::to_vec(&(&json, &prev))?) != revision {
        return invalid("条目已更新，请重新打开后编辑");
    }
    if row.text == text {
        if retired {
            remove_entry(&tx, docid)?;
            tx.commit()?;
            return Ok(());
        }
        tx.execute("DELETE FROM overrides WHERE id=?", [key])?;
    } else {
        row.text = text;
        overlay(&tx, &row, encoder)?;
    }
    tx.execute("DELETE FROM words WHERE rowid=?", [docid])?;
    index_text(&tx, docid, &row)?;
    tx.commit()?;
    Ok(())
}

pub(crate) fn export(db: &Connection, path: &std::path::Path) -> Result<()> {
    humhum_paths::require_absolute(path)?;
    if path.extension().and_then(|s| s.to_str()) != Some("json") {
        return invalid("请选择新的 .json 文件");
    }
    let mut stmt =
        db.prepare("SELECT id,original,current FROM entries JOIN overrides USING(id)")?;
    let mut rows = stmt.query([])?;
    let mut patch = BTreeMap::new();
    while let Some(row) = rows.next()? {
        let base =
            effective_text(&serde_json::from_str::<Record>(row.get_ref(1)?.as_str()?)?.text)?;
        let mut current = effective_text(&serde_json::from_str(row.get_ref(2)?.as_str()?)?)?;
        if let Some(obj) = current.as_object_mut() {
            obj.retain(|k, v| *v != base[k]);
        }
        patch.insert(row.get::<_, String>(0)?, current);
    }
    let bytes = serde_json::to_vec_pretty(&patch)?;
    let mut file = std::fs::File::create_new(path)?;
    std::io::Write::write_all(&mut file, &bytes)?;
    file.sync_all()?;
    Ok(())
}

struct Existing {
    docid: i64,
    old: String,
    changed: Option<KnowledgeText>,
}

pub(crate) fn import(
    db: &mut Connection,
    mut encoder: Option<&mut Encoder>,
    package: Package,
    sounds: &[Sound<'_>],
    choices: Choices<'_>,
    generation: u64,
) -> Result<KnowledgePreview> {
    let manifest = &package.manifest;
    let ticket = hash(format!("{}:{generation}", package.digest).as_bytes());
    if choices.ticket.is_some_and(|s| s != ticket) {
        return invalid("知识包或本地修改有变，请重新预览");
    }
    let write = choices.ticket.is_some();
    let tx = db.transaction()?;
    let mut existing = HashMap::new();
    {
        let mut stmt=tx.prepare("SELECT docid,original,e.id,current FROM entries e LEFT JOIN overrides USING(id) WHERE pack_id=?")?;
        let mut rows = stmt.query([&manifest.id])?;
        while let Some(row) = rows.next()? {
            existing.insert(
                Uuid::parse_str(row.get_ref(2)?.as_str()?)?,
                Existing {
                    docid: row.get(0)?,
                    old: row.get(1)?,
                    changed: row
                        .get_ref(3)?
                        .as_str_or_null()?
                        .map(serde_json::from_str)
                        .transpose()?,
                },
            );
        }
    }
    let sound_keys = sounds
        .iter()
        .map(|s| (s.class_id, s.kind, s.key))
        .collect::<HashSet<_>>();
    let mut report = KnowledgePreview {
        pack: manifest.summary(),
        ticket,
        added: 0,
        changed: 0,
        removed: 0,
        retained: 0,
        matched: 0,
        conflicts: vec![],
    };
    if write {
        tx.execute("INSERT INTO packs(id,version,manifest,fingerprint) VALUES(?,?,?,?)
            ON CONFLICT(id) DO UPDATE SET version=excluded.version,manifest=excluded.manifest,fingerprint=excluded.fingerprint,imported_at=unixepoch()",
            params![manifest.id,manifest.version,serde_json::to_string(manifest)?,package.digest])?;
    }
    for (mut row, vector) in package
        .rows
        .into_iter()
        .zip(package.vectors.as_chunks::<{ DIM * 4 }>().0)
    {
        let id = row.id.to_string();
        if row.identity.as_ref().is_some_and(|m| {
            m.keys.iter().any(|key| {
                sound_keys.contains(&(m.class_id.as_str(), row.kind.as_str(), key.as_str()))
            })
        }) {
            report.matched += 1;
        }
        let original = serde_json::to_string(&row)?;
        let old = existing.remove(&row.id);
        let mut customized = false;
        if let Some(e) = &old {
            if original != e.old {
                report.changed += 1;
            }
            if let Some(ref local) = e.changed {
                let base = serde_json::from_str::<Record>(&e.old)?.text;
                let merged = merge(
                    &base,
                    local,
                    &row.text,
                    row.id,
                    &mut report.conflicts,
                    &choices,
                )?;
                if merged != row.text {
                    customized = true;
                    report.retained += 1;
                    row.text = merged;
                }
            }
        } else {
            report.added += 1;
            if tx
                .prepare_cached("SELECT pack_id FROM entries WHERE id=?")?
                .query_row([&id], |r| r.get::<_, String>(0))
                .optional()?
                .is_some()
            {
                return invalid(format!("其他知识包已占用条目 ID {id}"));
            }
        }
        if !write {
            continue;
        }
        let docid = if let Some(e) = old {
            tx.prepare_cached("DELETE FROM words WHERE rowid=?")?
                .execute([e.docid])?;
            tx.prepare_cached("UPDATE entries SET kind=?,original=?,retired=0 WHERE docid=?")?
                .execute(params![row.kind, original, e.docid])?;
            if e.changed.is_some() && !customized {
                tx.execute("DELETE FROM overrides WHERE id=?", [&id])?;
            }
            e.docid
        } else {
            tx.prepare_cached("INSERT INTO entries(id,pack_id,kind,original) VALUES(?,?,?,?)")?
                .insert(params![id, manifest.id, row.kind, original])?
        };
        if customized {
            overlay(&tx, &row, encoder.as_deref_mut())?;
        }
        tx.prepare_cached("INSERT OR REPLACE INTO embeddings(entry_id,space,model_sha256,vector) VALUES(?,'text',?,?)")?
            .execute(params![id,MODEL_SHA,vector])?;
        index_text(&tx, docid, &row)?;
    }
    for (id, entry) in existing {
        if let Some(local) = entry.changed {
            report.conflicts.push(FieldConflict {
                id,
                title: local.title.clone(),
                field: "deleted".into(),
                base: serde_json::to_value(serde_json::from_str::<Record>(&entry.old)?.text)?,
                local: serde_json::to_value(&local)?,
                incoming: Value::Null,
            });
            if choices.get(id, "deleted")? == Resolution::Local {
                if write {
                    tx.execute("UPDATE entries SET retired=1 WHERE docid=?", [entry.docid])?;
                }
                report.retained += 1;
                continue;
            }
        }
        report.removed += 1;
        if write {
            remove_entry(&tx, entry.docid)?;
        }
    }
    report.conflicts.sort_by_key(|c| c.id);
    if write {
        tx.commit()?;
    }
    Ok(report)
}
