pub(super) mod audio;
use super::{AppHandle, Arc, DesktopState, State, ensure_client, local, render_audio::bar_range};
use humhum_api::HumhumClient;
use humhum_schema::{
    BeatRange, ClipContent, ProjectState, ProjectVersion, agent::AnalyzeMusicArgs,
};
use serde_json::{Value, json};
use std::path::Path;
use uuid::Uuid;

#[derive(Clone, Copy)]
struct Note {
    at: f64,
    end: f64,
    p: u8,
}

fn contour(notes: &[Note]) -> Vec<i16> {
    notes
        .windows(2)
        .map(|w| i16::from(w[1].p) - i16::from(w[0].p))
        .collect()
}

fn motifs(bars: &[Vec<Note>], first: u32) -> Vec<Value> {
    let mut out = vec![];
    for i in 0..bars.len() {
        for j in i + 1..bars.len() {
            let mut length = 0;
            let mut total = 0;
            let mut delta = None;
            for k in 0..(j - i).min(bars.len() - j) {
                let (a, b) = (&bars[i + k], &bars[j + k]);
                if a.len() != b.len() || a.is_empty() && length == 0 {
                    break;
                }
                if !a.iter().zip(b).all(|(x, y)| {
                    let offset = i16::from(y.p) - i16::from(x.p);
                    (x.at - y.at).abs() < 1e-4
                        && ((x.end - x.at) - (y.end - y.at)).abs() < 1e-4
                        && offset == *delta.get_or_insert(offset)
                }) {
                    break;
                }
                total += a.len();
                length += 1;
            }
            if total >= 3 {
                out.push(json!({"from_bar":first+i as u32,"returns_at":first+j as u32,"bars":length,"semitones":delta,"notes":total}));
            }
        }
    }
    out.sort_by_key(|r| std::cmp::Reverse(r["notes"].as_u64()));
    out.truncate(8);
    out
}
fn score(state: &ProjectState, args: &AnalyzeMusicArgs, ranges: &[BeatRange]) -> Value {
    let resolved = humhum_music::diff::editable(state);
    let state = resolved.as_ref();
    let mut tracks = vec![];
    let mut rhythms = vec![];
    for t in &state.tracks {
        if !args.tracks.is_empty() && !args.tracks.contains(&t.id) {
            continue;
        }
        let mut notes = vec![];
        let mut lyrics = vec![];
        for c in &t.clips {
            if c.muted {
                continue;
            }
            let ClipContent::Symbolic(s) = &c.content else {
                continue;
            };
            for n in &s.notes {
                let at = c.start_beat + n.start_beat;
                notes.push(Note {
                    at,
                    end: at + n.duration_beats,
                    p: n.pitch,
                });
            }
            if let Some(v) = &s.vocal {
                for w in &v.syllables {
                    if let Some(n) = s.notes.iter().find(|n| w.note_ids.first() == Some(&n.id)) {
                        let at = c.start_beat + n.start_beat;
                        if ranges.iter().any(|r| r.start_beat <= at && at < r.end_beat) {
                            lyrics.push(json!({"word":w.text,"beat":at,"phoneme_boundaries_ms":w.phonemes.iter().map(|p|p.start_ms).collect::<Vec<_>>()}))
                        }
                    }
                }
            }
        }
        if notes.is_empty() {
            continue;
        }
        notes.sort_by(|a, b| a.at.total_cmp(&b.at).then(a.p.cmp(&b.p)));
        let mut bars = vec![];
        let mut onsets = vec![];
        let mut patterns = vec![];
        for (i, r) in ranges.iter().enumerate() {
            let a = r.start_beat;
            let b = r.end_beat;
            let mut at = a;
            let mut gaps = vec![];
            let mut rest = 0.;
            let mut hits = vec![];
            let mut lo = 127;
            let mut hi = 0;
            for n in notes.iter().filter(|n| n.at < b && n.end > a) {
                lo = lo.min(n.p);
                hi = hi.max(n.p);
                if n.at > at {
                    gaps.push([at - a, n.at - a]);
                    rest += n.at - at;
                }
                at = at.max(n.end.min(b));
                if n.at >= a {
                    hits.push(Note {
                        at: n.at - a,
                        end: n.end - a,
                        p: n.p,
                    });
                    onsets.push((n.at * 960.).round() as i64);
                }
            }
            if at < b {
                gaps.push([at - a, b - a]);
                rest += b - at;
            }
            bars.push(json!({"bar":args.bars[0]+i as u32,"onsets":hits.len(),"occupancy":1.-rest/(b-a),"rests":gaps,
                "pitch_range":(hi>=lo).then_some([lo,hi]),"intervals":contour(&hits)}));
            patterns.push(hits);
        }
        onsets.dedup();
        rhythms.push((t.id, onsets));
        tracks.push(json!({"id":t.id,"name":t.name,"muted":t.mixer.mute,"bars":bars,"motifs":motifs(&patterns,args.bars[0]),"syllables":lyrics}));
    }
    let mut overlap = vec![];
    for (i, (a, left)) in rhythms.iter().enumerate() {
        for (b, right) in rhythms.iter().skip(i + 1) {
            let common = left
                .iter()
                .filter(|x| right.binary_search(x).is_ok())
                .count();
            if common > 0 {
                overlap.push(
                    json!({"a":a,"b":b,"shared_onsets":common,"distinct":[left.len(),right.len()]}),
                )
            }
        }
    }
    let active = |at: f64, len: f64| {
        ranges
            .iter()
            .any(|r| at < r.end_beat && at + len > r.start_beat)
    };
    let harmony = state
        .global
        .chord_track
        .iter()
        .filter(|c| active(c.start_beat, c.duration_beats))
        .collect::<Vec<_>>();
    let sections = state
        .global
        .sections
        .iter()
        .filter(|c| active(c.start_beat, c.duration_beats))
        .collect::<Vec<_>>();
    json!({"tracks":tracks,"rhythm":overlap,"sections":sections,"chords":harmony,"basis":"Resolved pitches including constraint-generated notes before plugins and mix, relative rests in beats, onset coincidence at 1/960 beat. Phoneme boundaries are authored offsets only. No listening judgement."})
}
pub(super) async fn analyze(
    client: &mut HumhumClient,
    root: &Path,
    version: ProjectVersion,
    args: AnalyzeMusicArgs,
) -> Result<Value, String> {
    let [first, last] = args.bars;
    if first == 0 || last < first || last - first >= 64 {
        return Err("选择 1 至 64 个连续小节。".into());
    }
    let snap = client
        .get_project_state()
        .await
        .map_err(|e| e.to_string())?;
    if snap.project_version != Some(version.clone().into()) {
        return Err("工程已变化，请刷新。".into());
    }
    let meter = &snap.state.global.time_signatures;
    let ranges = (first..=last)
        .map(|bar| bar_range(meter, [bar, bar]))
        .collect::<Result<Vec<_>, _>>()?;
    let mut result = score(&snap.state, &args, &ranges);
    result["version"] = json!(version);
    result["ranges"] = json!(ranges);
    if args.measure {
        let range = bar_range(meter, args.bars)?;
        let id = Uuid::new_v4();
        let path = super::precision::folder(root)?.join(format!("{id}.wav"));
        let measured = client
            .clone()
            .with_measurements(ranges, true)
            .render_scratch(Some(range), path.to_str(), None, &[])
            .await
            .map_err(|e| e.to_string())?;
        if measured.version != snap.project_version {
            return Err("工程已改变，请重新测量。".into());
        }
        let mut checks = vec![];
        let m = &measured.telemetry;
        for t in &snap.state.tracks {
            if !args.tracks.is_empty() && !args.tracks.contains(&t.id) {
                continue;
            }
            let level = m.track_metrics.iter().find(|l| l.track_id == t.id);
            let events = result["tracks"]
                .as_array()
                .and_then(|a| a.iter().find(|row| row["id"] == json!(t.id)))
                .and_then(|row| row["bars"].as_array())
                .is_some_and(|bars| {
                    bars.iter()
                        .any(|b| b["occupancy"].as_f64().unwrap_or_default() > 0.)
                });
            let issue = if t.mixer.mute {
                Some(("muted", "Audition only a mute toggle on this track."))
            } else if events && matches!(t.source, humhum_schema::SoundSource::None) {
                Some((
                    "notes_without_instrument",
                    "Check MIDI routing, source assignment and vocal synthesis before changing notes.",
                ))
            } else if level.is_none() {
                Some((
                    "unmeasured",
                    "Capture this stem. Missing telemetry does not mean silence.",
                ))
            } else if events && level.is_some_and(|l| l.peak_dbfs <= -90.) {
                Some((
                    "notes_below_minus_90_dbfs",
                    "Probe this register and velocity, then compare the dry stem to the processed stem.",
                ))
            } else {
                None
            };
            if let Some((evidence, test)) = issue {
                checks.push(json!({"track_id":t.id,"evidence":evidence,"test":test}))
            }
        }
        for pair in m
            .masking_hotspots
            .iter()
            .filter(|h| {
                args.tracks.is_empty()
                    || args.tracks.contains(&h.track_a_id)
                    || args.tracks.contains(&h.track_b_id)
            })
            .take(3)
        {
            checks.push(json!({"evidence":"spectral_overlap","tracks":[pair.track_a_id,pair.track_b_id],"hz":[pair.freq_low_hz,pair.freq_high_hz],
                "test":"Render repeat + one mute at a time on this range. Compare matched bands and listen before attributing masking."}))
        }
        result["diagnosis"] =
            json!({"checks":checks,"incomplete_render":!m.skipped_plugins.is_empty()});
        result["audio_id"] = json!(id);
        result["measured"] = json!(measured.analysis.windows);
        result["skipped_plugins"] = json!(measured.telemetry.skipped_plugins);
        result["masking"] = json!(measured.telemetry.masking_hotspots);
        result["track_levels"] = json!(measured.telemetry.track_metrics);
    }
    Ok(result)
}

#[tauri::command]
pub(crate) async fn agent_analyze_music(
    app: AppHandle,
    desktop: State<'_, Arc<DesktopState>>,
    version: ProjectVersion,
    args: AnalyzeMusicArgs,
) -> Result<Value, String> {
    let root = local::project_storage(&app, Some(&version.session_id)).await?;
    analyze(&mut ensure_client(&desktop).await?, &root, version, args).await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn four_bars_return_transposed() {
        let bars: Vec<_> = (0..8)
            .map(|i| {
                vec![Note {
                    at: 0.,
                    end: 1.,
                    p: 60 + i % 4 + i / 4 * 3,
                }]
            })
            .collect();
        let r = motifs(&bars, 33);
        assert_eq!(r[0]["bars"], 4);
        assert_eq!(r[0]["returns_at"], 37);
        assert_eq!(r[0]["semitones"], 3);
    }
}
