use serde::Serialize;
use std::collections::HashSet;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;
use tauri::window::Color;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, Position, WebviewUrl, WebviewWindowBuilder, WindowEvent};

const DOCK_TABS: &[&str] = &[
    "creation",
    "piano-roll",
    "mixer",
    "telemetry",
    "overview",
    "inspector",
    "performance",
    "sound-library",
    "constraints",
    "history",
    "automation",
    "export-master",
];

const PREFERENCE_TABS: &[&str] = &[
    "engine",
    "general",
    "shortcuts",
    "vst",
    "vocal",
    "model",
    "proxy",
    "appearance",
    "storage", "project", "render","transfer","sessions","project-storage",
];

const WINDOW_BUILD_TIMEOUT: Duration = Duration::from_secs(12);
const WINDOW_ACTION_TIMEOUT: Duration = Duration::from_secs(5);
const DEFAULT_BG_COLOR: Color = Color(8, 9, 14, 255);

static IN_FLIGHT_WINDOWS: LazyLock<Mutex<HashSet<String>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));

struct InFlightGuard {
    label: String,
}

impl InFlightGuard {
    fn acquire(label: &str) -> Result<Self, String> {
        let mut guard = IN_FLIGHT_WINDOWS
            .lock()
            .map_err(|_| "窗口并发保护锁已损坏".to_owned())?;
        if !guard.insert(label.to_owned()) {
            return Err(format!("窗口 {label} 正在创建中"));
        }
        Ok(Self {
            label: label.to_owned(),
        })
    }
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = IN_FLIGHT_WINDOWS.lock() {
            guard.remove(&self.label);
        }
    }
}

#[derive(Debug, Clone, Serialize)]
struct DockWindowEvent {
    tab: String,
}

fn validate_dock_tab(tab: &str) -> Result<(), String> {
    if DOCK_TABS.contains(&tab) {
        Ok(())
    } else {
        Err(format!("Unsupported dock tab: {tab}"))
    }
}

fn dock_window_label(tab: &str) -> String {
    format!("dock-{tab}")
}

fn resolve_bg_color(bg_rgb: Option<[u8; 3]>) -> Color {
    match bg_rgb {
        Some([r, g, b]) => Color(r, g, b, 255),
        None => DEFAULT_BG_COLOR,
    }
}

fn dock_window_size(tab: &str) -> (f64, f64, f64, f64) {
    match tab {
        "mixer" => (1080.0, 620.0, 520.0, 340.0),
        "piano-roll" => (1080.0, 640.0, 600.0, 360.0),
        "overview" => (1080.0, 310.0, 380.0, 160.0),
        "inspector" => (1200.0, 780.0, 660.0, 420.0),
        "performance" => (960.0, 640.0, 520.0, 340.0),
        "telemetry" => (940.0, 580.0, 520.0, 360.0),
        _ => (960.0, 600.0, 520.0, 360.0),
    }
}

fn focus_existing(window: &tauri::WebviewWindow) -> Result<(), String> {
    let _ = window.unminimize();
    window.show().map_err(|e| e.to_string())?;
    window.set_focus().map_err(|e| e.to_string())?;
    Ok(())
}

fn cascade_new_window(window: &tauri::WebviewWindow, existing_count: usize) {
    if existing_count == 0 {
        return;
    }
    let offset = ((existing_count % 6) as i32) * 28;
    if let (Ok(pos), Ok(size), Ok(Some(monitor))) = (
        window.outer_position(),
        window.outer_size(),
        window.current_monitor(),
    ) {
        let area = monitor.work_area();
        let max_x = area.position.x + area.size.width as i32 - size.width as i32;
        let max_y = area.position.y + area.size.height as i32 - size.height as i32;
        let next_x = (pos.x + offset).clamp(area.position.x, max_x.max(area.position.x));
        let next_y = (pos.y + offset).clamp(area.position.y, max_y.max(area.position.y));
        let _ = window.set_position(Position::Physical(PhysicalPosition::new(next_x, next_y)));
    }
}

