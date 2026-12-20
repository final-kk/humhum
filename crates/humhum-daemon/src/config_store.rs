use humhum_paths::{
    AppPaths, Location, copy_tree, ensure_writable, read_json, reject_link, require_absolute,
    walk_files, write_json,
};
use humhum_schema::{
    AppSettings, AppSettingsSnapshot, ConfigMigrationReport, Vst3ModuleFingerprint,
    Vst3PluginDescriptor, Vst3ScanCache,
};
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const SETTINGS_FILE: &str = "settings.json";
const RESOURCE_FILE: &str = "paths.json";
const VST3_CACHE_FILE: &str = "cache/vst3.json";
const OWNED: [&str; 5] = [SETTINGS_FILE, RESOURCE_FILE, "ui.json", "agent", "knowledge"];

// Knowledge databases and model weights can be much larger than the settings files.
fn identical_contents(source: &Path, copy: &Path) -> io::Result<bool> {
    use io::Read;
    let mut source = fs::File::open(source)?;
    let mut copy = fs::File::open(copy)?;
    let mut remaining = source.metadata()?.len();
    if remaining != copy.metadata()?.len() {
        return Ok(false);
    }
    let mut a = vec![0u8; 64 * 1024];
    let mut b = vec![0u8; a.len()];
    while remaining > 0 {
        let n = remaining.min(a.len() as u64) as usize;
        source.read_exact(&mut a[..n])?;
        copy.read_exact(&mut b[..n])?;
        if a[..n] != b[..n] {
            return Ok(false);
        }
        remaining -= n as u64;
    }
    Ok(true)
}

pub struct ConfigStore {
    paths: AppPaths,
    settings: AppSettings,
    vst3_cache: Vst3ScanCache,
}

fn read_settings(root: &Path) -> io::Result<AppSettings> {
    let settings = AppSettings {
        preferences: read_json(&root.join(SETTINGS_FILE))?.unwrap_or_default(),
        paths: read_json(&root.join(RESOURCE_FILE))?.unwrap_or_default(),
    };
    validate_paths(&settings)?;
    Ok(settings)
}

fn recent_paths(
    prefs: &mut humhum_schema::settings::AppPreferences,
) -> impl Iterator<Item = &mut String> {
    prefs
        .last_project_path
        .iter_mut()
        .chain(&mut prefs.recent_project_paths)
}
fn serialized_preferences(
    paths: &AppPaths,
    prefs: &humhum_schema::settings::AppPreferences,
) -> humhum_schema::settings::AppPreferences {
    let mut copy = prefs.clone();
    for item in recent_paths(&mut copy) {
        *item = paths
            .persisted_project(Path::new(item))
            .to_string_lossy()
            .into_owned();
    }
    copy
}

fn validate_paths(settings: &AppSettings) -> io::Result<()> {
    use humhum_schema::agent_config::ProxyMode;
    let n = &settings.preferences.network;
    let valid = match n.proxy_mode {
        ProxyMode::System | ProxyMode::Direct => true,
        ProxyMode::Http => {
            n.proxy_url.starts_with("http://") || n.proxy_url.starts_with("https://")
        }
        ProxyMode::Socks5 => n.proxy_url.starts_with("socks5://"),
    };
    if !valid
        || n.proxy_url.contains(['@', '?', '#'])
        || n.proxy_url
            .split_once("://")
            .is_some_and(|(_, host)| host.trim().is_empty() || host.contains(char::is_whitespace))
    {
        return Err(io::Error::other(
            "请填写对应协议的代理地址，不允许内嵌凭据。",
        ));
    }
    for path in settings.paths.directories() {
        require_absolute(Path::new(path))?;
    }
    Ok(())
}

fn describe(e: io::Error) -> String {
    e.to_string()
}

impl ConfigStore {
    pub fn load(paths: AppPaths) -> io::Result<Self> {
        ensure_writable(&paths.data)?;
        let mut settings = read_settings(&paths.data)?;
        for item in recent_paths(&mut settings.preferences) {
            *item = paths
                .resolve_project(Path::new(item))?
                .to_string_lossy()
                .into_owned();
        }
        let vst3_cache = read_json(&paths.data.join(VST3_CACHE_FILE))?.unwrap_or_default();
        Ok(Self {
            paths,
            settings,
            vst3_cache,
        })
    }

