use crate::WorkerRequest;
#[cfg(test)]
use humhum_schema::vocal::VocalPoint;
use humhum_schema::vocal::{
    CurveMode, TakeScope, VocalCapabilities, VocalRegion, VocalSetup, VocalTraces, VocalVibrato,
};
#[path = "tuning.rs"]
mod tuning;
pub use tuning::compatible_vocoders;
use tuning::*;
#[cfg(test)]
#[path = "tuning_tests.rs"]
mod tuning_tests;
use hound::{SampleFormat, WavSpec, WavWriter};
use humhum_schema::{
    NoteId,
    vocal::{
        VOCAL_PROTOCOL_VERSION, VocalBackend, VocalLanguageInfo, VocalParameter as Param,
        VocalPhoneme, VocalPronunciationArgs, VocalPronunciationCheck, VocalRenderResult,
        VocalRenderedPronunciation, VocalSyllable, VocalSynthesisRequest, VocalVoice,
        VocalVoiceInfo,
    },
};
use ort::{
    environment::Environment,
    ep,
    session::Session,
    value::{DynTensor, Tensor},
};
use pinyin::ToPinyin;
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

type Result<T> = std::result::Result<T, String>;
type Inputs = HashMap<&'static str, DynTensor>;

#[derive(Debug, Deserialize)]
struct Acoustic {
    acoustic: PathBuf,
    phonemes: PathBuf,
    languages: Option<PathBuf>,
    sample_rate: Option<u32>,
    hop_size: Option<usize>,
    num_mel_bins: Option<usize>,
    max_depth: Option<f32>,
    #[serde(default)]
    speakers: Vec<PathBuf>,
    #[serde(flatten)]
    flags: BTreeMap<String, serde_yaml_ng::Value>,
}

impl Acoustic {
    fn check_format(&self, vocoder: &Vocoder) -> Result<()> {
        if vocoder.hop_size == 0
            || vocoder.sample_rate == 0
            || self
                .sample_rate
                .is_some_and(|rate| rate != vocoder.sample_rate)
            || self.hop_size.is_some_and(|hop| hop != vocoder.hop_size)
            || self
                .num_mel_bins
                .is_some_and(|bins| bins != vocoder.num_mel_bins)
        {
            return Err("voicebank and vocoder audio formats differ".into());
        }
        Ok(())
    }
}

#[derive(Deserialize)]
struct Vocoder {
    model: PathBuf,
    sample_rate: u32,
    hop_size: usize,
    num_mel_bins: usize,
}

#[derive(Deserialize)]
struct Predictor {
    linguistic: PathBuf,
    phonemes: PathBuf,
    languages: Option<PathBuf>,
    use_lang_id: Option<bool>,
    dur: Option<PathBuf>,
    pitch: Option<PathBuf>,
    variance: Option<PathBuf>,
    #[serde(default)]
    speakers: Vec<PathBuf>,
}

#[derive(Deserialize, Default)]
struct Dictionary {
    #[serde(default)]
    symbols: Vec<DictionarySymbol>,
    #[serde(default)]
    #[serde(deserialize_with = "dictionary_entries")]
    entries: HashMap<String, Vec<String>>,
}

#[derive(Deserialize)]
struct DictionarySymbol {
    symbol: String,
    #[serde(rename = "type")]
    kind: String,
}

impl Dictionary {
    fn vowel(&self, phones: &[String], language: &str) -> Option<usize> {
        phones.iter().position(|phone| {
            let (lang, bare) = phone.split_once('/').unwrap_or((language, phone));
            !matches!(bare, "SP" | "AP")
                && self
                    .symbols
                    .iter()
                    .find(|symbol| symbol.symbol == *phone || symbol.symbol == bare)
                    .map_or_else(|| known_vowel(lang, bare), |symbol| symbol.kind == "vowel")
        })
    }
}

fn known_vowel(language: &str, phone: &str) -> bool {
    match language {
        "en" => matches!(
            phone,
            "aa" | "ae"
                | "ah"
                | "ao"
                | "aw"
                | "ax"
                | "ay"
                | "eh"
                | "er"
                | "ey"
                | "ih"
                | "iy"
                | "ow"
                | "oy"
                | "uh"
                | "uw"
        ),
        "ja" => matches!(phone, "a" | "e" | "i" | "o" | "u" | "N"),
        "zh" => matches!(
            phone,
            "a" | "ai"
                | "an"
                | "ang"
                | "ao"
                | "e"
                | "ei"
                | "en"
                | "eng"
                | "er"
                | "i"
                | "ia"
                | "ian"
                | "iang"
                | "iao"
                | "ie"
                | "in"
                | "ing"
                | "iong"
                | "iou"
                | "iu"
                | "ir"
                | "o"
                | "ong"
                | "ou"
                | "u"
                | "ua"
                | "uai"
                | "uan"
                | "uang"
                | "uei"
                | "uen"
                | "ueng"
                | "ui"
                | "un"
                | "uo"
                | "v"
                | "van"
                | "ve"
                | "vn"
        ),
        _ => false,
    }
}

#[derive(Deserialize)]
struct DictionaryEntry {
    grapheme: String,
    phonemes: Vec<String>,
}

fn dictionary_entries<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<HashMap<String, Vec<String>>, D::Error> {
    Ok(Vec::<DictionaryEntry>::deserialize(deserializer)?
        .into_iter()
        .map(|entry| (entry.grapheme, entry.phonemes))
        .collect())
}

struct Tokens {
    phones: HashMap<String, i64>,
    languages: HashMap<String, i64>,
}

impl Tokens {
    fn supported_languages(&self, bank: &Path) -> Vec<String> {
        let mut languages: Vec<_> = self
            .languages
            .keys()
            .filter(|code| code.as_str() != "mm")
            .cloned()
            .collect();
        if languages.is_empty() {
            for phone in self.phones.keys() {
                if let Some((code, _)) = phone.split_once('/')
                    && code != "mm"
                    && (code == "zh-yue"
                        || ((2..=3).contains(&code.len())
                            && code.bytes().all(|byte| byte.is_ascii_lowercase())))
                {
                    languages.push(code.into());
                }
            }
            for folder in [bank.join("dsdur"), bank.to_path_buf()] {
                let Ok(entries) = fs::read_dir(folder) else {
                    continue;
                };
                for entry in entries.flatten() {
                    let filename = entry.file_name();
                    if let Some(code) = filename
                        .to_str()
                        .and_then(|name| name.strip_prefix("dsdict-"))
                        .and_then(|name| name.strip_suffix(".yaml"))
                        && (code == "zh-yue"
                            || (2..=3).contains(&code.len())
                                && code.bytes().all(|byte| byte.is_ascii_lowercase()))
                    {
                        languages.push(code.into());
                    }
                }
            }
            if let Some(default) = character_language(bank) {
                languages.push(default.into());
            }
        }
        languages.sort_unstable();
        languages.dedup();
        languages
    }

    fn load(bank: &Path, from: &Path, phones: &Path, languages: Option<&Path>) -> Result<Self> {
        let path = bank_file(bank, from, phones)?;
        let source = fs::read_to_string(&path).map_err(error)?;
        let phones = if path.extension().is_some_and(|ext| ext == "json") {
            serde_json::from_str(&source).map_err(error)?
        } else {
            source
                .lines()
                .enumerate()
                .map(|(i, p)| (p.trim().to_owned(), i as i64))
                .collect()
        };
        let languages = languages
            .map(|file| {
                let source = fs::read_to_string(bank_file(bank, from, file)?).map_err(error)?;
                serde_json::from_str(&source).map_err(error)
            })
            .transpose()?
            .unwrap_or_default();
        Ok(Self { phones, languages })
    }

    fn encode(&self, symbol: &str, language: &str) -> Result<i64> {
        let (language, bare) = symbol.split_once('/').unwrap_or((language, symbol));
        let qualified = format!("{language}/{bare}");
        self.phones
            .get(&qualified)
            .or_else(|| self.phones.get(bare))
            .or_else(|| {
                self.languages
                    .contains_key("mm")
                    .then(|| self.phones.get(&format!("mm/{bare}")))
                    .flatten()
            })
            .copied()
            .ok_or_else(|| format!("voicebank has no phoneme '{symbol}' in {language}"))
    }
}

fn error(err: impl std::fmt::Display) -> String {
    err.to_string()
}

fn yaml<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    serde_yaml_ng::from_str(&fs::read_to_string(path).map_err(error)?).map_err(error)
}

fn bank_file(root: &Path, from: &Path, relative: &Path) -> Result<PathBuf> {
    let path = from
        .join(relative)
        .canonicalize()
        .map_err(|e| format!("{}: {e}", relative.display()))?;
    if !path.starts_with(root) || !path.is_file() {
        return Err(format!(
            "voicebank file '{}' is outside its directory",
            relative.display()
        ));
    }
    Ok(path)
}

pub fn resolved_search_roots(custom_paths: &[String], default: Option<PathBuf>) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    let mut roots = Vec::new();
    for raw in custom_paths {
        let trimmed = raw.trim().trim_matches('"').trim_matches('\'').trim();
        if trimmed.is_empty() {
            continue;
        }
        if seen.insert(trimmed.to_lowercase()) {
            roots.push(PathBuf::from(trimmed));
        }
    }
    if let Some(default_root) = default {
        let key = default_root.to_string_lossy().to_lowercase();
        if seen.insert(key) {
            roots.push(default_root);
        }
    }
    roots
}

