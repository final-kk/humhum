use humhum_paths::{
    AppPaths, ENTRY, ensure_writable, instance_lock, read_json, require_absolute, write_json,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    ffi::OsString,
    fs::File,
    io::{self, BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager, State};
use uuid::Uuid;

#[derive(Default)]
pub struct Launch {
    pub config: Option<PathBuf>,
    pub project: Option<PathBuf>,
    pub headless: bool,
}
impl Launch {
    pub fn parse(args: impl Iterator<Item = OsString>) -> io::Result<Self> {
        let mut launch = Self::default();
        let mut args = args.peekable();
        while let Some(arg) = args.next() {
            if arg == "--config-dir" {
                let value = PathBuf::from(
                    args.next()
                        .ok_or_else(|| io::Error::other("--config-dir 缺少目录"))?,
                );
                require_absolute(&value)?;
                if launch.config.replace(value).is_some() {
                    return Err(io::Error::other("重复指定配置目录"));
                }
            } else if arg == "--headless" {
                launch.headless = true;
            } else {
                let arg = if arg == "--project" {
                    args.next()
                        .ok_or_else(|| io::Error::other("--project 缺少工程"))?
                } else {
                    arg
                };
                let path = std::path::absolute(arg)?;
                validate(&path)?;
                if launch.project.replace(path).is_some() {
                    return Err(io::Error::other("一次只能指定一个工程"));
                }
            }
        }
        Ok(launch)
    }
}
fn validate(path: &Path) -> io::Result<()> {
    require_absolute(path)?;
    if !path.is_dir()
        && !path
            .file_name()
            .is_some_and(|s| s.eq_ignore_ascii_case(ENTRY)||s.eq_ignore_ascii_case("workspace.humlab"))
    {
        return Err(io::Error::other("请选择工程目录、project.humhum 或 workspace.humlab"));
    }
    Ok(())
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Channel {
    port: u16,
    nonce: Uuid,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    nonce: Uuid,
    project: Option<PathBuf>,
}
pub struct Owner {
    file: PathBuf,
    listener: TcpListener,
    nonce: Uuid,
    _lock: File,
}
impl Drop for Owner {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.file);
    }
}

pub fn claim(paths: &AppPaths, project: Option<&Path>) -> io::Result<Option<Owner>> {
    ensure_writable(&paths.runtime())?;
    let file = paths.runtime().join("desktop.json");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match instance_lock(&paths.runtime().join("desktop.lock")) {
            Ok(lock) => {
                let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
                let channel = Channel {
                    port: listener.local_addr()?.port(),
                    nonce: Uuid::new_v4(),
                };
                write_json(&file, &channel)?;
                return Ok(Some(Owner {
                    file,
                    listener,
                    nonce: channel.nonce,
                    _lock: lock,
                }));
            }
            Err(error) if Instant::now() >= deadline => return Err(error),
            Err(_) => {}
        }
        if let Some(channel) = read_json::<Channel>(&file)? {
            let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, channel.port));
            if let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(350)) {
                stream.set_read_timeout(Some(Duration::from_secs(20)))?;
                stream.set_write_timeout(Some(Duration::from_secs(2)))?;
                let mut hello = [0; 16];
                stream.read_exact(&mut hello)?;
                if hello != *channel.nonce.as_bytes() {
                    return Err(io::Error::other("运行实例身份校验失败"));
                }
                serde_json::to_writer(
                    &mut stream,
                    &Request {
                        nonce: channel.nonce,
                        project: project.map(Path::to_owned),
                    },
                )?;
                stream.write_all(b"\n")?;
                let mut ack = [0; 1];
                stream.read_exact(&mut ack)?;
                if ack != [1] {
                    return Err(io::Error::other("运行实例拒绝打开请求"));
                }
                return Ok(None);
            }
        }
        std::thread::sleep(Duration::from_millis(80));
    }
}

