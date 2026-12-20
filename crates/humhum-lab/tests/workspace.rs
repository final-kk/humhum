use humhum_lab::{workspace::*, worktree::*};
use humhum_schema::{agent_config::AgentExecution, composition::*, lab::*};
fn recipe() -> Design {
    Design {
        name: "A".into(),
        question: "同一起点".into(),
        parent: None,
        stages: vec![
            Stage::Render,
            Stage::Manual {
                instruction: "分支".into(),
            },
        ],
        conditions: [CompositionModel::Linked, CompositionModel::Merge]
            .map(|route| Condition {
                route,
                model: None,
                execution: AgentExecution::Script,
                intent: IntentStrategy::Context,
            })
            .to_vec(),
        repeats: 2,
        start: Start::Template {
            scenario: "H04".into(),
        },
    }
}
#[test]
fn independent_reproducible_worktrees_and_relocation() {
    let tmp = tempfile::tempdir().unwrap();
    let root = create(tmp.path(), "我的实验").unwrap();
    let mut book = load(&root).unwrap();
    let ids = design(&root, &mut book, recipe(), "r1").unwrap();
    assert_eq!(ids.len(), 4);
    let first = trial(&book, ids[0]).unwrap().clone();
    let child = root.join(&first.folder);
    let a = Base::open(&child, None).unwrap();
    let b = Base::open(&root.join(&book.trials[1].folder), None).unwrap();
    assert_ne!(a.source.project, b.source.project);
    assert_eq!(
        humhum_music::diff::performance(&a.state),
        humhum_music::diff::performance(&b.state)
    );
    assert_eq!(
        a.state.global.composition.as_ref().unwrap().model,
        CompositionModel::Linked
    );
    let mut store = humhum_state::ProjectStore::load_from_dir(&child).unwrap();
    assert!(!store.can_undo());
    assert!(
        store
            .apply_command(humhum_schema::Command::StartComposition {
                model: CompositionModel::Merge,
                intent: IntentStrategy::Active
            })
            .is_err()
    );
    store
        .apply_command(humhum_schema::Command::UpdateTrackMeta {
            track_id: a.state.tracks[0].id,
            name: Some("手动修改".into()),
            color: None,
        })
        .unwrap();
    store.save_to_dir(&child).unwrap();
    let old = Base::open(&child, Some(&first.initial)).unwrap();
    assert_ne!(
        old.state.tracks[0].name,
        store.current_state().tracks[0].name
    );
    old.fork(tmp.path(), "固化", None, true).unwrap();
    let baked = Base::open(&tmp.path().join("固化"), None).unwrap();
    assert!(baked.state.global.composition.is_none());
    assert_eq!(baked.state.tracks[0].name, old.state.tracks[0].name);
    let change = humhum_lab::comparison::commit(&store, store.head_commit()).unwrap();
    assert_eq!(change["parent"], first.initial);
    assert!(humhum_lab::comparison::commit(&store, "no-such-version").is_err());
    assert_eq!(
        humhum_music::diff::performance(&old.state),
        humhum_music::diff::performance(&baked.state)
    );
    assert!(old.fork(tmp.path(), "固化", None, true).is_err());
    assert!(old.fork(&child, "nested", None, true).is_err());
    let second = retry(&root, &mut book, ids[0], "r2").unwrap();
    assert_eq!(trial(&book, second).unwrap().retry_of, Some(ids[0]));
    assert_eq!(book.trials.len(), 5);
    let to = tmp.path().join("移动");
    std::fs::rename(root, &to).unwrap();
    let reopened = load(&to).unwrap();
    assert_eq!(reopened.trials.len(), 5);
    let sample = report(&to, first.id).unwrap();
    std::fs::create_dir_all(&sample).unwrap();
    std::fs::write(sample.join("0.json"), "{}").unwrap();
    let receipt = export_reports(&to, &reopened).unwrap();
    assert!(humhum_paths::is_batch_name(
        receipt.strip_prefix("exports/").unwrap()
    ));
    let export = to.join(receipt);
    assert!(export.join("research.json").is_file());
    assert!(
        export
            .join("experiments")
            .join(first.id.to_string())
            .join("0.json")
            .is_file()
    );
    assert!(!export.join(&first.folder).exists());
    let f = trial_directory(&to, &first).unwrap();
    let mut swapped = first.clone();
    swapped.folder = book.trials[1].folder.clone();
    assert!(trial_directory(&to, &swapped).is_err());
    let mut wrong_base = book.studies[0].clone();
    wrong_base.base.project = first.project;
    assert!(baseline(&to, &wrong_base).is_err());
    let stand = tmp.path().join("独立带走");
    std::fs::rename(&f, &stand).unwrap();
    assert_eq!(
        Base::open(&stand, None).unwrap().state.tracks[0].name,
        "手动修改"
    );
}
#[test]
fn reject_invalid_source_and_generated_conditions() {
    let tmp = tempfile::tempdir().unwrap();
    for n in ["../foo", "C:\\escape", ".", "..", "/", "a/b", "x:"] {
        assert!(create(tmp.path(), n).is_err());
    }
    let root = create(tmp.path(), "test").unwrap();
    let mut book = load(&root).unwrap();
    let mut d = recipe();
    d.conditions.push(d.conditions[0].clone());
    assert!(design(&root, &mut book, d, "r1").is_err());
    let mut d = recipe();
    d.stages.push(Stage::Agent {
        prompt: "hello".into(),
    });
    assert!(design(&root, &mut book, d, "r1").is_err());
    assert!(load(&root).unwrap().trials.is_empty());
}