fn character_language(bank: &Path) -> Option<&'static str> {
    #[derive(Deserialize)]
    struct Character {
        default_phonemizer: Option<String>,
    }
    let bytes = fs::read(bank.join("character.yaml")).ok()?;
    let character: Character = serde_yaml_ng::from_str(&String::from_utf8_lossy(&bytes)).ok()?;
    let phonemizer = character.default_phonemizer?.to_lowercase();
    [
        ("mandarin", "zh"),
        ("chinese", "zh"),
        ("japanese", "ja"),
        ("english", "en"),
        ("cantonese", "yue"),
    ]
    .into_iter()
    .find_map(|(name, code)| phonemizer.contains(name).then_some(code))
}

fn require_language(languages: &[String], language: &str) -> Result<()> {
    if languages.iter().any(|code| code == language) {
        return Ok(());
    }
    let available = if languages.is_empty() {
        "language metadata unavailable".into()
    } else {
        languages.join(", ")
    };
    Err(format!(
        "voicebank does not support '{language}'; supported languages: {available}"
    ))
}

pub fn voice_info(id: &str, folder: &Path) -> Result<VocalVoiceInfo> {
    let canonical = folder.canonicalize().map_err(error)?;
    let cfg: Acoustic = yaml(&canonical.join("dsconfig.yaml"))?;
    let tokens = Tokens::load(
        &canonical,
        &canonical,
        &cfg.phonemes,
        cfg.languages.as_deref(),
    )?;
    let name = fs::read_to_string(canonical.join("character.txt"))
        .ok()
        .and_then(|text| {
            text.lines()
                .find_map(|s| s.strip_prefix("name=").map(str::trim).map(str::to_owned))
        })
        .unwrap_or_else(|| id.to_owned());
    let supported_languages = tokens.supported_languages(&canonical);
    let language = character_language(&canonical)
        .filter(|code| supported_languages.iter().any(|lang| lang == code))
        .or_else(|| {
            ["zh", "ja", "en"]
                .into_iter()
                .find(|code| supported_languages.iter().any(|lang| lang == code))
        })
        .or_else(|| supported_languages.first().map(String::as_str))
        .unwrap_or("und");
    let languages = supported_languages
        .iter()
        .map(|code| VocalLanguageInfo {
            code: code.clone(),
            has_dictionary: dictionary(&canonical, code, language)
                .is_ok_and(|dict| !dict.entries.is_empty()),
        })
        .collect();
    let voice_type = crate::voice_catalog::infer_voice_type(id, &name, &canonical);
    let (parameters, capabilities) = capabilities(&canonical, &cfg, &tokens)?;
    Ok(VocalVoiceInfo {
        voice: VocalVoice {
            backend: VocalBackend::Diffsinger,
            voice_id: id.into(),
            language: language.into(),
        },
        name,
        voice_type,
        supported_languages,
        languages,
        parameters,
        capabilities,
        path: Some(canonical.to_string_lossy().into_owned()),
    })
}

pub fn list_voices_in_roots(roots: &[PathBuf]) -> Vec<VocalVoiceInfo> {
    let mut seen = HashSet::new();
    let mut voices = Vec::new();
    for root in roots {
        if root.join("dsconfig.yaml").is_file() {
            if let Some(id) = root.file_name().and_then(|s| s.to_str())
                && let Ok(info) = voice_info(id, root)
                && seen.insert(info.voice.voice_id.clone())
            {
                voices.push(info);
            }
            continue;
        }
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            let Some(id) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if let Ok(info) = voice_info(&id, &entry.path())
                && seen.insert(info.voice.voice_id.clone())
            {
                voices.push(info);
            }
        }
    }
    for info in &mut voices {
        if let Ok((bank, default)) = resolve_voice(roots, &info.voice.voice_id) {
            info.capabilities.vocoders = compatible_vocoders(roots, &bank, &default)
                .into_keys()
                .collect();
        }
    }
    voices.sort_by(|a, b| a.voice.voice_id.cmp(&b.voice.voice_id));
    voices
}

fn voice_folder(root: &Path, id: &str) -> Result<PathBuf> {
    let root = root.canonicalize().map_err(error)?;
    let candidate = root
        .join(id)
        .canonicalize()
        .map_err(|_| format!("voicebank '{id}' is missing"))?;
    if !candidate.starts_with(&root) || !candidate.join("dsconfig.yaml").is_file() {
        return Err(format!("voicebank '{id}' is missing"));
    }
    Ok(candidate)
}

fn vocoder_in_root(root: &Path, shared_name: Option<&str>) -> Option<PathBuf> {
    let shared = root.join("vocoders");
    if let Some(name) = shared_name {
        let folder = shared.join(name);
        if folder.join("vocoder.yaml").is_file() {
            return Some(folder);
        }
        #[derive(Deserialize)]
        struct Package {
            id: String,
        }
        if !yaml::<Package>(&shared.join("oudep.yaml")).is_ok_and(|package| package.id == name) {
            return None;
        }
    }
    shared.join("vocoder.yaml").is_file().then_some(shared)
}

pub fn resolve_voice(roots: &[PathBuf], id: &str) -> Result<(PathBuf, PathBuf)> {
    if id.is_empty()
        || Path::new(id).components().count() != 1
        || id == "."
        || id == ".."
        || id.contains(['/', '\\', ':'])
    {
        return Err("invalid voicebank ID".into());
    }
    let mut found: Option<(PathBuf, PathBuf)> = None;
    for root in roots {
        if root.join("dsconfig.yaml").is_file()
            && root.file_name().and_then(|s| s.to_str()) == Some(id)
            && let Ok(bank) = root.canonicalize()
        {
            let parent = bank.parent().unwrap_or(root).to_path_buf();
            found = Some((bank, parent));
            break;
        }
        if let Ok(bank) = voice_folder(root, id) {
            found = Some((bank, root.clone()));
            break;
        }
    }
    let (bank, primary_root) = found.ok_or_else(|| format!("voicebank '{id}' is missing"))?;
    let own = bank.join("dsvocoder");
    if own.join("vocoder.yaml").is_file() {
        return Ok((bank, own));
    }
    let cfg: Acoustic = yaml(&bank.join("dsconfig.yaml"))?;
    let shared_name = cfg.flags.get("vocoder").and_then(|v| v.as_str());
    if let Some(vocoder) = vocoder_in_root(&primary_root, shared_name) {
        return Ok((bank, vocoder));
    }
    for root in roots {
        if let Some(vocoder) = vocoder_in_root(root, shared_name) {
            return Ok((bank, vocoder));
        }
    }
    Err("matching DiffSinger vocoder is missing".into())
}

struct Word {
    phones: Vec<String>,
    language: Option<String>,
    vowel: Option<usize>,
    frames: usize,
    midi: i64,
    manual: Vec<Option<f64>>,
    note: Option<(NoteId, f64)>,
}

fn dictionary(bank: &Path, language: &str, default: &str) -> Result<Dictionary> {
    let folders = [bank.join("dsdur"), bank.to_path_buf()];
    for filename in [
        Some(format!("dsdict-{language}.yaml")),
        (language == default).then(|| "dsdict.yaml".into()),
    ]
    .into_iter()
    .flatten()
    {
        for folder in &folders {
            let path = folder.join(&filename);
            if path.is_file() {
                let dict: Dictionary = yaml(&path)?;
                if !dict.entries.is_empty() || !dict.symbols.is_empty() {
                    return Ok(dict);
                }
            }
        }
    }
    for filename in [
        format!("dictionary-{language}.txt"),
        "dictionary.txt".to_string(),
    ] {
        if filename == "dictionary.txt" && language != default {
            continue;
        }
        let f = bank.join(&filename);
        if !f.is_file() {
            continue;
        }
        let bytes =
            fs::read_to_string(bank_file(bank, bank, Path::new(&filename))?).map_err(error)?;
        let mut dict = Dictionary::default();
        for line in bytes.lines().filter(|s| !s.trim().starts_with('#')) {
            let mut parts = line.split_whitespace();
            if let Some(key) = parts.next() {
                let phones: Vec<_> = parts.map(String::from).collect();
                if !phones.is_empty() {
                    dict.entries.entry(key.to_lowercase()).or_insert(phones);
                }
            }
        }
        if !dict.entries.is_empty() {
            return Ok(dict);
        }
    }
    Ok(Dictionary::default())
}

