use super::{Entry, Set};
use humhum_compiler::CompiledTempoMap;
use humhum_schema::TempoPoint;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::HashSet, path::Path};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CandidateFeedback {
    pub candidate_id: Uuid,
    pub index: usize,
    pub marks: Vec<FeedbackMark>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FeedbackMark {
    pub index: usize,
    pub seconds: f64,
    pub offset: usize,
}

// The composer uses DOM offsets. Equal offsets represent adjacent marks.
fn validate_marks(marks: &[FeedbackMark], text: &str) -> Result<(), String> {
    if marks.len() > 64 {
        return Err("一条反馈最多添加 64 个试听标记。".into());
    }
    let mut chars = text.chars();
    let mut offset = 0;
    for mark in marks {
        while offset < mark.offset {
            offset += chars
                .next()
                .ok_or("试听标记超出了反馈文字范围。")?
                .len_utf16();
        }
        if offset != mark.offset {
            return Err("试听标记顺序或文字位置无效，请重新标记。".into());
        }
        if !mark.seconds.is_finite() || mark.seconds < 0. {
            return Err("试听标记的时间无效。".into());
        }
    }
    Ok(())
}

fn audio_rate(dir: &Path, entry: &Entry) -> Result<u32, String> {
    let invalid = "这版试听音频无效或已丢失，请重新生成。";
    let id = entry.audio_id.ok_or(invalid)?;
    let seconds = entry.seconds.ok_or(invalid)?;
    if entry.error.is_some()
        || !seconds.is_finite()
        || seconds <= 0.
        || !entry.lufs.is_some_and(|l| l.is_finite() && l > -69.9)
    {
        return Err(invalid.into());
    }
    let path = humhum_paths::resolve_under(dir, &format!("{id}.wav")).map_err(|_| invalid)?;
    let reader = hound::WavReader::open(path).map_err(|_| invalid)?;
    let spec = reader.spec();
    if !super::super::listen::supported_wav(spec)
        || reader.duration() == 0
        || (f64::from(reader.duration()) - seconds * f64::from(spec.sample_rate)).abs() > 0.5
    {
        return Err(invalid.into());
    }
    Ok(spec.sample_rate)
}

fn timeline(group: &Set, rate: u32) -> Result<CompiledTempoMap, String> {
    let invalid = "试听的来源时间信息无效，请重新生成。";
    let range = group.range;
    let edit = group.selection.range;
    let tempo: Vec<TempoPoint> =
        serde_json::from_value(group.tempo.clone()).map_err(|_| invalid)?;
    if !(range.start_beat >= 0.
        && range.start_beat <= edit.start_beat
        && edit.start_beat < edit.end_beat
        && edit.end_beat <= range.end_beat
        && range.end_beat - range.start_beat <= 256.)
        || tempo.first().is_none_or(|p| p.beat != 0.)
        || tempo
            .iter()
            .any(|p| !p.beat.is_finite() || !(20.0..=300.0).contains(&p.bpm))
        || tempo.windows(2).any(|p| p[0].beat >= p[1].beat)
        || group.meter.as_ref().is_some_and(|meter| {
            meter.iter().any(|p| {
                !p.beat.is_finite()
                    || p.beat < 0.
                    || p.numerator == 0
                    || !p.denominator.is_power_of_two()
            }) || meter.windows(2).any(|p| p[0].beat >= p[1].beat)
        })
    {
        return Err(invalid.into());
    }
    CompiledTempoMap::build(rate, &tempo).map_err(|_| invalid.into())
}

fn describe(group: &Set, index: usize) -> Value {
    let entry = &group.entries[index];
    let mix = entry
        .trial
        .as_ref()
        .map_or_else(|| group.reference_mix(), |trial| trial.mix.as_slice());
    // The model can request all patches via read_note_candidates for large selections.
    let patches = &entry.patches[..entry.patches.len().min(128)];
    let mut info = json!({
        "index":index, "name":entry.name, "audio_id":entry.audio_id,
        "duration_seconds":entry.seconds, "temporary_mix":mix,
        "patches":patches, "patch_count":entry.patches.len(),
        "patches_truncated":patches.len() < entry.patches.len()
    });
    if !entry.pitch_order.is_empty() {
        if entry.pitch_order.len() <= 128 {
            info["pitch_order"] = json!(entry.pitch_order);
        } else {
            info["pitch_order_count"] = json!(entry.pitch_order.len());
        }
    }
    info
}

pub(crate) fn context(
    root: &Path,
    branch: &str,
    instance_id: &str,
    feedback: &CandidateFeedback,
    text: &str,
) -> Result<Value, String> {
    validate_marks(&feedback.marks, text)?;
    let missing = "在当前工程分支找不到这组试听。";
    let dir = humhum_paths::resolve_under(root, "variations").map_err(|_| missing)?;
    let group = super::load(&dir, feedback.candidate_id).map_err(|_| missing)?;
    if group.base.branch != branch {
        return Err(missing.into());
    }
    if instance_id.is_empty() || group.base.session_id != instance_id {
        return Err("请在本次打开的工程中重新生成试听，再继续修改。".into());
    }
    let entry = |index: usize| group.entries.get(index).ok_or("找不到对应的试听版本。");
    let target = entry(feedback.index)?;
    let rate = audio_rate(&dir, target)?;
    let map = timeline(&group, rate)?;
    let start = map.beat_to_seconds(group.range.start_beat);
    let duration = map.beat_to_seconds(group.range.end_beat) - start;
    let mut seen = HashSet::new();
    let mut comparisons = Vec::new();
    for index in std::iter::once(feedback.index).chain(feedback.marks.iter().map(|m| m.index)) {
        if !seen.insert(index) {
            continue;
        }
        let take = entry(index)?;
        if index != feedback.index {
            if audio_rate(&dir, take)? != rate {
                return Err("试听版本的采样率不一致，请重新生成。".into());
            }
            comparisons.push(describe(&group, index));
        }
        // The renderer rounds both ends of the excerpt to sample boundaries.
        let seconds = take.seconds.ok_or("试听时长无效。")?;
        if !duration.is_finite() || (duration - seconds).abs() > 1.01 / f64::from(rate) {
            return Err("试听时长与来源拍位不匹配，请重新生成。".into());
        }
    }
    let mut marks = Vec::with_capacity(feedback.marks.len());
    for mark in &feedback.marks {
        let take = entry(mark.index)?;
        if mark.seconds >= take.seconds.ok_or("试听时长无效。")? {
            return Err("试听标记超出了对应版本的音频时长。".into());
        }
        // The preview often starts a bar earlier than the notes being edited.
        let beat = map
            .seconds_to_beat(start + mark.seconds)
            .clamp(group.range.start_beat, group.range.end_beat);
        let bar = group
            .meter
            .as_ref()
            .filter(|m| !m.is_empty())
            .map(|m| super::bar_at(m, beat));
        let edit = group.selection.range;
        marks.push(json!({
            "offset_utf16":mark.offset, "index":mark.index, "name":take.name, "audio_id":take.audio_id,
            "seconds":mark.seconds, "project_beat":beat, "bar":bar,
            "in_selection":beat >= edit.start_beat && beat < edit.end_beat
        }));
    }
    Ok(json!({
        "candidate_id":group.id, "source_revision":group.base.revision, "source_commit":group.base.head_commit,
        "track_id":group.selection.track_id, "clip_id":group.selection.clip_id,
        "clip_start_beat":group.clip_start_beat, "selection_range":group.selection.range,
        "audition_range":group.range, "solo":group.solo,
        "target":describe(&group, feedback.index), "comparisons":comparisons, "marks":marks,
        "hint":"Only target sets the edit direction. Marks refer to the version heard at each UTF-16 offset. Patch starts are clip-relative. Read current notes before editing. Mix overrides are for listening only. Use target.pitch_order for new pitches. Use read_note_candidates for complete patches or if only pitch_order_count is shown."
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use humhum_schema::{ClipId, NoteId, TrackId};

    fn fixture() -> (tempfile::TempDir, CandidateFeedback) {
        let root = tempfile::tempdir().unwrap();
        let dir = super::super::folder(root.path()).unwrap();
        let wav = || {
            let id = Uuid::new_v4();
            let mut writer = hound::WavWriter::create(
                dir.join(format!("{id}.wav")),
                hound::WavSpec {
                    channels: 1,
                    bits_per_sample: 16,
                    sample_rate: 8_000,
                    sample_format: hound::SampleFormat::Int,
                },
            )
            .unwrap();
            // 6–8 @ 120 BPM, 8–10 @ 60 BPM, 10–11 @ 150 BPM = 3.4 s.
            for _ in 0..27_200 {
                writer.write_sample(1000_i16).unwrap();
            }
            writer.finalize().unwrap();
            id
        };
        let id = Uuid::new_v4();
        let track = TrackId::new();
        let note = NoteId::new();
        let group: Set = serde_json::from_value(json!({
            "id":id, "created":1, "shared_mix":true,
            "base":{"session_id":"open","branch":"main","revision":29,"sequence":1,"head_commit":"source"},
            "selection":{"track_id":track,"clip_id":ClipId::new(),"note_ids":[note],"fields":["pitch"],
                "range":{"start_beat":8.0,"end_beat":11.0}},
            "clip_start_beat":8.0, "range":{"start_beat":6.0,"end_beat":11.0}, "solo":false,
            "tempo":[{"beat":0,"bpm":120},{"beat":8,"bpm":60},{"beat":10,"bpm":150}],
            "meter":[{"beat":0,"numerator":4,"denominator":4},{"beat":8,"numerator":3,"denominator":4}],
            "sources":{"internal":"private metadata"}, "votes":[], "adoptions":[],
            "entries":[
                {"name":"reference","audio_id":wav(),"seconds":3.4,"lufs":-18.0,"patches":[],
                    "audition_only":false,"reused":true},
                {"name":"B","audio_id":wav(),"seconds":3.4,"lufs":-17.0,
                    "patches":[{"note_id":note,"pitch":70}],"pitch_order":[note],"audition_only":false,"reused":false,
                    "trial":{"name":"B","pitches":[70],"mix":[{"track_id":track,"gain_delta_db":-4}]}},
                {"name":"failed","error":"private metadata","patches":[],"audition_only":false,"reused":false}
            ]
        })).unwrap();
        super::super::save(&dir, &group).unwrap();
        (
            root,
            CandidateFeedback {
                candidate_id: id,
                index: 1,
                marks: vec![
                    FeedbackMark {
                        index: 0,
                        seconds: 0.5,
                        offset: 0,
                    },
                    FeedbackMark {
                        index: 1,
                        seconds: 3.2,
                        offset: 1,
                    },
                    FeedbackMark {
                        index: 0,
                        seconds: 2.0,
                        offset: 3,
                    },
                    FeedbackMark {
                        index: 1,
                        seconds: 1.0,
                        offset: 3,
                    },
                ],
            },
        )
    }

    #[test]
    fn maps_marks_with_the_original_tempo_and_lead_in_without_switching_target() {
        let (root, feedback) = fixture();
        let value = context(root.path(), "main", "open", &feedback, "好🎶").unwrap();
        assert_eq!(value["target"]["name"], "B");
        assert_eq!(value["target"]["index"], 1);
        assert_eq!(value["target"]["patches"][0]["pitch"], 70);
        assert_eq!(
            value["target"]["patches"][0]["note_id"],
            value["target"]["pitch_order"][0]
        );
        assert_eq!(value["comparisons"].as_array().unwrap().len(), 1);
        let reference = &value["comparisons"][0];
        assert_eq!(reference["temporary_mix"][0]["gain_delta_db"], -4.);
        let marks = &value["marks"];
        assert_eq!(marks[0]["audio_id"], reference["audio_id"]);
        assert_eq!(marks[0]["project_beat"], 7.);
        assert_eq!(marks[0]["in_selection"], false);
        assert_eq!(marks[1]["audio_id"], value["target"]["audio_id"]);
        assert_eq!(marks[1]["project_beat"], 10.5);
        assert_eq!(marks[2]["offset_utf16"], 3);
        assert_eq!(marks[2]["project_beat"], 9.);
        assert_eq!(marks[3]["project_beat"], 8.);
        assert_eq!(marks[3]["bar"], 3);
        assert_eq!(marks[3]["in_selection"], true);
        assert!(!value.to_string().contains("private metadata"));
        assert!(!value.to_string().contains("好🎶"));
    }

    #[test]
    fn rejects_other_instances_branches_failed_takes_and_bad_mark_times() {
        let (root, mut feedback) = fixture();
        assert!(context(root.path(), "alt", "open", &feedback, "abc").is_err());
        assert!(context(root.path(), "main", "reopened", &feedback, "abc").is_err());
        let resolve =
            |input: &CandidateFeedback| context(root.path(), "main", "open", input, "abc");
        for index in [2, 4] {
            feedback.index = index;
            assert!(resolve(&feedback).is_err());
            feedback.index = 1;
            feedback.marks[0].index = index;
            assert!(resolve(&feedback).is_err());
            feedback.marks[0].index = 0;
        }
        for seconds in [3.4, 3.5, -1., f64::NAN, f64::INFINITY] {
            feedback.marks[0].seconds = seconds;
            assert!(resolve(&feedback).is_err());
        }
        feedback.marks.clear();
        assert!(resolve(&feedback).is_ok());
    }

    #[test]
    fn rejects_unusable_audio_and_timing_in_the_saved_group() {
        let (root, feedback) = fixture();
        let dir = super::super::folder(root.path()).unwrap();
        let mut group = super::super::load(&dir, feedback.candidate_id).unwrap();
        let resolve = |group: &Set| {
            super::super::save(&dir, group).unwrap();
            context(root.path(), "main", "open", &feedback, "abc")
        };
        group.meter = None;
        let value = resolve(&group).unwrap();
        assert!(value["marks"][0]["bar"].is_null());
        assert_eq!(value["marks"][0]["project_beat"], 7.);
        group.tempo[1]["bpm"] = json!(0);
        assert!(resolve(&group).is_err());
        group.tempo[1]["bpm"] = json!(60);
        group.entries[0].seconds = Some(15.);
        assert!(resolve(&group).is_err());
        group.entries[0].seconds = Some(3.4);
        group.entries[0].audio_id = Some(Uuid::new_v4());
        assert!(resolve(&group).is_err());
    }

    #[test]
    fn rejects_marks_between_surrogates_out_of_bounds_and_out_of_order() {
        let mark = |offset| FeedbackMark {
            offset,
            index: 0,
            seconds: 0.,
        };
        assert!(validate_marks(&[mark(2)], "好🎶").is_err());
        assert!(validate_marks(&[mark(4)], "好🎶").is_err());
        assert!(validate_marks(&[mark(3), mark(1)], "好🎶").is_err());
        assert!(validate_marks(&vec![mark(0); 65], "").is_err());
        assert!(validate_marks(&vec![mark(0); 64], "").is_ok());
        assert!(
            serde_json::from_value::<CandidateFeedback>(json!({
                "candidate_id":Uuid::new_v4(), "index":0, "marks":[], "name":"untrusted"
            }))
            .is_err()
        );
    }
}
