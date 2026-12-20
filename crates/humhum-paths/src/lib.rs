//! Storage locations are resolved once at process startup. Child processes receive explicit roots.
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    env, fs,
    io::{self, Write},
    path::{Component, Path, PathBuf},
};

pub mod cache;
pub const ENTRY: &str = "project.humhum";
pub const PORTABLE_FLAG: &str = "portable.flag";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    pub install: PathBuf,
    pub data: PathBuf,
    pub system: PathBuf,
    pub default_projects: PathBuf,
    pub mode: Location,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Location {
    Explicit,
    Portable,
    Custom,
    System,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Pointer {
    data_root: PathBuf,
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

fn system_base() -> io::Result<PathBuf> {
    #[cfg(windows)]
    let base = env::var_os("LOCALAPPDATA").map(PathBuf::from);
    #[cfg(not(windows))]
    let base = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".local/share")));
    base.filter(|p| p.is_absolute())
        .ok_or_else(|| invalid("系统用户数据目录不可用"))
}

pub fn require_absolute(path: &Path) -> io::Result<()> {
    if !path.is_absolute() || path.components().any(|p| p == Component::ParentDir) {
        return Err(invalid(format!(
            "需要无上级跳转的绝对路径：{}",
            path.display()
        )));
    }
    Ok(())
}

pub fn instance_lock(path: &Path) -> io::Result<fs::File> {
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)?;
    file.try_lock()
        .map_err(|error| io::Error::other(format!("{}: {error}", path.display())))?;
    Ok(file)
}

/// Secrets written below this directory inherit only the current user's access.
pub fn private_directory(path: &Path) -> io::Result<()> {
    fs::create_dir_all(path)?;
    reject_link(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(windows)]
    {
        use std::{os::windows::process::CommandExt, process::Command};
        let system = env::var_os("SystemRoot")
            .map(PathBuf::from)
            .ok_or_else(|| invalid("找不到系统目录"))?
            .join("System32");
        let output = Command::new(system.join("whoami.exe"))
            .creation_flags(0x08000000)
            .args(["/user", "/fo", "csv", "/nh"])
            .output()?;
        let sid = String::from_utf8_lossy(&output.stdout);
        let sid = sid
            .trim()
            .rsplit(',')
            .next()
            .unwrap_or_default()
            .trim_matches('"');
        if !output.status.success()
            || !sid.starts_with("S-1-")
            || !sid[4..].chars().all(|c| c == '-' || c.is_ascii_digit())
        {
            return Err(invalid("无法读取当前用户 SID"));
        }
        let output = Command::new(system.join("icacls.exe"))
            .creation_flags(0x08000000)
            .arg(path)
            .args(["/inheritance:r", "/grant:r", &format!("*{sid}:(OI)(CI)F")])
            .output()?;
        if !output.status.success() {
            return Err(invalid("无法设置 Agent 凭据的用户访问权限"));
        }
    }
    Ok(())
}

pub fn scratch(root: &Path) -> io::Result<tempfile::TempDir> {
    require_absolute(root)?;
    fs::create_dir_all(root)?;
    reject_link(root)?;
    tempfile::tempdir_in(root)
}

pub fn ensure_writable(path: &Path) -> io::Result<()> {
    require_absolute(path)?;
    fs::create_dir_all(path)?;
    tempfile::NamedTempFile::new_in(path)?.close()
}

pub fn read_json<T: DeserializeOwned>(path: &Path) -> io::Result<Option<T>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    serde_json::from_slice(&bytes).map(Some).map_err(|e| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{}: {e}", path.display()),
        )
    })
}

pub fn write_bytes(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path.parent().ok_or_else(|| invalid("文件缺少上级目录"))?;
    fs::create_dir_all(parent)?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    temp.persist(path).map_err(|e| e.error)?;
    Ok(())
}
pub fn write_json<T: Serialize + ?Sized>(path: &Path, value: &T) -> io::Result<()> {
    write_bytes(path, &serde_json::to_vec_pretty(value)?)
}

impl AppPaths {
    pub fn knowledge(&self) -> PathBuf {
        self.data.join("knowledge")
    }