fn japanese_mora(text: &str) -> Option<&'static str> {
    const SIMPLE: &str = "ぁあぃいぅうぇえぉおかがきぎくぐけげこごさざしじすずせぜそぞただちぢっつづてでとどなにぬねのはばぱひびぴふぶぷへべぺほぼぽまみむめもゃやゅゆょよらりるれろゎわゐゑをんゔ";
    const ROMAJI: &[&str] = &[
        "a", "a", "i", "i", "u", "u", "e", "e", "o", "o", "ka", "ga", "ki", "gi", "ku", "gu", "ke",
        "ge", "ko", "go", "sa", "za", "shi", "ji", "su", "zu", "se", "ze", "so", "zo", "ta", "da",
        "chi", "ji", "cl", "tsu", "zu", "te", "de", "to", "do", "na", "ni", "nu", "ne", "no", "ha",
        "ba", "pa", "hi", "bi", "pi", "fu", "bu", "pu", "he", "be", "pe", "ho", "bo", "po", "ma",
        "mi", "mu", "me", "mo", "ya", "ya", "yu", "yu", "yo", "yo", "ra", "ri", "ru", "re", "ro",
        "wa", "wa", "wi", "we", "wo", "n", "vu",
    ];
    const DIGRAPHS: &[(&str, &str)] = &[
        ("きゃ", "kya"),
        ("きゅ", "kyu"),
        ("きょ", "kyo"),
        ("ぎゃ", "gya"),
        ("ぎゅ", "gyu"),
        ("ぎょ", "gyo"),
        ("しゃ", "sha"),
        ("しゅ", "shu"),
        ("しょ", "sho"),
        ("じゃ", "ja"),
        ("じゅ", "ju"),
        ("じょ", "jo"),
        ("ちゃ", "cha"),
        ("ちゅ", "chu"),
        ("ちょ", "cho"),
        ("にゃ", "nya"),
        ("にゅ", "nyu"),
        ("にょ", "nyo"),
        ("ひゃ", "hya"),
        ("ひゅ", "hyu"),
        ("ひょ", "hyo"),
        ("びゃ", "bya"),
        ("びゅ", "byu"),
        ("びょ", "byo"),
        ("ぴゃ", "pya"),
        ("ぴゅ", "pyu"),
        ("ぴょ", "pyo"),
        ("みゃ", "mya"),
        ("みゅ", "myu"),
        ("みょ", "myo"),
        ("りゃ", "rya"),
        ("りゅ", "ryu"),
        ("りょ", "ryo"),
        ("てぃ", "ti"),
        ("でぃ", "di"),
        ("とぅ", "tu"),
        ("どぅ", "du"),
        ("ふぁ", "fa"),
        ("ふぃ", "fi"),
        ("ふぇ", "fe"),
        ("ふぉ", "fo"),
        ("ゔぁ", "va"),
        ("ゔぃ", "vi"),
        ("ゔぇ", "ve"),
        ("ゔぉ", "vo"),
    ];
    let kana = text
        .chars()
        .map(|c| {
            if ('ァ'..='ヶ').contains(&c) {
                char::from_u32(u32::from(c) - 0x60).unwrap_or(c)
            } else {
                c
            }
        })
        .collect::<String>();
    let mut chars = kana.chars();
    let first = chars.next()?;
    if chars.next().is_none() {
        return SIMPLE
            .chars()
            .position(|c| c == first)
            .and_then(|index| ROMAJI.get(index).copied());
    }
    DIGRAPHS
        .iter()
        .find_map(|(syllable, mora)| (kana == *syllable).then_some(*mora))
}

fn lookup_phones(
    lyric: &str,
    pronunciation: Option<&str>,
    lang: &str,
    dict: &Dictionary,
    tokens: &Tokens,
) -> Result<Vec<String>> {
    let text = pronunciation.unwrap_or(lyric);
    let pinyin: String = if lang == "zh" && text.chars().count() == 1 {
        text.chars()
            .next()
            .and_then(|c| c.to_pinyin())
            .map_or_else(|| text.into(), |p| p.plain().into())
    } else {
        text.into()
    };
    let key = pinyin
        .to_lowercase()
        .replace('ü', "v")
        .trim_end_matches(|c: char| c.is_ascii_digit())
        .to_owned();
    let mora = (lang == "ja").then(|| japanese_mora(text)).flatten();
    if let Some(phones) = dict
        .entries
        .get(&key)
        .or_else(|| dict.entries.get(text))
        .or_else(|| mora.and_then(|mora| dict.entries.get(mora)))
    {
        return Ok(phones.clone());
    }
    if tokens.encode(&key, lang).is_ok() {
        return Ok(vec![key]);
    }
    if let Some(mora) = mora.filter(|mora| tokens.encode(mora, lang).is_ok()) {
        return Ok(vec![mora.into()]);
    }
    if lang == "zh" {
        let initial = [
            "zh", "ch", "sh", "b", "p", "m", "f", "d", "t", "n", "l", "g", "k", "h", "j", "q", "x",
            "z", "c", "s", "r", "y", "w",
        ]
        .into_iter()
        .find(|p| key.starts_with(p));
        if let Some(initial) = initial {
            let mut vowel = &key[initial.len()..];
            if vowel == "i" && matches!(initial, "zh" | "ch" | "sh" | "r" | "z" | "c" | "s") {
                vowel = "ir";
            }
            if vowel == "ei" && initial == "h" && tokens.encode("ei", lang).is_err() {
                vowel = "e";
            }
            if tokens.encode(initial, lang).is_ok() && tokens.encode(vowel, lang).is_ok() {
                return Ok(vec![initial.into(), vowel.into()]);
            }
        }
    }
    if lang == "en" && pronunciation.is_none() {
        // Use known dictionary stems for regular inflections only. Never invent
        // phones for an unknown stem or a bank with a different inventory.
        for ending in ["ing", "ed", "s"] {
            let Some(stem) = key.strip_suffix(ending).filter(|s| s.len() >= 2) else {
                continue;
            };
            let Some(phones) = dict.entries.get(stem) else {
                continue;
            };
            let last = phones
                .last()
                .and_then(|p| p.rsplit('/').next())
                .unwrap_or("");
            let extra = english_ending(ending, last);
            if extra.iter().all(|s| tokens.encode(s, lang).is_ok()) {
                return Ok(phones
                    .iter()
                    .cloned()
                    .chain(extra.iter().map(|s| String::from(*s)))
                    .collect());
            }
        }
    }
    Err(format!(
        "no pronunciation for '{}'; enter a pronunciation or explicit phonemes",
        lyric
    ))
}

struct Lyrics<'a> {
    bank: &'a Path,
    tokens: &'a Tokens,
    default: &'a str,
    languages: Vec<String>,
    dictionaries: HashMap<String, Dictionary>,
}

impl<'a> Lyrics<'a> {
    fn new(bank: &'a Path, tokens: &'a Tokens, default: &'a str) -> Self {
        Self {
            bank,
            tokens,
            default,
            languages: tokens.supported_languages(bank),
            dictionaries: HashMap::new(),
        }
    }

    fn resolve(
        &mut self,
        language: &str,
        text: &str,
        pronunciation: Option<&str>,
        explicit: Vec<String>,
    ) -> Result<(Vec<String>, Option<usize>)> {
        require_language(&self.languages, language)?;
        if !self.dictionaries.contains_key(language) {
            self.dictionaries.insert(
                language.into(),
                dictionary(self.bank, language, self.default)?,
            );
        }
        let dict = &self.dictionaries[language];
        let phones = if explicit.is_empty() {
            lookup_phones(text, pronunciation, language, dict, self.tokens)?
        } else {
            explicit
        };
        for symbol in &phones {
            if let Some((prefix, _)) = symbol.split_once('/')
                && (prefix != "mm" || !self.tokens.languages.contains_key("mm"))
            {
                require_language(&self.languages, prefix)?;
            }
            self.tokens.encode(symbol, language)?;
        }
        let vowel = dict.vowel(&phones, language);
        Ok((phones, vowel))
    }
}

pub fn check_pronunciation(
    roots: &[PathBuf],
    args: VocalPronunciationArgs,
) -> Result<Vec<VocalPronunciationCheck>> {
    let (bank, _) = resolve_voice(roots, &args.voice.voice_id)?;
    let cfg: Acoustic = yaml(&bank.join("dsconfig.yaml"))?;
    let tokens = Tokens::load(&bank, &bank, &cfg.phonemes, cfg.languages.as_deref())?;
    let mut lyrics = Lyrics::new(&bank, &tokens, &args.voice.language);
    Ok(args
        .units
        .into_iter()
        .enumerate()
        .map(|(index, unit)| {
            let language = unit.language.unwrap_or_else(|| args.voice.language.clone());
            let result = lyrics.resolve(
                &language,
                &unit.text,
                unit.pronunciation.as_deref(),
                unit.phonemes,
            );
            let (phonemes, vowel_index, error) = match result {
                Ok((phonemes, vowel)) => (phonemes, vowel, None),
                Err(error) => (Vec::new(), None, Some(error)),
            };
            VocalPronunciationCheck {
                index,
                text: unit.text,
                language,
                vowel_index,
                phonemes,
                error,
            }
        })
        .collect())
}

pub fn check_score(
    roots: &[PathBuf],
    voice: &VocalVoice,
    phrases: &[crate::score::Phrase],
) -> Result<serde_json::Value> {
    let (bank, vocoder) = resolve_voice(roots, &voice.voice_id)?;
    let cfg: Acoustic = yaml(&bank.join("dsconfig.yaml"))?;
    let voc: Vocoder = yaml(&vocoder.join("vocoder.yaml"))?;
    cfg.check_format(&voc)?;
    let tokens = Tokens::load(&bank, &bank, &cfg.phonemes, cfg.languages.as_deref())?;
    let mut lyrics = Lyrics::new(&bank, &tokens, &voice.language);
    let rate = f64::from(voc.sample_rate) / voc.hop_size as f64;
    let (params, cap) = capabilities(&bank, &cfg, &tokens)?;
    let mut timing = Vec::new();
    let mut failures = Vec::new();
    let mut unsupported = Vec::new();
    let mut checked = 0;
    for phrase in phrases {
        let request = &phrase.request;
        unsupported.extend(unsupported_parameters(&params, request));
        if let Err(e) = validate_capabilities(&params, &cap, request) {
            failures.push(serde_json::json!({"error":e}));
        }
        let before = failures.len();
        for syllable in &request.syllables {
            checked += 1;
            let language = syllable.language.as_deref().unwrap_or(&voice.language);
            let explicit = syllable
                .phonemes
                .iter()
                .map(|phoneme| phoneme.symbol.clone())
                .collect();
            if let Err(error) = lyrics.resolve(
                language,
                &syllable.text,
                contextual_reading(request, syllable),
                explicit,
            ) {
                failures.push(serde_json::json!({
                    "first_note_id": syllable.note_ids.first(), "text": syllable.text,
                    "language": language, "error": error,
                }));
            }
        }
        if before != failures.len() {
            continue;
        }
        let estimated = (|| {
            let data = score(request, rate, &mut lyrics)?;
            let mut durations =
                frames_from_weights(&data.words, &default_weights(&data.words), rate)?;
            align_vowels(
                &data.words,
                &mut durations,
                rate,
                request.leading_space_seconds,
                &request.tuning.setup,
            );
            describe_timing(&data, &durations, rate)
        })();
        match estimated {
            Ok(pronunciations) => timing.extend(pronunciations),
            Err(error) => failures
                .push(serde_json::json!({ "start_beat": phrase.start_beat, "error": error })),
        }
    }
    unsupported.sort_unstable();
    unsupported.dedup();
    Ok(serde_json::json!({
        "voice": voice, "checked_syllables": checked, "failure_count": failures.len(),
        "failures": failures, "timing_estimate": timing, "unsupported_parameters": unsupported,
        "timing_source": "dictionary_estimate",
    }))
}

