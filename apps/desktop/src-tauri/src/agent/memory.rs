use super::*;
use humhum_schema::agent_memory::{Entry, Memo, Scope};
use std::time::{SystemTime, UNIX_EPOCH};

static WRITER: std::sync::Mutex<()> = std::sync::Mutex::new(());
#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ledger {
    revision: u64,
    // Invalidate derived summaries in every session after destructive changes.
    generation: u64,
    notes: Vec<Entry>,
}
fn current_ms() -> Result<u64, String> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_millis() as u64)
}
impl Ledger {
    fn expire(&mut self, now: u64) -> bool {
        let size = self.notes.len();
        self.notes
            .retain(|e| e.note.expires_at.is_none_or(|at| at > now));
        if self.notes.len() == size {
            return false;
        }
        self.revision += 1;
        self.generation += 1;
        true
    }
    fn apply(
        &mut self,
        mut note: Memo,
        branch: &str,
        source: &str,
        now: u64,
    ) -> Result<&'static str, String> {
        let human = source == "user";
        if !human && (note.scope == Scope::User || note.pinned) {
            return Err("Only a user can pin or change global preferences".into());
        }
        if matches!(note.scope, Scope::Section | Scope::Candidate) != note.target.is_some() {
            return Err("Provide a target ID only for section or candidate notes".into());
        }
        let branch =
            (!matches!(note.scope, Scope::User | Scope::Project)).then(|| branch.to_owned());
        note.key = note.key.trim().to_owned();
        note.value = note.value.trim().to_owned();
        if note.key.is_empty()
            || note.key.chars().count() > 96
            || note.value.chars().count() > 1200
            || note.expires_at.is_some_and(|at| at <= now)
            || note.pinned && note.expires_at.is_some()
        {
            return Err(
                "Key 1..96 and value up to 1200 characters. Pinned notes cannot expire.".into(),
            );
        }
        let mut notes = self.notes.clone();
        let group = |e: &&Entry| {
            e.note.scope == note.scope && e.branch == branch && e.note.target == note.target
        };
        let existing = notes
            .iter()
            .position(|e| group(&e) && e.note.key == note.key);
        if let Some(i) = existing {
            let old = notes.remove(i);
            if !human && (old.note.pinned || old.source == "user") {
                return Err("Only a user can change that note".into());
            }
            if old.note.value == note.value
                && old.note.expires_at == note.expires_at
                && old.note.pinned == note.pinned
                && (!human || old.source == "user")
            {
                return Ok("unchanged");
            }
        } else if note.value.is_empty() {
            return Ok("absent");
        }
        let action = if note.value.is_empty() {
            "deleted"
        } else {
            if notes
                .iter()
                .filter(group)
                .any(|e| e.note.value == note.value)
            {
                return Err("Same text already saved in this scope".into());
            }
            let used: usize = notes
                .iter()
                .filter(group)
                .map(|e| e.note.value.chars().count() + e.note.key.chars().count())
                .sum();
            if used + note.value.chars().count() + note.key.chars().count() > 6000
                || notes.iter().filter(group).count() >= 32
                || notes.len() >= 256
            {
                return Err("Memory full. Review and remove obsolete notes first.".into());
            }
            notes.push(Entry {
                note,
                branch,
                source: source.into(),
                updated_at: now,
            });
            if existing.is_some() {
                "replaced"
            } else {
                "created"
            }
        };
        self.notes = notes;
        self.revision += 1;
        if existing.is_some() {
            self.generation += 1;
        }
        Ok(action)
    }
}

// A background worker can expire a shared preference while the foreground
// settings window edits it. Serialize that read/modify/write across processes.
fn user_lease(dir:&Path)->Result<std::fs::File,String>{
    std::fs::create_dir_all(dir).map_err(|e|e.to_string())?;
    let path=dir.join(".creative-memory.lock");
    if path.try_exists().map_err(|e|e.to_string())?{humhum_paths::reject_link(&path).map_err(|e|e.to_string())?;}
    let file=std::fs::File::options().read(true).write(true).create(true).truncate(false).open(path).map_err(|e|e.to_string())?;
    file.lock().map_err(|e|e.to_string())?;
    Ok(file)
}

fn file(dir: &Path) -> Result<PathBuf, String> {
    let path = dir.join("creative-memory.json");
    if path.try_exists().map_err(|e| e.to_string())? {
        humhum_paths::reject_link(&path).map_err(|e| e.to_string())?;
    }
    Ok(path)
}

