//! Process-wide environment shared by control-plane inference sessions.
use ort::environment::Environment;
use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};

pub fn environment(library: &Path) -> Result<Environment, String> {
    // ORT allows one environment per process, even after closing the last session.
    static RUNTIME: Mutex<Option<(PathBuf, Environment)>> = Mutex::new(None);
    let path = library
        .canonicalize()
        .map_err(|e| format!("{}: {e}", library.display()))?;
    let mut runtime = RUNTIME.lock().map_err(|e| e.to_string())?;
    if let Some((loaded, environment)) = runtime.as_ref() {
        if *loaded != path {
            return Err(format!(
                "ONNX Runtime 已从 {} 初始化，切换运行库需要重启",
                loaded.display()
            ));
        }
        return Ok(environment.clone());
    }
    let environment = ort::init_from(&path)
        .map_err(|e| e.to_string())?
        .build()
        .map_err(|e| e.to_string())?;
    *runtime = Some((path, environment.clone()));
    Ok(environment)
}