fn rest(frames: usize, midi: i64) -> Word {
    Word {
        phones: vec!["SP".into()],
        language: None,
        vowel: None,
        frames,
        midi,
        manual: Vec::new(),
        note: None,
    }
}

struct Score {
    words: Vec<Word>,
    midi: Vec<f32>,
    note_midi: Vec<f32>,
    note_rest: Vec<bool>,
    note_dur: Vec<i64>,
    padding: usize,
}

fn score(request: &VocalSynthesisRequest, rate: f64, lyrics: &mut Lyrics<'_>) -> Result<Score> {
    let first = request.notes.first().ok_or("vocal phrase has no notes")?;
    let padding =
        (rate * f64::from(request.tuning.setup.padding_ms.unwrap_or(200)) / 1000.).ceil() as usize;
    let boundary = |seconds: f64| padding + (seconds * rate).round().max(0.0) as usize;
    let mut words = vec![rest(padding, first.pitch.into())];
    let mut midi = vec![f32::from(first.pitch); padding];
    let mut note_midi = vec![f32::from(first.pitch)];
    let mut note_rest = vec![true];
    let mut note_dur = vec![padding as i64];
    let mut cursor = padding;
    let mut previous_midi = i64::from(first.pitch);
    let syllables: HashMap<NoteId, &VocalSyllable> = request
        .syllables
        .iter()
        .flat_map(|s| s.note_ids.iter().map(move |id| (*id, s)))
        .collect();
    for (i, note) in request.notes.iter().enumerate() {
        let start = boundary(note.start_seconds);
        let end = boundary(note.start_seconds + note.duration_seconds);
        if start < cursor || end <= start || end as f64 > 60.0 * rate {
            return Err(format!("invalid timeline for vocal note {}", note.id));
        }
        if start > cursor {
            let length = start - cursor;
            let ap = i
                .checked_sub(1)
                .and_then(|prev| request.tuning.breaths.get(&request.notes[prev].id))
                .map_or(0, |ms| {
                    (rate * f64::from(*ms) / 1000.).round().max(1.) as usize
                });
            if ap > length {
                return Err("inhalation exceeds available gap".into());
            }
            if length > ap {
                words.push(rest(length - ap, previous_midi));
            }
            if ap > 0 {
                let mut breath = rest(ap, previous_midi);
                breath.phones[0] = "AP".into();
                words.push(breath);
            }
            midi.extend(std::iter::repeat_n(previous_midi as f32, length));
            note_midi.push(previous_midi as f32);
            note_rest.push(true);
            note_dur.push(length as i64);
        }
        if request.tuning.breaths.contains_key(&note.id)
            && request
                .notes
                .get(i + 1)
                .is_none_or(|next| boundary(next.start_seconds) <= end)
        {
            return Err("inhalation needs a gap before the next note".into());
        }
        let length = end - start;
        let syllable = syllables
            .get(&note.id)
            .ok_or_else(|| format!("missing lyric for {}", note.id))?;
        let continuation = syllable.note_ids.first() != Some(&note.id);
        if continuation {
            if i == 0
                || start != cursor
                || syllables.get(&request.notes[i - 1].id).map(|s| &s.note_ids)
                    != Some(&syllable.note_ids)
            {
                return Err("one syllable must use consecutive touching notes".into());
            }
            words.last_mut().ok_or("missing leading syllable")?.frames += length;
        } else {
            let language = syllable
                .language
                .as_deref()
                .unwrap_or(&request.voice.language);
            let explicit = syllable
                .phonemes
                .iter()
                .map(|phoneme| phoneme.symbol.clone())
                .collect();
            let reading = contextual_reading(request, syllable);
            let (phones, vowel) = lyrics.resolve(language, &syllable.text, reading, explicit)?;
            words.push(Word {
                phones,
                language: Some(language.into()),
                vowel,
                frames: length,
                midi: note.pitch.into(),
                manual: syllable.phonemes.iter().map(|p| p.start_ms).collect(),
                note: Some((note.id, note.start_seconds)),
            });
        }
        midi.extend(std::iter::repeat_n(f32::from(note.pitch), length));
        note_midi.push(f32::from(note.pitch));
        note_rest.push(false);
        note_dur.push(length as i64);
        previous_midi = note.pitch.into();
        cursor = end;
    }
    words.push(rest(padding, previous_midi));
    midi.extend(std::iter::repeat_n(previous_midi as f32, padding));
    note_midi.push(previous_midi as f32);
    note_rest.push(true);
    note_dur.push(padding as i64);
    for i in 1..words.len() {
        if let Some(ms) = words[i]
            .manual
            .first()
            .copied()
            .flatten()
            .filter(|ms| *ms < 0.0)
        {
            let advance = (-ms * rate / 1000.0).round() as usize;
            if advance >= words[i - 1].frames
                || (i == 1 && -ms > request.leading_space_seconds * 1000.0)
            {
                return Err("phoneme starts before preceding segment".into());
            }
            words[i - 1].frames -= advance;
            words[i].frames += advance;
        }
    }
    Ok(Score {
        words,
        midi,
        note_midi,
        note_rest,
        note_dur,
        padding,
    })
}

fn put<
    T: ort::value::PrimitiveTensorElementType + std::fmt::Debug + Clone + 'static,
    const N: usize,
>(
    inputs: &mut Inputs,
    name: &'static str,
    shape: [usize; N],
    data: Vec<T>,
) -> Result<()> {
    let tensor = Tensor::from_array((shape, data)).map_err(error)?;
    inputs.insert(name, tensor.upcast());
    Ok(())
}

fn run<'s>(
    session: &'s mut Session,
    mut inputs: Inputs,
) -> Result<ort::session::SessionOutputs<'s>> {
    let mut selected = Vec::new();
    for item in session.inputs() {
        let name = item.name();
        let tensor = inputs
            .remove(name)
            .ok_or_else(|| format!("unsupported DiffSinger input '{name}'"))?;
        selected.push((name.to_owned(), tensor));
    }
    session.run(selected).map_err(error)
}

fn frames_from_weights(words: &[Word], weights: &[f32], rate: f64) -> Result<Vec<i64>> {
    let mut durations = Vec::with_capacity(weights.len());
    let mut offset = 0;
    for word in words {
        let count = word.phones.len();
        if count == 0 || word.frames < count {
            return Err("note is too short for its phonemes".into());
        }
        let local = &weights[offset..offset + count];
        let advance = word.manual.first().copied().flatten().unwrap_or(0.).min(0.);
        // A manual boundary only constrains its neighbors. Rebalance every open
        // interval separately so a short anchor never gets consumed by an earlier phone.
        let mut begin = 0;
        let mut frame = 0;
        for j in 1..=count {
            let end = if j == count {
                word.frames
            } else if let Some(ms) = word.manual.get(j).copied().flatten() {
                ((ms - advance) * rate / 1000.).round() as usize
            } else {
                continue;
            };
            if end < frame + j - begin || end > word.frames - (count - j) {
                return Err("manual phoneme boundary is outside its syllable".into());
            }
            let sum = local[begin..j].iter().map(|w| w.max(0.01)).sum::<f32>();
            let mut total = 0.;
            let mut prev = frame;
            for (i, w) in local.iter().enumerate().take(j).skip(begin) {
                total += w.max(0.01);
                let cut = if i + 1 == j {
                    end
                } else {
                    (frame + ((end - frame) as f32 * total / sum).round() as usize)
                        .clamp(prev + 1, end - (j - i - 1))
                };
                durations.push((cut - prev) as i64);
                prev = cut;
            }
            begin = j;
            frame = end;
        }
        offset += count;
    }
    Ok(durations)
}

fn describe_timing(
    data: &Score,
    durations: &[i64],
    rate: f64,
) -> Result<Vec<VocalRenderedPronunciation>> {
    let mut diagnostics = Vec::new();
    let mut lengths = durations.iter();
    let mut frame = 0.0;
    for word in &data.words {
        let mut phones = Vec::with_capacity(word.phones.len());
        let note_onset = word.note.map_or(0.0, |(_, start)| start);
        for symbol in &word.phones {
            let start_ms = ((frame - data.padding as f64) / rate - note_onset) * 1000.0;
            frame += *lengths
                .next()
                .ok_or("phoneme durations do not match score")? as f64;
            phones.push(VocalPhoneme {
                duration_percent: None,
                symbol: symbol.clone(),
                start_ms: Some(start_ms),
            });
        }
        if let Some((first_note_id, _)) = word.note {
            diagnostics.push(VocalRenderedPronunciation {
                first_note_id,
                language: word.language.clone().unwrap_or_default(),
                vowel_onset_ms: word.vowel.and_then(|vowel| phones[vowel].start_ms),
                phonemes: phones,
            });
        }
    }
    Ok(diagnostics)
}

