use super::{Asset, ScratchRender};
use humhum_api::HumhumClient;
use humhum_schema::{
    BeatRange, ClipContent, Command, ProjectState, SoundSource, TimeSignaturePoint,
    agent::AgentRenderArgs, edits::EditTool,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};
use uuid::Uuid;

pub(in crate::agent) fn bar_range(
    meter: &[TimeSignaturePoint],
    [first, last]: [u32; 2],
) -> Result<BeatRange, String> {
    if first == 0 || last < first {
        return Err("小节从 1 开始，结束小节包含在内。".into());
    }
    let boundary = |mut bars: u32| {
        let mut beat = 0.0;
        let mut width = 4.0;
        for point in meter {
            let count = ((point.beat - beat) / width - 1e-9).ceil() as u32;
            if bars < count {
                break;
            }
            bars -= count;
            beat = point.beat;
            width = 4.0 * f64::from(point.numerator) / f64::from(point.denominator);
        }
        beat + f64::from(bars) * width
    };
    Ok(BeatRange {
        start_beat: boundary(first - 1),
        end_beat: boundary(last),
    })
}

pub(super) fn check_score(state: &ProjectState, range: Option<BeatRange>) -> Value {
    let mut notes = 0;
    let mut issues = Vec::new();
    for t in &state.tracks {
        for clip in &t.clips {
            if clip.muted
                || range.is_some_and(|r| {
                    r.start_beat >= clip.start_beat + clip.duration_beats
                        || r.end_beat <= clip.start_beat
                })
            {
                continue;
            }
            let ClipContent::Symbolic(content) = &clip.content else {
                continue;
            };
            let mut seen = HashSet::new();
            let mut duplicate = 0;
            let mut overflow = 0;
            let mut count = 0;
            for n in &content.notes {
                let start = clip.start_beat + n.start_beat;
                if range.is_some_and(|r| {
                    start >= r.end_beat || start + n.duration_beats <= r.start_beat
                }) {
                    continue;
                }
                count += 1;
                if !seen.insert((n.channel, n.pitch, n.start_beat.to_bits())) {
                    duplicate += 1;
                }
                if n.start_beat + n.duration_beats > clip.duration_beats + 1e-7 {
                    overflow += 1;
                }
            }
            notes += count;
            let no_source = count > 0 && matches!(t.source, SoundSource::None);
            if duplicate > 0 || overflow > 0 || no_source {
                issues.push(json!({"track_id":t.id,"clip_id":clip.id,"same_pitch_onsets":duplicate,"past_clip_end":overflow,"no_source":no_source}));
            }
        }
    }
    json!({"notes":notes, "flagged_clips":issues.len(), "issues":issues})
}

async fn digest(path: PathBuf) -> Result<String, String> {
    tokio::task::spawn_blocking(move || {
        let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let mut hash = Sha256::new();
        std::io::copy(&mut file, &mut hash).map_err(|e| e.to_string())?;
        Ok(format!("{:x}", hash.finalize()))
    })
    .await
    .map_err(|e| e.to_string())?
}

