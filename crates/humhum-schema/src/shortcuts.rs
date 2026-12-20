use crate::settings::ShortcutPreset;
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    sync::LazyLock,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ShortcutPlatform {
    Windows,
    Macos,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShortcutMacro {
    pub id: String,
    pub name: String,
    pub commands: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShortcutProfile {
    pub platform: ShortcutPlatform,
    pub preset: ShortcutPreset,
    // An empty list is an explicit unbind, unlike an absent command.
    pub bindings: BTreeMap<String, Vec<String>>,
    pub macros: Vec<ShortcutMacro>,
}

#[derive(Deserialize)]
struct Definition {
    scope: String,
    #[serde(default)]
    keys: BTreeMap<String, String>,
    #[serde(default, rename = "macro")]
    composable: bool,
}

#[derive(Deserialize)]
struct Catalogue {
    keys: Vec<String>,
    reserved: BTreeMap<String, Vec<String>>,
    commands: BTreeMap<String, Definition>,
}

static CATALOGUE: LazyLock<Catalogue> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../resources/shortcuts.json"))
        .expect("invalid bundled shortcut definitions")
});

pub fn deserialize_profiles<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<ShortcutProfile>, D::Error> {
    let profiles = Vec::<ShortcutProfile>::deserialize(d)?;
    validate_profiles(&profiles).map_err(serde::de::Error::custom)?;
    Ok(profiles)
}

pub fn validate_profiles(profiles: &[ShortcutProfile]) -> Result<(), String> {
    for (index, p) in profiles.iter().enumerate() {
        if profiles[..index]
            .iter()
            .any(|a| a.preset == p.preset && a.platform == p.platform)
        {
            return Err("duplicate shortcut profile".into());
        }
        p.validate()?;
    }
    Ok(())
}

fn scope_mask(scope: &str) -> u8 {
    match scope {
        "arrangement" => 1,
        "piano" => 2,
        "mixer" => 4,
        "editor" => 1 | 2,
        "selection" => 1 | 2 | 4,
        "track" => 1 | 4,
        _ => u8::MAX,
    }
}

fn valid_stroke(stroke: &str, mac: bool) -> bool {
    let mut key = stroke;
    for modifier in ["Ctrl+", "Alt+", "Cmd+", "Shift+"] {
        if modifier != "Cmd+" || mac {
            key = key.strip_prefix(modifier).unwrap_or(key);
        }
    }
    let platform = if mac { "macos" } else { "windows" };
    !CATALOGUE.reserved[platform].iter().any(|s| s == stroke)
        && (CATALOGUE.keys.iter().any(|k| k == key)
            || (key.len() == 1
                && (key.as_bytes()[0].is_ascii_uppercase() || key.as_bytes()[0].is_ascii_digit()))
            || (1..=24).any(|i| key == format!("F{i}"))
            || key
                .strip_prefix("Num")
                .is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit()))
}