fn default_weights(words: &[Word]) -> Vec<f32> {
    words
        .iter()
        .flat_map(|word| {
            (0..word.phones.len()).map(|index| if Some(index) == word.vowel { 5.0 } else { 1.0 })
        })
        .collect()
}

fn align_vowels(
    words: &[Word],
    durations: &mut [i64],
    rate: f64,
    leading_space: f64,
    setup: &VocalSetup,
) {
    let max_preroll =
        (rate * f64::from(setup.max_preroll_ms.unwrap_or(160)) / 1000.).round() as i64;
    let max_overlap = (rate * f64::from(setup.max_overlap_ms.unwrap_or(60)) / 1000.).round() as i64;
    let mut offset = words.first().map_or(0, |word| word.phones.len());
    for (index, pair) in words.windows(2).enumerate() {
        let [previous, word] = pair else {
            unreachable!()
        };
        let start = offset;
        offset += word.phones.len();
        let Some(vowel) = word.vowel.filter(|&index| index > 0) else {
            continue;
        };
        if word.manual.iter().take(vowel + 1).any(Option::is_some) {
            continue;
        }
        let current = &durations[start..start + vowel];
        let natural: i64 = current.iter().sum();
        let available = (durations[start - 1] - 1).max(0);
        let available = if index == 0 {
            available.min((leading_space * rate).floor() as i64)
        } else if previous.phones.first().is_some_and(|p| p == "AP") {
            0
        } else if previous.note.is_none() {
            available
        } else {
            available.min(max_overlap).min(durations[start - 1] / 3)
        };
        let advance = natural.min(max_preroll).min(available);
        let wanted = natural
            .min(max_preroll)
            .min(advance + (rate * 0.035).round() as i64)
            .max(vowel as i64);
        let mut sum = 0;
        let mut last = 0;
        for (index, duration) in durations[start..start + vowel].iter_mut().enumerate() {
            sum += *duration;
            let boundary = ((sum * wanted + natural / 2) / natural)
                .clamp(last + 1, wanted - (vowel - index - 1) as i64);
            *duration = boundary - last;
            last = boundary;
        }
        durations[start - 1] -= advance;
        durations[start + vowel] += advance + natural - wanted;
    }
}

fn phone_inputs(words: &[Word], tokens: &Tokens, lang: &str) -> Result<Inputs> {
    let mut inputs = Inputs::new();
    let mut ids = Vec::new();
    let mut langs = Vec::new();
    for word in words {
        let lang = word.language.as_deref().unwrap_or(lang);
        for ph in &word.phones {
            ids.push(tokens.encode(ph, lang)?);
            langs.push(
                tokens
                    .languages
                    .get(ph.split_once('/').map_or(lang, |p| p.0))
                    .or_else(|| tokens.languages.get("mm"))
                    .copied()
                    .unwrap_or(0),
            );
        }
    }
    let dim = [1, ids.len()];
    put(&mut inputs, "tokens", dim, ids)?;
    put(&mut inputs, "languages", dim, langs)?;
    Ok(inputs)
}

fn add_speaker(
    inputs: &mut Inputs,
    bank: &Path,
    from: &Path,
    speakers: &[PathBuf],
    setup: &VocalSetup,
    mix: &[f32],
) -> Result<()> {
    if speakers.is_empty() {
        return Ok(());
    }
    let load = |id: Option<&String>, fallback: usize| -> Result<Vec<f32>> {
        let p = if let Some(id) = id.filter(|_| speakers.len() > 1) {
            let key = |s: &str| s.rsplit(['_', '.']).next().unwrap_or(s).to_lowercase();
            speakers
                .iter()
                .find(|p| speaker_id(p) == *id)
                .or_else(|| speakers.iter().find(|p| key(&speaker_id(p)) == key(id)))
                .ok_or_else(|| format!("speaker {id} missing from predictor"))?
        } else {
            &speakers[fallback]
        };
        let bytes = fs::read(bank_file(bank, from, &p.with_extension("emb"))?).map_err(error)?;
        let (words, rest) = bytes.as_chunks::<4>();
        let x: Vec<_> = words.iter().copied().map(f32::from_le_bytes).collect();
        if !rest.is_empty() || x.is_empty() || x.len() > 8192 || x.iter().any(|v| !v.is_finite()) {
            return Err("invalid speaker embedding".into());
        }
        Ok(x)
    };
    let mut a = load(setup.speaker.as_ref(), 0)?;
    if !setup.speaker_weights.is_empty() {
        let total = setup
            .speaker_weights
            .values()
            .map(|x| f32::from(*x))
            .sum::<f32>();
        if total <= 0. {
            return Err("zero speaker weight".into());
        }
        a.fill(0.);
        for (id, w) in &setup.speaker_weights {
            let embedding = load(Some(id), 0)?;
            if embedding.len() != a.len() {
                return Err("speaker dimensions differ".into());
            }
            for (x, v) in a.iter_mut().zip(embedding) {
                *x += v * f32::from(*w) / total;
            }
        }
    }
    let target = usize::from(
        speakers.len() > 1
            && setup
                .speaker
                .as_ref()
                .is_none_or(|id| speaker_id(&speakers[1]) != *id),
    );
    let b = load(setup.blend.as_ref(), target)?;
    if a.len() != b.len() {
        return Err("speaker dimensions differ".into());
    }
    let mut data = Vec::with_capacity(mix.len() * a.len());
    for w in mix {
        data.extend(a.iter().zip(&b).map(|(x, y)| x + (y - x) * w));
    }
    put(inputs, "spk_embed", [1, mix.len(), a.len()], data)
}
type Predictions = HashMap<String, Vec<f32>>;

pub struct Engine {
    environment: Environment,
    sessions: HashMap<PathBuf, Session>,
    stages: HashMap<[u8; 32], Predictions>,
}

impl Engine {
    pub fn new(library: &Path) -> Result<Self> {
        let environment = crate::inference_environment(library)?;
        Ok(Self {
            environment,
            sessions: HashMap::new(),
            stages: HashMap::new(),
        })
    }

    fn session(&mut self, path: &Path) -> Result<&mut Session> {
        if !self.sessions.contains_key(path) {
            if self.sessions.len() >= 12 {
                self.sessions.clear();
            }
            let session = Session::builder(&self.environment)
                .map_err(error)?
                .with_execution_providers([ep::CPU::default().build()])
                .map_err(error)?
                .with_intra_threads(4)
                .map_err(error)?
                .with_inter_threads(1)
                .map_err(error)?
                .with_config_entry("session.intra_op.allow_spinning", "0")
                .map_err(error)?
                .commit_from_file(path)
                .map_err(error)?;
            self.sessions.insert(path.to_owned(), session);
        }
        self.sessions
            .get_mut(path)
            .ok_or_else(|| format!("failed to load {}", path.display()))
    }

    fn sample(&mut self, path: &Path, inputs: Inputs, seed: u32) -> Result<Predictions> {
        use sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        hash.update(path.as_os_str().as_encoded_bytes());
        hash.update(seed.to_le_bytes());
        hash.update(format!(
            "{:?}",
            fs::metadata(path)
                .and_then(|m| m.modified())
                .map_err(error)?
        ));
        for (name, value) in inputs.iter().collect::<BTreeMap<_, _>>() {
            hash.update(name.as_bytes());
            if let Ok((shape, x)) = value.try_extract_tensor::<f32>() {
                hash.update(format!("{shape:?}"));
                for v in x {
                    hash.update(v.to_le_bytes())
                }
            } else if let Ok((shape, x)) = value.try_extract_tensor::<i64>() {
                hash.update(format!("{shape:?}"));
                for v in x {
                    hash.update(v.to_le_bytes())
                }
            } else {
                let (shape, x) = value.try_extract_tensor::<bool>().map_err(error)?;
                hash.update(format!("{shape:?}"));
                for v in x {
                    hash.update([u8::from(*v)])
                }
            }
        }
        let key: [u8; 32] = hash.finalize().into();
        if let Some(out) = self.stages.get(&key) {
            return Ok(out.clone());
        }
        let mut seeded;
        let session = if let Some(bytes) = crate::model::seeded(path, seed).map_err(error)? {
            seeded = Session::builder(&self.environment)
                .map_err(error)?
                .with_intra_threads(4)
                .map_err(error)?
                .with_inter_threads(1)
                .map_err(error)?
                .commit_from_memory(&bytes)
                .map_err(error)?;
            &mut seeded
        } else {
            self.session(path)?
        };
        let mut result = Predictions::new();
        for (key, value) in run(session, inputs)? {
            let (_, values) = value.try_extract_tensor::<f32>().map_err(error)?;
            if values.iter().any(|v| !v.is_finite()) {
                return Err(format!("nonfinite output {key}"));
            }
            result.insert(key.to_string(), values.to_vec());
        }
        if self.stages.len() >= 48 {
            self.stages.clear()
        }
        self.stages.insert(key, result.clone());
        Ok(result)
    }