    pub fn active_dir(&self) -> &Path {
        &self.paths.data
    }
    pub fn locations(&self) -> &AppPaths {
        &self.paths
    }
    pub fn projects_dir(&self) -> PathBuf {
        self.settings
            .paths
            .project_directory
            .as_ref()
            .map(PathBuf::from)
            .unwrap_or_else(|| self.paths.default_projects.clone())
    }

    #[must_use]
    pub fn settings(&self) -> &AppSettings {
        &self.settings
    }

    #[must_use]
    pub fn cached_plugins(&self) -> Vec<Vst3PluginDescriptor> {
        self.vst3_cache.plugins.clone()
    }

    #[must_use]
    pub fn vst3_cache(&self) -> &Vst3ScanCache {
        &self.vst3_cache
    }

    #[must_use]
    pub fn snapshot(&self) -> AppSettingsSnapshot {
        AppSettingsSnapshot {
            settings: self.settings.clone(),
            active_config_dir: self.paths.data.to_string_lossy().into_owned(),
            default_config_dir: self.paths.system.to_string_lossy().into_owned(),
            default_projects_dir: self.paths.default_projects.to_string_lossy().into_owned(),
            default_voicebank_dir: self.paths.voicebanks().to_string_lossy().into_owned(),
            config_override: self.paths.mode == Location::Explicit,
            app_local_config_dir: Some(self.paths.portable_root().to_string_lossy().into_owned()),
            cached_vst3_count: self.vst3_cache.plugins.len(),
            vst3_scan_cores: crate::scan_capacity::available_cores()
                .ok()
                .map(usize::from),
            last_vst3_scan_epoch_secs: self.vst3_cache.last_scanned_epoch_secs,
        }
    }

    pub fn validate_update(&self, next: &AppSettings) -> Result<(), String> {
        if next.preferences.revision != self.settings.preferences.revision {
            return Err("配置已在其他窗口更改，请重新加载".into());
        }
        if next.preferences.vst3_scan_threads != self.settings.preferences.vst3_scan_threads
            && let humhum_schema::settings::Vst3ScanThreads::Manual { threads } =
                next.preferences.vst3_scan_threads
        {
            let available = crate::scan_capacity::available_cores()
                .map_err(|e| format!("无法读取可用核心数：{e}"))?;
            if threads > available {
                return Err(format!(
                    "扫描线程数不能超过当前可用的 {available} 个逻辑核心"
                ));
            }
        }
        if next.preferences.track_duplication.single == humhum_schema::duplicate::Placement::Group {
            return Err("Single-track copies require each or end placement".into());
        }
        humhum_schema::shortcuts::validate_profiles(&next.preferences.shortcut_profiles)?;
        validate_paths(next).map_err(describe)
    }

    pub fn update_settings(
        &mut self,
        mut next: AppSettings,
    ) -> Result<AppSettingsSnapshot, String> {
        self.validate_update(&next)?;
        let current = &self.settings.preferences;
        next.preferences
            .last_project_path
            .clone_from(&current.last_project_path);
        next.preferences
            .recent_project_paths
            .clone_from(&current.recent_project_paths);
        if current.audition_velocity != next.preferences.audition_velocity {
            next.preferences.audition_velocity = humhum_schema::numeric::Domain::Velocity
                .in_range(next.preferences.audition_velocity, 0.05, 1.)?;
        }
        next.preferences.sanitize();
        next.paths.normalize();
        next.preferences.revision = current.revision.checked_add(1).ok_or("配置修订计数溢出")?;
        let paths = self.active_dir().join(RESOURCE_FILE);
        if next.paths != self.settings.paths {
            write_json(&paths, &next.paths).map_err(describe)?;
        }
        if let Err(error) = write_json(
            &self.active_dir().join(SETTINGS_FILE),
            &serialized_preferences(&self.paths, &next.preferences),
        ) {
            if next.paths != self.settings.paths {
                write_json(&paths, &self.settings.paths)
                    .map_err(|rollback| format!("{error}，资源配置回滚失败：{rollback}"))?;
            }
            return Err(error.to_string());
        }
        self.settings = next;
        Ok(self.snapshot())
    }

