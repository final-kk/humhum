use crate::StateError;
use humhum_schema::{
    NativeSynthPreset, SoundSource, StateDiffEvent, Track, TrackColorMode, TrackId,
};
use std::collections::HashSet;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Family {
    Voice,
    Drums,
    Bass,
    Keys,
    Guitar,
    Strings,
    Brass,
    Synth,
    Woodwinds,
    Mallets,
}

const COLORS: [[&str; 4]; 10] = [
    ["#ec4899", "#fb7185", "#e879b8", "#db2777"],
    ["#f97316", "#fb923c", "#ed6748", "#ffa75a"],
    ["#a855f7", "#8b5cf6", "#c084fc", "#bd62eb"],
    ["#3b82f6", "#60a5fa", "#6366f1", "#498bd9"],
    ["#eab308", "#f59e0b", "#e8bd52", "#f0a340"],
    ["#22c55e", "#10b981", "#73c674", "#4ade80"],
    ["#ef4444", "#f87171", "#e54a67", "#ff7760"],
    ["#06b6d4", "#2dd4bf", "#0ea5e9", "#22d3ee"],
    ["#14b8a6", "#2bb6a3", "#34d399", "#0d9488"],
    ["#d97706", "#ca8a04", "#ffb454", "#d9a742"],
];

fn named_family(name: &str) -> Option<Family> {
    use Family::*;
    let lower = name.to_lowercase();
    for word in lower.split(|c: char| !c.is_alphabetic()) {
        let family = match word {
            "vocal" | "vocals" | "vox" | "voice" | "choir" | "singer" | "harmonies" => Voice,
            "drum" | "drums" | "kick" | "snare" | "hat" | "hats" | "hihat" | "percussion"
            | "perc" | "shaker" | "clap" | "tom" | "toms" | "cymbal" | "crash" | "ride" => Drums,
            "bass" | "sub" | "subbass" | "basses" | "contrabass" => Bass,
            "piano" | "organ" | "rhodes" | "keys" | "keyboard" | "ep" | "wurlitzer" => Keys,
            "guitar" | "guitars" | "gtr" | "ukulele" | "banjo" => Guitar,
            "strings" | "string" | "violin" | "violins" | "viola" | "violas" | "cello"
            | "cellos" | "harp" => Strings,
            "brass" | "horn" | "horns" | "trumpet" | "trumpets" | "trombone" | "trombones"
            | "tuba" | "tubas" => Brass,
            "woodwind" | "woodwinds" | "oboe" | "oboes" | "flute" | "flutes" | "piccolo"
            | "clarinet" | "clarinets" | "bassoon" | "bassoons" | "sax" | "saxophone" => Woodwinds,
            "marimba" | "celesta" | "glockenspiel" | "vibraphone" | "xylophone" | "crotales"
            | "bells" | "mallets" => Mallets,
            "synth" | "pad" | "pads" | "synthesizer" | "fx" | "echo" | "tape" | "drone" | "arp" => {
                Synth
            }
            _ => continue,
        };
        return Some(family);
    }
    [
        (
            Voice,
            &["人声", "主唱", "和声", "歌声", "合唱", "ボーカル"][..],
        ),
        (Drums, &["鼓", "镲", "鈸", "打楽器", "打击", "ドラム"]),
        (Bass, &["贝斯", "貝斯", "低音提琴", "ベース"]),
        (Keys, &["钢琴", "鋼琴", "键盘", "风琴", "ピアノ"]),
        (Guitar, &["吉他", "ギター"]),
        (Strings, &["弦乐", "弦樂", "提琴", "竖琴", "ストリングス"]),
        (Brass, &["铜管", "銅管", "小号", "长号", "圆号", "ブラス"]),
        (
            Woodwinds,
            &[
                "木管",
                "长笛",
                "单簧管",
                "双簧管",
                "萨克斯",
                "大管",
                "フルート",
            ],
        ),
        (Mallets, &["钟琴", "钢片琴", "木琴", "颤音琴", "マリンバ"]),
        (Synth, &["合成器", "特效", "音效", "シンセ"]),
    ]
    .into_iter()
    .find_map(|(family, words)| {
        words
            .iter()
            .any(|word| name.contains(word))
            .then_some(family)
    })
}