async fn run_window_op<T, F>(timeout: Duration, timeout_msg: &str, op: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    let handle = tokio::task::spawn_blocking(op);
    match tokio::time::timeout(timeout, handle).await {
        Ok(Ok(res)) => res,
        Ok(Err(join_err)) => Err(format!("窗口任务异常退出: {join_err}")),
        Err(_) => Err(timeout_msg.to_owned()),
    }
}

#[tauri::command]
pub async fn open_dock_window(
    app: AppHandle,
    tab: String,
    title: Option<String>,
    bg_rgb: Option<[u8; 3]>,
) -> Result<(), String> {
    validate_dock_tab(&tab)?;
    let label = dock_window_label(&tab);
    let _in_flight = InFlightGuard::acquire(&label)?;

    if let Some(existing) = app.get_webview_window(&label) {
        return run_window_op(
            WINDOW_ACTION_TIMEOUT,
            "聚焦独立窗口超时",
            move || focus_existing(&existing),
        )
        .await;
    }

    let bg_color = resolve_bg_color(bg_rgb);
    let app_for_build = app.clone();
    let label_for_build = label.clone();
    let tab_for_build = tab.clone();

    let build_res = run_window_op(
        WINDOW_BUILD_TIMEOUT,
        "独立窗口创建超时，已自动取消",
        move || {
            let open_dock_count = app_for_build
                .webview_windows()
                .keys()
                .filter(|name| name.starts_with("dock-"))
                .count();

            let (width, height, min_w, min_h) = dock_window_size(&tab_for_build);
            let url = WebviewUrl::App(format!("index.html?window=dock&tab={tab_for_build}").into());
            let win_title = title
                .filter(|t| !t.trim().is_empty())
                .unwrap_or_else(|| tab_for_build.clone());

            let window = WebviewWindowBuilder::new(&app_for_build, &label_for_build, url)
                .data_directory(app_for_build.state::<std::sync::Arc<crate::DesktopState>>().daemon.paths.webview())
                .title(format!("{win_title} — humhum"))
                .inner_size(width, height)
                .min_inner_size(min_w, min_h)
                .resizable(true)
                .decorations(false)
                .background_color(bg_color)
                .center()
                .build()
                .map_err(|e| e.to_string())?;

            cascade_new_window(&window, open_dock_count);

            let app_handle = app_for_build.clone();
            let tab_owned = tab_for_build;
            window.on_window_event(move |event| {
                if matches!(event, WindowEvent::Destroyed) {
                    let _ = app_handle.emit_to(
                        "main",
                        "humhum://dock-window-closed",
                        DockWindowEvent {
                            tab: tab_owned.clone(),
                        },
                    );
                }
            });

            Ok(())
        },
    )
    .await;

    if build_res.is_err()
        && let Some(partial) = app.get_webview_window(&label)
    {
        let _ = partial.destroy();
    }

    build_res
}

#[tauri::command]
pub async fn focus_dock_window(app: AppHandle, tab: String) -> Result<bool, String> {
    validate_dock_tab(&tab)?;
    let label = dock_window_label(&tab);
    if let Some(existing) = app.get_webview_window(&label) {
        run_window_op(
            WINDOW_ACTION_TIMEOUT,
            "聚焦独立窗口超时",
            move || focus_existing(&existing),
        )
        .await?;
        return Ok(true);
    }
    Ok(false)
}

#[tauri::command]
pub async fn close_dock_window(app: AppHandle, tab: String) -> Result<(), String> {
    validate_dock_tab(&tab)?;
    let label = dock_window_label(&tab);
    if let Some(existing) = app.get_webview_window(&label) {
        run_window_op(
            WINDOW_ACTION_TIMEOUT,
            "关闭独立窗口超时",
            move || existing.close().map_err(|e| e.to_string()),
        )
        .await?;
    }
    Ok(())
}