    fn predictor_base(
        &mut self,
        bank: &Path,
        folder: &Path,
        cfg: &Predictor,
        words: &[Word],
        lang: &str,
        durations: &[i64],
    ) -> Result<Inputs> {
        let language_map = cfg
            .languages
            .as_deref()
            .filter(|_| cfg.use_lang_id != Some(false));
        let tokens = Tokens::load(bank, folder, &cfg.phonemes, language_map)?;
        let mut inputs = phone_inputs(words, &tokens, lang)?;
        put(
            &mut inputs,
            "ph_dur",
            [1, durations.len()],
            durations.to_owned(),
        )?;
        put(
            &mut inputs,
            "word_div",
            [1, words.len()],
            words.iter().map(|w| w.phones.len() as i64).collect(),
        )?;
        put(
            &mut inputs,
            "word_dur",
            [1, words.len()],
            words.iter().map(|w| w.frames as i64).collect(),
        )?;
        let out = run(
            self.session(&bank_file(bank, folder, &cfg.linguistic)?)?,
            inputs,
        )?;
        let mut result = Inputs::new();
        let (shape, encoded) = out["encoder_out"]
            .try_extract_tensor::<f32>()
            .map_err(error)?;
        put(
            &mut result,
            "encoder_out",
            [shape[0] as usize, shape[1] as usize, shape[2] as usize],
            encoded.to_vec(),
        )?;
        let (shape, mask) = out["x_masks"].try_extract_tensor::<bool>().map_err(error)?;
        put(
            &mut result,
            "x_masks",
            [shape[0] as usize, shape[1] as usize],
            mask.to_vec(),
        )?;
        put(
            &mut result,
            "ph_dur",
            [1, durations.len()],
            durations.to_owned(),
        )?;
        put(
            &mut result,
            "word_div",
            [1, words.len()],
            words.iter().map(|w| w.phones.len() as i64).collect(),
        )?;
        put(
            &mut result,
            "word_dur",
            [1, words.len()],
            words.iter().map(|w| w.frames as i64).collect(),
        )?;
        Ok(result)
    }

    fn durations(
        &mut self,
        bank: &Path,
        score: &Score,
        lang: &str,
        rate: f64,
        timeline: &Frames,
    ) -> Result<Vec<i64>> {
        let hand = default_weights(&score.words);
        let scale: Vec<_> = score
            .words
            .iter()
            .flat_map(|w| {
                let ph = w.note.and_then(|(id, _)| {
                    timeline
                        .q
                        .syllables
                        .iter()
                        .find(|s| s.note_ids.first() == Some(&id))
                });
                (0..w.phones.len()).map(move |i| {
                    ph.and_then(|s| s.phonemes.get(i))
                        .and_then(|p| p.duration_percent)
                        .unwrap_or(100) as f32
                        / 100.
                })
            })
            .collect();
        let weighted = |w: &[f32]| w.iter().zip(&scale).map(|(x, s)| x * s).collect::<Vec<_>>();
        let defaults = frames_from_weights(&score.words, &weighted(&hand), rate)?;
        let folder = bank.join("dsdur");
        if !folder.join("dsconfig.yaml").is_file() {
            return Ok(defaults);
        }
        let cfg: Predictor = yaml(&folder.join("dsconfig.yaml"))?;
        let Some(dur) = &cfg.dur else {
            return Ok(defaults);
        };
        let midi: Vec<_> = score
            .words
            .iter()
            .flat_map(|w| std::iter::repeat_n(w.midi, w.phones.len()))
            .collect();
        let mut inputs = self.predictor_base(bank, &folder, &cfg, &score.words, lang, &defaults)?;
        put(&mut inputs, "ph_midi", [1, midi.len()], midi)?;
        let mut cursor = 0;
        let mix = defaults
            .iter()
            .map(|d| {
                let i = cursor;
                cursor += *d as usize;
                value(timeline.q, Param::SpeakerMix, timeline.time(i), 0., 0.)
            })
            .collect::<Vec<_>>();
        add_speaker(
            &mut inputs,
            bank,
            &folder,
            &cfg.speakers,
            &timeline.q.tuning.setup,
            &mix,
        )?;
        let out = run(self.session(&bank_file(bank, &folder, dur)?)?, inputs)?;
        let (_, values) = out["ph_dur_pred"]
            .try_extract_tensor::<f32>()
            .map_err(error)?;
        if values.len() != hand.len() || values.iter().any(|v| !v.is_finite()) {
            return Err("invalid predicted phoneme durations".into());
        }
        frames_from_weights(&score.words, &weighted(values), rate)
    }

    #[allow(clippy::too_many_arguments)]
    fn pitch(
        &mut self,
        bank: &Path,
        data: &Score,
        lang: &str,
        durations: &[i64],
        timeline: &Frames,
        prior: &[f32],
        mask: &[bool],
        seed: u32,
    ) -> Result<Vec<f32>> {
        let folder = bank.join("dspitch");
        if !folder.join("dsconfig.yaml").is_file() {
            return Ok(data.midi.clone());
        }
        let cfg: Predictor = yaml(&folder.join("dsconfig.yaml"))?;
        let Some(path) = &cfg.pitch else {
            return Ok(data.midi.clone());
        };
        let mut inputs = self.predictor_base(bank, &folder, &cfg, &data.words, lang, durations)?;
        let notes = [1, data.note_midi.len()];
        let frames = [1, data.midi.len()];
        put(&mut inputs, "note_midi", notes, data.note_midi.clone())?;
        put(&mut inputs, "note_dur", notes, data.note_dur.clone())?;
        put(&mut inputs, "note_rest", notes, data.note_rest.clone())?;
        let setup = &timeline.q.tuning.setup;
        put(&mut inputs, "pitch", frames, prior.to_vec())?;
        put(
            &mut inputs,
            "expr",
            frames,
            timeline.lane(Param::PitchExpression, 1.),
        )?;
        put(&mut inputs, "retake", frames, mask.to_vec())?;
        put(
            &mut inputs,
            "steps",
            [],
            vec![i64::from(setup.prediction_steps.unwrap_or(8))],
        )?;
        add_speaker(
            &mut inputs,
            bank,
            &folder,
            &cfg.speakers,
            setup,
            &timeline.lane(Param::SpeakerMix, 0.),
        )?;
        let mut pred = self
            .sample(&bank_file(bank, &folder, path)?, inputs, seed)?
            .remove("pitch_pred")
            .ok_or("missing pitch output")?;
        if pred.len() != prior.len() {
            return Err("invalid pitch shape".into());
        }
        restore(&mut pred, prior, mask);
        Ok(pred)
    }

    #[allow(clippy::too_many_arguments)]
    fn variance(
        &mut self,
        bank: &Path,
        data: &Score,
        lang: &str,
        durations: &[i64],
        midi: &[f32],
        timeline: &Frames,
        prior: &Predictions,
        mask: &[bool],
        seed: u32,
    ) -> Result<Predictions> {
        let folder = bank.join("dsvariance");
        if !folder.join("dsconfig.yaml").is_file() {
            return Ok(HashMap::new());
        }
        let cfg: Predictor = yaml(&folder.join("dsconfig.yaml"))?;
        let Some(path) = &cfg.variance else {
            return Ok(HashMap::new());
        };
        let mut inputs = self.predictor_base(bank, &folder, &cfg, &data.words, lang, durations)?;
        let frames = [1, midi.len()];
        put(&mut inputs, "pitch", frames, midi.to_vec())?;
        let setup = &timeline.q.tuning.setup;
        put(
            &mut inputs,
            "steps",
            [],
            vec![i64::from(setup.prediction_steps.unwrap_or(8))],
        )?;

        let file = bank_file(bank, &folder, path)?;
        let outputs = crate::model::inspect(&file).map_err(error)?.outputs;
        let channels = outputs
            .iter()
            .filter_map(|s| s.strip_suffix("_pred"))
            .collect::<Vec<_>>();
        let mut flags = vec![false; midi.len() * channels.len()];
        for (j, &name) in channels.iter().enumerate() {
            let &(key, k, _) = VARS
                .iter()
                .find(|(n, _, _)| *n == name)
                .ok_or("unknown variance output")?;
            let mut values = prior
                .get(key)
                .cloned()
                .unwrap_or_else(|| vec![0.; midi.len()]);
            for (i, v) in values.iter_mut().enumerate() {
                let locked = region(timeline.q, k, timeline.time(i))
                    .filter(|(r, _, w)| r.mode == CurveMode::Absolute && *w >= 1.);
                flags[i * channels.len() + j] = mask[i] && locked.is_none();
                if let Some((_, x, _)) = locked {
                    *v = x
                }
            }
            put(&mut inputs, key, frames, values)?;
        }
        put(
            &mut inputs,
            "retake",
            [1, midi.len(), channels.len()],
            flags,
        )?;
        add_speaker(
            &mut inputs,
            bank,
            &folder,
            &cfg.speakers,
            setup,
            &timeline.lane(Param::SpeakerMix, 0.),
        )?;
        let mut output = self.sample(&file, inputs, seed)?;
        let mut result = Predictions::new();
        for (name, _, _) in VARS {
            if let Some(mut values) = output.remove(&format!("{name}_pred")) {
                if values.len() != midi.len() {
                    return Err("invalid variance shape".into());
                }
                if let Some(x) = prior.get(name) {
                    restore(&mut values, x, mask)
                }
                result.insert(name.into(), values);
            }
        }
        Ok(result)
    }

