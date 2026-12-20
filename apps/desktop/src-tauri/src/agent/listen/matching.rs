use hound::{WavReader, WavWriter};
use humhum_dsp::LoudnessMeter;
use std::io::Cursor;

pub(super) fn level(wav: &[u8]) -> Result<f32, String> {
    let mut r = WavReader::new(Cursor::new(wav)).map_err(|e| e.to_string())?;
    let spec = r.spec();
    let mut meter = LoudnessMeter::new(spec.sample_rate as f32);
    let mut pcm = r.samples::<i16>();
    let mut l = [0f32; 512];
    let mut right = l;
    loop {
        let mut n = 0;
        while n < l.len() {
            let Some(v) = pcm.next() else { break };
            l[n] = f32::from(v.map_err(|e| e.to_string())?) / 32768.;
            right[n] = if spec.channels == 2 {
                f32::from(
                    pcm.next()
                        .ok_or("立体声帧不完整")?
                        .map_err(|e| e.to_string())?,
                ) / 32768.
            } else {
                l[n]
            };
            n += 1;
        }
        if n == 0 {
            break;
        }
        meter.process(&l[..n], &right[..n]);
    }
    let v = meter.integrated_lufs();
    if !v.is_finite() || v <= -69.9 {
        return Err("选区过短或近似静音，不能确认等响。请调整比较区间。".into());
    }
    Ok(v)
}

pub(super) fn attenuate(wav: &mut Vec<u8>, measured: f32, target: f32) -> Result<f32, String> {
    let mut gain = target - measured;
    if gain.abs() < 0.01 {
        return Ok(0.);
    }
    // Re-measure after quantization. Gated LUFS may change nonlinearly near the noise floor.
    for _ in 0..3 {
        let mut input = WavReader::new(Cursor::new(&wav)).map_err(|e| e.to_string())?;
        let mut out = Cursor::new(Vec::with_capacity(wav.len()));
        let mut writer = WavWriter::new(&mut out, input.spec()).map_err(|e| e.to_string())?;
        let scale = 10f32.powf(gain / 20.);
        for sample in input.samples::<i16>() {
            writer
                .write_sample(
                    (f32::from(sample.map_err(|e| e.to_string())?) * scale).round() as i16,
                )
                .map_err(|e| e.to_string())?;
        }
        writer.finalize().map_err(|e| e.to_string())?;
        let error = target - level(out.get_ref())?;
        if error.abs() <= 0.15 {
            *wav = out.into_inner();
            return Ok(gain);
        }
        gain = (gain + error).min(0.);
    }
    Err("无法在 0.15 LU 内匹配，未发送不等响的候选。".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tone(gain: f32) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        let mut writer = WavWriter::new(
            &mut out,
            hound::WavSpec {
                sample_rate: 48000,
                channels: 2,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )
        .unwrap();
        for i in 0..48000 {
            let x = ((i as f32 * 0.05).sin() * gain * 32000.) as i16;
            writer.write_sample(x).unwrap();
            writer.write_sample(x).unwrap();
        }
        writer.finalize().unwrap();
        out.into_inner()
    }
    #[test]
    fn match_four_stems_by_the_pcm_actually_sent() {
        let target = level(&tone(0.1)).unwrap();
        for g in [0.1, 0.3, 0.48, 0.12] {
            let mut wav = tone(g);
            let before = level(&wav).unwrap();
            let db = attenuate(&mut wav, before, target).unwrap();
            assert!(db <= 0. && (level(&wav).unwrap() - target).abs() <= 0.15);
        }
        assert!(level(&tone(0.)).is_err());
    }
}
