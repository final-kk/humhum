use super::*;
use crate::model::{DIM, MODEL_SHA};
use humhum_schema::knowledge::{KnowledgeAction as A, KnowledgeResponse as R};
use serde_json::{Value, json};
use std::io::Write;
use tempfile::TempDir;

const ID: &str = "6aea5a33-0b1c-4db1-9008-695364e33554";
const GUIDE: &str = "59d5d109-39d3-48c5-9fe6-aac62d5b3b1e";
const CID: &str = "0123456789ABCDEF0123456789ABCDEF";
const SOUND: Sound<'static> = Sound {
    id: "i_new-machine",
    key: "adapter_1",
    kind: "instrument",
    class_id: CID,
};
const MISSING: Sound<'static> = Sound {
    id: "i_different",
    key: "adapter_2",
    kind: "instrument",
    class_id: CID,
};

fn group<const N: usize>(sounds: [Sound<'static>; N]) -> [SoundGroup<[Sound<'static>; N]>; 1] {
    [SoundGroup {
        generation: Uuid::new_v4(),
        selected: true,
        sounds,
    }]
}

fn record() -> Value {
    json!({"id":ID,"kind":"instrument","plugin":"Sampler","title":"Nightingale",
        "source":"test","library":"Concert","category":"keys","aliases":["钢琴","piano"],
        "tags":["Grand Piano"],"roles":["harmony"],
        "match":{"class_id":CID,"root":"factory","relative":"Piano.nki","keys":["adapter_1"]}})
}
fn guide() -> Value {
    json!({"id":GUIDE,"kind":"guide","title":"弦乐配器","source":"test","description":"在歌唱的停顿处安排副旋律","roles":["melody"]})
}
fn make(path: &Path, version: &str, items: &[Value], corrupt: bool) -> String {
    let entries = items
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    let mut vectors = vec![0; items.len() * 4 * DIM];
    for v in vectors.as_chunks_mut::<{ 4 * DIM }>().0 {
        v[..4].copy_from_slice(&1f32.to_le_bytes());
    }
    let manifest = json!({
        "id":"org.example.kb", "version":version, "schema_version":1,"entries":items.len(),
        "embedding":{"dimensions":DIM,"engine":"e5-mean-l2-v1","max_tokens":128,
            "model_sha256":MODEL_SHA,"name":"intfloat/multilingual-e5-small",
            "revision":"614241f622f53c4eeff9890bdc4f31cfecc418b3",
            "tokenizer_sha256":"0b44a9d7b51c3c62626640cda0e2c2f70fdacdc25bbbd68038369d14ebdf4c39"},
        "entries_sha256":hash(entries.as_bytes()),"vectors_sha256":hash(&vectors)
    });
    if corrupt {
        vectors[0] = 1;
    }
    let mut out = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    for (name, content) in [
        ("manifest.json", manifest.to_string().into_bytes()),
        ("entries.jsonl", entries.into_bytes()),
        ("vectors.bin", vectors),
    ] {
        out.start_file(
            name,
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored),
        )
        .unwrap();
        out.write_all(&content).unwrap();
    }
    out.finish().unwrap();
    path.to_str().unwrap().into()
}