    pub(crate) fn save_adapter_index(
        &self,
        registry: &crate::vst3_adapters::registry::AdapterRegistry,
    ) -> io::Result<()> {
        let entries: Vec<_> = registry
            .adapters
            .values()
            .map(|a| (&a.package_dir, &a.manifest))
            .collect();
        write_json(&self.paths.cache().join("adapters.json"), &entries)
    }
    pub fn save_vst3_cache(
        &mut self,
        plugins: Vec<Vst3PluginDescriptor>,
        scanned_paths: Vec<String>,
    ) -> Result<Vst3ScanCache, String> {
        self.save_vst3_cache_with_fingerprints(plugins, scanned_paths, Vec::new())
    }

    pub fn save_vst3_cache_with_fingerprints(
        &mut self,
        plugins: Vec<Vst3PluginDescriptor>,
        scanned_paths: Vec<String>,
        module_fingerprints: Vec<Vst3ModuleFingerprint>,
    ) -> Result<Vst3ScanCache, String> {
        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .map(|d| d.as_secs());
        let cache = Vst3ScanCache {
            plugins,
            scanned_paths,
            last_scanned_epoch_secs: now_secs,
            module_fingerprints,
        };
        write_json(&self.active_dir().join(VST3_CACHE_FILE), &cache).map_err(describe)?;
        self.vst3_cache = cache.clone();
        Ok(cache)
    }

    pub fn set_last_project_path(&mut self, path: &str) -> io::Result<()> {
        if !path.is_empty() {
            require_absolute(Path::new(path))?;
        }
        let mut next = self.settings.preferences.clone();
        next.set_active_project(path);
        if next != self.settings.preferences {
            write_json(
                &self.active_dir().join(SETTINGS_FILE),
                &serialized_preferences(&self.paths, &next),
            )?;
            self.settings.preferences = next;
        }
        Ok(())
    }

    pub fn switch_config_dir(&self, raw: &str) -> io::Result<ConfigMigrationReport> {
        let target = Path::new(raw.trim());
        if self.paths.mode == Location::Explicit {
            return Err(io::Error::other(
                "显式配置目录已覆盖启动定位，需先移除启动参数或环境变量",
            ));
        }
        ensure_writable(target)?;
        reject_link(target)?;
        let src = self.active_dir().canonicalize()?;
        let dest = target.canonicalize()?;
        if src.starts_with(&dest) || dest.starts_with(&src) {
            return Err(io::Error::other("配置目录不能相同或互相嵌套"));
        }
        let runtime = target.join("runtime");
        fs::create_dir_all(&runtime)?;
        reject_link(&runtime)?;
        let _desktop = humhum_paths::instance_lock(&runtime.join("desktop.lock"))?;
        let _daemon = humhum_paths::instance_lock(&runtime.join("daemon.lock"))?;
        let mut target_paths = self.paths.clone();
        target_paths.mode = if target == self.paths.portable_root() {
            Location::Portable
        } else {
            Location::Custom
        };
        target_paths.default_projects = self.paths.install.join("projects");
        let mut adopt = false;
        for name in OWNED {
            let entry = target.join(name);
            if entry.try_exists()? {
                reject_link(&entry)?;
                adopt = true;
            }
        }
        if !adopt {
            let staging = tempfile::tempdir_in(target)?;
            let mut entries = vec![];
            for name in OWNED {
                let source = src.join(name);
                if source.try_exists()? {
                    let copy = staging.path().join(name);
                    if name == "agent" {
                        humhum_paths::private_directory(&copy)?;
                        for item in fs::read_dir(&source)? {
                            let item = item?;
                            copy_tree(&item.path(), &copy.join(item.file_name()))?;
                        }
                    } else {
                        copy_tree(&source, &copy)?;
                    }
                    walk_files(&source, &mut |file| {
                        let relative = file.strip_prefix(&src).map_err(io::Error::other)?;
                        if !identical_contents(file, &staging.path().join(relative))? {
                            return Err(io::Error::other("配置复制校验失败"));
                        }
                        Ok(())
                    })?;
                    entries.push(name);
                }
            }
            if entries.contains(&SETTINGS_FILE)
                && (self.paths.mode == Location::Portable
                    || target_paths.mode == Location::Portable)
            {
                write_json(
                    &staging.path().join(SETTINGS_FILE),
                    &serialized_preferences(&target_paths, &self.settings.preferences),
                )?;
            }
            check_destination(staging.path(), &target_paths)?;
            for (index, name) in entries.iter().enumerate() {
                if let Err(e) = fs::rename(staging.path().join(name), target.join(name)) {
                    for prior in &entries[..index] {
                        fs::rename(target.join(prior), staging.path().join(prior))?;
                    }
                    return Err(e);
                }
            }
        }
        check_destination(target, &target_paths)?;
        self.paths.select_for_restart(target)?;
        Ok(ConfigMigrationReport {
            snapshot: self.snapshot(),
            action: if adopt { "adopt" } else { "copy" }.into(),
            message: format!("重启后使用 {}，原目录保留。", target.display()),
        })
    }
}

