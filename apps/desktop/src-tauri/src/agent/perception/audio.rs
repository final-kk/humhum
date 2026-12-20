use crate::agent::listen::EncodedSample;
use humhum_dsp::{LoudnessMeter, SpectrumAnalyzer};
use humhum_schema::telemetry::SpectrumBand;
use serde_json::{Value, json};
use std::io::Cursor;

const EDGES: [f32; 8] = [20., 80., 200., 500., 2000., 5000., 10000., 20000.];
#[derive(Clone)]
pub(in crate::agent) struct Levels {
    lu: f32,
    tp: f32,
    bands: [f32; 7],
}

impl Levels {
    pub(in crate::agent) fn new(lu: f32, tp: f32, spectrum: &[SpectrumBand]) -> Self {
        let bands = std::array::from_fn(|i| {
            let mut energy = 0.;
            let mut n = 0;
            for b in spectrum
                .iter()
                .filter(|b| b.center_hz >= EDGES[i] && b.center_hz < EDGES[i + 1])
            {
                n += 1;
                energy += 10f32.powf(b.magnitude_db * 0.1);
            }
            10. * (energy / n.max(1) as f32).max(1e-12).log10()
        });
        Self { lu, tp, bands }
    }
    pub(in crate::agent) fn relative(&self, base: &Self, repeat: Option<&Self>) -> Value {
        let delta = self.lu - base.lu;
        let peak = self.tp - base.tp;
        let audible = self.lu > -69.9 && base.lu > -69.9;
        let strong = |x: &Self, i: usize| {
            x.bands[i] > -72. && x.bands[i] > x.bands.iter().copied().fold(-120., f32::max) - 45.
        };
        let bands=(0..7).map(|i|{
            let enough=audible&&strong(base,i)&&strong(self,i)&&repeat.is_none_or(|r|strong(r,i));
            let change=self.bands[i]-base.bands[i]-delta;
            let floor=repeat.map(|r|(r.bands[i]-base.bands[i]-(r.lu-base.lu)).abs());
            let status=if !enough{"insufficient"}else if floor.is_some_and(|f|change.abs()<=f+0.1){"within_repeat_variation"}else if change.abs()<=0.1{"unchanged"}else{"measured"};
            json!({"hz":[EDGES[i],EDGES[i+1]],"matched_db":enough.then_some(change),"repeat_db":floor,"status":status})
        }).collect::<Vec<_>>();
        json!({"raw_delta_lu":audible.then_some(delta),"raw_delta_dbtp":peak,"level_within_repeat":repeat.map(|r|delta.abs()<=(r.lu-base.lu).abs()+0.1),
            "matched_bands":bands})
    }
}
fn measure(bytes: &[u8]) -> Result<(Levels, Value), String> {
    let mut reader = hound::WavReader::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let spec = reader.spec();
    let rate = spec.sample_rate;
    let frames = reader.duration();
    let mut loud = LoudnessMeter::new(rate as f32);
    let mut spectrum = SpectrumAnalyzer::new(rate as f32);
    let mut samples = reader.samples::<i16>();
    let mut left = vec![0.; (rate / 100) as usize];
    let mut right = left.clone();
    let mut envelope = vec![];
    loop {
        let mut n = 0;
        let mut peak = 0f32;
        while n < left.len() {
            let Some(s) = samples.next() else { break };
            left[n] = f32::from(s.map_err(|e| e.to_string())?) / 32768.;
            right[n] = if spec.channels == 1 {
                left[n]
            } else {
                f32::from(
                    samples
                        .next()
                        .ok_or("truncated stereo")?
                        .map_err(|e| e.to_string())?,
                ) / 32768.
            };
            peak = peak.max(left[n].abs()).max(right[n].abs());
            n += 1;
        }
        if n == 0 {
            break;
        }
        loud.process(&left[..n], &right[..n]);
        spectrum.process(&left[..n], &right[..n]);
        envelope.push(20. * peak.max(1e-6).log10());
    }
    let levels = Levels::new(
        loud.integrated_lufs(),
        loud.true_peak_dbtp(),
        &spectrum.to_spectrum_bands(),
    );
    let threshold = (loud.peak_dbfs() - 40.).max(-65.);
    let first = envelope.iter().position(|x| *x > threshold);
    let last = envelope.iter().rposition(|x| *x > threshold);
    let mut peaks: Vec<_> = envelope
        .iter()
        .filter(|x| **x > threshold)
        .copied()
        .collect();
    peaks.sort_by(f32::total_cmp);
    let transients = envelope
        .windows(2)
        .enumerate()
        .filter(|(_, w)| w[1] > threshold && w[1] - w[0] > 10.)
        .take(64)
        .map(|(i, _)| (i + 1) * 10)
        .collect::<Vec<_>>();
    let profile = json!({"seconds":f64::from(frames)/f64::from(rate),"integrated_lufs":levels.lu,"true_peak_dbtp":levels.tp,
        "first_signal_ms":first.map(|i|i*10),"last_signal_ms":last.map(|i|(i+1)*10),"threshold_dbfs":threshold,
        "attack_candidates_ms":transients,"active_peak_p90_p10_db":(!peaks.is_empty()).then(||peaks[peaks.len()*9/10]-peaks[peaks.len()/10])});
    Ok((levels, profile))
}
pub(in crate::agent) fn compare(encoded: Vec<EncodedSample>, repeat: bool) -> Result<Value, String> {
    let mut entries = vec![];
    let mut meters: Vec<Levels> = vec![];
    let mut duration = None;
    for sample in encoded {
        let (levels, mut row) = measure(&sample.wav)?;
        let seconds = row["seconds"].as_f64().ok_or("invalid duration")?;
        if (seconds - *duration.get_or_insert(seconds)).abs() > 0.001 {
            return Err("对比必须使用相同时长的音频，请指定各自的起止秒数。".into());
        }
        if let Some(base) = meters.first() {
            row["difference"] = levels.relative(base, if repeat { meters.get(1) } else { None });
        }
        for k in ["id", "index", "start", "end", "range"] {
            row[k] = sample.metadata[k].clone()
        }
        entries.push(row);
        meters.push(levels);
    }
    Ok(
        json!({"measurements":entries,"alignment":"Window starts, no waveform shift. 10 ms peak envelope. Decoded listening PCM, matched spectrum excludes weak bands. Overlap alone is not evidence of masking."}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn signal(scale: f32, mid: f32) -> Levels {
        let mut out = Cursor::new(Vec::new());
        let mut w = hound::WavWriter::new(
            &mut out,
            hound::WavSpec {
                channels: 1,
                sample_rate: 48000,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )
        .unwrap();
        for i in 0..96000 {
            let t = i as f32 / 48000. * std::f32::consts::TAU;
            w.write_sample(
                (scale * 5000. * ((t * 110.).sin() + mid * (t * 900.).sin() + (t * 3100.).sin()))
                    as i16,
            )
            .unwrap();
        }
        w.finalize().unwrap();
        measure(out.get_ref()).unwrap().0
    }
    #[test]
    fn matched_spectra_separate_gain_mid_boost_and_floor() {
        let a = signal(1., 1.);
        assert_eq!(
            a.relative(&a, None)["matched_bands"][3]["status"],
            "unchanged"
        );
        let half = signal(0.5, 1.).relative(&a, None);
        assert!((half["raw_delta_lu"].as_f64().unwrap() + 6.02).abs() < 0.05);
        assert!(
            half["matched_bands"][3]["matched_db"]
                .as_f64()
                .unwrap()
                .abs()
                < 0.05
        );
        let b = signal(1., 2.);
        let diff = b.relative(&a, None);
        assert!(diff["matched_bands"][3]["matched_db"].as_f64().unwrap() > 1.);
        assert_eq!(
            b.relative(&a, Some(&b))["matched_bands"][3]["status"],
            "within_repeat_variation"
        );
        assert_eq!(diff["matched_bands"][6]["status"], "insufficient");
        assert_eq!(
            signal(0., 0.).relative(&a, None)["matched_bands"][3]["status"],
            "insufficient"
        );
    }
}
