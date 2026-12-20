use humhum_schema::creation::HummedNote;
use ort::{session::Session, value::Tensor};
use std::path::Path;

pub const RATE: usize = 22050;
const WINDOW: usize = 43844;
const OVERLAP: usize = 30;
const HOP: usize = 256;
const STRIDE: usize = WINDOW - OVERLAP * HOP;
const FRAMES: usize = 172;
const KEYS: usize = 88;
const MODEL: &[u8] = include_bytes!("../models/basic-pitch/nmp.onnx");

struct Frame {
    pitch: u8,
    probability: f32,
    onset: f32,
    rms: f32,
}

pub fn transcribe(
    pcm: &[f32],
    library: &Path,
    cancelled: impl Fn() -> bool,
) -> Result<Vec<HummedNote>, String> {
    if pcm.is_empty() || pcm.len() > RATE * 120 || pcm.iter().any(|v| !v.is_finite()) {
        return Err("请选择两分钟以内的一段录音".into());
    }
    let err = |e: ort::Error| e.to_string();
    let env = crate::inference_environment(library)?;
    let mut session = Session::builder(&env)
        .map_err(err)?
        .with_intra_threads(2)
        .map_err(|e| e.to_string())?
        .with_inter_threads(1)
        .map_err(|e| e.to_string())?
        .commit_from_memory(MODEL)
        .map_err(err)?;
    let mut frames = Vec::new();
    for start in (0..pcm.len()).step_by(STRIDE) {
        if cancelled() {
            return Err("已取消转写".into());
        }
        let mut input = vec![0.; WINDOW];
        let pad = (OVERLAP / 2 * HOP).saturating_sub(start);
        let begin = start.saturating_sub(OVERLAP / 2 * HOP);
        let len = (WINDOW - pad).min(pcm.len() - begin);
        input[pad..pad + len].copy_from_slice(&pcm[begin..begin + len]);
        let tensor = Tensor::from_array(([1, WINDOW, 1], input)).map_err(err)?;
        let outputs = session.run(ort::inputs![tensor]).map_err(err)?;
        let (_, notes) = outputs["StatefulPartitionedCall:1"]
            .try_extract_tensor::<f32>()
            .map_err(err)?;
        let (_, onsets) = outputs["StatefulPartitionedCall:2"]
            .try_extract_tensor::<f32>()
            .map_err(err)?;
        if notes.len() != FRAMES * KEYS || onsets.len() != notes.len() {
            return Err("转写模型输出维度不匹配".into());
        }
        for i in OVERLAP / 2..FRAMES - OVERLAP / 2 {
            let pos = start + (i - OVERLAP / 2) * STRIDE / (FRAMES - OVERLAP);
            if pos >= pcm.len() {
                break;
            }
            let samples = &pcm[pos..(pos + HOP).min(pcm.len())];
            let rms = (samples.iter().map(|v| v * v).sum::<f32>() / samples.len() as f32).sqrt();
            let row = &notes[i * KEYS..(i + 1) * KEYS];
            // Restrict the decoder to a single human singing voice. A harmonic can otherwise win a frame at an onset.
            let (key, &probability) = row
                .iter()
                .enumerate()
                .filter(|(k, _)| (14..=69).contains(k))
                .max_by(|(_, a), (_, b)| a.total_cmp(b))
                .ok_or("缺少音高输出")?;
            frames.push(Frame {
                pitch: 21 + key as u8,
                probability,
                onset: onsets[i * KEYS + key],
                rms,
            });
        }
    }
    Ok(decode(&frames, pcm.len()))
}

