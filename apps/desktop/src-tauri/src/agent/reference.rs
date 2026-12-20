use humhum_schema::{
    Articulation, Clip, ClipContent, ClipId, Command, NoteId, NotePerformance, SemanticNote, SymbolicClip,
    agent::ReferenceEditArgs,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::Path;

#[derive(Deserialize)]
struct Evidence {
    evidence_id: String,
    source_id: String,
    source_title: String,
    url: Option<String>,
    range: Value,
    view: String,
    duration_beats: f64,
    notes: Vec<EvidenceNote>,
}

#[derive(Deserialize)]
struct EvidenceNote {
    pitch: u8,
    start_beat: f64,
    duration_beats: f64,
    velocity: f32,
    reference_id: Option<usize>,
    articulation: Option<Articulation>,
    performance: Option<EvidencePerformance>,
}

#[derive(Deserialize)]
struct EvidencePerformance {
    string: Option<u8>,
    fret: Option<u8>,
    transition_from: Option<usize>,
}

pub(super) async fn prepare(directory: &Path, args: ReferenceEditArgs) -> Result<(Command, Value, String), String> {
    if !args.evidence_id.strip_prefix("e_").is_some_and(|id| id.len() == 24 && id.bytes().all(|byte| byte.is_ascii_hexdigit()))
        || !args.start_beat.is_finite() || args.start_beat < 0.0
    {
        return Err("请使用阅读回执的证据 ID 和有效的工程起拍。".into());
    }
    let path = directory.join("evidence").join(&args.evidence_id);
    let info = tokio::fs::metadata(&path).await.map_err(|_| "当前会话没有这份证据。")?;
    if !info.is_file() || info.len() > 10 * 1024 * 1024 {
        return Err("资料证据超出读取限制。".into());
    }
    let bytes = tokio::fs::read(path).await.map_err(|_| "无法读取资料证据。")?;
    let evidence: Evidence = serde_json::from_slice(&bytes).map_err(|_| "证据无法转换为可写入音符。")?;
    if evidence.evidence_id != args.evidence_id || !matches!(evidence.view.as_str(), "note_events" | "notation")
        || !evidence.duration_beats.is_finite() || evidence.duration_beats <= 0.0 || evidence.notes.is_empty() || evidence.notes.len() > 16_384
    {
        return Err("请应用包含音符的 MIDI 或乐谱范围。".into());
    }
    let title: String = evidence.source_title.chars().filter(|c| !c.is_control()).take(100).collect();
    let note_count = evidence.notes.len();
    let clip_duration = evidence.notes.iter().fold(evidence.duration_beats, |end, note|
        end.max(note.start_beat + note.duration_beats));
    let clip_id = ClipId::new();
    let ids: HashMap<_, _> = evidence.notes.iter()
        .filter_map(|note| note.reference_id.map(|id| (id, NoteId::new())))
        .collect();
    let command = Command::AddClip {
        track_id: args.track_id,
        clip: Clip {
            id: clip_id,
            name: if title.is_empty() { "参考资料".into() } else { title.clone() },
            start_beat: args.start_beat,
            duration_beats: clip_duration,
            muted: false,
            content: ClipContent::Symbolic(SymbolicClip { drummer: None, midi_events: Vec::new(), vocal: None, expression_lanes: vec![],
                notes: evidence.notes.into_iter().map(|note| SemanticNote {
                    channel: 1,
                    id: note.reference_id.and_then(|id| ids.get(&id).copied()).unwrap_or_else(NoteId::new),
                    pitch: note.pitch, start_beat: note.start_beat,
                    duration_beats: note.duration_beats, velocity: note.velocity,
                    articulation: note.articulation.unwrap_or_default(), humanize_offset_ms: 0.0,
                    performance: note.performance.map(|p| NotePerformance {
                        string: p.string, fret: p.fret, transition_from: p.transition_from.and_then(|id| ids.get(&id).copied()),
                    }),
                }).collect(),
            }),
        },
    };
    let provenance = json!({ "evidence_id": args.evidence_id, "source_id": evidence.source_id,
        "source_title": title, "url": evidence.url, "range": evidence.range, "view": evidence.view,
        "note_count": note_count, "track_id": args.track_id, "clip_id": clip_id });
    Ok((command, provenance, format!("应用参考资料 · {title} · {note_count} 个音符")))
}
