use super::*;
use humhum_dsp::analyzer::LoudnessMeter;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Selection {
    tracks: Vec<Uuid>,
    start: f64,
    end: Option<f64>,
}
pub(super) fn mix(file: &Path, selection: Selection, stage: Option<usize>) -> Result<Vec<u8>> {
    let Selection { tracks, start, end } = selection;
    if start < 0. || end.is_some_and(|v| v <= start) {
        return Err("试听范围无效".into());
    }
    let mut files = vec![];
    if tracks.is_empty() {
        files.push(file.to_owned());
    } else {
        let dir = safe_file(
            file.parent()
                .ok_or("无效项目")?
                .join(format!("{}-stems", stage.ok_or("旧报告没有分轨音频")?)),
        )?;
        for track in tracks {
            files.push(dir.join(format!("{track}.wav")));
        }
    }
    let mut mix: Vec<f32> = vec![];
    let mut rate = 0;
    for f in files {
        let mut wav = hound::WavReader::open(safe_file(f)?).map_err(err)?;
        let spec = wav.spec();
        if spec.channels != 2 || (rate != 0 && spec.sample_rate != rate) {
            return Err("声道数或采样率不一致".into());
        }
        rate = spec.sample_rate;
        let from = (start * f64::from(rate)).round() as u32;
        let to = end
            .map_or(wav.duration(), |v| (v * f64::from(rate)).round() as u32)
            .min(wav.duration());
        if from >= to {
            return Err("所选小节没有音频".into());
        }
        let count = (to - from) as usize * 2;
        if count > 64 * 1024 * 1024 {
            return Err("试听范围过长，请按小节截取".into());
        }
        wav.seek(from).map_err(err)?;
        if mix.is_empty() {
            mix.resize(count, 0.);
        }
        if count != mix.len() {
            return Err("分轨时长不一致".into());
        }
        match spec.sample_format {
            hound::SampleFormat::Float => {
                for (v, s) in mix.iter_mut().zip(wav.samples::<f32>()) {
                    *v += s.map_err(err)?
                }
            }
            hound::SampleFormat::Int => {
                for (v, s) in mix.iter_mut().zip(wav.samples::<i32>()) {
                    *v += s.map_err(err)? as f32 / 2f32.powi(i32::from(spec.bits_per_sample) - 1)
                }
            }
        }
    }
    let peak = mix.iter().map(|x| x.abs()).fold(1f32, f32::max);
    let mut out = std::io::Cursor::new(Vec::with_capacity(mix.len() * 4 + 64));
    let mut meter = LoudnessMeter::new(rate as f32);
    let mut writer = hound::WavWriter::new(
        &mut out,
        hound::WavSpec {
            channels: 2,
            sample_rate: rate,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        },
    )
    .map_err(err)?;
    let mut left = [0.; 1024];
    let mut right = left;
    for chunk in mix.chunks(2048) {
        for (i, s) in chunk.as_chunks::<2>().0.iter().enumerate() {
            if !s[0].is_finite() || !s[1].is_finite() {
                return Err("音频中有非法采样值".into());
            }
            left[i] = s[0] / peak;
            right[i] = s[1] / peak;
            writer.write_sample(left[i]).map_err(err)?;
            writer.write_sample(right[i]).map_err(err)?;
        }
        meter.process_loudness(&left[..chunk.len() / 2], &right[..chunk.len() / 2]);
    }
    writer.finalize().map_err(err)?;
    let mut bytes = meter.integrated_lufs().to_le_bytes().to_vec();
    bytes.extend(out.into_inner());
    Ok(bytes)
}
