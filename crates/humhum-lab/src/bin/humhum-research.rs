//! Read-only, offline research index for agents working from a distributed build.
use humhum_lab::{Result, err, workspace as ws};
use humhum_paths::{AppPaths, read_json, reject_link, require_absolute};
use humhum_schema::{
    ResourcePaths,
    lab::{Stage, Status, Trial, Workspace},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
};
use uuid::Uuid;

const HELP: &str = "humhum-research — read-only, offline, UTF-8 JSON
  list [--projects ABS_DIR | --config-dir ABS_DIR]
  legacy [--projects ABS_DIR | --config-dir ABS_DIR]
  summary ABS_WORKSPACE [--group UUID]
  trial ABS_WORKSPACE UUID
ABS_WORKSPACE = directory or workspace.humlab. See research/README.md.";

fn collection(args: &[String]) -> Result<PathBuf> {
    let (config, projects) = match args {
        [] => (None, None),
        [flag, dir] if flag == "--projects" => (None, Some(PathBuf::from(dir))),
        [flag, dir] if flag == "--config-dir" => (Some(Path::new(dir)), None),
        _ => return Err(HELP.into()),
    };
    let path = if let Some(path) = projects {
        path
    } else {
        let app = AppPaths::resolve(config, None).map_err(err)?;
        let file = app.data.join("paths.json");
        if file.try_exists().map_err(err)? {
            reject_link(&file).map_err(err)?;
        }
        read_json::<ResourcePaths>(&file)
            .map_err(err)?
            .and_then(|r| r.project_directory)
            .map(PathBuf::from)
            .unwrap_or(app.default_projects)
    };
    require_absolute(&path).map_err(err)?;
    Ok(path)
}

fn dirs(path: &Path) -> Result<Vec<PathBuf>> {
    reject_link(path).map_err(err)?;
    let mut out = vec![];
    for item in fs::read_dir(path).map_err(err)? {
        let item = item.map_err(err)?;
        if item.file_type().map_err(err)?.is_dir() {
            out.push(item.path());
        }
    }
    out.sort();
    Ok(out)
}

fn counts(book: &Workspace, group: Option<Uuid>) -> BTreeMap<String, usize> {
    let mut result = BTreeMap::new();
    for t in &book.trials {
        if group.is_none_or(|g| g == t.group) {
            *result
                .entry(json!(t.status).as_str().unwrap_or("unknown").to_owned())
                .or_default() += 1;
        }
    }
    result
}

fn discover(root: &Path, legacy: bool) -> Result<Value> {
    let mut entries = vec![];
    let mut issues = vec![];
    if !root.try_exists().map_err(err)? {
        return Ok(json!({"projects":root,"entries":[],"issues":["工程集合不存在"]}));
    }
    for dir in dirs(root)? {
        let inspect = || -> Result<Vec<Value>> {
            reject_link(&dir).map_err(err)?;
            if legacy {
                let mut reports = vec![];
                let mut folder = dir.clone();
                for part in ["agent", "lab"] {
                    folder.push(part);
                    if !folder.try_exists().map_err(err)? {
                        return Ok(vec![]);
                    }
                    reject_link(&folder).map_err(err)?;
                }
                for d in dirs(&folder)? {
                    if d.file_name()
                        .is_none_or(|n| Uuid::parse_str(&n.to_string_lossy()).is_err())
                    {
                        continue;
                    }
                    reject_link(&d).map_err(err)?;
                    let file = d.join("report.json");
                    reject_link(&file).map_err(err)?;
                    if file.is_file() {
                        reports.push(json!(file));
                    }
                }
                return Ok(reports);
            }
            if !dir.join(ws::ENTRY).try_exists().map_err(err)? {
                return Ok(vec![]);
            }
            let b = ws::load(&dir)?;
            Ok(vec![
                json!({"path":dir,"id":b.id,"name":b.name,"groups":b.studies.len(),
                "statuses":counts(&b,None),"imports":b.imports.len(),"updated":b.trials.iter().map(|t|t.updated).max()}),
            ])
        };
        match inspect() {
            Ok(rows) => entries.extend(rows),
            Err(e) => issues.push(json!({"path":dir,"error":e})),
        }
    }
    Ok(json!({"projects":root,"entries":entries,"issues":issues}))
}