fn setup() -> (TempDir, Library, String) {
    let dir = tempfile::tempdir().unwrap();
    let mut lib = Library::at(dir.path().join("knowledge"), dir.path().join("no-runtime"));
    assert!(lib.rank_sounds("abc", None, group([])).unwrap().is_none());
    assert!(!lib.database().exists());
    let path = make(
        &dir.path().join("pack.hkb"),
        "1.0.0",
        &[record(), guide()],
        false,
    );
    let p = preview(&mut lib, &path);
    assert_eq!(p.matched, 1);
    assert_eq!(p.added, 2);
    assert!(lib.status(&[]).unwrap().packs.is_empty());
    lib.manage(install(&path, &p, None), &[SOUND]).unwrap();
    (dir, lib, path)
}
fn preview(lib: &mut Library, path: &str) -> KnowledgePreview {
    let R::Preview(p) = lib
        .manage(A::Preview { path: path.into() }, &[SOUND])
        .unwrap()
    else {
        panic!("expected preview")
    };
    p
}
fn install(path: &str, p: &KnowledgePreview, resolution: Option<Resolution>) -> A {
    A::Import {
        path: path.into(),
        ticket: p.ticket.clone(),
        resolution,
        choices: Default::default(),
    }
}
fn detail(lib: &mut Library) -> Box<KnowledgeDetail> {
    let R::Detail(d) = lib
        .manage(
            A::Detail {
                id: ID.parse().unwrap(),
            },
            &[SOUND, MISSING],
        )
        .unwrap()
    else {
        panic!("expected detail")
    };
    d
}
fn query(q: &str) -> SearchKnowledgeArgs {
    SearchKnowledgeArgs {
        query: q.into(),
        ..Default::default()
    }
}
fn edit(lib: &mut Library, title: &str) {
    let d = detail(lib);
    let mut text = d.current;
    text.title = title.into();
    lib.manage(
        A::Edit {
            id: d.hit.id,
            revision: d.revision,
            text,
        },
        &[],
    )
    .unwrap();
}

#[test]
fn fts_survives_restart_and_never_invents_an_installation() {
    let (_dir, lib, _) = setup();
    let mut restored = Library::at(lib.root.clone(), lib.runtime.clone());
    drop(lib);
    let groups = group([
        SOUND,
        MISSING,
        Sound {
            class_id: "different",
            ..SOUND
        },
        Sound {
            kind: "snapshot",
            ..SOUND
        },
    ]);
    let key = groups[0].generation;
    let rank = restored.rank_sounds("钢琴", None, groups).unwrap().unwrap();
    let bound = rank.group(key).unwrap();
    assert!(bound.get(0).unwrap().score > 0);
    for n in 1..4 {
        assert!(bound.get(n).is_none());
    }
    assert!(rank.notice.as_ref().unwrap().contains("BM25"));
    assert_eq!(
        restored.search(&query("钢琴")).unwrap().hits[0].title,
        "Nightingale"
    );
    let mut args = query("给弦乐写副旋律");
    args.role = Some("melody".into());
    args.kind = Some("guide".into());
    assert_eq!(
        restored.search(&args).unwrap().hits[0].id.to_string(),
        GUIDE
    );
    assert!(restored.search(&query("\" OR (*) NOT :-")).is_ok());
    assert!(restored.search(&query(&"x".repeat(2050))).is_err());
    args.limit = Some(0);
    assert!(restored.search(&args).is_err());
    let s = restored.status(&[SOUND, MISSING]).unwrap();
    assert_eq!((s.bound, s.vectors, s.sounds), (1, 2, 1));
}

#[test]
fn local_corrections_merge_per_field_and_require_a_current_preview() {
    let (dir, mut lib, path) = setup();
    let old = detail(&mut lib);
    let previous = preview(&mut lib, &path);
    edit(&mut lib, "Midnight");
    assert!(lib.manage(install(&path, &previous, None), &[]).is_err());
    assert!(
        lib.manage(
            A::Edit {
                id: old.hit.id,
                revision: old.revision,
                text: old.current
            },
            &[]
        )
        .is_err()
    );
    assert_eq!(lib.status(&[]).unwrap().vectors, 1);
    let patch = dir.path().join("contribution.json");
    lib.manage(
        A::ExportEdits {
            path: patch.display().to_string(),
        },
        &[],
    )
    .unwrap();
    let fields: Value = serde_json::from_slice(&std::fs::read(patch).unwrap()).unwrap();
    assert_eq!(fields[ID], json!({"title":"Midnight"}));
    let mut item = record();
    item["description"] = json!("Verified text");
    make(Path::new(&path), "1.1.0", &[item.clone(), guide()], false);
    let p = preview(&mut lib, &path);
    assert!(p.conflicts.is_empty());
    lib.manage(install(&path, &p, None), &[]).unwrap();
    let d = detail(&mut lib);
    assert_eq!(d.current.title, "Midnight");
    assert_eq!(d.current.description, "Verified text");
    item["title"] = json!("Dawn");
    make(Path::new(&path), "1.2.0", &[item, guide()], false);
    let p = preview(&mut lib, &path);
    assert_eq!(p.conflicts[0].field, "title");
    assert!(lib.manage(install(&path, &p, None), &[]).is_err());
    assert_eq!(detail(&mut lib).version, "1.1.0");
    lib.manage(install(&path, &p, Some(Resolution::Incoming)), &[])
        .unwrap();
    let d = detail(&mut lib);
    assert_eq!(d.current.title, "Dawn");
    assert!(!d.hit.edited);
    assert_eq!(lib.status(&[]).unwrap().vectors, 2);
    assert!(lib.search(&query("Midnight")).unwrap().hits.is_empty());
}

