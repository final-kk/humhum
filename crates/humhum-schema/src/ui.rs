use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Appearance {
    pub theme: String,
    pub density: String,
    pub shape: String,
    pub glow: String,
    pub glass: bool,
    pub reduced_motion: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accent_hue: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub neutral_hue: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeline: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub piano: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub playhead: Option<String>,
    pub ui_size: f64,
    pub agent_size: f64,
    pub mono_size: f64,
    pub mono_font: String,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Divisions {
    pub bars: String,
    pub time: String,
    pub timecode: String,
    pub samples: String,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Timeline {
    pub ruler_unit: String,
    pub timecode_fps: f64,
    pub dual_ruler: bool,
    pub arrangement_division_by_unit: Divisions,
    pub arrangement_snap_enabled: bool,
    pub arrangement_snap_mode: String,
    pub arrangement_snap_reference: String,
    pub show_sections: bool,
    pub show_chords: bool,
    pub piano_follows_main_ruler: bool,
    pub piano_local_ruler_unit: String,
    pub piano_division_by_unit: Divisions,
    pub piano_snap_enabled: bool,
    pub piano_snap_mode: String,
    pub piano_snap_reference: String,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub enum UiLocale {
    #[serde(rename = "zh-CN")]
    SimplifiedChinese,
    #[serde(rename = "en")]
    English,
}

#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct UiSettings {
    pub revision: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub locale: Option<UiLocale>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub appearance: Option<Appearance>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeline: Option<Timeline>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tabs: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub creation_tool: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chat_width: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dock_height: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub collapsed: Option<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(
    deny_unknown_fields,
    tag = "field",
    content = "value",
    rename_all = "camelCase"
)]
pub enum UiChange {
    Locale(UiLocale),
    Appearance(Box<Appearance>),
    Timeline(Box<Timeline>),
    Tabs(Vec<String>),
    CreationTool(String),
    ChatWidth(f64),
    DockHeight(f64),
    Collapsed(bool),
    Replace(Box<UiSettings>),
    ResetLayout,
}
impl UiSettings {
    pub fn apply(&mut self, change: UiChange) {
        match change {
            UiChange::Locale(value) => self.locale = Some(value),
            UiChange::Appearance(value) => self.appearance = Some(*value),
            UiChange::Timeline(value) => self.timeline = Some(*value),
            UiChange::Tabs(value) => self.tabs = Some(value),
            UiChange::CreationTool(value) => self.creation_tool = Some(value),
            UiChange::ChatWidth(value) => self.chat_width = Some(value),
            UiChange::DockHeight(value) => self.dock_height = Some(value),
            UiChange::Collapsed(value) => self.collapsed = Some(value),
            UiChange::Replace(next) => {
                let revision = self.revision;
                *self = *next;
                self.revision = revision;
            }
            UiChange::ResetLayout => {
                self.appearance = None;
                self.tabs = None;
                self.chat_width = None;
                self.dock_height = None;
                self.collapsed = None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{from_value, json, to_value};

    #[test]
    fn locale_is_an_explicit_application_preference() {
        let mut settings = UiSettings::default();
        assert_eq!(to_value(&settings).unwrap(), json!({"revision": 0}));
        for (code, locale) in [
            ("en", UiLocale::English),
            ("zh-CN", UiLocale::SimplifiedChinese),
        ] {
            settings.apply(from_value(json!({"field":"locale", "value":code})).unwrap());
            settings.apply(UiChange::ResetLayout);
            assert_eq!(settings.locale, Some(locale));
            let snapshot = to_value(&settings).unwrap();
            assert_eq!(snapshot["locale"], code);
            assert_eq!(from_value::<UiSettings>(snapshot).unwrap(), settings);
        }
        settings.revision = 12;
        settings.apply(UiChange::Replace(Box::default()));
        assert_eq!(settings.locale, None);
        assert_eq!(settings.revision, 12);
        assert!(from_value::<UiSettings>(json!({"revision":0,"locale":"auto"})).is_err());
        assert!(from_value::<UiChange>(json!({"field":"locale","value":"fr"})).is_err());
    }
}