fn family(track: &Track) -> Option<Family> {
    use Family::*;
    use NativeSynthPreset::*;
    if matches!(track.source, SoundSource::Vocal(_)) {
        return Some(Voice);
    }
    // A named part is more specific than the generic piano or VST host used to create it.
    if let Some(named) = named_family(&track.name) {
        return Some(named);
    }
    match &track.source {
        SoundSource::NativeSynth(config) => Some(match config.preset {
            ElectricPiano | AcousticPiano | FeltPiano | HammondOrgan => Keys,
            WarmPad => Synth,
            PluckBass | UprightBass => Bass,
            DrumKit | SoftJazzKit => Drums,
            AcousticGuitar | BluesGuitar => Guitar,
            JazzBrass => Brass,
            SoloCello | SoloViolin | OrchestralStrings => Strings,
            ConcertFlute => Woodwinds,
        }),
        SoundSource::ExternalVst3(plugin) => plugin
            .instrument_selection
            .as_ref()
            .and_then(|selection| named_family(&selection.name))
            .or_else(|| named_family(&plugin.plugin_name)),
        _ => None,
    }
}

pub fn manual(value: String) -> Result<String, StateError> {
    match value.strip_prefix('#') {
        Some(hex) if matches!(hex.len(), 3 | 6) && hex.bytes().all(|c| c.is_ascii_hexdigit()) => {
            if hex.len() == 3 {
                Ok(format!(
                    "#{}",
                    hex.chars().flat_map(|c| [c, c]).collect::<String>()
                ))
            } else {
                Ok(value)
            }
        }
        _ => Err(StateError::Validation(
            "Track color must be #RRGGBB or #RGB".into(),
        )),
    }
}

fn by_position(index: usize) -> &'static str {
    COLORS[index % COLORS.len()][(index / COLORS.len()) % 4]
}

#[derive(Default)]
struct Palette {
    counts: [usize; COLORS.len()],
}

impl Palette {
    fn next(&mut self, track: &Track, index: usize) -> &'static str {
        if let Some(group) = family(track) {
            let slot = group as usize;
            let n = self.counts[slot];
            self.counts[slot] += 1;
            COLORS[slot][n % COLORS[slot].len()]
        } else {
            by_position(index)
        }
    }
}

/// Assign colors during import only. A supplied DAW color remains an explicit choice.
pub fn color_imported_tracks(tracks: &mut [Track]) {
    let mut palette = Palette::default();
    for (index, track) in tracks.iter_mut().enumerate() {
        let swatch = palette.next(track, index);
        if track.color.is_empty() {
            track.color = swatch.to_owned();
            track.color_mode = Some(TrackColorMode::Instrument);
        } else {
            track.color_mode = Some(TrackColorMode::Manual);
        }
    }
}

pub fn auto(tracks: &[Track], track: &Track) -> String {
    let mut palette = Palette::default();
    for (index, previous) in tracks.iter().enumerate() {
        palette.next(previous, index);
    }
    palette.next(track, tracks.len()).to_owned()
}

pub fn refresh(tracks: &mut [Track], id: TrackId) {
    if let Some(index) = tracks.iter().position(|t| t.id == id)
        && tracks[index].color_mode == Some(TrackColorMode::Instrument)
    {
        tracks[index].color = auto(&tracks[..index], &tracks[index]);
    }
}

fn manual_color(track: &Track) -> bool {
    // Older projects did not record provenance. Only the old unassigned blue is eligible.
    match track.color_mode {
        Some(mode) => mode == TrackColorMode::Manual,
        None => !track.color.eq_ignore_ascii_case("#38bdf8"),
    }
}