#[test]
fn expression_survives_a_later_pitch_change() {
    let tmp = tempfile::tempdir().unwrap();
    let root = create(tmp.path(), "retention").unwrap();
    let mut book = load(&root).unwrap();
    design(&root, &mut book, recipe(), "v1").unwrap();
    let original = baseline(&root, &book.studies[0]).unwrap();
    fn first_note(state: &mut humhum_schema::ProjectState) -> &mut humhum_schema::SemanticNote {
        let humhum_schema::ClipContent::Symbolic(clip) = &mut state.tracks[0].clips[0].content
        else {
            panic!()
        };
        &mut clip.notes[0]
    }
    let mut manual = (*original.state).clone();
    first_note(&mut manual).velocity = 0.321;
    let mut final_state = manual.clone();
    first_note(&mut final_state).pitch += 1;
    let result = humhum_lab::comparison::retention(&original.state, &manual, &final_state);
    assert_eq!(result, serde_json::json!({"velocity":[1,1]}));
    let changes = humhum_lab::comparison::transition(&manual, &final_state);
    assert_eq!(changes[0]["pitch"], 1);
    assert_eq!(changes[0]["velocity"], 0);
}

#[test]
fn release_agent_can_triage_without_opening_or_recovering_a_workspace() {
    use serde_json::{Value, json};
    use std::{fs, process::Command};
    let tmp = tempfile::tempdir().unwrap();
    let root = create(tmp.path(), "对照 A").unwrap();
    let mut book = load(&root).unwrap();
    design(&root, &mut book, recipe(), "build").unwrap();
    let id = book.trials[0].id;
    let dir = report(&root, id).unwrap();
    fs::create_dir(&dir).unwrap();
    book.trials[0].status = Status::Done;
    book.trials[0].stage = 2;
    book.trials[1].status = Status::Running;
    book.trials[2].status = Status::Manual;
    save(&root, &book).unwrap();
    humhum_paths::write_json(&dir.join("0.json"),&json!({
        "checks":{"history":false},
        "turn":{"retries":1,"answer":"PRIVATE_BODY","tools":[{"result_bytes":70,"error":"PRIVATE_BODY"}]}
    })).unwrap();
    let event = json!({"kind":"tool_result","name":"apply_project_edits",
        "input":{"steps":[{"tool":"edit_composition","args":{"operation":{"action":"bind"}}}]},
        "result":{"committed_version":{"head_commit":"test"}}});
    fs::write(dir.join("0.jsonl"), format!("{event}\n{{")).unwrap();
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_humhum-research"))
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!String::from_utf8_lossy(&output.stdout).contains("PRIVATE_BODY"));
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    let path = root.to_str().unwrap();
    let entry = root.join(ENTRY);
    let before = fs::read(&entry).unwrap();
    let list = run(&["list", "--projects", tmp.path().to_str().unwrap()]);
    assert_eq!(list["entries"][0]["statuses"]["running"], 1);
    let summary = run(&["summary", entry.to_str().unwrap()]);
    assert_eq!(
        summary["attention"][0]["flags"],
        json!(["check_failed", "incomplete", "model_retry", "tool_error"])
    );
    assert_eq!(summary["attention"][1]["flags"], json!(["waiting"]));
    assert_eq!(
        run(&["summary", path, "--group", &book.studies[0].id.to_string()])["runs"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    let trial = run(&["trial", path, &id.to_string()]);
    assert_eq!(
        trial["runs"][0]["logs"]["0.jsonl"]["invalid_lines"],
        json!([2])
    );
    assert_eq!(
        trial["runs"][0]["logs"]["0.jsonl"]["committed_receipts"][0]["explicit"],
        json!(["bind"])
    );
    assert_eq!(trial["runs"][0]["stages"][0]["turn"]["result_bytes"], 70);
    assert_eq!(fs::read(entry).unwrap(), before);
    assert!(!root.join("research/.owner").exists());
}