pub(super) fn access(
    user: &Path,
    root: &Path,
    branch: &str,
    change: Option<(Memo, &str, &str)>,
) -> Result<Value, String> {
    let _guard = WRITER.lock().map_err(|e| e.to_string())?;
    let now = current_ms()?;
    let _lease=user_lease(user)?;
    let files = [file(user)?, file(root)?];
    let mut stores = [Ledger::default(), Ledger::default()];
    for (ledger, path) in stores.iter_mut().zip(&files) {
        *ledger = humhum_paths::read_json(path)
            .map_err(|e| e.to_string())?
            .unwrap_or_default();
        if ledger.expire(now) {
            humhum_paths::write_json(path, ledger).map_err(|e| e.to_string())?;
        }
    }
    let version = |s: &[Ledger; 2]| format!("{}/{}", s[0].revision, s[1].revision);
    let mut action = "read";
    if let Some((note, expected, source)) = change {
        if expected != version(&stores) {
            return Err("记忆已更新，请重新读取后再修改".into());
        }
        let i = usize::from(note.scope != Scope::User);
        action = stores[i].apply(note, branch, source, now)?;
        if !matches!(action, "absent" | "unchanged") {
            humhum_paths::write_json(&files[i], &stores[i]).map_err(|e| e.to_string())?;
        }
    }
    let notes: Vec<_> = stores
        .iter()
        .flat_map(|l| l.notes.iter())
        .filter(|e| e.branch.as_deref().is_none_or(|b| b == branch))
        .collect();
    Ok(
        json!({"action":action,"revision":version(&stores),"generation":format!("{}/{}",stores[0].generation,stores[1].generation),"entries":notes}),
    )
}

#[tauri::command]
pub(crate) async fn creative_memory(
    app: AppHandle,
    desktop: State<'_, Arc<DesktopState>>,
    instance_id: Option<String>,
    branch: String,
    revision: Option<String>,
    note: Option<Memo>,
) -> Result<Value, String> {
    let Some(instance_id)=instance_id else{
        if note.as_ref().is_some_and(|n|n.scope!=Scope::User){return Err("全局设置只能管理用户偏好".into())}
        let root=local::app_paths(&app).agent();
        let _guard=WRITER.lock().map_err(|e|e.to_string())?;
        let _lease=user_lease(&root)?;
        let path=file(&root)?;
        let now=current_ms()?;
        let mut ledger=humhum_paths::read_json::<Ledger>(&path).map_err(|e|e.to_string())?.unwrap_or_default();
        let expired=ledger.expire(now);
        if let Some(m)=note{
            if revision!=Some(ledger.revision.to_string()){return Err("偏好已更新，请重新加载".into())}
            ledger.apply(m,&branch,"user",now)?;
            humhum_paths::write_json(&path,&ledger).map_err(|e|e.to_string())?;
        }else if expired{humhum_paths::write_json(&path,&ledger).map_err(|e|e.to_string())?}
        return Ok(json!({"entries":ledger.notes,"revision":ledger.revision.to_string(),"generation":ledger.generation.to_string()}))
    };
    let root = local::project_storage(&app, Some(&instance_id)).await?;
    let mut client = ensure_client(&desktop).await?;
    let active = client
        .get_project_state()
        .await
        .map_err(|e| e.to_string())?
        .project_version
        .ok_or("工程不可用")?;
    if active.session_id != instance_id || active.branch != branch {
        return Err("工程或分支已切换".into());
    }
    access(
        &local::app_paths(&app).agent(),
        &root,
        &branch,
        note.map(|n| (n, revision.as_deref().unwrap_or_default(), "user")),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn memo(i: usize) -> Memo {
        Memo {
            scope: Scope::Branch,
            key: format!("key{i}"),
            value: format!("groove{i}"),
            target: None,
            pinned: false,
            expires_at: None,
        }
    }
    #[test]
    fn memory_expiry_and_authority() {
        let mut l = Ledger::default();
        let mut m = memo(1);
        m.pinned = true;
        assert!(l.apply(m.clone(), "main", "agent", 1).is_err());
        l.apply(m, "main", "user", 1).unwrap();
        assert!(l.apply(memo(1), "main", "agent", 2).is_err());
        let mut tmp = memo(2);
        tmp.expires_at = Some(8);
        l.apply(tmp, "main", "agent", 1).unwrap();
        assert!(l.expire(9));
        for i in 2..=32 {
            l.apply(memo(i), "main", "agent", 9).unwrap();
        }
        assert!(l.apply(memo(33), "main", "agent", 9).is_err());
        assert_eq!(l.notes.len(), 32);
        assert_eq!(l.generation, 1);
    }
    #[test]
    fn destructive_changes_survive_restart_and_branches_do_not_leak() {
        let t = tempfile::tempdir().unwrap();
        let user = t.path().join("user");
        let root = t.path().join("project");
        let read = |branch| access(&user, &root, branch, None).unwrap();
        let update = |m, rev: &str| access(&user, &root, "main", Some((m, rev, "agent")));
        update(memo(1), "0/0").unwrap();
        assert_eq!(read("next")["entries"], json!([]));
        assert!(update(memo(1), "0/0").is_err());
        let mut m = memo(1);
        m.value = "new".into();
        update(m.clone(), "0/1").unwrap();
        m.value.clear();
        update(m, "0/2").unwrap();
        let restarted = read("main");
        assert_eq!(restarted["entries"], json!([]));
        assert_eq!(restarted["generation"], "0/2");
    }
}