#[tauri::command]
pub async fn list_dock_windows(app: AppHandle) -> Vec<String> {
    app.webview_windows()
        .keys()
        .filter_map(|label| label.strip_prefix("dock-").map(str::to_owned))
        .filter(|tab| DOCK_TABS.contains(&tab.as_str()))
        .collect()
}

#[tauri::command]
pub async fn open_preferences_window(
    app: AppHandle,
    tab: Option<String>,
    bg_rgb: Option<[u8; 3]>,
) -> Result<(), String> {
    let valid_tab = tab.filter(|t| PREFERENCE_TABS.contains(&t.as_str()));
    let _in_flight = InFlightGuard::acquire("preferences")?;

    if let Some(existing) = app.get_webview_window("preferences") {
        let app_for_emit = app.clone();
        return run_window_op(
            WINDOW_ACTION_TIMEOUT,
            "聚焦偏好设置窗口超时",
            move || {
                focus_existing(&existing)?;
                if let Some(next_tab) = valid_tab {
                    let _ = app_for_emit.emit_to("preferences", "humhum://preferences-tab", next_tab);
                }
                Ok(())
            },
        )
        .await;
    }

    let bg_color = resolve_bg_color(bg_rgb);
    let app_for_build = app.clone();
    let build_res = run_window_op(
        WINDOW_BUILD_TIMEOUT,
        "偏好设置窗口创建超时，已自动取消",
        move || {
            let query = match &valid_tab {
                Some(t) => format!("index.html?window=preferences&tab={t}"),
                None => "index.html?window=preferences".to_owned(),
            };

            let window = WebviewWindowBuilder::new(
                &app_for_build,
                "preferences",
                WebviewUrl::App(query.into()),
            )
            .data_directory(app_for_build.state::<std::sync::Arc<crate::DesktopState>>().daemon.paths.webview())
            .title("humhum")
            .inner_size(940.0, 640.0)
            .min_inner_size(720.0, 480.0)
            .resizable(true)
            .decorations(false)
            .background_color(bg_color)
            .center()
            .build()
            .map_err(|e| e.to_string())?;

            let app_handle = app_for_build.clone();
            window.on_window_event(move |event| {
                if matches!(event, WindowEvent::Destroyed) {
                    let _ = app_handle.emit_to("main", "humhum://preferences-window-closed", ());
                }
            });

            Ok(())
        },
    )
    .await;

    if build_res.is_err()
        && let Some(partial) = app.get_webview_window("preferences")
    {
        let _ = partial.destroy();
    }

    build_res
}

pub fn attach_main_window_lifecycle(app: &tauri::App) {
    if let Some(main_window) = app.get_webview_window("main") {
        let app_handle = app.handle().clone();
        main_window.on_window_event(move |event| {
            if matches!(event, WindowEvent::Destroyed) {
                for (label, window) in app_handle.webview_windows() {
                    if label != "main" {
                        let _ = window.destroy();
                    }
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_dock_tabs() {
        for tab in DOCK_TABS {
            assert!(validate_dock_tab(tab).is_ok());
        }
        assert!(validate_dock_tab("unknown").is_err());
        assert!(validate_dock_tab("").is_err());
    }

    #[test]
    fn builds_dock_window_labels() {
        assert_eq!(dock_window_label("mixer"), "dock-mixer");
        assert_eq!(dock_window_label("piano-roll"), "dock-piano-roll");
    }

    #[test]
    fn resolves_background_color_with_dark_fallback() {
        assert_eq!(resolve_bg_color(None), DEFAULT_BG_COLOR);
        assert_eq!(resolve_bg_color(Some([245, 247, 250])), Color(245, 247, 250, 255));
    }

    #[test]
    fn in_flight_guard_deduplicates_until_dropped() {
        let label = "dock-test-guard";
        let first = InFlightGuard::acquire(label);
        assert!(first.is_ok());
        assert!(InFlightGuard::acquire(label).is_err());
        drop(first);
        assert!(InFlightGuard::acquire(label).is_ok());
    }
}