fn events(path: &Path) -> Result<Value> {
    reject_link(path).map_err(err)?;
    let mut edits = vec![];
    let mut failures = vec![];
    let mut invalid = vec![];
    let mut results = 0;
    for (index, line) in BufReader::new(fs::File::open(path).map_err(err)?)
        .lines()
        .enumerate()
    {
        let n = index + 1;
        let Ok(e) = serde_json::from_str::<Value>(&line.map_err(err)?) else {
            invalid.push(n);
            continue;
        };
        if e["kind"] != "tool_result" {
            continue;
        }
        results += 1;
        let result = &e["result"];
        if !result["error"].is_null() || result["ok"] == false || result["denied"] == true {
            failures.push(json!({"line":n,"name":e["name"],"code":result["error_code"]}));
            continue;
        }
        if let Some(head) = result["committed_version"]["head_commit"].as_str()
            && result["replayed"] != true
            && e["input"]["preview"] != true
        {
            let mut actions = vec![];
            let mut push = |name: &Value, input: &Value| {
                if name == "edit_composition" {
                    actions.push(input["operation"]["action"].clone());
                }
                if name == "publish_program" {
                    actions.push(name.clone());
                }
            };
            if e["name"] == "apply_project_edits" {
                for step in e["input"]["steps"].as_array().into_iter().flatten() {
                    push(&step["tool"], &step["args"]);
                }
            } else {
                push(&e["name"], &e["input"]);
            }
            edits.push(json!({"line":n,"head":head,"name":e["name"],"explicit":actions}));
        }
    }
    Ok(
        json!({"results":results,"failures":failures,"committed_receipts":edits,"invalid_lines":invalid}),
    )
}

fn stage(dir: &Path, n: usize, detail: bool) -> Result<Value> {
    let path = dir.join(format!("{n}.json"));
    reject_link(&path).map_err(err)?;
    let r = read_json::<Value>(&path)
        .map_err(err)?
        .filter(Value::is_object)
        .ok_or("阶段报告缺失或无效")?;
    let mut fields = json!({"index":n,"has_error":!r["error"].is_null()});
    for key in [
        "build",
        "head",
        "before",
        "elapsed_ms",
        "reopen_equal",
        "checks",
        "action",
        "model",
        "render",
    ] {
        if let Some(v) = r.get(key) {
            fields[key] = v.clone()
        }
    }
    if let Some(turn) = r.get("turn") {
        let mut info = json!({});
        for key in ["model", "terminal", "input", "cached", "output", "retries"] {
            if let Some(v) = turn.get(key) {
                info[key] = v.clone()
            }
        }
        if let Some(tools) = turn["tools"].as_array() {
            info["receipts"] = json!(tools.len());
            info["errors"] = json!(tools.iter().filter(|r| !r["error"].is_null()).count());
            info["result_bytes"] = json!(
                tools
                    .iter()
                    .filter_map(|r| r["result_bytes"].as_u64())
                    .try_fold(0_u64, u64::checked_add)
                    .ok_or("回执字节数溢出")?
            );
        }
        fields["turn"] = info;
    }
    if detail {
        for key in ["scenario", "changes", "checkpoint"] {
            if let Some(v) = r.get(key) {
                fields[key] = v.clone()
            }
        }
    }
    Ok(fields)
}

fn inspect(root: &Path, t: &Trial, detail: bool) -> Result<Value> {
    let dir = ws::report(root, t.id)?;
    let mut stages = vec![];
    let mut issues = vec![];
    for n in 0..t.stage {
        match stage(&dir, n, detail) {
            Ok(row) => stages.push(row),
            Err(e) => issues.push(json!({"file":format!("{n}.json"),"error":e})),
        }
    }
    let mut row = json!({"id":t.id,"group":t.group,"condition":t.condition,"repetition":t.repetition,
        "retry_of":t.retry_of,"status":t.status,"stage":t.stage,"head":t.head,"initial":t.initial,
        "build":t.build,"updated":t.updated,"elapsed_ms":t.elapsed_ms,"has_error":t.error.is_some(),
        "stages":stages,"issues":issues});
    if detail {
        row["folder"] = json!(t.folder);
        row["evidence"] = json!(dir);
        let mut logs = json!({});
        for n in 0..=t.stage {
            let file = format!("{n}.jsonl");
            let path = dir.join(&file);
            if path.try_exists().map_err(err)? {
                logs[&file] = events(&path).unwrap_or_else(|e| json!({"error":e}));
            }
        }
        row["logs"] = logs;
    }
    Ok(row)
}