pub fn assign(
    tracks: &mut [Track],
    ids: &[TrackId],
    by_order: bool,
    preserve_manual: bool,
    diffs: &mut Vec<StateDiffEvent>,
) -> Result<(), StateError> {
    let mut targets: HashSet<_> = ids.iter().copied().collect();
    if targets.is_empty() || targets.len() != ids.len() {
        return Err(StateError::Validation(
            "Choose distinct tracks to color".into(),
        ));
    }
    let mut palette = Palette::default();
    for (index, track) in tracks.iter_mut().enumerate() {
        let auto = palette.next(track, index);
        if !targets.remove(&track.id) || (preserve_manual && manual_color(track)) {
            continue;
        }
        let (color, mode) = if by_order {
            (by_position(index), TrackColorMode::Order)
        } else {
            (auto, TrackColorMode::Instrument)
        };
        if track.color == color && track.color_mode == Some(mode) {
            continue;
        }
        track.color = color.to_owned();
        track.color_mode = Some(mode);
        diffs.push(StateDiffEvent {
            kind: "update_track_meta".into(),
            summary: format!("Colored track '{}'", track.name),
            affected_track_id: Some(track.id),
            affected_clip_id: None,
        });
    }
    if let Some(id) = targets.into_iter().next() {
        return Err(StateError::TrackNotFound(id));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ProjectStore;
    use humhum_schema::{Command, ProjectState, TrackKind};

    fn new_track(name: &str, color: Option<&str>) -> Command {
        Command::AddTrack {
            track_id: TrackId::new(),
            name: name.into(),
            color: color.map(str::to_owned),
            kind: TrackKind::Instrument,
            source: SoundSource::NativeSynth(Default::default()),
            profile_id: None,
        }
    }

    #[test]
    fn track_roles_and_automatic_shades_are_deterministic() {
        let mut store = ProjectStore::new(ProjectState::new("Palette"));
        for name in [
            "主唱", "Kick", "Snare", "Hats", "Bass", "Rhodes", "弦乐", "Brass", "Pad", "Guitar",
        ] {
            store.apply_command(new_track(name, None)).unwrap();
        }
        let state = store.current_state();
        assert_eq!(
            state
                .tracks
                .iter()
                .map(|t| t.color.as_str())
                .collect::<HashSet<_>>()
                .len(),
            10
        );
        assert_eq!(state.tracks[2].color, COLORS[Family::Drums as usize][1]);
        assert_eq!(state.tracks[6].color, COLORS[Family::Strings as usize][0]);
        assert!(
            state
                .tracks
                .iter()
                .all(|t| t.color_mode == Some(TrackColorMode::Instrument))
        );
    }

    #[test]
    fn imported_colors_and_automatic_sources_remain_distinct() {
        let mut tracks = crate::create_demo_project().tracks;
        for (track, name) in tracks.iter_mut().zip(["Oboe", "长笛", "Celesta", "Snare"]) {
            track.name = name.to_owned();
            track.color.clear();
        }
        tracks[0].color = "#38bdf8".into();
        color_imported_tracks(&mut tracks);
        assert_eq!(tracks[0].color, "#38bdf8");
        assert_eq!(tracks[0].color_mode, Some(TrackColorMode::Manual));
        assert_eq!(tracks[1].color, COLORS[Family::Woodwinds as usize][1]);
        assert_eq!(tracks[2].color, COLORS[Family::Mallets as usize][0]);
        assert_eq!(tracks[3].color, COLORS[Family::Drums as usize][0]);
        assert!(
            tracks
                .iter()
                .skip(1)
                .all(|track| track.color_mode == Some(TrackColorMode::Instrument))
        );
    }

    #[test]
    fn changing_an_instrument_refreshes_only_automatic_colors() {
        let mut store = ProjectStore::new(ProjectState::new("Sources"));
        store.apply_command(new_track("Part 1", None)).unwrap();
        let id = store.current_state().tracks[0].id;
        store
            .apply_command(Command::SetTrackSource {
                track_id: id,
                source: SoundSource::NativeSynth(humhum_schema::NativeSynthConfig::from_preset(
                    NativeSynthPreset::ConcertFlute,
                )),
            })
            .unwrap();
        assert_eq!(
            store.current_state().tracks[0].color,
            COLORS[Family::Woodwinds as usize][0]
        );
        for color in [None, Some("#38bdf8".to_owned())] {
            let manual = color.is_some();
            store
                .apply_command(Command::UpdateTrackMeta {
                    track_id: id,
                    name: Some("Kick".to_owned()),
                    color,
                })
                .unwrap();
            let expected = if manual {
                "#38bdf8"
            } else {
                COLORS[Family::Drums as usize][0]
            };
            assert_eq!(store.current_state().tracks[0].color, expected);
        }
        store
            .apply_command(Command::UpdateTrackMeta {
                track_id: id,
                name: Some("Guitar".to_owned()),
                color: None,
            })
            .unwrap();
        assert_eq!(store.current_state().tracks[0].color, "#38bdf8");
    }

    #[test]
    fn organizing_colors_is_one_reversible_edit_and_protects_manual_blue_across_reopen() {
        let mut store = ProjectStore::new(ProjectState::new("Colors"));
        for (name, color) in [("Kick", None), ("Snare", None), ("Vox", Some("#38bdf8"))] {
            store.apply_command(new_track(name, color)).unwrap();
        }
        let original = store.current_state();
        let ids = original.tracks.iter().map(|t| t.id).collect::<Vec<_>>();
        let assign = |preserve_manual| Command::AssignTrackColors {
            track_ids: ids.clone(),
            by_order: true,
            preserve_manual,
        };
        store.apply_command(assign(true)).unwrap();
        let changed = store.current_state();
        assert_eq!(changed.tracks[0].color_mode, Some(TrackColorMode::Order));
        assert_eq!(changed.tracks[2], original.tracks[2]);
        store.undo().unwrap();
        assert_eq!(store.current_state(), original);
        store.redo().unwrap();
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("color-test");
        store.save_to_dir(&dir).unwrap();
        let mut reopened = ProjectStore::load_from_dir(&dir).unwrap();
        assert_eq!(reopened.current_state(), changed);
        reopened.apply_command(assign(false)).unwrap();
        assert_ne!(reopened.current_state().tracks[2].color, "#38bdf8");
        reopened.undo().unwrap();
        assert_eq!(reopened.current_state(), changed);
    }

    #[test]
    fn invalid_selection_or_color_cannot_partially_recolor_a_project() {
        let mut store = ProjectStore::with_demo();
        let state = store.current_state();
        let id = state.tracks[0].id;
        for ids in [vec![id, TrackId::new()], vec![id, id], vec![]] {
            assert!(
                store
                    .apply_command(Command::AssignTrackColors {
                        track_ids: ids,
                        by_order: true,
                        preserve_manual: false,
                    })
                    .is_err()
            );
        }
        let edit = |color: &str| Command::UpdateTrackMeta {
            track_id: id,
            name: None,
            color: Some(color.into()),
        };
        assert!(
            store
                .apply_command(Command::Batch {
                    commands: vec![edit("#fff"), edit("none")]
                })
                .is_err()
        );
        assert_eq!(store.current_state(), state);
        store.apply_command(edit("#abc")).unwrap();
        assert_eq!(store.current_state().tracks[0].color, "#aabbcc");
        store
            .apply_command(Command::AssignTrackColors {
                track_ids: vec![id],
                by_order: false,
                preserve_manual: false,
            })
            .unwrap();
        assert_eq!(
            store.current_state().tracks[0].color_mode,
            Some(TrackColorMode::Instrument)
        );
    }
}
