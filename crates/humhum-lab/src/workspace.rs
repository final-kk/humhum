use crate::{
    Result, err, now,
    worktree::{self, Base, name},
};
use humhum_paths::{read_json, reject_link, write_json};
use humhum_schema::{ProjectState, composition::*, lab::*};
use humhum_state::ProjectStore;
use std::{
    fs,
    path::{Path, PathBuf},
};
use uuid::Uuid;
pub const ENTRY: &str = "workspace.humlab";
pub const FORMAT: &str = "humhum-lab";
pub const REPORTS: &str = "experiments";
pub const AREAS: [&str; 4] = [REPORTS, "evaluations", "observations", "reports"];

pub fn area(root: &Path, kind: &str) -> Result<PathBuf> {
    if !AREAS.contains(&kind) {
        return Err("未知研究目录".into());
    }
    let dir = root.join("research");
    reject_link(&dir).map_err(err)?;
    let folder = dir.join(kind);
    reject_link(&folder).map_err(err)?;
    Ok(folder)
}
/// Snapshot the evidence only. External registrations and independent projects stay in place.
pub fn export_reports(root: &Path, book: &Workspace) -> Result<String> {
    let temp = humhum_paths::ensure_directory(root, ".temp").map_err(err)?;
    let stage = tempfile::tempdir_in(temp).map_err(err)?;
    for key in AREAS {
        humhum_paths::copy_tree(&area(root, key)?, &stage.path().join(key)).map_err(err)?;
    }
    write_json(&stage.path().join("research.json"), book).map_err(err)?;
    let batch = humhum_paths::batch_name();
    let exports = humhum_paths::ensure_directory(root, "exports").map_err(err)?;
    humhum_paths::publish_directory(stage.path(), &exports.join(&batch)).map_err(err)?;
    Ok(format!("exports/{batch}"))
}

pub fn report(root: &Path, id: Uuid) -> Result<PathBuf> {
    humhum_paths::resolve_under(&area(root, REPORTS)?, &id.to_string()).map_err(err)
}
pub fn path(root: &Path, folder: &str) -> Result<PathBuf> {
    name(folder)?;
    let p = humhum_paths::resolve_under(root, folder).map_err(err)?;
    reject_link(&p).map_err(err)?;
    Ok(p)
}
pub fn trial_directory(root: &Path, t: &Trial) -> Result<PathBuf> {
    let dir = path(root, &t.folder)?;
    let project = humhum_state::manifest_id(&dir).map_err(err)?;
    if project != t.project {
        return Err("子工程身份与实验记录不符".into());
    }
    Ok(dir)
}