fn check_destination(root: &Path, paths: &AppPaths) -> io::Result<()> {
    let mut settings = read_settings(root)?;
    for recent in recent_paths(&mut settings.preferences) {
        paths.resolve_project(Path::new(recent))?;
    }
    read_json::<humhum_schema::ui::UiSettings>(&root.join("ui.json"))?;
    humhum_api::agent_store::StoredAgent::read(&root.join("agent")).map_err(io::Error::other)?;
    for name in ["agent", "ui.json"] {
        let path = root.join(name);
        if path.try_exists()? {
            if (name == "agent") != path.is_dir() {
                return Err(io::Error::other("应用配置文件类型不正确"));
            }
            walk_files(&path, &mut |file| {
                if file.extension().is_some_and(|v| v == "json") {
                    read_json::<serde_json::Value>(file)?;
                }
                Ok(())
            })?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn load(base: &Path) -> ConfigStore {
        ConfigStore::load(AppPaths::locate(base, &base.join("install"), None).unwrap()).unwrap()
    }
    #[test]
    fn thread_modes_recompute_from_available_cores_and_reject_invalid_edits() {
        use humhum_schema::settings::Vst3ScanThreads::{All, Auto, Manual};
        for (cores, expected) in [(1, 1), (2, 1), (3, 1), (7, 3), (8, 4), (16, 8), (64, 32)] {
            assert_eq!(Auto.effective(cores), expected);
            assert_eq!(All.effective(cores), cores);
            assert_eq!(
                Manual {
                    threads: 5.try_into().unwrap()
                }
                .effective(cores),
                cores.min(5)
            );
        }
        assert!(
            serde_json::from_str::<humhum_schema::settings::Vst3ScanThreads>(
                r#"{"mode":"manual","threads":0}"#
            )
            .is_err()
        );
        let dir = tempfile::tempdir().unwrap();
        let mut store = load(dir.path());
        let mut next = store.settings.clone();
        assert_eq!(next.preferences.vst3_scan_threads, Auto);
        let Some(limit) = store.snapshot().vst3_scan_cores else {
            return;
        };
        next.preferences.vst3_scan_threads = Manual {
            threads: (limit + 1).try_into().unwrap(),
        };
        assert!(store.update_settings(next.clone()).is_err());
        next.preferences.vst3_scan_threads = Manual {
            threads: limit.try_into().unwrap(),
        };
        let saved = store.update_settings(next).unwrap();
        assert_eq!(
            load(dir.path()).settings.preferences.vst3_scan_threads,
            saved.settings.preferences.vst3_scan_threads
        );
    }

    #[test]
    fn split_config_conflict_and_independent_recents() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = load(dir.path());
        let mut next = store.settings.clone();
        next.paths.project_directory = Some(dir.path().join("scores").display().to_string());
        next.preferences.vst3_lazy_dormant_load = false;
        store
            .set_last_project_path(dir.path().join("a").to_str().unwrap())
            .unwrap();
        store.update_settings(next.clone()).unwrap();
        assert!(store.update_settings(next).is_err());
        let reopened = load(dir.path());
        assert_eq!(store.settings, reopened.settings);
        assert_eq!(reopened.projects_dir(), dir.path().join("scores"));
        assert_eq!(
            reopened.settings.preferences.recent_project_paths,
            [dir.path().join("a").display().to_string()]
        );
        assert!(!reopened.settings.preferences.vst3_lazy_dormant_load);
        assert!(reopened.settings.preferences.vst3_progressive_load);
        assert!(
            !fs::read_to_string(store.active_dir().join(SETTINGS_FILE))
                .unwrap()
                .contains("project_directory")
        );
    }
    #[test]
    fn switch_restarts_without_moving_resources_or_merging() {
        let dir = tempfile::tempdir().unwrap();
        let mut source = load(dir.path());
        let dest = dir.path().join("alternate");
        source
            .set_last_project_path(dir.path().join("a").to_str().unwrap())
            .unwrap();
        fs::create_dir_all(source.paths.voicebanks()).unwrap();
        source.save_vst3_cache(vec![], vec![]).unwrap();
        write_json(&source.paths.agent().join("oauth/host.json"), &"example").unwrap();
        let knowledge = source.paths.knowledge().join("knowledge.sqlite");
        humhum_paths::write_bytes(&knowledge,&vec![42; 132_000]).unwrap();
        source.switch_config_dir(dest.to_str().unwrap()).unwrap();
        assert!(identical_contents(&knowledge, &dest.join("knowledge/knowledge.sqlite")).unwrap());
        assert_eq!(source.paths.mode, Location::System);
        assert!(!dest.join("voicebanks").exists());
        assert!(!dest.join("cache").exists());
        assert!(dest.join("agent/oauth/host.json").is_file());
        let mut next = load(dir.path());
        assert_eq!(next.paths.data, dest);
        next.set_last_project_path(dir.path().join("b").to_str().unwrap())
            .unwrap();
        next.switch_config_dir(source.active_dir().to_str().unwrap())
            .unwrap();
        assert_eq!(source.settings, load(dir.path()).settings);
        assert!(dest.join(SETTINGS_FILE).exists());
    }
    #[test]
    fn portable_recents_move_with_install_and_cannot_escape() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("install");
        fs::create_dir(&bin).unwrap();
        fs::write(bin.join("portable.flag"), "").unwrap();
        let mut source = load(dir.path());
        let a = source.projects_dir().join("琴");
        source.set_last_project_path(a.to_str().unwrap()).unwrap();
        let moved = dir.path().join("搬迁");
        fs::rename(bin, &moved).unwrap();
        let next = AppPaths::locate(dir.path(), &moved, None).unwrap();
        assert!(next.resolve_project(Path::new("../escape")).is_err());
        let store = ConfigStore::load(next).unwrap();
        assert_eq!(
            store
                .settings
                .preferences
                .last_project_path
                .as_ref()
                .map(PathBuf::from),
            Some(moved.join("projects").join("琴"))
        );
        store
            .switch_config_dir(dir.path().join("other").to_str().unwrap())
            .unwrap();
        assert_eq!(
            ConfigStore::load(AppPaths::locate(dir.path(), &moved, None).unwrap())
                .unwrap()
                .settings,
            store.settings
        );
    }
    #[test]
    fn rejects_invalid_agent_and_busy_target() {
        let dir = tempfile::tempdir().unwrap();
        let source = load(dir.path());
        let dest = dir.path().join("alternate");
        fs::create_dir_all(dest.join("runtime")).unwrap();
        let lock = humhum_paths::instance_lock(&dest.join("runtime/desktop.lock")).unwrap();
        assert!(source.switch_config_dir(dest.to_str().unwrap()).is_err());
        drop(lock);
        write_json(&dest.join("agent/settings.json"), &"invalid").unwrap();
        assert!(source.switch_config_dir(dest.to_str().unwrap()).is_err());
        assert_eq!(source.paths, load(dir.path()).paths);
    }
    #[test]
    fn corrupt_target_does_not_redirect() {
        let dir = tempfile::tempdir().unwrap();
        let source = load(dir.path());
        let dest = dir.path().join("alternate");
        fs::create_dir(&dest).unwrap();
        fs::write(dest.join(SETTINGS_FILE), "{}").unwrap();
        assert!(source.switch_config_dir(dest.to_str().unwrap()).is_err());
        assert_eq!(load(dir.path()).paths, source.paths);
    }
}
