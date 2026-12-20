pub mod analyzer;
pub mod delay_line;
pub mod dynamics;
pub mod eq;
pub mod reverb;
pub mod safety;
pub mod synth;

pub use analyzer::{CorrelationMeter, LoudnessMeter, MaskingAnalyzer, SpectrumAnalyzer};
pub use delay_line::PdcDelayLine;
pub use dynamics::{Compressor, LookaheadLimiter};
pub use eq::{ParametricEq, eq_magnitude_db};
pub use reverb::StereoReverb;
pub use safety::{SmoothedParam, db_to_linear, linear_to_db, sanitize_sample};
pub use synth::{MAX_VOICES, PolySynth};

#[cfg(test)]
mod tests {
    use super::*;
    use humhum_schema::{
        CompressorParams, EqBand, EqFilterType, EqParams, LimiterParams, NativeSynthConfig,
        NativeSynthPreset, SPECTRUM_BAND_COUNT, TrackId,
    };
    use std::f32::consts::TAU;

    #[test]
    fn short_term_max_requires_a_full_three_second_window() {
        let mut meter = LoudnessMeter::new(48000.);
        let burst: Vec<_> = (0..4800).map(|n| (n as f32 * 0.13).sin()).collect();
        meter.process_loudness(&burst, &burst);
        assert_eq!(meter.short_term_lufs_max(), -70.);
        let silence = vec![0.; 48000 * 3];
        meter.process_loudness(&silence, &silence);
        assert!(meter.short_term_lufs_max() > -40. && meter.short_term_lufs_max() < -10.);
    }

    #[test]
    fn programme_correlation_is_independent_of_trailing_silence() {
        use crate::analyzer::ProgrammeCorrelation;
        for (right, expected) in [([1., -1.], Some(1.)), ([-1., 1.], Some(-1.)), ([1., 1.], Some(0.)), ([0., 0.], None)] {
            let mut meter = ProgrammeCorrelation::default();
            assert_eq!(meter.correlation(), None);
            meter.process(&[1., -1.], &right);
            meter.process(&[0.; 4096], &[0.; 4096]);
            assert_eq!(meter.correlation(), expected);
        }
    }

    #[test]
    fn intersample_peak_survives_chunk_boundaries_and_flush() {
        let signal = [0.5, 0.5, -0.5, -0.5].repeat(100);
        let mut whole = LoudnessMeter::new(48000.);
        whole.process(&signal, &signal);
        let mut split = LoudnessMeter::new(48000.);
        for part in signal.chunks(3) { split.process(part, part); }
        assert!(whole.true_peak_dbtp() > whole.peak_dbfs() + 2.);
        assert_eq!(whole.true_peak_dbtp(), split.true_peak_dbtp());
        let mut tail = LoudnessMeter::new(48000.);
        tail.process(&[0.8, 0.8], &[0., 0.]);
        let before_padding = tail.true_peak_dbtp();
        tail.process(&[0.; 12], &[0.; 12]);
        assert_eq!(before_padding, tail.true_peak_dbtp());
        assert!(before_padding > tail.peak_dbfs() + 1.);
    }

    #[test]
    fn all_sound_off_clears_one_input_channel_and_preserves_another() {
        let mut synth = PolySynth::new(48_000.0);
        synth.note_on_channel(7, 60, 0.8);
        synth.note_on_channel(10, 72, 0.8);
        synth.control_change_on(7, 64, 127);
        synth.note_off_channel(7, 60);
        synth.control_change_on(7, 120, 0);
        let mut left = [0.0; 128];
        let mut right = [0.0; 128];
        synth.render(&mut left, &mut right);
        assert!(left.iter().any(|sample| sample.abs() > 1e-5));
        synth.control_change_on(10, 120, 0);
        synth.render(&mut left, &mut right);
        assert_eq!(left, [0.0; 128]);
    }