#[derive(Default)]
pub(crate) struct Pending(Mutex<VecDeque<PathBuf>>);
impl Pending {
    pub fn new(project: Option<PathBuf>) -> Self {
        Self(Mutex::new(project.into_iter().collect()))
    }
    pub fn take_arrangement(&self) -> Result<Option<PathBuf>, String> {
        let mut queue = self.0.lock().map_err(|e| e.to_string())?;
        if queue.front().is_some_and(|p| humhum_lab::workspace::is_workspace(p)) {
            return Ok(None);
        }
        Ok(queue.pop_front())
    }
    pub fn take(&self) -> Result<Option<PathBuf>, String> {
        Ok(self.0.lock().map_err(|e| e.to_string())?.pop_front())
    }
    fn push(&self, path: PathBuf) -> io::Result<()> {
        validate(&path)?;
        self.0
            .lock()
            .map_err(|_| io::Error::other("打开队列不可用"))?
            .push_back(path);
        Ok(())
    }
}
#[tauri::command]
pub(crate) fn next_open_request(
    window: tauri::Window,
    pending: State<'_, std::sync::Arc<Pending>>,
) -> Result<Option<PathBuf>, String> {
    if window.label() != "main" {
        return Err("只能通过主窗口打开工程".into());
    }
    pending.take()
}
impl Owner {
    pub fn serve(&self, app: AppHandle) -> io::Result<()> {
        let listener = self.listener.try_clone()?;
        let nonce = self.nonce;
        std::thread::Builder::new()
            .name("desktop-open".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    let Ok(mut stream) = stream else { break };
                    let result = receive(&mut stream, nonce, |project| {
                        if let Some(path) = project {
                            app.state::<std::sync::Arc<Pending>>().push(path)?;
                        }
                        if let Some(window) = app.get_webview_window("main") {
                            let _ = window.show();
                            let _ = window.unminimize();
                            let _ = window.set_focus();
                            let _ = window.emit("humhum://open-request", ());
                        }
                        Ok(())
                    });
                    let _ = stream.write_all(&[u8::from(result.is_ok())]);
                }
            })?;
        Ok(())
    }
}
fn receive(
    stream: &mut TcpStream,
    nonce: Uuid,
    accept: impl FnOnce(Option<PathBuf>) -> io::Result<()>,
) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    stream.write_all(nonce.as_bytes())?;
    let mut bytes = Vec::new();
    BufReader::new(stream.take(128 * 1024)).read_until(b'\n', &mut bytes)?;
    let request: Request = serde_json::from_slice(&bytes)?;
    if request.nonce != nonce {
        return Err(io::Error::other("桌面实例不匹配"));
    }
    accept(request.project)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn forward_only_within_data_root() {
        let dir = tempfile::tempdir().unwrap();
        let a = AppPaths::locate(dir.path(), dir.path(), None).unwrap();
        let b = AppPaths::locate(dir.path(), dir.path(), Some(&dir.path().join("独立"))).unwrap();
        let project = dir.path().join("作品").join(ENTRY);
        let owner = claim(&a, None).unwrap().unwrap();
        let _other = claim(&b, None).unwrap().unwrap();
        std::thread::scope(|scope| {
            let client = scope.spawn(|| assert!(claim(&a, Some(&project)).unwrap().is_none()));
            let (mut stream, _) = owner.listener.accept().unwrap();
            receive(&mut stream, owner.nonce, |path| {
                assert_eq!(path.as_ref(), Some(&project));
                Ok(())
            })
            .unwrap();
            stream.write_all(&[1]).unwrap();
            client.join().unwrap();
        });
        let launch = Launch::parse(
            [
                project.into_os_string(),
                "--config-dir".into(),
                b.data.into_os_string(),
            ]
            .into_iter(),
        )
        .unwrap();
        assert!(launch.project.unwrap().ends_with(ENTRY));
        assert!(Launch::parse(["other.humhum".into()].into_iter()).is_err());
    }
}