impl ShortcutProfile {
    pub fn validate(&self) -> Result<(), String> {
        let catalogue = &*CATALOGUE;
        let mac = self.platform == ShortcutPlatform::Macos;
        let preset = match self.preset {
            ShortcutPreset::Humhum => "humhum",
            ShortcutPreset::Cubase => "cubase",
            ShortcutPreset::AbletonLive => "ableton_live",
            ShortcutPreset::LogicPro => "logic_pro",
            ShortcutPreset::FlStudio => "fl_studio",
        };
        if self.macros.len() > 32 {
            return Err("too many shortcut macros".into());
        }
        let mut ids = HashSet::new();
        for m in &self.macros {
            if !m.id.strip_prefix("macro.").is_some_and(|s| {
                !s.is_empty()
                    && s.len() <= 64
                    && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
            }) || !ids.insert(&m.id)
                || m.name.trim().is_empty()
                || m.name.chars().count() > 64
                || m.name.chars().any(char::is_control)
                || !(1..=16).contains(&m.commands.len())
                || !m
                    .commands
                    .iter()
                    .all(|id| catalogue.commands.get(id).is_some_and(|d| d.composable))
            {
                return Err("invalid shortcut macro".into());
            }
        }
        if let Some(id) = self
            .bindings
            .keys()
            .find(|id| !catalogue.commands.contains_key(*id) && !ids.contains(*id))
        {
            return Err(format!("unrecognized shortcut command: {id}"));
        }
        let mut occupied: Vec<(&str, u8, String)> = Vec::new();
        let mac_preset = format!("mac_{preset}");
        for (id, def) in catalogue
            .commands
            .iter()
            .map(|(id, d)| (id, Some(d)))
            .chain(ids.into_iter().map(|id| (id, None)))
        {
            let scope = def.map_or(2, |d| scope_mask(&d.scope));
            let defaults: Vec<String>;
            let keys = if let Some(custom) = self.bindings.get(id) {
                custom
            } else if let Some(d) = def {
                let keys = &d.keys;
                let raw = (if mac { keys.get(&mac_preset) } else { None })
                    .or_else(|| keys.get(preset))
                    .or_else(|| if mac { keys.get("mac") } else { None })
                    .or_else(|| keys.get("default"));
                defaults = raw
                    .into_iter()
                    .flat_map(|s| s.split(';'))
                    .filter(|s| !s.is_empty())
                    .map(|s| s.replace("Mod+", if mac { "Cmd+" } else { "Ctrl+" }))
                    .collect();
                &defaults
            } else {
                continue;
            };
            if keys.len() > 4 {
                return Err(format!("too many bindings for {id}"));
            }
            for key in keys {
                let mut parts = key.split(',');
                if key.len() > 80
                    || !parts.next().is_some_and(|k| valid_stroke(k, mac))
                    || parts
                        .next()
                        .is_some_and(|k| k == "Escape" || !valid_stroke(k, mac))
                    || parts.next().is_some()
                {
                    return Err(format!("invalid shortcut for {id}"));
                }
                if let Some((other, _, _)) = occupied.iter().find(|(_, mask, prev)| {
                    scope & mask != 0
                        && (prev == key
                            || prev.strip_prefix(key).is_some_and(|s| s.starts_with(','))
                            || key.strip_prefix(prev).is_some_and(|s| s.starts_with(',')))
                }) {
                    return Err(format!("shortcut conflict: {id} / {other} ({key})"));
                }
                occupied.push((id, scope, key.clone()));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn profile() -> ShortcutProfile {
        ShortcutProfile {
            preset: ShortcutPreset::Humhum,
            platform: ShortcutPlatform::Windows,
            bindings: BTreeMap::new(),
            macros: Vec::new(),
        }
    }
    #[test]
    fn defaults_are_unambiguous() {
        for platform in [ShortcutPlatform::Windows, ShortcutPlatform::Macos] {
            for preset in [
                ShortcutPreset::Humhum,
                ShortcutPreset::Cubase,
                ShortcutPreset::AbletonLive,
                ShortcutPreset::FlStudio,
                ShortcutPreset::LogicPro,
            ] {
                ShortcutProfile {
                    platform,
                    preset,
                    ..profile()
                }
                .validate()
                .unwrap();
            }
        }
    }
    #[test]
    fn imported_settings_cannot_hide_conflicts_or_run_arbitrary_macros() {
        let mut p = profile();
        for key in [
            "Ctrl+K,B",
            "Shift+Ctrl+S",
            "Cmd+K",
            "Alt+F4",
            "A,B,C",
            "A,Escape",
            "Space",
        ] {
            p.bindings.insert("file.save".into(), vec![key.into()]);
            assert!(p.validate().is_err(), "{key}");
        }
        p.bindings.insert("file.save".into(), vec![]);
        p.bindings
            .insert("workspace.commands".into(), vec!["Ctrl+S".into()]);
        p.validate().unwrap();
        assert!(validate_profiles(&[p.clone(), p.clone()]).is_err());
        p.macros.push(ShortcutMacro {
            id: "macro.test".into(),
            name: "Test".into(),
            commands: vec!["piano.up".into(), "piano.quantize".into()],
        });
        p.validate().unwrap();
        p.macros[0].commands[0] = "file.close".into();
        let mut json = serde_json::to_value(crate::AppPreferences::default()).unwrap();
        json["shortcut_profiles"] = serde_json::json!([p]);
        assert!(serde_json::from_value::<crate::AppPreferences>(json).is_err());
    }
}