    pub fn resolve(override_dir: Option<&Path>, install: Option<&Path>) -> io::Result<Self> {
        let exe = env::current_exe()?;
        let install = install
            .or(exe.parent())
            .ok_or_else(|| invalid("无法确定程序目录"))?;
        let explicit = env::var_os("HUMHUM_CONFIG_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);
        Self::locate(
            &system_base()?,
            install,
            override_dir.or(explicit.as_deref()),
        )
    }

    pub fn locate(base: &Path, install: &Path, explicit: Option<&Path>) -> io::Result<Self> {
        require_absolute(install)?;
        let system = base.join("humhum");
        let (data, mode) = if let Some(path) = explicit {
            (path.to_path_buf(), Location::Explicit)
        } else if install.join(PORTABLE_FLAG).try_exists()? {
            (install.join("data"), Location::Portable)
        } else if let Some(pointer) = read_json::<Pointer>(&system.join("location.json"))? {
            if !pointer.data_root.is_dir() {
                return Err(invalid(format!(
                    "配置目录不可用：{}",
                    pointer.data_root.display()
                )));
            }
            (pointer.data_root, Location::Custom)
        } else {
            (system.clone(), Location::System)
        };
        require_absolute(&data)?;
        let default_projects = if mode == Location::Portable {
            install.join("projects")
        } else {
            base.join("humhum-projects")
        };
        Ok(Self {
            data,
            system,
            mode,
            install: install.to_path_buf(),
            default_projects,
        })
    }
    pub fn agent(&self) -> PathBuf {
        self.data.join("agent")
    }
    pub fn cache(&self) -> PathBuf {
        self.data.join("cache")
    }
    pub fn webview(&self) -> PathBuf {
        self.cache().join("webview")
    }
    pub fn runtime(&self) -> PathBuf {
        self.data.join("runtime")
    }
    pub fn discovery(&self) -> PathBuf {
        self.runtime().join("daemon.json")
    }
    pub fn temp(&self) -> PathBuf {
        self.data.join(".temp")
    }
    pub fn voicebanks(&self) -> PathBuf {
        self.data.join("voicebanks")
    }
    pub fn persisted_project(&self, path: &Path) -> PathBuf {
        if self.mode == Location::Portable
            && let Ok(relative) =
                dunce::simplified(path).strip_prefix(dunce::simplified(&self.default_projects))
            && relative
                .components()
                .all(|p| matches!(p, Component::Normal(_)))
            && !relative.as_os_str().is_empty()
        {
            return relative.to_owned();
        }
        path.to_owned()
    }

    pub fn resolve_project(&self, path: &Path) -> io::Result<PathBuf> {
        if self.mode == Location::Portable
            && !path.is_absolute()
            && !path.as_os_str().is_empty()
            && path.components().all(|p| matches!(p, Component::Normal(_)))
        {
            return Ok(self.default_projects.join(path));
        }
        require_absolute(path)?;
        Ok(path.to_owned())
    }

    pub fn portable_root(&self) -> PathBuf {
        self.install.join("data")
    }
    pub fn select_for_restart(&self, target: &Path) -> io::Result<()> {
        ensure_writable(target)?;
        let flag = self.install.join(PORTABLE_FLAG);
        if target == self.portable_root() {
            return write_bytes(&flag, b"");
        }
        if target == self.system {
            let pointer = self.system.join("location.json");
            if pointer.try_exists()? {
                fs::remove_file(pointer)?;
            }
        } else {
            write_json(
                &self.system.join("location.json"),
                &Pointer {
                    data_root: target.to_path_buf(),
                },
            )?;
        }
        if flag.try_exists()? {
            fs::remove_file(flag)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectPaths(PathBuf);
impl ProjectPaths {
    pub fn at(root: &Path) -> io::Result<Self> {
        require_absolute(root)?;
        if root.file_name().is_none() {
            return Err(invalid("不能用磁盘根目录作为工程目录"));
        }
        Ok(Self(dunce::simplified(root).to_path_buf()))
    }
    pub fn open(path: &Path) -> io::Result<Self> {
        require_absolute(path)?;
        let root = if path.is_file()
            && path
                .file_name()
                .is_some_and(|s| s.eq_ignore_ascii_case(ENTRY))
        {
            path.parent()
                .ok_or_else(|| invalid("工程入口缺少上级目录"))?
        } else {
            path
        };
        let paths = Self::at(root)?;
        for name in [
            ENTRY,
            "settings.json",
            "media",
            "tracks",
            "clips",
            "blobs",
            "history",
            "exports",
            "agent",
            "proposals",
            ".recovery",
            ".cache",
            ".temp",
        ] {
            resolve_under(root, name)?;
        }
        if !paths.entry().is_file() {
            return Err(invalid(format!(
                "找不到工程入口：{}",
                paths.entry().display()
            )));
        }
        Ok(paths)
    }
    pub fn root(&self) -> &Path {
        &self.0
    }
    pub fn entry(&self) -> PathBuf {
        self.0.join(ENTRY)
    }
    pub fn settings(&self) -> PathBuf {
        self.0.join("settings.json")
    }
    pub fn agent(&self) -> PathBuf {
        self.0.join("agent")
    }
    /// Streaming decoders also run standalone on files outside any HumHum project.
    /// Only claim files under the bundle's managed media locations.
    pub fn for_audio(source: &Path) -> io::Result<Option<Self>> {
        let Some(dir) = source.parent() else {
            return Ok(None);
        };
        let root = if dir.ends_with("media") {
            dir.parent()
        } else if dir.ends_with("history/assets") || dir.ends_with(".cache/vocal") {
            dir.parent().and_then(Path::parent)
        } else {
            None
        };
        let Some(root) = root else { return Ok(None) };
        if !root.join(ENTRY).try_exists()? {
            return Ok(None);
        }
        Self::open(root).map(Some)
    }

    pub fn audio_spool(&self) -> io::Result<tempfile::NamedTempFile> {
        fs::create_dir_all(self.temp())?;
        reject_link(&self.temp())?;
        tempfile::NamedTempFile::new_in(self.temp())
    }

    pub fn preview(&self) -> io::Result<tempfile::TempDir> {
        let cache = self.cache();
        fs::create_dir_all(&cache)?;
        reject_link(&cache)?;
        scratch(&cache.join("previews"))
    }

    pub fn media(&self) -> PathBuf {
        self.0.join("media")
    }
    pub fn recovery(&self) -> PathBuf {
        self.0.join(".recovery")
    }
    pub fn cache(&self) -> PathBuf {
        self.0.join(".cache")
    }
    pub fn temp(&self) -> PathBuf {
        self.0.join(".temp")
    }
    pub fn media_file(&self, relative: &str) -> io::Result<PathBuf> {
        let file = relative
            .strip_prefix("media/")
            .or_else(|| relative.strip_prefix("history/assets/"))
            .ok_or_else(|| invalid("音频必须引用工程媒体或历史资产"))?;
        validate_name(file)?;
        if !matches!(file.rsplit_once('.'), Some((_, "wav" | "flac"))) {
            return Err(invalid("无效音频扩展名"));
        }
        self.resolve(relative)
    }
    pub fn exports(&self) -> PathBuf {
        self.root().join("exports")
    }
    pub fn resolve(&self, relative: &str) -> io::Result<PathBuf> {
        resolve_under(self.root(), relative)
    }
}

pub fn relative_to(root: &Path, selected: &Path) -> io::Result<String> {
    require_absolute(root)?;
    require_absolute(selected)?;
    #[cfg(windows)]
    let relative = windows_relative(root, selected);
    #[cfg(not(windows))]
    let relative = selected.strip_prefix(root).ok();
    let relative = relative.ok_or_else(|| invalid("路径不在指定目录内"))?;
    let mut names = Vec::new();
    for part in relative.iter() {
        let name = part.to_str().ok_or_else(|| invalid("路径需要 UTF-8"))?;
        validate_name(name)?;
        names.push(name);
    }
    if names.is_empty() {
        return Err(invalid("需要目录内的相对位置"));
    }
    Ok(names.join("/"))
}

mod scoped;
pub use scoped::{
    batch_name, ensure_directory, is_batch_name, publish_directory, resolve_under, validate_name,
    validate_relative,
};

// Native file dialogs and the engine can return different prefixes for the same directory.
// Compare complete path components without probing a possibly offline external location.
#[cfg(windows)]
fn windows_relative<'a>(root: &Path, selected: &'a Path) -> Option<&'a Path> {
    use std::path::Prefix::{Disk, UNC, VerbatimDisk, VerbatimUNC};
    let mut parts = selected.components();
    for expected in root.components() {
        let actual = parts.next()?;
        let matches = match (expected, actual) {
            (Component::Prefix(a), Component::Prefix(b)) => match (a.kind(), b.kind()) {
                (Disk(x) | VerbatimDisk(x), Disk(y) | VerbatimDisk(y)) => {
                    x.eq_ignore_ascii_case(&y)
                }
                (UNC(a, b) | VerbatimUNC(a, b), UNC(c, d) | VerbatimUNC(c, d)) => {
                    a.eq_ignore_ascii_case(c) && b.eq_ignore_ascii_case(d)
                }
                _ => a == b,
            },
            (Component::Normal(a), Component::Normal(b)) => a.eq_ignore_ascii_case(b),
            _ => expected == actual,
        };
        if !matches {
            return None;
        }
    }
    Some(parts.as_path())
}

pub fn reject_link(path: &Path) -> io::Result<()> {
    let info = fs::symlink_metadata(path)?;
    #[cfg(windows)]
    let link = {
        use std::os::windows::fs::MetadataExt;
        info.file_attributes() & 0x400 != 0
    };
    #[cfg(not(windows))]
    let link = info.is_symlink();
    if link {
        return Err(invalid(format!("拒绝跟随链接：{}", path.display())));
    }
    Ok(())
}

pub fn walk_files(path: &Path, visit: &mut impl FnMut(&Path) -> io::Result<()>) -> io::Result<()> {
    reject_link(path)?;
    if path.is_dir() {
        for item in fs::read_dir(path)? {
            walk_files(&item?.path(), visit)?
        }
    } else if path.is_file() {
        visit(path)?
    } else {
        return Err(invalid("不支持的文件类型"));
    }
    Ok(())
}

pub fn copy_tree(source: &Path, dest: &Path) -> io::Result<()> {
    reject_link(source)?;
    if source.is_file() {
        let mut input = fs::File::open(source)?;
        let mut output = fs::File::create_new(dest)?;
        let expected = input.metadata()?.len();
        if io::copy(&mut input, &mut output)? != expected {
            return Err(io::Error::other("复制不完整"));
        }
        output.sync_all()?;
    } else if source.is_dir() {
        fs::create_dir(dest)?;
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            copy_tree(&entry.path(), &dest.join(entry.file_name()))?;
        }
    } else {
        return Err(invalid("不支持的文件类型"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn precedence_and_broken_pointer() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path();
        let app = base.join("bin");
        fs::create_dir(&app).unwrap();
        let resolve = |p| AppPaths::locate(base, &app, p);
        let current = resolve(None).unwrap();
        assert_eq!(current.data, base.join("humhum"));
        assert_eq!(current.default_projects, base.join("humhum-projects"));
        let custom = base.join("自定义");
        current.select_for_restart(&custom).unwrap();
        assert_eq!(resolve(None).unwrap().data, custom);
        fs::remove_dir(&custom).unwrap();
        assert!(resolve(None).is_err());
        current.select_for_restart(&app.join("data")).unwrap();
        assert_eq!(
            resolve(None).unwrap().default_projects,
            app.join("projects")
        );
        assert_eq!(resolve(Some(&custom)).unwrap().data, custom);
        assert!(resolve(Some(Path::new("relative"))).is_err());
    }
    #[cfg(windows)]
    #[test]
    fn export_dialog_and_canonical_windows_paths_share_a_root() {
        let paths = ProjectPaths::at(Path::new(r"\\?\D:\Work\曲目")).unwrap();
        assert_eq!(paths.root(), Path::new(r"D:\Work\曲目"));
        for selected in [
            r"d:\work\曲目\mix\demo",
            r"\\?\D:\Work\曲目\mix\demo",
            r"D:/Work/曲目/mix/demo",
        ] {
            assert_eq!(
                relative_to(paths.root(), Path::new(selected)).unwrap(),
                "mix/demo"
            );
        }
        let outside = r"D:\Work\曲目副本\mix";
        assert!(relative_to(paths.root(), Path::new(outside)).is_err());
        let network = ProjectPaths::at(Path::new(r"\\?\UNC\server\share\song")).unwrap();
        assert_eq!(
            relative_to(network.root(), Path::new(r"\\server\share\song\mix")).unwrap(),
            "mix"
        );
    }

    #[test]
    fn file_and_folder_identify_same_project() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("新工程");
        let paths = ProjectPaths::at(&root).unwrap();
        assert!(ProjectPaths::open(&root).is_err());
        write_bytes(&paths.entry(), b"{}").unwrap();
        assert_eq!(
            ProjectPaths::open(&paths.entry()).unwrap(),
            ProjectPaths::open(&root).unwrap()
        );
        assert!(paths.resolve("../outside").is_err());
        assert_eq!(paths.exports(), root.join("exports"));
    }
}

mod clone_file;
pub use clone_file::copy_independent;

/// Present ordinary Windows paths without the verbatim prefix when that is lossless.
pub fn display_path(path: &std::path::Path) -> &std::path::Path {
    dunce::simplified(path)
}