pub(super) async fn compare(
    client: &mut HumhumClient,
    storage: &Path,
    args: &AgentRenderArgs,
    range: BeatRange,
    version: humhum_api::pb::ProjectVersion,
) -> Result<Value, String> {
    if !args.stem_track_ids.is_empty() {
        return Err("对比试听只渲染总线，请单独抓取分轨。".into());
    }
    let mut plans = vec![("baseline", None)];
    if args.repeat {
        plans.push(("repeat", None));
    }
    for variant in &args.variants {
        if variant.steps.iter().any(|step| {
            !matches!(
                step.tool,
                EditTool::UpdateMixer
                    | EditTool::EditSend
                    | EditTool::UpdateEffect
                    | EditTool::EditComposition
                    | EditTool::EditChords
                    | EditTool::EditArrangement
                    | EditTool::PatchNotes
                    | EditTool::WriteNotes
                    | EditTool::DeleteNotes
                    | EditTool::ReplaceNotes
                    | EditTool::EditMidiEvents
                    | EditTool::SetExpressionCurve
                    | EditTool::SetAutomationLane
            )
        }) {
            return Err("临时对比支持乐句、和弦、编排、混音、发送、效果参数、自动化、音符、表情及 MIDI 事件。其他编辑请用 apply_project_edits 的 audition_range。".into());
        }
        let (planned, base) = client
            .plan_edits(&variant.steps)
            .await
            .map_err(|e| format!("{}: {e}", variant.summary))?;
        if base != version {
            return Err("工程版本已变化，请重新对比。".into());
        }
        plans.push((
            &variant.summary,
            Some(Command::Batch {
                commands: planned.commands,
            }),
        ));
    }
    let mut pending = Vec::new();
    let mut entries = Vec::new();
    let mut rows = Vec::new();
    let mut details = Vec::new();
    let mut base_metrics = None;
    let mut measurements: Vec<crate::agent::perception::audio::Levels> = vec![];
    let mut rows_incomplete = false;
    let mut wav_hashes = Vec::new();
    for (index, (name, command)) in plans.into_iter().enumerate() {
        let tmp = ScratchRender::new(storage).await?;
        let path = tmp.path().join("audio.wav");
        let reply = client
            .render_proposal_excerpt(
                version.clone(),
                command.as_ref(),
                range,
                path.to_str().ok_or("无法表示试听路径")?,
            )
            .await
            .map_err(|e| format!("{name}: {e}"))?;
        let m = &reply.telemetry;
        let (lufs, peak) = *base_metrics.get_or_insert((m.integrated_lufs, m.true_peak_dbtp));
        let id = Uuid::new_v4();
        let digest = digest(path).await?;
        rows.push(json!({"name":name,"id":id,"integrated_lufs":m.integrated_lufs,"true_peak_dbtp":m.true_peak_dbtp,
            "delta_lu":m.integrated_lufs-lufs,"delta_dbtp":m.true_peak_dbtp-peak,
            "same_wav":wav_hashes.first().map(|first|first==&digest),"skipped_plugins":m.skipped_plugins.len()}));
        let levels = crate::agent::perception::audio::Levels::new(
            m.integrated_lufs,
            m.true_peak_dbtp,
            &m.spectrum_bands,
        );
        if let Some(base) = measurements.first() {
            let difference = levels.relative(
                base,
                if args.repeat {
                    measurements.get(1)
                } else {
                    None
                },
            );
            if let Some(row) = rows.last_mut() {
                if let Some(variant) = index
                    .checked_sub(1 + usize::from(args.repeat))
                    .and_then(|i| args.variants.get(i))
                {
                    let incomplete = rows_incomplete || !m.skipped_plugins.is_empty();
                    row["diagnosis"] =
                        evidence(&difference, variant.steps.len(), args.repeat, incomplete);
                }
                row["difference"] = difference
            }
        }
        if index <= usize::from(args.repeat) {
            rows_incomplete |= !m.skipped_plugins.is_empty();
        }
        measurements.push(levels);
        wav_hashes.push(digest);
        details.push(reply.telemetry);
        entries.push((
            id,
            Asset {
                name: name.to_owned(),
                directory: tmp.id()?,
                track_id: None,
            },
        ));
        pending.push(tmp);
    }
    super::publish(storage, entries).await?;
    for tmp in &mut pending {
        tmp.retained = true;
    }
    Ok(
        json!({"version":version,"range":range,"comparisons":rows,"wav_sha256":wav_hashes,
        "telemetry":details.remove(0),"other_telemetry":details}),
    )
}

fn evidence(d: &Value, steps: usize, repeat: bool, incomplete: bool) -> Value {
    let changed = d["matched_bands"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|b| b["status"] == "measured")
        .map(|b| &b["hz"])
        .collect::<Vec<_>>();
    let outcome = if incomplete {
        "incomplete_render"
    } else if !repeat {
        "repeat_needed"
    } else if d["raw_delta_lu"].is_null() {
        "insufficient_signal"
    } else if d["level_within_repeat"] == false || !changed.is_empty() {
        "exceeds_repeat"
    } else {
        "no_resolved_level_or_band_change"
    };
    json!({"status":outcome,"steps":steps,"changed_bands_hz":changed,
        "scope":"Applies to the complete intervention and this excerpt only. Vary one parameter at a time to isolate causes. A single repeat is not a significance test."})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn intervention_evidence_requires_repeat_and_complete_signal() {
        let d = json!({"raw_delta_lu":0.05,"level_within_repeat":true,"matched_bands":[{"hz":[20,80],"status":"measured"}]});
        assert_eq!(evidence(&d, 2, false, false)["status"], "repeat_needed");
        assert_eq!(evidence(&d, 2, true, true)["status"], "incomplete_render");
        assert_eq!(evidence(&d, 2, true, false)["status"], "exceeds_repeat");
        assert_eq!(
            evidence(&json!({}), 1, true, false)["status"],
            "insufficient_signal"
        );
    }
    #[test]
    fn inclusive_bars_follow_meter_changes() {
        let signatures = [
            TimeSignaturePoint {
                beat: 0.,
                numerator: 3,
                denominator: 4,
            },
            TimeSignaturePoint {
                beat: 6.,
                numerator: 6,
                denominator: 8,
            },
            TimeSignaturePoint {
                beat: 12.,
                numerator: 5,
                denominator: 4,
            },
        ];
        let range = bar_range(&signatures, [2, 5]).unwrap();
        assert_eq!((range.start_beat, range.end_beat), (3., 17.));
        assert!(bar_range(&signatures, [0, 1]).is_err());
    }
}