fn decode(frames: &[Frame], samples: usize) -> Vec<HummedNote> {
    let seconds = STRIDE as f64 / ((FRAMES - OVERLAP) * RATE) as f64;
    let peak = frames.iter().map(|f| f.rms).fold(0., f32::max);
    let voiced: Vec<u8> = frames
        .iter()
        .map(|f| {
            if f.probability >= 0.22 && f.rms >= (peak * 0.018).max(0.001) {
                f.pitch
            } else {
                0
            }
        })
        .collect();
    // Median smoothing rejects isolated octave flips without erasing a new attack on the same pitch.
    let mut pitches: Vec<u8> = (0..voiced.len())
        .map(|i| {
            let mut window = [
                voiced[i.saturating_sub(2)],
                voiced[i.saturating_sub(1)],
                voiced[i],
                voiced[(i + 1).min(voiced.len() - 1)],
                voiced[(i + 2).min(voiced.len() - 1)],
            ];
            window.sort_unstable();
            window[2]
        })
        .collect();
    // A singer often approaches or leaves a sustained pitch through an adjacent semitone.
    // Preserve a short articulated note when the onset head detects an attack.
    let mut first = 0;
    while first < pitches.len() {
        let key = pitches[first];
        let mut end = first + 1;
        while end < pitches.len() && pitches[end] == key {
            end += 1;
        }
        if key != 0 && end - first <= 13 && frames[first..end].iter().take(4).all(|f| f.onset < 0.5)
        {
            let previous = first.checked_sub(1).map(|i| pitches[i]);
            let next = pitches.get(end).copied();
            let longer = |a: u8| a != 0 && a.abs_diff(key) == 1;
            let before = previous.filter(|&a| longer(a)).map_or(0, |a| {
                pitches[..first]
                    .iter()
                    .rev()
                    .take_while(|&&v| v == a)
                    .take(24)
                    .count()
            });
            let after = next.filter(|&a| longer(a)).map_or(0, |a| {
                pitches[end..]
                    .iter()
                    .take_while(|&&v| v == a)
                    .take(24)
                    .count()
            });
            if before.max(after) >= end - first + 4 {
                let target = if before > after { previous } else { next };
                if let Some(target) = target {
                    pitches[first..end].fill(target);
                }
            }
        }
        first = end;
    }
    let mut notes = vec![];
    let mut start = 0;
    for i in 1..=frames.len() {
        let reattack = i + 1 < frames.len()
            && i - start >= 7
            && frames[i].onset > 0.55
            && frames[i].onset > frames[i - 1].onset
            && frames[i].onset >= frames[i + 1].onset
            && frames[i - 4..i - 1]
                .iter()
                .all(|f| f.onset < frames[i].onset - 0.16);
        if i < frames.len() && pitches[i] == pitches[start] && !reattack {
            continue;
        }
        if pitches[start] > 0 && i - start >= 4 {
            let run = &frames[start..i];
            let confidence = run.iter().map(|f| f.probability).sum::<f32>() / run.len() as f32;
            let rms = run.iter().map(|f| f.rms).sum::<f32>() / run.len() as f32;
            notes.push(HummedNote {
                pitch: pitches[start],
                start_sec: start as f64 * seconds,
                end_sec: (i as f64 * seconds).min(samples as f64 / RATE as f64),
                confidence,
                velocity: (0.35 + 0.65 * (rms / peak.max(1e-6)).sqrt()).clamp(0.05, 1.),
            });
        }
        start = i;
    }
    notes
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn brief_semitone_slide_and_vibrato_merge_but_an_articulated_neighbor_survives() {
        let input:Vec<_>=[(59,9,false),(60,25,false),(61,7,false),(60,23,false),(61,10,true),(60,30,false)]
            .into_iter().flat_map(|(pitch,length,attack)|(0..length).map(move|i|
                Frame{pitch,probability:0.8,onset:if i==1 && attack{0.85}else{0.15},rms:0.4})).collect();
        let notes=decode(&input,input.len()*HOP);
        assert_eq!(notes.iter().map(|n|n.pitch).collect::<Vec<_>>(),[60,61,60]);
        assert_eq!(notes[0].start_sec,0.);
    }
}
