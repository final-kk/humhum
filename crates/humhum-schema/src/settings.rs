use crate::vst3::Vst3PluginDescriptor;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

fn default_audition_duration_ms() -> u32 {
    320
}

fn default_audition_velocity() -> f32 {
    0.85
}

fn default_arrangement_zoom() -> u32 {
    20
}

fn default_piano_roll_zoom() -> u32 {
    56
}

const RECENT_PROJECT_LIMIT: usize = 8;

fn project_path_key(path: &str) -> String {
    let path = path.trim_end_matches(std::path::is_separator);
    if cfg!(windows) {
        path.replace('\\', "/").to_lowercase()
    } else {
        path.to_string()
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ShortcutPreset {
    #[default]
    Humhum,
    Cubase,
    LogicPro,
    AbletonLive,
    FlStudio,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ResourcePaths {
    pub project_directory: Option<String>,
    pub import_directory: Option<String>,
    pub profiles_directory: Option<String>,
    pub adapter_search_paths: Vec<String>,
    pub vst3_preset_search_paths: Vec<String>,
    pub vst3_search_paths: Vec<String>,
    pub include_default_vst3_paths: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub skip_instrument_scan: bool,
    pub diffsinger_search_paths: Vec<String>,
    pub include_default_diffsinger_paths: bool,
}

impl Default for ResourcePaths {
    fn default() -> Self {
        Self {
            project_directory: None,
            import_directory: None,
            profiles_directory: None,
            adapter_search_paths: vec![],
            vst3_preset_search_paths: vec![],
            vst3_search_paths: vec![],
            include_default_vst3_paths: true,
            skip_instrument_scan: false,
            diffsinger_search_paths: vec![],
            include_default_diffsinger_paths: true,
        }
    }
}

impl ResourcePaths {
    pub fn normalize(&mut self) {
        for paths in [
            &mut self.vst3_search_paths,
            &mut self.diffsinger_search_paths,
            &mut self.adapter_search_paths,
            &mut self.vst3_preset_search_paths,
        ] {
            *paths = normalize_search_paths(paths);
        }
    }
    pub fn directories(&self) -> impl Iterator<Item = &String> {
        self.project_directory
            .iter()
            .chain(&self.import_directory)
            .chain(&self.profiles_directory)
            .chain(&self.adapter_search_paths)
            .chain(&self.vst3_preset_search_paths)
            .chain(&self.vst3_search_paths)
            .chain(&self.diffsinger_search_paths)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AppSettings {
    pub preferences: AppPreferences,
    pub paths: ResourcePaths,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum Vst3ScanThreads {
    #[default]
    Auto,
    All,
    Manual {
        threads: std::num::NonZeroUsize,
    },
}

impl Vst3ScanThreads {
    pub fn effective(self, available: usize) -> usize {
        let limit = available.max(1);
        match self {
            Self::Auto => (limit / 2).max(1),
            Self::All => limit,
            Self::Manual { threads } => threads.get().min(limit),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AppPreferences {
    pub network: crate::agent_config::Network,
    pub revision: u64,
    pub audio: crate::device::AudioSettings,
    pub vst3_auto_recover: bool,
    pub vst3_progressive_load: bool,
    pub vst3_lazy_dormant_load: bool,
    #[serde(default)]
    pub vst3_scan_threads: Vst3ScanThreads,
    #[serde(default)]
    pub track_duplication: crate::duplicate::DuplicatePreferences,
    pub follow_playhead: bool,
    pub shortcut_preset: ShortcutPreset,
    #[serde(default, skip_serializing_if = "Vec::is_empty", deserialize_with = "crate::shortcuts::deserialize_profiles")]
    #[schemars(with = "Vec<crate::shortcuts::ShortcutProfile>")]
    pub shortcut_profiles: Vec<crate::shortcuts::ShortcutProfile>,
    pub audition_duration_ms: u32,
    pub audition_velocity: f32,
    pub default_arrangement_zoom: u32,
    pub default_piano_roll_zoom: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_project_path: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recent_project_paths: Vec<String>,
}

impl Default for AppPreferences {
    fn default() -> Self {
        Self {
            network: Default::default(),
            revision: 0,
            audio: crate::device::AudioSettings::default(),
            vst3_auto_recover: true,
            vst3_progressive_load: true,
            vst3_lazy_dormant_load: true,
            vst3_scan_threads: Vst3ScanThreads::Auto,
            track_duplication: Default::default(),
            follow_playhead: true,
            shortcut_preset: ShortcutPreset::default(),
            shortcut_profiles: Vec::new(),
            audition_duration_ms: default_audition_duration_ms(),
            audition_velocity: default_audition_velocity(),
            default_arrangement_zoom: default_arrangement_zoom(),
            default_piano_roll_zoom: default_piano_roll_zoom(),
            last_project_path: None,
            recent_project_paths: Vec::new(),
        }
    }
}

impl AppPreferences {
    pub fn sanitize(&mut self) {
        self.audition_duration_ms = self.audition_duration_ms.clamp(40, 4000);
        self.default_arrangement_zoom = self.default_arrangement_zoom.clamp(8, 64);
        self.default_piano_roll_zoom = self.default_piano_roll_zoom.clamp(24, 120);
    }

    pub fn set_active_project(&mut self, path: &str) {
        let path = path.trim();
        self.last_project_path = (!path.is_empty()).then(|| path.to_string());
        let mut seen = HashSet::new();
        self.recent_project_paths = self
            .last_project_path
            .iter()
            .chain(&self.recent_project_paths)
            .map(|path| path.trim())
            .filter(|path| !path.is_empty() && seen.insert(project_path_key(path)))
            .take(RECENT_PROJECT_LIMIT)
            .map(str::to_string)
            .collect();
    }
}

fn normalize_search_paths(paths: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut clean_paths = Vec::new();
    for raw in paths {
        let trimmed = raw.trim().trim_matches('"').trim_matches('\'').trim();
        if trimmed.is_empty() {
            continue;
        }
        let key = trimmed.to_lowercase();
        if seen.insert(key) {
            clean_paths.push(trimmed.to_string());
        }
    }
    clean_paths
}

/// File metadata fingerprint for incremental VST3 scanning.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Vst3ModuleFingerprint {
    pub path: String,
    pub modified_epoch_secs: u64,
    pub modified_subsec_nanos: u32,
    pub file_size: u64,
}

/// Cached VST3 scan catalog persisted locally as `cache/vst3.json`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Vst3ScanCache {
    #[serde(default)]
    pub plugins: Vec<Vst3PluginDescriptor>,
    #[serde(default)]
    pub scanned_paths: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_scanned_epoch_secs: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub module_fingerprints: Vec<Vst3ModuleFingerprint>,
}

/// Runtime settings snapshot returned to the UI, including storage path diagnostics.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AppSettingsSnapshot {
    pub settings: AppSettings,
    pub active_config_dir: String,
    pub default_config_dir: String,
    pub default_projects_dir: String,
    pub default_voicebank_dir: String,
    pub config_override: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_local_config_dir: Option<String>,
    pub cached_vst3_count: usize,
    pub vst3_scan_cores: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_vst3_scan_epoch_secs: Option<u64>,
}

/// Result of switching the persistent config directory.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ConfigMigrationReport {
    pub snapshot: AppSettingsSnapshot,
    pub action: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExportSettings {
    pub format: crate::media::ExportFormat,
    pub sample_rate: u32,
    pub stems: bool,
}

impl Default for ExportSettings {
    fn default() -> Self {
        Self {
            format: crate::media::ExportFormat::Wav24,
            sample_rate: 48000,
            stems: false,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectView {
    pub scroll_beat: f64,
    pub scroll_y: f64,
    pub arrangement_zoom: Option<f64>,
    pub track_header_width: Option<u32>,
    pub track_height: Option<u32>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub track_heights: std::collections::BTreeMap<crate::TrackId, u32>,
    pub overview_height: Option<u32>,
    pub piano_roll_zoom: Option<f64>,
    pub collapsed_tracks: Vec<crate::TrackId>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectSettings {
    pub revision: u64,
    pub export: ExportSettings,
    pub view: ProjectView,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectSettingsUpdate {
    pub instance_id: String,
    pub settings: ProjectSettings,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ActiveProject {
    pub root: String,
    pub instance_id: String,
    pub name: String,
    pub dirty: bool,
    pub settings: ProjectSettings,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ProjectSaveStatus {
    pub instance_id: String,
    pub sequence: u64,
    pub dirty: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct WorkspaceSnapshot {
    pub active: Option<ActiveProject>,
    pub startup_error: Option<String>,
}