    #[test]
    fn all_synth_presets_produce_finite_non_silent_audio() {
        let presets = [
            (NativeSynthPreset::ElectricPiano, 60),
            (NativeSynthPreset::WarmPad, 60),
            (NativeSynthPreset::PluckBass, 36),
            (NativeSynthPreset::DrumKit, 36),
            (NativeSynthPreset::SoftJazzKit, 38),
            (NativeSynthPreset::AcousticGuitar, 55),
            (NativeSynthPreset::UprightBass, 36),
            (NativeSynthPreset::HammondOrgan, 60),
            (NativeSynthPreset::JazzBrass, 60),
            (NativeSynthPreset::BluesGuitar, 60),
            (NativeSynthPreset::AcousticPiano, 60),
            (NativeSynthPreset::FeltPiano, 60),
            (NativeSynthPreset::SoloCello, 55),
            (NativeSynthPreset::ConcertFlute, 72),
            (NativeSynthPreset::SoloViolin, 69),
            (NativeSynthPreset::OrchestralStrings, 60),
        ];
        for (preset, pitch) in presets {
            let mut synth = PolySynth::new(48_000.0);
            synth.update_config(&NativeSynthConfig::from_preset(preset));
            synth.note_on(pitch, 0.9);
            let mut l = vec![0.0_f32; 8192];
            let mut r = vec![0.0_f32; 8192];
            synth.render(&mut l, &mut r);
            let peak = l
                .iter()
                .chain(r.iter())
                .map(|x| x.abs())
                .fold(0.0_f32, f32::max);
            assert!(peak > 0.01, "preset {preset:?} produced silence (peak={peak})");
            assert!(l.iter().all(|x| x.is_finite()));
            assert!(r.iter().all(|x| x.is_finite()));
        }
    }

    #[test]
    fn stereo_reverb_produces_decaying_finite_tail() {
        let mut rev = StereoReverb::new(48_000.0);
        rev.update_params(humhum_schema::ReverbParams {
            room_size: 0.78,
            damping: 0.45,
            wet: 1.0,
            dry: 0.0,
            width: 0.9,
            pre_delay_ms: 10.0,
        });
        let mut l = vec![0.0_f32; 24_000];
        let mut r = vec![0.0_f32; 24_000];
        l[0] = 0.8;
        r[0] = 0.8;
        l[5] = f32::NAN;
        rev.process_in_place(&mut l, &mut r);
        assert!(l.iter().all(|x| x.is_finite()));
        assert!(r.iter().all(|x| x.is_finite()));
        let tail_peak = l[2000..16000]
            .iter()
            .chain(r[2000..16000].iter())
            .map(|x| x.abs())
            .fold(0.0_f32, f32::max);
        assert!(tail_peak > 1.0e-3, "reverb tail too weak: {tail_peak}");
        let late_peak = l[22000..].iter().map(|x| x.abs()).fold(0.0_f32, f32::max);
        assert!(late_peak < tail_peak, "reverb tail did not decay");
    }

    #[test]
    fn parametric_eq_boosts_target_frequency() {
        let mut params = EqParams::default();
        params.bands[1] = EqBand {
            enabled: true,
            filter_type: EqFilterType::Bell,
            freq_hz: 1000.0,
            gain_db: 6.0,
            q: 1.5,
        };
        let mag_1k = eq_magnitude_db(&params, 1000.0, 48_000.0);
        assert!((mag_1k - 6.0).abs() < 0.35, "mag at 1k was {mag_1k}");

        let mut eq = ParametricEq::new(48_000.0);
        eq.update_params(&params);
        let mut l = vec![0.0_f32; 4096];
        let mut r = vec![0.0_f32; 4096];
        for i in 0..4096 {
            let s = (TAU * 1000.0 * (i as f32) / 48_000.0).sin() * 0.1;
            l[i] = s;
            r[i] = s;
        }
        eq.process_in_place(&mut l, &mut r);
        let out_peak = l[2048..].iter().map(|x| x.abs()).fold(0.0_f32, f32::max);
        assert!(out_peak > 0.17, "expected ~+6dB boost from 0.1, got {out_peak}");
    }

