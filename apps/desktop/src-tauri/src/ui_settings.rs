use humhum_schema::ui::{UiChange, UiSettings};
use std::{path::PathBuf, sync::Mutex};
use tauri::{AppHandle, Emitter, State};

pub(crate) struct UiStore {
    file: PathBuf,
    current: Mutex<Option<UiSettings>>,
}

impl UiStore {
    pub fn new(file: PathBuf) -> Self {
        Self {
            file,
            current: Mutex::new(None),
        }
    }

    // A malformed file must stay intact. The startup screen can retry loading
    // it after a repair, without exposing a writable default snapshot.
    fn load<'a>(&self, slot: &'a mut Option<UiSettings>) -> Result<&'a mut UiSettings, String> {
        if let Some(settings) = slot {
            return Ok(settings);
        }
        let settings = humhum_paths::read_json(&self.file)
            .map_err(|e| format!("{}: {e}", self.file.display()))?
            .unwrap_or_default();
        Ok(slot.insert(settings))
    }
}

#[tauri::command]
pub(crate) fn get_ui_settings(state: State<'_, UiStore>) -> Result<UiSettings, String> {
    let mut slot = state.current.lock().map_err(|e| e.to_string())?;
    Ok(state.load(&mut slot)?.clone())
}
#[tauri::command]
pub(crate) fn update_ui_settings(
    app: AppHandle,
    state: State<'_, UiStore>,
    revision: u64,
    changes: Vec<UiChange>,
) -> Result<(bool, UiSettings), String> {
    let mut slot = state.current.lock().map_err(|e| e.to_string())?;
    let current = state.load(&mut slot)?;
    if current.revision != revision {
        return Ok((false, current.clone()));
    }
    let mut next = current.clone();
    for change in changes {
        next.apply(change);
    }
    use humhum_schema::numeric::Domain;
    for (size, old) in [
        (&mut next.chat_width, current.chat_width),
        (&mut next.dock_height, current.dock_height),
    ] {
        if *size != old
            && let Some(x) = size
        {
            *x = Domain::Continuous.normalize(*x)?;
        }
    }
    if next.appearance != current.appearance
        && let Some(a) = &mut next.appearance
    {
        for n in [&mut a.ui_size, &mut a.agent_size, &mut a.mono_size]
            .into_iter()
            .chain(a.accent_hue.iter_mut())
            .chain(a.neutral_hue.iter_mut())
        {
            *n = Domain::Continuous.normalize(*n)?;
        }
    }
    if let Some(t) = &next.timeline
        && (!t.timecode_fps.is_finite() || t.timecode_fps <= 0.)
    {
        return Err("Invalid timecode frame rate".into());
    }
    if next != *current {
        next.revision = revision.checked_add(1).ok_or("UI settings revision overflow")?;
        humhum_paths::write_json(&state.file, &next).map_err(|e| e.to_string())?;
        *current = next.clone();
        app.emit("humhum://ui", &next).map_err(|e| e.to_string())?;
    }
    Ok((true, next))
}