#[test]
fn edited_deletion_requires_a_decision_and_cannot_be_silently_uninstalled() {
    let (_dir, mut lib, path) = setup();
    edit(&mut lib, "Retained");
    make(Path::new(&path), "2.0.0", &[guide()], false);
    let p = preview(&mut lib, &path);
    assert_eq!(p.conflicts[0].field, "deleted");
    lib.manage(install(&path, &p, Some(Resolution::Local)), &[])
        .unwrap();
    assert_eq!(detail(&mut lib).current.title, "Retained");
    assert!(detail(&mut lib).retired);
    let remove = A::RemovePack {
        pack: p.pack.id,
        version: p.pack.version,
    };
    assert!(lib.manage(remove.clone(), &[]).is_err());
    let d = detail(&mut lib);
    lib.manage(
        A::Edit {
            id: d.hit.id,
            revision: d.revision,
            text: d.original,
        },
        &[],
    )
    .unwrap();
    lib.manage(remove, &[]).unwrap();
    assert!(lib.status(&[]).unwrap().packs.is_empty());
    assert!(lib.search(&query("弦乐")).unwrap().hits.is_empty());
}

#[test]
fn malformed_package_and_manual_links_are_isolated() {
    let (_dir, mut lib, path) = setup();
    for (items, corrupt) in [
        (vec![record()], true),
        (vec![record(), record()], false),
        (
            {
                let mut row = record();
                row["match"]["relative"] = json!("../not-allowed");
                vec![row]
            },
            false,
        ),
    ] {
        make(Path::new(&path), "1.0.1", &items, corrupt);
        assert!(lib.manage(A::Preview { path: path.clone() }, &[]).is_err());
    }
    let id = ID.parse::<Uuid>().unwrap();
    let bind = A::Bind {
        sound: MISSING.id.into(),
        id: Some(id),
    };
    assert!(lib.manage(bind.clone(), &[SOUND]).is_err());
    assert!(
        lib.manage(
            bind.clone(),
            &[Sound {
                class_id: "another",
                ..MISSING
            }]
        )
        .is_err()
    );
    lib.manage(bind, &[MISSING]).unwrap();
    assert_eq!(detail(&mut lib).manual, [MISSING.id]);
    lib.manage(
        A::Bind {
            sound: MISSING.id.into(),
            id: None,
        },
        &[],
    )
    .unwrap();
    assert!(detail(&mut lib).manual.is_empty());
    assert_eq!(lib.status(&[SOUND]).unwrap().bound, 1);
}
#[test]
fn lexical_results_keep_working_if_the_model_is_corrupt() {
    let (_dir, mut lib, _) = setup();
    std::fs::create_dir_all(lib.model_dir()).unwrap();
    std::fs::write(lib.model_dir().join("model.json"), "{}").unwrap();
    let result = lib.search(&query("Nightingale")).unwrap();
    assert_eq!(result.hits[0].title, "Nightingale");
    assert!(result.notice.unwrap().contains("不可用"));
}