    #[test]
    fn compressor_and_limiter_enforce_ceiling_and_sanitize_nan() {
        let mut comp = Compressor::new(48_000.0);
        comp.update_params(CompressorParams {
            threshold_db: -20.0,
            ratio: 4.0,
            attack_ms: 1.0,
            release_ms: 50.0,
            knee_db: 0.0,
            makeup_db: 0.0,
        });
        let mut cl = vec![0.8_f32; 1024];
        let mut cr = vec![0.8_f32; 1024];
        comp.process_in_place(&mut cl, &mut cr);
        assert!(comp.last_gain_reduction_db() > 3.0);

        let mut lim = LookaheadLimiter::new(48_000.0);
        lim.update_params(LimiterParams {
            ceiling_db: -1.0,
            release_ms: 50.0,
            lookahead_samples: 64,
        });
        let ceiling = db_to_linear(-1.0);
        let mut ll = vec![2.5_f32; 256];
        let mut lr = vec![2.5_f32; 256];
        ll[10] = f32::NAN;
        lr[12] = f32::INFINITY;
        lim.process_in_place(&mut ll, &mut lr);
        assert!(ll.iter().all(|x| x.is_finite() && x.abs() <= ceiling + 1.0e-5));
        assert!(lr.iter().all(|x| x.is_finite() && x.abs() <= ceiling + 1.0e-5));
    }

    #[test]
    fn loudness_and_fft_meet_reference_benchmarks() {
        let sr = 48_000.0_f32;
        let mut lufs = LoudnessMeter::new(sr);
        let mut fft = SpectrumAnalyzer::new(sr);

        let n = 48_000; // 1 second stereo 1kHz sine at 0 dBFS
        let mut l = vec![0.0_f32; n];
        let mut r = vec![0.0_f32; n];
        for i in 0..n {
            let s = (TAU * 1000.0 * (i as f32) / sr).sin();
            l[i] = s;
            r[i] = s;
        }
        lufs.process(&l, &r);
        fft.process(&l, &r);

        let integrated = lufs.integrated_lufs();
        // Stereo 0 dBFS 1 kHz sine: K-weighting adds +0.691 dB at 1 kHz, canceling -0.691 offset -> ~0.0 LUFS.
        assert!(
            integrated.abs() < 0.5,
            "unexpected 1kHz stereo sine LUFS: {integrated}"
        );

        let dom = fft.dominant_freq_hz();
        assert!(
            (dom - 1000.0).abs() < 200.0,
            "expected ~1kHz peak, got {dom} Hz"
        );
    }

    #[test]
    fn masking_analyzer_detects_clash_and_ignores_separated_bands() {
        let mut spec_a = [-80.0_f32; SPECTRUM_BAND_COUNT];
        let mut spec_b = [-80.0_f32; SPECTRUM_BAND_COUNT];
        let mut spec_c = [-80.0_f32; SPECTRUM_BAND_COUNT];
        let mut centers = [0.0_f32; SPECTRUM_BAND_COUNT];
        for (i, c) in centers.iter_mut().enumerate() {
            *c = 20.0 * (1000.0_f32).powf((i as f32 + 0.5) / (SPECTRUM_BAND_COUNT as f32));
        }

        // Tracks A and B clash heavily around band 28 (~440 Hz); Track C sits up around band 50 (~6 kHz).
        spec_a[28] = -12.0;
        spec_b[28] = -14.0;
        spec_c[50] = -12.0;

        let tracks = vec![
            (TrackId::new(), "Keys".into(), spec_a),
            (TrackId::new(), "Pad".into(), spec_b),
            (TrackId::new(), "Hats".into(), spec_c),
        ];
        let hotspots = MaskingAnalyzer::analyze(&tracks, &centers, |_, _| true);
        assert_eq!(hotspots.len(), 1);
        assert_eq!(hotspots[0].track_a_name, "Keys");
        assert_eq!(hotspots[0].track_b_name, "Pad");
    }

    #[test]
    fn related_signals_do_not_consume_the_masking_report_budget() {
        let mut tracks: Vec<_> = (0..14)
            .map(|i| (TrackId::new(), format!("Return {i}"), [-12.0; SPECTRUM_BAND_COUNT]))
            .collect();
        let independent = TrackId::new();
        tracks.push((independent, "Bass".into(), [-17.0; SPECTRUM_BAND_COUNT]));
        let result = MaskingAnalyzer::analyze(&tracks, &[440.0; SPECTRUM_BAND_COUNT], |a, b| {
            a == independent || b == independent
        });
        assert_eq!(result.len(), 12);
        assert!(result.iter().all(|h| h.track_b_id == independent));
    }
}
