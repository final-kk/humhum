use crate::diffsinger::list_voices_in_roots;
use humhum_schema::vocal::{VocalCatalogArgs, VocalCatalogEntry, VocalCatalogItem, VocalVoiceType};
use serde::Deserialize;
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::OnceLock,
};

fn catalog_entries() -> &'static [VocalCatalogEntry] {
    static ENTRIES: OnceLock<Vec<VocalCatalogEntry>> = OnceLock::new();
    ENTRIES.get_or_init(|| {
        serde_json::from_str(include_str!("voice_catalog.json").trim_start_matches('\u{feff}'))
            .expect("valid bundled voice_catalog.json")
    })
}

fn parse_voice_type(raw: &str) -> Option<VocalVoiceType> {
    let norm = raw.trim().to_lowercase();
    if norm.is_empty() {
        return None;
    }
    if norm == "f" || norm.contains("female") || norm.contains("woman") || norm.contains('女') {
        return Some(VocalVoiceType::Female);
    }
    if norm == "m" || norm.contains("male") || norm.contains("man") || norm.contains('男') {
        return Some(VocalVoiceType::Male);
    }
    if norm.contains("androgynous") || norm.contains("neutral") || norm.contains("中性") {
        return Some(VocalVoiceType::Androgynous);
    }
    if norm.contains("variable") || norm.contains("多") {
        return Some(VocalVoiceType::Variable);
    }
    None
}

fn explicit_voice_type(bank: &Path) -> Option<VocalVoiceType> {
    if let Ok(text) = fs::read_to_string(bank.join("character.txt")) {
        for line in text.lines() {
            let trimmed = line.trim();
            for prefix in ["gender=", "voice_type=", "sex="] {
                if let Some(rest) = trimmed
                    .get(..prefix.len())
                    .filter(|p| p.eq_ignore_ascii_case(prefix))
                    .and_then(|_| trimmed.get(prefix.len()..))
                    && let Some(parsed) = parse_voice_type(rest)
                {
                    return Some(parsed);
                }
            }
        }
    }

    #[derive(Deserialize)]
    struct CharacterMeta {
        gender: Option<String>,
        voice_type: Option<String>,
        sex: Option<String>,
    }

    if let Ok(bytes) = fs::read(bank.join("character.yaml"))
        && let Ok(meta) = serde_yaml_ng::from_str::<CharacterMeta>(&String::from_utf8_lossy(&bytes))
    {
        for field in [meta.voice_type, meta.gender, meta.sex].into_iter().flatten() {
            if let Some(parsed) = parse_voice_type(&field) {
                return Some(parsed);
            }
        }
    }

    None
}

fn ascii_tokens(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|tok| !tok.is_empty())
        .map(|tok| tok.to_lowercase())
        .collect()
}

fn match_catalog_voice_type(id: &str, name: &str) -> Option<VocalVoiceType> {
    let id_lower = id.to_lowercase();
    let name_lower = name.to_lowercase();
    let mut tokens = ascii_tokens(id);
    tokens.extend(ascii_tokens(name));

    for entry in catalog_entries() {
        let Some(voice_type) = entry.voice_type else {
            continue;
        };
        if id_lower == entry.id {
            return Some(voice_type);
        }
        let entry_id_tokens = ascii_tokens(&entry.id);
        if !entry_id_tokens.is_empty()
            && entry_id_tokens
                .iter()
                .all(|et| et.len() >= 3 && tokens.iter().any(|t| t == et))
        {
            return Some(voice_type);
        }
        for alias in entry.name.split(['/', '·']) {
            let trimmed = alias.trim().to_lowercase();
            let char_count = trimmed.chars().count();
            let has_non_ascii = !trimmed.is_ascii();
            if (char_count >= 3 || (has_non_ascii && char_count >= 1))
                && (name_lower.contains(&trimmed) || id_lower.contains(&trimmed))
            {
                return Some(voice_type);
            }
        }
    }

    None
}

pub(crate) fn infer_voice_type(id: &str, name: &str, bank: &Path) -> Option<VocalVoiceType> {
    if let Some(explicit) = explicit_voice_type(bank) {
        return Some(explicit);
    }
    if let Some(matched) = match_catalog_voice_type(id, name) {
        return Some(matched);
    }
    if name.contains('♀') || id.contains('♀') {
        return Some(VocalVoiceType::Female);
    }
    if name.contains('♂') || id.contains('♂') {
        return Some(VocalVoiceType::Male);
    }
    None
}

pub fn list(
    roots: &[PathBuf],
    args: &VocalCatalogArgs,
) -> serde_json::Result<Vec<VocalCatalogItem>> {
    let installed: HashMap<_, _> = list_voices_in_roots(roots)
        .into_iter()
        .map(|info| (info.voice.voice_id.clone(), info.voice))
        .collect();
    Ok(catalog_entries()
        .iter()
        .filter(|&voice| {
            (!args.monolingual || voice.monolingual)
                && args
                    .language
                    .as_ref()
                    .is_none_or(|code| voice.languages.contains(code))
                && args
                    .voice_type
                    .is_none_or(|kind| voice.voice_type == Some(kind))
        })
        .cloned()
        .map(|entry| {
            let voice = installed.get(&entry.id).cloned();
            VocalCatalogItem {
                installed: voice.is_some(),
                voice,
                entry,
            }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("humhum_vc_test_{tag}_{nanos}"));
        fs::create_dir_all(&dir).expect("mkdir");
        dir
    }

    #[test]
    fn infer_voice_type_handles_character_metadata_catalog_and_symbols() {
        let explicit_dir = temp_dir("explicit");
        fs::write(explicit_dir.join("character.txt"), "name=Test\ngender=male\n").unwrap();
        assert_eq!(
            infer_voice_type("custom", "Test", &explicit_dir),
            Some(VocalVoiceType::Male)
        );
        let _ = fs::remove_dir_all(&explicit_dir);

        let empty_dir = temp_dir("catalog");
        assert_eq!(
            infer_voice_type("Yoko_0814", "Yoko 0814", &empty_dir),
            Some(VocalVoiceType::Female)
        );
        assert_eq!(
            infer_voice_type("yousa_v1", "泠鸢 yousa", &empty_dir),
            Some(VocalVoiceType::Female)
        );
        assert_eq!(
            infer_voice_type("tiger_ds", "TIGER DS", &empty_dir),
            Some(VocalVoiceType::Male)
        );
        assert_eq!(
            infer_voice_type("LIEE", "LIEE : Immortal Idol MM 2.8 (JubiLIEE 2025)", &empty_dir),
            Some(VocalVoiceType::Androgynous)
        );
        assert_eq!(
            infer_voice_type("ruko_ds", "DiffSinger 欲音ルコ♀ Ver.2.01", &empty_dir),
            Some(VocalVoiceType::Female)
        );
        assert_eq!(
            infer_voice_type("custom_singer", "Custom Singer ♂", &empty_dir),
            Some(VocalVoiceType::Male)
        );
        assert_eq!(
            infer_voice_type("unknown_bank", "Unknown Singer", &empty_dir),
            None
        );
        let _ = fs::remove_dir_all(&empty_dir);
    }
}
