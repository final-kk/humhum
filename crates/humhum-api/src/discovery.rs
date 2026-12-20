use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const DEFAULT_DAEMON_ADDR: &str = "127.0.0.1:47711";

use humhum_paths::{AppPaths, read_json, write_json};
use std::io;
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DaemonDiscoveryInfo {
    pub pid: u32,
    pub addr: String,
    pub version: String,
    pub app_root: PathBuf,
    pub data_root: PathBuf,
}
pub fn write_discovery(paths: &AppPaths, info: &DaemonDiscoveryInfo) -> io::Result<()> {
    write_json(&paths.discovery(), info)
}

pub fn read_discovery(paths: &AppPaths) -> io::Result<Option<DaemonDiscoveryInfo>> {
    let info = read_json::<DaemonDiscoveryInfo>(&paths.discovery())?;
    if let Some(record) = &info {
        let addr = record
            .addr
            .parse::<std::net::SocketAddr>()
            .map_err(io::Error::other)?;
        if !addr.ip().is_loopback()
            || record.pid == 0
            || record.data_root.canonicalize()? != paths.data.canonicalize()?
        {
            return Err(io::Error::other("daemon 发现记录与当前数据目录不匹配"));
        }
    }
    Ok(info)
}

pub fn remove_discovery(paths: &AppPaths, pid: u32) -> io::Result<()> {
    if read_discovery(paths)?.is_some_and(|record| record.pid == pid) {
        std::fs::remove_file(paths.discovery())?;
    }
    Ok(())
}

pub fn verify_daemon(paths: &AppPaths, info: &crate::pb::DaemonInfo, pid: u32) -> io::Result<()> {
    if info.pid != pid
        || PathBuf::from(&info.data_root).canonicalize()? != paths.data.canonicalize()?
        || PathBuf::from(&info.app_root).canonicalize()? != paths.install.canonicalize()?
    {
        return Err(io::Error::other("daemon 实例、应用程序或配置目录不匹配"));
    }
    Ok(())
}
#[must_use]
pub fn configured_daemon_addr() -> Option<String> {
    std::env::var("HUMHUM_DAEMON_ADDR")
        .ok()
        .and_then(|addr| (!addr.trim().is_empty()).then(|| addr.trim().to_owned()))
}

#[must_use]
pub fn to_http_endpoint(addr: &str) -> String {
    if addr.starts_with("http://") || addr.starts_with("https://") {
        addr.to_string()
    } else {
        format!("http://{addr}")
    }
}