pub fn create(root: &Path, folder: &str) -> Result<PathBuf> {
    let target = worktree::fresh(root, folder)?;
    if root.ancestors().any(|a| a.join(ENTRY).exists()) {
        return Err("不能嵌套实验项目".into());
    }
    let dir = tempfile::tempdir_in(root).map_err(err)?;
    for key in AREAS {
        fs::create_dir_all(dir.path().join("research").join(key)).map_err(err)?
    }
    save(
        dir.path(),
        &Workspace {
            format: FORMAT.into(),
            id: Uuid::new_v4(),
            name: folder.into(),
            resources: Resources::default(),
            studies: vec![],
            trials: vec![],
            imports: vec![],
        },
    )?;
    humhum_paths::publish_directory(dir.path(), &target).map_err(err)?;
    Ok(target)
}
pub fn save(root: &Path, book: &Workspace) -> Result<()> {
    for n in limits(&book.resources) {
        if !(1..=64).contains(&n) {
            return Err("并发数应在 1 至 64 之间".into());
        }
    }
    write_json(&root.join(ENTRY), book).map_err(err)
}
pub fn limits(r: &Resources) -> [usize; 5] {
    [r.workers, r.instruments, r.renders, r.vocals, r.models]
}
pub fn load(root: &Path) -> Result<Workspace> {
    humhum_paths::require_absolute(root).map_err(err)?;
    reject_link(root).map_err(err)?;
    let entry = root.join(ENTRY);
    reject_link(&entry).map_err(err)?;
    let book = read_json::<Workspace>(&entry)
        .map_err(err)?
        .ok_or("找不到 workspace.humlab")?;
    if book.format != FORMAT || root.join(humhum_paths::ENTRY).exists() {
        return Err("无效实验项目入口".into());
    }
    for key in AREAS {
        area(root, key)?;
    }
    let mut ids = std::collections::HashSet::new();
    let mut dirs = std::collections::HashSet::new();
    for (id, folder) in book
        .trials
        .iter()
        .map(|t| (t.id, &t.folder))
        .chain(book.studies.iter().map(|s| (s.id, &s.folder)))
    {
        name(folder)?;
        if ["research", "exports", ".temp"]
            .iter()
            .any(|key| folder.eq_ignore_ascii_case(key))
            || !ids.insert(id)
            || !dirs.insert(folder.to_lowercase())
        {
            return Err("实验标识或目录重复".into());
        }
    }
    for i in &book.imports {
        name(&i.collection_folder)?;
        if !ids.insert(i.id) {
            return Err("重复的外部记录标识".into());
        }
    }
    for t in &book.trials {
        let g = group(&book, t.group)?;
        if t.stage > g.stages.len() {
            return Err("实验进度无效".into());
        }
    }
    if limits(&book.resources)
        .iter()
        .any(|n| !(1..=64).contains(n))
    {
        return Err("无效调度配置".into());
    }
    Ok(book)
}
pub fn group(book: &Workspace, id: Uuid) -> Result<&Study> {
    book.studies
        .iter()
        .find(|s| s.id == id)
        .ok_or("找不到实验组".into())
}
pub fn trial(book: &Workspace, id: Uuid) -> Result<&Trial> {
    book.trials
        .iter()
        .find(|t| t.id == id)
        .ok_or("找不到实验".into())
}
pub fn baseline(root: &Path, g: &Study) -> Result<Base> {
    let base = Base::open(&path(root, &g.folder)?, Some(&g.base.commit))?;
    if base.source.project != g.base.project {
        return Err("共同起点的工程身份与实验记录不符".into());
    }
    Ok(base)
}

fn validate(d: &Design) -> Result<()> {
    if d.name.trim().is_empty() || d.stages.is_empty() || d.conditions.is_empty() || d.repeats == 0
    {
        return Err("需要名称、阶段、实验条件及正数重复次数".into());
    }
    for (idx, c) in d.conditions.iter().enumerate() {
        if d.conditions[..idx].contains(c) {
            return Err("条件重复，请使用重复次数".into());
        }
        let mut model = c.model.is_some();
        for stage in &d.stages {
            match stage {
                Stage::Agent { prompt } if !model || prompt.trim().is_empty() => {
                    return Err("Agent 阶段需要模型和任务".into());
                }
                Stage::Model { .. } => model = true,
                Stage::Script { source } if source.trim().is_empty() => {
                    return Err("脚本为空".into());
                }
                Stage::Checkpoint { name } if name.trim().is_empty() => {
                    return Err("检查点需要名称".into());
                }
                _ => {}
            }
        }
    }
    Ok(())
}