fn overview(
    root: &Path,
    book: &Workspace,
    group: Option<Uuid>,
    trial: Option<Uuid>,
) -> Result<Value> {
    let mut groups = vec![];
    for s in &book.studies {
        if group.is_some_and(|id| id != s.id) {
            continue;
        }
        let stages = s
            .stages
            .iter()
            .map(|a| match a {
                Stage::Agent { .. } => "agent",
                Stage::Model { .. } => "model",
                Stage::Manual { .. } => "manual",
                Stage::Review { .. } => "review",
                Stage::Verify { .. } => "verify",
                Stage::Render => "render",
                Stage::Script { .. } => "script",
                Stage::Checkpoint { .. } => "checkpoint",
            })
            .collect::<Vec<_>>();
        groups.push(json!({"id":s.id,"name":s.name,"question":s.question,"scenario":s.scenario,
            "base":s.base.commit,"parent":s.parent,"stages":stages,"statuses":counts(book,Some(s.id))}));
    }
    let mut runs = vec![];
    for t in &book.trials {
        if group.is_some_and(|g| g != t.group) || trial.is_some_and(|id| id != t.id) {
            continue;
        }
        let mut row = match inspect(root, t, trial.is_some()) {
            Ok(r) => r,
            Err(e) => {
                runs.push(json!({"id":t.id,"status":t.status,"issues":[e]}));
                continue;
            }
        };
        let mut flags = vec![];
        if t.error.is_some() || matches!(t.status, Status::Failed | Status::Interrupted) {
            flags.push("failure")
        }
        if matches!(t.status, Status::Manual | Status::Review | Status::Paused) {
            flags.push("waiting")
        }
        if row["issues"].as_array().is_some_and(|a| !a.is_empty()) {
            flags.push("incomplete")
        }
        for s in row["stages"].as_array().into_iter().flatten() {
            if s["has_error"] == true {
                flags.push("failure")
            }
            if s["reopen_equal"] == false
                || s["checks"]
                    .as_object()
                    .is_some_and(|m| m.values().any(|v| v == false))
            {
                flags.push("check_failed")
            }
            if s["turn"]["errors"].as_u64().is_some_and(|v| v > 0) {
                flags.push("tool_error")
            }
            if s["turn"]["retries"].as_u64().is_some_and(|v| v > 0) {
                flags.push("model_retry")
            }
            if s["render"]["skipped"]
                .as_array()
                .is_some_and(|a| !a.is_empty())
            {
                flags.push("skipped_plugins")
            }
        }
        flags.sort_unstable();
        flags.dedup();
        if group.is_none() {
            if flags.is_empty() {
                continue;
            }
            row = json!({"id":t.id,"group":t.group,"status":t.status,"stage":t.stage,"issues":row["issues"]});
        }
        row["flags"] = json!(flags);
        runs.push(row);
    }
    let mut out =
        json!({"workspace":book.id,"name":book.name,"groups":groups,"imports":book.imports.len()});
    out[if group.is_none() { "attention" } else { "runs" }] = json!(runs);
    Ok(out)
}

fn run(args: &[String]) -> Result<Value> {
    let (input, group, trial) = match args {
        [cmd, rest @ ..] if cmd == "list" || cmd == "legacy" => {
            return discover(&collection(rest)?, cmd == "legacy");
        }
        [cmd, p] if cmd == "summary" => (p, None, None),
        [cmd, p, flag, id] if cmd == "summary" && flag == "--group" => {
            (p, Some(Uuid::parse_str(id).map_err(err)?), None)
        }
        [cmd, p, id] if cmd == "trial" => (p, None, Some(Uuid::parse_str(id).map_err(err)?)),
        _ => return Err(HELP.into()),
    };
    let mut root = Path::new(input);
    if ws::entry_path(root) && !root.is_dir() {
        root = root.parent().ok_or("缺少工作空间路径")?;
    }
    let book = ws::load(root)?;
    let group = if let Some(id) = trial {
        Some(ws::trial(&book, id)?.group)
    } else {
        group
    };
    if let Some(g) = group {
        ws::group(&book, g)?;
    }
    let mut out = overview(root, &book, group, trial)?;
    // A reader takes no lease and must never recover or change a running experiment.
    out["index_changed"] = json!(json!(book) != json!(ws::load(root)?));
    Ok(out)
}

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.is_empty() || args == ["--help"] {
        println!("{HELP}");
        return;
    }
    match run(&args) {
        Ok(v) => println!("{v}"),
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    }
}