    pub fn render(&mut self, job: &WorkerRequest) -> Result<VocalRenderResult> {
        let request = &job.request;
        if request.protocol_version != VOCAL_PROTOCOL_VERSION
            || request.voice.backend != VocalBackend::Diffsinger
        {
            return Err("unsupported vocal synthesis protocol or backend".into());
        }
        let bank = job.bank.canonicalize().map_err(error)?;
        let vocoder = job.vocoder.canonicalize().map_err(error)?;
        let cfg: Acoustic = yaml(&bank.join("dsconfig.yaml"))?;
        let voc: Vocoder = yaml(&vocoder.join("vocoder.yaml"))?;
        cfg.check_format(&voc)?;
        let lang = &request.voice.language;
        let tokens = Tokens::load(&bank, &bank, &cfg.phonemes, cfg.languages.as_deref())?;
        let mut lyrics = Lyrics::new(&bank, &tokens, lang);
        let rate = f64::from(voc.sample_rate) / voc.hop_size as f64;
        let data = score(request, rate, &mut lyrics)?;
        let (params, cap) = capabilities(&bank, &cfg, &tokens)?;
        validate_capabilities(&params, &cap, request)?;
        let setup = &request.tuning.setup;
        let f = Frames {
            q: request,
            rate,
            padding: data.padding,
            n: data.midi.len(),
        };
        let mut durations = self.durations(&bank, &data, lang, rate, &f)?;
        align_vowels(
            &data.words,
            &mut durations,
            rate,
            request.leading_space_seconds,
            setup,
        );
        let diagnostics = describe_timing(&data, &durations, rate)?;
        let all = vec![true; f.n];
        let mut midi = if setup.score_pitch {
            data.midi.clone()
        } else {
            self.pitch(
                &bank, &data, lang, &durations, &f, &data.midi, &all, setup.seed,
            )?
        };
        let mut traces = VocalTraces {
            seconds: (0..f.n).map(|i| f.time(i)).collect(),
            ..Default::default()
        };
        for (&id, take) in &request.tuning.takes {
            if setup.score_pitch || take.scope == TakeScope::Variance {
                continue;
            }
            let mut mask = f.mask(id, take.end_note_id)?;
            for (i, change) in mask.iter_mut().enumerate() {
                if let Some((r, x, w)) = region(request, Param::PitchCents, f.time(i))
                    && r.mode == CurveMode::Absolute
                    && w >= 1.
                {
                    *change = false;
                    midi[i] = x / 100.;
                }
            }
            midi = self.pitch(&bank, &data, lang, &durations, &f, &midi, &mask, take.seed)?;
        }
        if cap.pitch && !setup.score_pitch {
            traces
                .predicted
                .insert(Param::PitchCents, midi.iter().map(|p| p * 100.).collect());
        }
        for (i, p) in midi.iter_mut().enumerate() {
            let n = f.note(i);
            let base = if n.vibrato.is_some_and(|v| v.replace_pitch)
                && f.time(i) >= n.start_seconds
                && f.time(i) < n.start_seconds + n.duration_seconds
            {
                data.midi[i]
            } else {
                *p
            };
            *p = (value(
                request,
                Param::PitchCents,
                f.time(i),
                base * 100.,
                f.vibrato(i),
            ) / 100.)
                .clamp(0., 127.);
        }
        traces
            .target
            .insert(Param::PitchCents, midi.iter().map(|p| p * 100.).collect());
        let mut variances = if setup.manual_variance {
            Predictions::new()
        } else {
            self.variance(
                &bank,
                &data,
                lang,
                &durations,
                &midi,
                &f,
                &Predictions::new(),
                &all,
                setup.seed,
            )?
        };
        for (&id, take) in &request.tuning.takes {
            if setup.manual_variance || take.scope == TakeScope::Pitch {
                continue;
            }
            let mask = f.mask(id, take.end_note_id)?;
            variances = self.variance(
                &bank, &data, lang, &durations, &midi, &f, &variances, &mask, take.seed,
            )?;
        }
        let f0: Vec<_> = midi
            .iter()
            .map(|p| 440.0 * 2.0_f32.powf((p.clamp(0.0, 127.0) - 69.0) / 12.0))
            .collect();
        let voiced_region = &f0[data.padding..f0.len() - data.padding];
        let pitch_min = voiced_region.iter().copied().reduce(f32::min);
        let modeled_pitch_hz = pitch_min
            .zip(voiced_region.iter().copied().reduce(f32::max))
            .map(|(low, high)| [low, high]);
        let frames = [1, midi.len()];
        let mut inputs = phone_inputs(&data.words, &tokens, lang)?;
        put(&mut inputs, "durations", [1, durations.len()], durations)?;
        put(&mut inputs, "f0", frames, f0.clone())?;
        let depth = setup
            .depth_permille
            .map(|n| f32::from(n) / 1000.)
            .unwrap_or(cfg.max_depth.unwrap_or(0.6))
            .clamp(0., 1.);
        if cap.steps {
            put(
                &mut inputs,
                "steps",
                [],
                vec![i64::from(setup.steps.unwrap_or(10))],
            )?;
            put(&mut inputs, "depth", [], vec![depth])?;
        } else {
            let speedup = i64::from(setup.speedup.unwrap_or(50)).max(1);
            put(&mut inputs, "speedup", [], vec![speedup])?;
            put(
                &mut inputs,
                "depth",
                [],
                vec![(depth * 1000.).round() as i64 / speedup * speedup],
            )?;
        }
        for (name, k, base) in VARS {
            if !params.contains(&k) {
                continue;
            }
            let mut values = variances
                .remove(name)
                .inspect(|v| {
                    traces.predicted.insert(k, v.clone());
                })
                .unwrap_or_else(|| vec![base; f.n]);
            for (i, x) in values.iter_mut().enumerate() {
                let n = f.note(i);
                let power = (n.velocity - 0.8) * f32::from(setup.intensity_percent) / 100.;
                let link = n
                    .vibrato
                    .map_or(0., |v| f32::from(v.link_percent) * f.vibrato(i) / 10000.);
                let delta = match k {
                    Param::EnergyDb => power * 9. + link,
                    Param::TensionDb => power * 4. + link,
                    Param::BreathinessDb => -power * 6.,
                    _ => 0.,
                };
                *x = value(request, k, f.time(i), *x, delta);
            }
            traces.target.insert(k, values.clone());
            put(&mut inputs, name, frames, values)?;
        }
        for (name, k, base) in [
            ("gender", Param::FormantSemitones, 0.),
            ("velocity", Param::PronunciationSpeed, 1.),
        ] {
            if params.contains(&k) {
                let values = f.lane(k, base);
                traces.target.insert(k, values.clone());
                put(&mut inputs, name, frames, values)?;
            }
        }
        for k in [Param::PitchExpression, Param::SpeakerMix] {
            if params.contains(&k) {
                traces
                    .target
                    .insert(k, f.lane(k, if k == Param::SpeakerMix { 0. } else { 1. }));
            }
        }
        add_speaker(
            &mut inputs,
            &bank,
            &bank,
            &cfg.speakers,
            setup,
            &f.lane(Param::SpeakerMix, 0.),
        )?;
        let values = self
            .sample(&bank_file(&bank, &bank, &cfg.acoustic)?, inputs, setup.seed)?
            .remove("mel")
            .ok_or("missing mel")?;
        let mut inputs = Inputs::new();
        put(&mut inputs, "mel", [1, f.n, voc.num_mel_bins], values)?;
        put(&mut inputs, "f0", frames, f0)?;
        let samples = self
            .sample(
                &bank_file(&vocoder, &vocoder, &voc.model)?,
                inputs,
                setup.seed,
            )?
            .remove("waveform")
            .ok_or("missing waveform")?;
        if samples.len() != midi.len() * voc.hop_size {
            return Err("vocoder emitted invalid waveform".into());
        }
        let mut wav = WavWriter::create(
            &job.output,
            WavSpec {
                channels: 1,
                sample_rate: voc.sample_rate,
                bits_per_sample: 32,
                sample_format: SampleFormat::Float,
            },
        )
        .map_err(error)?;
        let mut peak = 0.0_f32;
        let mut energy = 0.0_f64;
        let mut waveform_peaks = vec![0.0_f32; 64];
        let gains = waveform_gains(request, midi.len(), data.padding, rate);
        let hop = voc.hop_size;
        for (i, &s) in samples.iter().enumerate() {
            let frame = i / hop;
            let fraction = (i % hop) as f32 / hop as f32;
            let gain = gains[frame]
                + fraction * (gains.get(frame + 1).copied().unwrap_or(gains[frame]) - gains[frame]);
            let s = (s * gain).clamp(-1.0, 1.0);
            peak = peak.max(s.abs());
            let bin = i * waveform_peaks.len() / samples.len();
            waveform_peaks[bin] = waveform_peaks[bin].max(s.abs());
            energy += f64::from(s).powi(2);
            wav.write_sample(s).map_err(error)?;
        }
        wav.finalize().map_err(error)?;
        let rms = (energy / samples.len() as f64).sqrt() as f32;
        traces.target.insert(
            Param::GainDb,
            gains.iter().map(|v| 20. * v.log10()).collect(),
        );
        Ok(VocalRenderResult {
            traces,
            sample_rate: voc.sample_rate,
            samples: samples.len(),
            peak,
            rms,
            onset_offset_samples: (data.padding * voc.hop_size) as i64,
            waveform_peaks,
            pronunciations: diagnostics,
            modeled_pitch_hz,
            unsupported_parameters: unsupported_parameters(&params, request),
        })
    }
}

fn unsupported_parameters(supported: &[Param], request: &VocalSynthesisRequest) -> Vec<Param> {
    request
        .curves
        .keys()
        .filter(|key| !supported.contains(key))
        .copied()
        .collect()
}

fn waveform_gains(
    request: &VocalSynthesisRequest,
    frames: usize,
    padding: usize,
    rate: f64,
) -> Vec<f32> {
    let mut active = 0;
    let mut smoothed = 0.0;
    let smoothing = (1.0 - (-1.0 / (rate * 0.018)).exp()) as f32;
    (0..frames)
        .map(|frame| {
            let time = (frame as f64 - padding as f64) / rate;
            while active + 1 < request.notes.len()
                && request.notes[active + 1].start_seconds <= time
            {
                active += 1;
            }
            let dynamics = if request.tuning.setup.tone_only {
                0.
            } else {
                (request.notes[active].velocity.clamp(0.0, 1.0) - 0.8) * 24.0
            };
            let target = value(request, Param::GainDb, time, 0., dynamics).clamp(-48.0, 12.0);
            if frame == 0
                || region(request, Param::GainDb, time)
                    .is_some_and(|(r, _, w)| r.mode == CurveMode::Absolute && w == 1.)
            {
                smoothed = target;
            }
            smoothed += (target - smoothed) * smoothing;
            10.0_f32.powf(smoothed / 20.0)
        })
        .collect()
}