#[test]
fn semantic_candidates_are_scoped_before_ranking_and_require_evidence() {
    let (_dir, mut lib, _) = setup();
    let index = lib.active_index().unwrap().unwrap();
    let mut vector = vec![0.; DIM];
    vector[0] = 1.;
    // Fixture embeddings are the first basis vector. No literal tokens match this request.
    let q = "a soft velvet timbre";
    assert!(lib.search(&query(q)).unwrap().hits.is_empty());
    let semantic = search::rank(
        lib.connection().unwrap(),
        index.clone(),
        0,
        q,
        Some(&vector),
        None,
        search::Filter {
            role: Some("harmony"),
            ..Default::default()
        },
    )
    .unwrap();
    let hits = semantic.results(&query(q), false, None, 0).unwrap().hits;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id.to_string(), ID);
    vector.swap(0, 1);
    let unrelated = search::rank(
        lib.connection().unwrap(),
        index,
        0,
        q,
        Some(&vector),
        None,
        Default::default(),
    )
    .unwrap();
    assert!(
        unrelated
            .results(&query(q), false, None, 0)
            .unwrap()
            .hits
            .is_empty()
    );
    let uninstalled = lib
        .rank_sounds("Nightingale", None, group([MISSING]))
        .unwrap()
        .unwrap();
    assert!(
        uninstalled
            .results(&query("Nightingale"), false, None, 0)
            .unwrap()
            .hits
            .is_empty()
    );
}

#[test]
fn slow_pad_filter_only_relies_on_evidence_in_the_current_catalog() {
    let dir = tempfile::tempdir().unwrap();
    let mut lib = Library::at(dir.path().join("knowledge"), dir.path().join("no-runtime"));
    let mut pad = record();
    pad["category"] = json!("pad");
    pad["tags"] = json!(["Synth Pad", "Evolving"]);
    let mut slow = pad.clone();
    slow["id"] = json!(GUIDE);
    slow["tags"] = json!(["Synth Pad", "Slow Attack"]);
    slow["match"]["keys"] = json!([MISSING.key]);
    slow["match"]["relative"] = json!("Slow.nki");
    let path = make(&dir.path().join("pads.hkb"), "1.0.0", &[pad, slow], false);
    let p = preview(&mut lib, &path);
    lib.manage(install(&path, &p, None), &[SOUND]).unwrap();
    let rank = lib
        .rank_sounds("慢起音铺底", None, group([SOUND]))
        .unwrap()
        .unwrap();
    assert!(rank.notice.unwrap().contains("待试听"));
    let groups = group([SOUND, MISSING]);
    let key = groups[0].generation;
    let rank = lib.rank_sounds("slow pad", None, groups).unwrap().unwrap();
    let hits = rank.group(key).unwrap();
    assert!(hits.get(0).unwrap().score < 0);
    assert!(hits.get(1).unwrap().score > 0);
    assert!(!rank.notice.unwrap().contains("待试听"));
}
#[test]
fn a_rescan_and_a_binding_change_each_invalidate_cached_matches() {
    let (_dir, mut lib, _) = setup();
    let groups = group([SOUND, MISSING]);
    let old = groups[0].generation;
    let first = lib.rank_sounds("钢琴", None, groups).unwrap().unwrap();
    let groups = group([MISSING, SOUND]);
    let key = groups[0].generation;
    let second = lib.rank_sounds("钢琴", None, groups).unwrap().unwrap();
    assert!(second.group(old).is_none());
    assert!(second.group(key).unwrap().get(0).is_none());
    assert!(first.group(old).unwrap().get(0).is_some());
    lib.manage(
        A::Bind {
            sound: MISSING.id.into(),
            id: Some(ID.parse().unwrap()),
        },
        &[MISSING],
    )
    .unwrap();
    let updated = lib
        .rank_sounds(
            "钢琴",
            None,
            [SoundGroup {
                generation: key,
                selected: true,
                sounds: [MISSING, SOUND],
            }],
        )
        .unwrap()
        .unwrap();
    assert!(updated.group(key).unwrap().get(0).is_some());
    assert!(second.group(key).unwrap().get(0).is_none());
}
