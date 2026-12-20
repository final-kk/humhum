//! Deletion is deferred until the owner starts with an exclusive instance lock.
//! An on-disk request contains no file list. Targets are always re-derived from the owning root.
use super::{AppPaths, ProjectPaths, invalid, read_json, reject_link, write_json};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    Application,
    Project,
    Webview,
}
#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pending {
    projects: Vec<PathBuf>,
    application: bool,
}

// Chromium can evict an entry between enumeration and metadata lookup, even
// during shutdown. A vanished file contributes no bytes and needs no deletion.
fn visit_existing(path: &Path, visit: &mut impl FnMut(&Path) -> io::Result<()>) -> io::Result<()> {
    let mut walk = || -> io::Result<()> {
        reject_link(path)?;
        let meta = fs::symlink_metadata(path)?;
        if meta.is_dir() {
            for entry in fs::read_dir(path)? {
                match entry {
                    Ok(item) => visit_existing(&item.path(), visit)?,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                    Err(e) => return Err(e),
                }
            }
            Ok(())
        } else if meta.is_file() {
            visit(path)
        } else {
            Err(invalid("不支持的缓存文件类型"))
        }
    };
    match walk() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

pub fn size(path: &Path) -> io::Result<u64> {
    if !path.try_exists()? {
        return Ok(0);
    }
    let mut size = 0;
    visit_existing(path, &mut |f| {
        size += fs::metadata(f)?.len();
        Ok(())
    })?;
    Ok(size)
}

fn hash(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}
fn catalog(text: &str) -> bool {
    text.len() == 36
        && text.bytes().enumerate().all(|(i, c)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                c == b'-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
}
fn collected(root: &Path, scope: Scope) -> io::Result<Vec<PathBuf>> {
    if !root.try_exists()? {
        return Ok(vec![]);
    }
    reject_link(root)?;
    let mut files = vec![];
    let vocal = root.join("vocal");
    let directories: &[&str] = match scope {
        Scope::Application => &["models", "instruments"],
        // Inspect the entire project cache for links, including unknown subdirectories.
        Scope::Project => &[""],
        Scope::Webview => &[
            "EBWebView/Default/Cache",
            "EBWebView/Default/Code Cache",
            "EBWebView/Default/GPUCache",
            "EBWebView/ShaderCache",
            "EBWebView/GrShaderCache",
            "EBWebView/GraphiteDawnCache",
        ],
    };
    if scope == Scope::Application {
        for name in ["vst3.json", "voicebanks.json", "adapters.json"] {
            let file = root.join(name);
            if file.try_exists()? {
                reject_link(&file)?;
                if !file.is_file() {
                    return Err(invalid("缓存索引类型错误"));
                }
                files.push(file);
            }
        }
    }
    'subtree: for relative in directories {
        let mut directory = root.to_owned();
        for part in Path::new(relative).components() {
            directory.push(part);
            if !directory.try_exists()? {
                continue 'subtree;
            }
            reject_link(&directory)?;
        }
        if !directory.is_dir() {
            return Err(invalid("缓存目录类型错误"));
        }
        visit_existing(&directory, &mut |file| {
            let stem = file.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            let extension = file.extension().and_then(|s| s.to_str()).unwrap_or("");
            let direct = file.parent() == Some(directory.as_path());
            let managed = match scope {
                Scope::Application => {
                    direct && extension == "json" && (hash(stem) || (*relative == "models" && catalog(stem)))
                }
                Scope::Project => {
                    file.parent() == Some(vocal.as_path()) && extension == "wav" && hash(stem)
                }
                Scope::Webview => true,
            };
            if managed {
                files.push(file.to_owned());
            }
            Ok(())
        })?;
    }
    Ok(files)
}
fn remove(files: Vec<PathBuf>) -> io::Result<()> {
    for file in files {
        if let Err(error) = reject_link(&file).and_then(|_| fs::remove_file(&file))
            && error.kind() != io::ErrorKind::NotFound
        {
            return Err(error);
        }
    }
    Ok(())
}
fn pending(app: &AppPaths) -> PathBuf {
    app.runtime().join("clear-cache.json")
}
fn browser(app: &AppPaths) -> PathBuf {
    app.runtime().join("clear-webview.json")
}

pub fn scheduled(app: &AppPaths, scope: Scope, project: Option<&ProjectPaths>) -> io::Result<bool> {
    let jobs: Pending = read_json(&pending(app))?.unwrap_or_default();
    Ok(match scope {
        Scope::Application => jobs.application,
        Scope::Webview => read_json::<bool>(&browser(app))?.unwrap_or(false),
        Scope::Project => project.is_some_and(|p| jobs.projects.iter().any(|q| q == p.root())),
    })
}
pub fn schedule(
    app: &AppPaths,
    scope: Scope,
    project: Option<&ProjectPaths>,
    enable: bool,
) -> io::Result<()> {
    fs::create_dir_all(app.runtime())?;
    let _lock = super::instance_lock(&app.runtime().join("maintenance.lock"))?;
    let mut jobs: Pending = read_json(&pending(app))?.unwrap_or_default();
    match scope {
        Scope::Application => {
            if enable {
                collected(&app.cache(), scope)?;
            }
            jobs.application = enable;
        }
        Scope::Webview => {
            if enable {
                reject_link(&app.cache())?;
                collected(&app.webview(), scope)?;
            }
            return write_json(&browser(app), &enable);
        }
        Scope::Project => {
            let project = project.ok_or_else(|| invalid("未选择工程"))?;
            jobs.projects.retain(|p| p != project.root());
            if enable {
                collected(&project.cache(), scope)?;
                jobs.projects.push(project.root().to_path_buf());
            }
        }
    }
    write_json(&pending(app), &jobs)
}
pub fn before_webview(app: &AppPaths) -> io::Result<()> {
    let file = browser(app);
    if read_json::<bool>(&file)?.unwrap_or(false) {
        if app.cache().try_exists()? {
            reject_link(&app.cache())?;
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            match collected(&app.webview(), Scope::Webview).and_then(remove) {
                Ok(()) => break,
                Err(e)
                    if std::time::Instant::now() < deadline
                        && (e.kind() == io::ErrorKind::NotFound
                            || cfg!(windows) && matches!(e.raw_os_error(), Some(5 | 32 | 33))) =>
                {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                Err(e) => return Err(e),
            }
        }
    }
    if file.try_exists()? {
        fs::remove_file(file)?;
    }
    Ok(())
}
pub fn before_engine(app: &AppPaths) -> io::Result<()> {
    fs::create_dir_all(app.runtime())?;
    let _lock = super::instance_lock(&app.runtime().join("maintenance.lock"))?;
    let Some(jobs) = read_json::<Pending>(&pending(app))? else {
        return Ok(());
    };
    let mut files = vec![];
    if jobs.application {
        files.extend(collected(&app.cache(), Scope::Application)?);
    }
    for root in &jobs.projects {
        if !root.try_exists()? {
            continue;
        }
        reject_link(root)?;
        let project = ProjectPaths::open(root)?;
        if project.root() != root {
            return Err(invalid("工程位置已改变，取消清理"));
        }
        files.extend(collected(&project.cache(), Scope::Project)?);
    }
    remove(files)?;
    fs::remove_file(pending(app))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn webview_eviction_during_cleanup_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let app = AppPaths::locate(dir.path(), dir.path(), None).unwrap();
        let profile = app.webview().join("EBWebView/Default");
        let evicted = profile.join("Cache/gone");
        let live = profile.join("Cache/other");
        let prefs = profile.join("Preferences");
        fs::create_dir_all(profile.join("Cache")).unwrap();
        for path in [&evicted, &live, &prefs] {
            fs::write(path, "fixture").unwrap();
        }
        schedule(&app, Scope::Webview, None, true).unwrap();
        let files = collected(&app.webview(), Scope::Webview).unwrap();
        fs::remove_file(&evicted).unwrap();
        remove(files).unwrap();
        assert!(!live.exists());
        assert!(prefs.is_file());
        before_webview(&app).unwrap();
        assert!(!scheduled(&app, Scope::Webview, None).unwrap());
    }
    #[test]
    fn cleanup_preserves_originals_and_unknown_files() {
        let dir = tempfile::tempdir().unwrap();
        let app = AppPaths::locate(dir.path(), dir.path(), None).unwrap();
        let root = dir.path().join("测试");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join(super::super::ENTRY), "{}").unwrap();
        let project = ProjectPaths::open(&root).unwrap();
        fs::create_dir_all(project.cache().join("vocal")).unwrap();
        fs::create_dir_all(app.cache()).unwrap();
        let render = project
            .cache()
            .join("vocal")
            .join(format!("{}.wav", "a".repeat(64)));
        let index = app.cache().join("vst3.json");
        let sounds = app.cache().join(format!("instruments/{}.json","b".repeat(64)));
        let assets = [
            project.cache().join("vocal/unknown.wav"),
            project.media().join("a.wav"),
            project.recovery().join("a.wav"),
            app.voicebanks().join("vocoder.onnx"),
            app.cache().join("instruments/unmanaged.json"),
        ];
        for path in assets.iter().chain([&render, &index, &sounds]) {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "x").unwrap();
        }
        schedule(&app, Scope::Project, Some(&project), true).unwrap();
        schedule(&app, Scope::Application, None, true).unwrap();
        assert!(index.is_file() && render.is_file());
        before_engine(&app).unwrap();
        assert!(!index.exists() && !render.exists() && !sounds.exists());
        for file in &assets {
            assert!(file.is_file())
        }
    }
    #[cfg(unix)]
    #[test]
    fn cleanup_rejects_link_before_removing_anything() {
        let dir = tempfile::tempdir().unwrap();
        let app = AppPaths::locate(dir.path(), dir.path(), None).unwrap();
        fs::create_dir_all(app.cache()).unwrap();
        let file = app.cache().join("vst3.json");
        fs::write(&file, "x").unwrap();
        schedule(&app, Scope::Application, None, true).unwrap();
        std::os::unix::fs::symlink(dir.path(), app.cache().join("models")).unwrap();
        assert!(before_engine(&app).is_err());
        assert!(file.is_file());
    }
}