fn make_trial(
    root: &Path,
    g: &Study,
    base: &Base,
    c: Condition,
    repetition: u32,
    retry_of: Option<Uuid>,
    build: &str,
) -> Result<Trial> {
    let id = Uuid::new_v4();
    let model = c.model.as_ref().map(|m| m.slug.as_str()).unwrap_or("local");
    let slug: String = model
        .chars()
        .map(|x| {
            if x.is_alphanumeric() || ".-".contains(x) {
                x
            } else {
                '-'
            }
        })
        .take(32)
        .collect();
    let folder = format!(
        "{}-{:?}-{slug}-{repetition:02}-{}",
        &g.id.to_string()[..8],
        c.route,
        &id.to_string()[..8]
    );
    let source = base.fork(root, &folder, Some((c.route, c.intent)), false)?;
    let initial = source.commit;
    Ok(Trial {
        id,
        project: source.project,
        group: g.id,
        folder,
        condition: c,
        repetition,
        retry_of,
        status: Status::Queued,
        stage: 0,
        created: now(),
        updated: now(),
        build: build.into(),
        head: initial.clone(),
        initial,
        elapsed_ms: 0,
        error: None,
    })
}
/// Stage only new directories. Never erase a published child if the final index update fails.
pub fn design(root: &Path, book: &mut Workspace, d: Design, build: &str) -> Result<Vec<Uuid>> {
    validate(&d)?;
    if let Some(id) = d.parent {
        group(book, id)?;
    }
    let id = Uuid::new_v4();
    let folder = format!("base-{}", &id.to_string()[..8]);
    let mut scenario = None;
    let parent = match &d.start {
        Start::Trial { id } => Some(trial(book, *id)?.group),
        Start::Base { group } => Some(*group),
        _ => None,
    };
    let start = match &d.start {
        Start::Empty => Base::from_store(&ProjectStore::new(ProjectState::new("空白起点")), None)?,
        Start::Template { scenario: which } => {
            if !matches!(
                which.as_str(),
                "H01" | "H02" | "H03" | "H04" | "H11" | "H20"
            ) {
                return Err("未知模板".into());
            }
            scenario = Some(which.clone());
            let mut s = ProjectStore::new(ProjectState::new(which));
            s.apply_command(crate::scenarios::setup_score(
                which,
                CompositionModel::Score,
                IntentStrategy::Context,
            ))
            .map_err(err)?;
            Base::from_store(&s, None)?
        }
        Start::Project { path, commit } => Base::open(Path::new(path), commit.as_deref())?,
        Start::Base { group: id } => {
            let g = group(book, *id)?;
            scenario = g.scenario.clone();
            baseline(root, g)?
        }
        Start::Trial { id } => {
            let t = trial(book, *id)?;
            Base::open(&trial_directory(root, t)?, Some(&t.head))?
        }
    };
    let staged = tempfile::tempdir_in(root).map_err(err)?;
    let base = start.fork(staged.path(), &folder, None, true)?;
    let g = Study {
        id,
        name: d.name,
        question: d.question,
        origin: start.source,
        base,
        folder,
        parent: d.parent.or(parent),
        scenario,
        stages: d.stages,
        created: now(),
    };
    let base = baseline(staged.path(), &g)?;
    let mut trials = vec![];
    for n in 1..=d.repeats {
        for c in &d.conditions {
            trials.push(make_trial(
                staged.path(),
                &g,
                &base,
                c.clone(),
                n,
                None,
                build,
            )?);
        }
    }
    for folder in std::iter::once(&g.folder).chain(trials.iter().map(|t| &t.folder)) {
        let to = worktree::fresh(root, folder)?;
        fs::rename(staged.path().join(folder), to).map_err(err)?;
    }
    let ids = trials.iter().map(|t| t.id).collect();
    book.studies.push(g);
    book.trials.extend(trials);
    save(root, book)?;
    Ok(ids)
}
pub fn retry(root: &Path, book: &mut Workspace, id: Uuid, build: &str) -> Result<Uuid> {
    let old = trial(book, id)?;
    let g = group(book, old.group)?;
    let t = make_trial(
        root,
        g,
        &baseline(root, g)?,
        old.condition.clone(),
        old.repetition,
        Some(id),
        build,
    )?;
    let id = t.id;
    book.trials.push(t);
    save(root, book)?;
    Ok(id)
}

pub fn entry_path(p: &Path) -> bool {
    p.file_name()
        .is_some_and(|file| file.eq_ignore_ascii_case(ENTRY))
}
pub fn is_workspace(p: &Path) -> bool {
    entry_path(p) || p.join(ENTRY).is_file()
}
