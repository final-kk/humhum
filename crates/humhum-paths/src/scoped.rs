use super::{invalid, reject_link, require_absolute};
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

/// Common portable component alphabet, including when reading Windows projects on Unix.
pub fn validate_name(name: &str) -> io::Result<()> {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    let device = matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(prefix).is_some_and(|s| {
            matches!(
                s,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    });
    if name.is_empty()
        || name.trim() != name
        || name.ends_with('.')
        || name.len() > 255
        || name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|'])
        || name.chars().any(char::is_control)
        || device
    {
        return Err(invalid(format!("无效的文件或目录名 {name:?}")));
    }
    Ok(())
}

pub fn validate_relative(relative: &str) -> io::Result<()> {
    relative.split('/').try_for_each(validate_name)
}

/// Check each ancestor, including dangling links which Path::exists would miss.
pub fn resolve_under(root: &Path, relative: &str) -> io::Result<PathBuf> {
    require_absolute(root)?;
    validate_relative(relative)?;
    reject_link(root)?;
    let mut path = root.to_owned();
    for name in relative.split('/') {
        path.push(name);
        match reject_link(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            result => result?,
        }
    }
    Ok(path)
}

pub fn ensure_directory(root: &Path, relative: &str) -> io::Result<PathBuf> {
    let path = resolve_under(root, relative)?;
    let mut dir = root.to_owned();
    for name in relative.split('/') {
        dir.push(name);
        match fs::create_dir(&dir) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            result => result?,
        }
        reject_link(&dir)?;
        if !dir.is_dir() {
            return Err(invalid("目标不是目录"));
        }
    }
    Ok(path)
}

pub fn is_batch_name(name: &str) -> bool {
    let mut fields = name.split('-');
    [8, 4, 3].into_iter().all(|len| {
        fields
            .next()
            .is_some_and(|v| v.len() == len && v.bytes().all(|b| b.is_ascii_digit()))
    }) && fields.next().is_some_and(|v| {
        v.len() == 8
            && v.bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    }) && fields.next().is_none()
}

pub fn batch_name() -> String {
    let hash = Sha256::digest(uuid::Uuid::new_v4().as_bytes());
    format!(
        "{}-{:02x}{:02x}{:02x}{:02x}",
        chrono::Local::now().format("%Y%m%d-%H%M-%3f"),
        hash[0],
        hash[1],
        hash[2],
        hash[3]
    )
}

#[cfg(windows)]
pub fn publish_directory(source: &Path, destination: &Path) -> std::io::Result<()> {
    if destination.exists() {
        return Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists));
    }
    std::fs::rename(source, destination)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub fn publish_directory(source: &Path, destination: &Path) -> std::io::Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    renameat_with(CWD, source, CWD, destination, RenameFlags::NOREPLACE).map_err(Into::into)
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub fn publish_directory(source: &Path, destination: &Path) -> std::io::Result<()> {
    // The new directory is reserved before copying any project data into it.
    std::fs::create_dir(destination)?;
    let copied = (|| {
        for entry in std::fs::read_dir(source)? {
            let entry = entry?;
            std::fs::rename(entry.path(), destination.join(entry.file_name()))?;
        }
        Ok(())
    })();
    if copied.is_err() {
        let _ = std::fs::remove_dir_all(destination);
    }
    copied
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn portable_components_and_batch() {
        for bad in [
            "", "foo/..", "../x", "C:/foo", "C:foo", "/x", "a//b", "./x", "a\\b", "Nul.wav",
            "com2", "a.", "a ", "<>", "x:y", "a/\n",
        ] {
            assert!(validate_relative(bad).is_err(), "{bad:?}");
        }
        let d = tempfile::tempdir().unwrap();
        assert_eq!(
            ensure_directory(d.path(), "中文/valid.名称").unwrap(),
            d.path().join("中文/valid.名称")
        );
        let a = batch_name();
        assert!(is_batch_name(&a));
        assert!(!is_batch_name("20261214-2148-105-aBcd1234"));
        let fields: Vec<_> = a.split('-').collect();
        assert_eq!(
            fields.iter().map(|s| s.len()).collect::<Vec<_>>(),
            [8, 4, 3, 8]
        );
        assert!(
            fields[..3]
                .iter()
                .all(|s| s.bytes().all(|c| c.is_ascii_digit()))
        );
        assert!(
            fields[3]
                .bytes()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        );
        assert_ne!(a, batch_name());
    }
    #[test]
    fn refuses_directory_links() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let link = root.path().join("link");
        #[cfg(windows)]
        if std::os::windows::fs::symlink_dir(outside.path(), &link).is_err() {
            return;
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(outside.path(), &link).unwrap();
        assert!(ensure_directory(root.path(), "link/out").is_err());
        assert!(!outside.path().join("out").exists());
    }
}
