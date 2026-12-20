use super::*;
#[derive(Serialize, Deserialize)]
struct Take {
    folder: String,
    id: Uuid,
}
fn safe(path: PathBuf) -> io::Result<PathBuf> {
    if path.try_exists()? {
        reject_link(&path)?;
    }
    Ok(path)
}
fn folder(base: &Path, name: &str) -> io::Result<PathBuf> {
    humhum_paths::validate_name(name)?;
    let root = safe(base.join(name))?;
    let agent = ProjectPaths::open(&root)?.agent();
    safe(agent.join("lab"))
}
fn record(base: &Path, key: &Take) -> io::Result<PathBuf> {
    safe(folder(base, &key.folder)?.join(key.id.to_string()))
}
pub(super) fn collection(base: &Path) -> io::Result<Value> {
    let mut runs = vec![];
    let mut issues = vec![];
    for entry in fs::read_dir(base)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !entry.path().join("agent/lab").is_dir() {
            continue;
        }
        let dir = match folder(base, &name).and_then(fs::read_dir) {
            Ok(d) => d,
            Err(e) => {
                issues.push(format!("{name} · {e}"));
                continue;
            }
        };
        for item in dir {
            let item = item?;
            let Ok(id) = Uuid::parse_str(&item.file_name().to_string_lossy()) else {
                continue;
            };
            let key = Take {
                folder: name.clone(),
                id,
            };
            let read = || -> io::Result<Value> {
                let root = record(base, &key)?;
                let file = safe(root.join("report.json"))?;
                if file.metadata()?.len() > 2_000_000 {
                    return Err(io::Error::other("实验报告超过 2 MB"));
                }
                let report = read_json::<Value>(&file)?.ok_or(io::Error::other("报告缺失"))?;
                let audio = safe(root.join("preview.wav"))?.is_file();
                if !report["spec"]["composition"].is_string()
                    || !report["spec"]["prompt"].is_string()
                    || !report["metrics"].is_object()
                {
                    return Err(io::Error::other("无效实验报告"));
                }
                Ok(json!({"key":key,"audio":audio,"report":report}))
            };
            match read() {
                Ok(v) => runs.push(v),
                Err(e) => issues.push(format!("{name} · {e}")),
            }
        }
    }
    runs.sort_by_key(|r| std::cmp::Reverse(r["report"]["completed"].as_u64()));
    Ok(json!({"root":base,"runs":runs,"issues":issues}))
}
pub(super) async fn base(desktop: &Arc<DesktopState>) -> Result<PathBuf> {
    let settings = ensure_client(desktop)
        .await?
        .get_settings()
        .await
        .map_err(err)?;
    Ok(PathBuf::from(
        settings
            .settings
            .paths
            .project_directory
            .as_deref()
            .unwrap_or(&settings.default_projects_dir),
    ))
}