fn curve(request: &VocalSynthesisRequest, parameter: Param, time: f64, default: f32) -> f32 {
    let Some(points) = request.curves.get(&parameter) else {
        return default;
    };
    let Some(first) = points.first() else {
        return default;
    };
    let i = points.partition_point(|p| p.seconds <= time);
    if i == 0 {
        return first.value;
    }
    let before = points[i - 1];
    let Some(after) = points.get(i) else {
        return before.value;
    };
    before.value
        + (after.value - before.value)
            * ((time - before.seconds) / (after.seconds - before.seconds)) as f32
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("humhum_diffsinger_{label}_{nanos}"));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn write_voicebank(folder: &Path, name: &str, vocoder: Option<&str>) {
        fs::create_dir_all(folder).expect("create voice folder");
        fs::write(folder.join("acoustic.onnx"), b"").expect("acoustic");
        fs::write(folder.join("phonemes.txt"), "SP\nAP\na\n").expect("phonemes");
        fs::write(folder.join("character.txt"), format!("name={name}\n")).expect("character");
        let extra = vocoder
            .map(|v| format!("vocoder: {v}\n"))
            .unwrap_or_default();
        fs::write(
            folder.join("dsconfig.yaml"),
            format!(
                "acoustic: acoustic.onnx\nphonemes: phonemes.txt\nsample_rate: 44100\nhop_size: 512\nnum_mel_bins: 128\nuse_energy_embed: true\n{extra}"
            ),
        )
        .expect("dsconfig");
    }

    #[test]
    fn resolved_search_roots_dedups_and_orders_custom_before_default() {
        let roots = resolved_search_roots(
            &[
                r#" "D:\Voices\A" "#.to_string(),
                r"d:\voices\a".to_string(),
                "".to_string(),
                r"E:\Voices\B".to_string(),
            ],
            Some(PathBuf::from("default")),
        );
        assert_eq!(roots.len(), 3);
        assert_eq!(roots[0], PathBuf::from(r"D:\Voices\A"));
        assert_eq!(roots[1], PathBuf::from(r"E:\Voices\B"));
        assert_eq!(roots[2], PathBuf::from("default"));
    }

    #[test]
    fn list_and_resolve_voices_across_parent_and_direct_roots() {
        let root = temp_dir("multi_root");
        let custom_parent = root.join("custom");
        let direct_bank = root.join("direct_singer");
        let fallback_parent = root.join("fallback");

        write_voicebank(&custom_parent.join("singer_a"), "Custom A", None);
        fs::create_dir_all(custom_parent.join("singer_a").join("dsvocoder")).expect("vocoder dir");
        fs::write(
            custom_parent
                .join("singer_a")
                .join("dsvocoder")
                .join("vocoder.yaml"),
            "model: vocoder.onnx\nsample_rate: 44100\nhop_size: 512\nnum_mel_bins: 128\n",
        )
        .expect("vocoder yaml");

        write_voicebank(&fallback_parent.join("singer_a"), "Fallback A", None);
        write_voicebank(&direct_bank, "Direct Singer", Some("shared_voc"));
        fs::create_dir_all(fallback_parent.join("vocoders").join("shared_voc"))
            .expect("shared voc");
        fs::write(
            fallback_parent
                .join("vocoders")
                .join("shared_voc")
                .join("vocoder.yaml"),
            "model: vocoder.onnx\nsample_rate: 44100\nhop_size: 512\nnum_mel_bins: 128\n",
        )
        .expect("shared vocoder yaml");

        let roots = vec![
            custom_parent.clone(),
            direct_bank.clone(),
            fallback_parent.clone(),
        ];
        let voices = list_voices_in_roots(&roots);
        assert_eq!(voices.len(), 2);
        assert_eq!(voices[0].voice.voice_id, "direct_singer");
        assert_eq!(voices[0].name, "Direct Singer");
        assert!(voices[0].path.is_some());
        assert_eq!(voices[1].voice.voice_id, "singer_a");
        assert_eq!(voices[1].name, "Custom A");

        let (bank_a, voc_a) = resolve_voice(&roots, "singer_a").expect("resolve singer_a");
        assert_eq!(
            bank_a,
            custom_parent.join("singer_a").canonicalize().unwrap()
        );
        assert_eq!(voc_a, bank_a.join("dsvocoder"));

        let (bank_b, voc_b) =
            resolve_voice(&roots, "direct_singer").expect("resolve direct_singer");
        assert_eq!(bank_b, direct_bank.canonicalize().unwrap());
        assert_eq!(voc_b, fallback_parent.join("vocoders").join("shared_voc"));

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn lists_each_language_and_checks_words_with_the_selected_dictionary() {
        use humhum_schema::vocal::VocalPronunciationInput;

        let bank = temp_dir("pronunciation");
        write_voicebank(&bank, "Multilingual singer", None);
        fs::create_dir(bank.join("dsvocoder")).unwrap();
        fs::write(bank.join("dsvocoder/vocoder.yaml"), "model: vocoder.onnx\n").unwrap();
        let config = fs::read_to_string(bank.join("dsconfig.yaml")).unwrap();
        fs::write(
            bank.join("dsconfig.yaml"),
            format!("{config}languages: languages.json\n"),
        )
        .unwrap();
        fs::write(bank.join("languages.json"), r#"{"en":1,"zh":2,"ja":3}"#).unwrap();
        fs::write(bank.join("phonemes.txt"), "SP\nAP\nen/ah\nen/v\nzh/a\n").unwrap();
        fs::write(
            bank.join("dsdict-en.yaml"),
            "entries:\n- grapheme: of\n  phonemes: [en/ah, en/v]\n",
        )
        .unwrap();
        let id = bank.file_name().unwrap().to_str().unwrap();
        let info = voice_info(id, &bank).unwrap();
        assert_eq!(info.voice.language, "zh");
        assert_eq!(info.supported_languages, ["en", "ja", "zh"]);
        let mut voice = info.voice;
        voice.language = "en".into();
        let units = vec![
            VocalPronunciationInput {
                text: "of".into(),
                language: None,
                pronunciation: None,
                phonemes: vec![],
            },
            VocalPronunciationInput {
                text: "frag".into(),
                language: None,
                pronunciation: None,
                phonemes: vec![],
            },
            VocalPronunciationInput {
                text: "frag".into(),
                language: None,
                pronunciation: None,
                phonemes: vec!["en/ah".into()],
            },
        ];
        let roots = std::slice::from_ref(&bank);
        let result = check_pronunciation(
            roots,
            VocalPronunciationArgs {
                voice: voice.clone(),
                units,
            },
        )
        .unwrap();
        assert_eq!(result[0].phonemes, ["en/ah", "en/v"]);
        assert!(result[1].error.is_some());
        assert_eq!(result[2].phonemes, ["en/ah"]);
        voice.language = "fr".into();
        let unit = VocalPronunciationInput {
            text: "of".into(),
            language: None,
            pronunciation: None,
            phonemes: vec![],
        };
        let failed = check_pronunciation(
            roots,
            VocalPronunciationArgs {
                voice,
                units: vec![unit],
            },
        )
        .unwrap();
        assert!(failed[0].error.as_deref().unwrap().contains("en, ja, zh"));
        let _ = fs::remove_dir_all(bank);
    }

    #[test]
    fn advances_consonants_and_keeps_the_note_and_phrase_boundaries() {
        let vowel = Word {
            phones: ["t", "w", "ih", "n"].map(str::to_owned).to_vec(),
            vowel: Some(2),
            language: Some("en".into()),
            frames: 50,
            midi: 67,
            manual: vec![None; 4],
            note: Some((NoteId::new(), 0.0)),
        };
        let words = vec![rest(20, 67), vowel, rest(20, 67)];
        let base = [20, 18, 5, 14, 13, 20];
        let mut available = base;
        align_vowels(&words, &mut available, 100.0, 0.25, &VocalSetup::default());
        assert_eq!(available[..3].iter().sum::<i64>(), 20);
        assert_eq!(available.iter().sum::<i64>(), base.iter().sum::<i64>());
        assert!(available.iter().all(|&frames| frames > 0));
        let mut limited = base;
        align_vowels(
            &words,
            &mut limited,
            100.,
            0.25,
            &VocalSetup {
                max_preroll_ms: Some(50),
                ..Default::default()
            },
        );
        assert_eq!(limited[0], 15);
        assert_eq!(limited.iter().sum::<i64>(), base.iter().sum::<i64>());
        let mut no_preroll = base;
        align_vowels(&words, &mut no_preroll, 100.0, 0.0, &VocalSetup::default());
        assert_eq!(no_preroll[0], 20);
        assert!(no_preroll[..3].iter().sum::<i64>() <= 24);
    }

    #[test]
    fn uses_romaji_dictionaries_for_hiragana_and_katakana() {
        assert_eq!(japanese_mora("あ"), Some("a"));
        assert_eq!(japanese_mora("キョ"), Some("kyo"));
        assert_eq!(japanese_mora("ちゃ"), Some("cha"));
        assert_eq!(japanese_mora("くるま"), None);
    }
}
