//! Runs the shipped entry point without a WebView, model credentials or sound card.
use humhum_lab::{workspace as ws, worktree::Base};
use humhum_schema::{agent_config::AgentExecution, composition::*, lab::*};
use serde_json::{Value, json};
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

fn job(root: &Path, config: &Path, g: &Study, t: &Trial) -> Value {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_humhum-desktop"));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd
        .arg("--lab-worker")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let req = json!({"root":root,"config":config,"study":g,"trial":t,"stage":g.stages[t.stage]});
    child
        .stdin
        .take()
        .unwrap()
        .write_all(&serde_json::to_vec(&req).unwrap())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{:?}", out.status);
    serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("{e} {}", String::from_utf8_lossy(&out.stderr)))
}

#[test]
fn concurrent_headless_stages_lock_and_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let root = ws::create(dir.path(), "Lab").unwrap();
    let mut b = ws::load(&root).unwrap();
    let stages = vec![
        Stage::Checkpoint {
            name: "start".into(),
        },
        Stage::Verify {
            min_tracks: 4,
            min_notes: 10,
            preserve_expression: true,
        },
        Stage::Render,
    ];
    ws::design(
        &root,
        &mut b,
        Design {
            start: Start::Template {
                scenario: "H04".into(),
            },
            name: "组".into(),
            parent: None,
            question: String::new(),
            stages,
            conditions: [CompositionModel::Linked, CompositionModel::Layered]
                .map(|route| Condition {
                    route,
                    model: None,
                    execution: AgentExecution::Script,
                    intent: IntentStrategy::Context,
                })
                .to_vec(),
            repeats: 1,
        },
        "test",
    )
    .unwrap();
    let g = &b.studies[0];
    let owner =
        humhum_paths::instance_lock(&root.join(&b.trials[0].folder).join(".lab-owner")).unwrap();
    assert!(
        job(&root, dir.path(), g, &b.trials[0])["Err"]
            .as_str()
            .unwrap()
            .contains("锁定")
    );
    drop(owner);
    std::thread::scope(|scope| {
        for t in &mut b.trials {
            let root = &root;
            let config = dir.path();
            scope.spawn(move || {
                let dir = ws::report(root, t.id).unwrap();
                std::fs::create_dir_all(&dir).unwrap();
                for i in 0..g.stages.len() {
                    t.stage = i;
                    let r = job(root, config, g, t);
                    assert_eq!(r["Ok"]["data"]["reopen_equal"], true, "{r}");
                    if i == 1 {
                        assert_eq!(r["Ok"]["data"]["checks"]["expression"], true)
                    }
                    if i == 2 {
                        assert!(r["Ok"]["data"]["render"]["lufs"].as_f64().unwrap() > -70.);
                    }
                }
                assert!(dir.join("2.wav").metadata().unwrap().len() > 1000);
            });
        }
    });
}

#[test]
#[ignore = "requires the built TypeScript script sidecar"]
fn script_without_a_provider() {
    let dir = tempfile::tempdir().unwrap();
    let root = ws::create(dir.path(), "Lab").unwrap();
    let mut b = ws::load(&root).unwrap();
    let stages = vec![Stage::Script {
        source: "track('Keys').clips[0].notes[0].velocity = 57; print('ok');".into(),
    }];
    ws::design(
        &root,
        &mut b,
        Design {
            start: Start::Template {
                scenario: "H01".into(),
            },
            name: "script".into(),
            parent: None,
            question: String::new(),
            stages,
            conditions: vec![Condition {
                route: CompositionModel::Score,
                model: None,
                execution: AgentExecution::Script,
                intent: IntentStrategy::Context,
            }],
            repeats: 1,
        },
        "test",
    )
    .unwrap();
    let t = &b.trials[0];
    let r = job(&root, dir.path(), &b.studies[0], t);
    assert_eq!(r["Ok"]["data"]["turn"]["terminal"], "done", "{r}");
    let state = Base::open(&root.join(&t.folder), None).unwrap();
    assert_ne!(state.source.commit, t.head);
    assert_eq!(
        (humhum_lab::scenarios::events(&state.state, "Keys")[0]
            .1
            .velocity
            * 127.)
            .round(),
        57.
    );
}
