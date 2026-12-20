use crate::safety::sanitize_sample;
use humhum_schema::{EqBand, EqFilterType, EqParams};
use std::f32::consts::PI;

#[derive(Debug, Clone, Copy)]
struct BiquadCoeffs {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

impl Default for BiquadCoeffs {
    fn default() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct StereoBiquad {
    coeffs: BiquadCoeffs,
    z1_l: f32,
    z2_l: f32,
    z1_r: f32,
    z2_r: f32,
}

impl StereoBiquad {
    fn reset(&mut self) {
        self.z1_l = 0.0;
        self.z2_l = 0.0;
        self.z1_r = 0.0;
        self.z2_r = 0.0;
    }

    #[inline]
    fn process_sample(&mut self, xl: f32, xr: f32) -> (f32, f32) {
        let c = self.coeffs;
        let yl = c.b0 * xl + self.z1_l;
        self.z1_l = c.b1 * xl - c.a1 * yl + self.z2_l;
        self.z2_l = c.b2 * xl - c.a2 * yl;

        let yr = c.b0 * xr + self.z1_r;
        self.z1_r = c.b1 * xr - c.a1 * yr + self.z2_r;
        self.z2_r = c.b2 * xr - c.a2 * yr;

        (sanitize_sample(yl), sanitize_sample(yr))
    }
}

/// Hard-real-time 4-band stereo parametric equalizer (RBJ Audio EQ Cookbook).
#[derive(Debug, Clone)]
pub struct ParametricEq {
    sample_rate: f32,
    bands: [StereoBiquad; 4],
    last_params: EqParams,
}

impl ParametricEq {
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let params = EqParams::default();
        let mut eq = Self {
            sample_rate: sample_rate.max(8_000.0),
            bands: [StereoBiquad::default(); 4],
            last_params: params,
        };
        eq.force_update(&params);
        eq
    }

    pub fn reset(&mut self) {
        for b in &mut self.bands {
            b.reset();
        }
    }

    pub fn update_params(&mut self, params: &EqParams) {
        if &self.last_params == params {
            return;
        }
        self.force_update(params);
    }

    fn force_update(&mut self, params: &EqParams) {
        for (i, band) in params.bands.iter().enumerate() {
            self.bands[i].coeffs = compute_biquad_coeffs(band, self.sample_rate);
        }
        self.last_params = *params;
    }

    pub fn process_in_place(&mut self, left: &mut [f32], right: &mut [f32]) {
        let n = left.len().min(right.len());
        for i in 0..n {
            let mut l = sanitize_sample(left[i]);
            let mut r = sanitize_sample(right[i]);
            for band_idx in 0..4 {
                if self.last_params.bands[band_idx].enabled {
                    (l, r) = self.bands[band_idx].process_sample(l, r);
                }
            }
            left[i] = l;
            right[i] = r;
        }
    }
}

fn compute_biquad_coeffs(band: &EqBand, sample_rate: f32) -> BiquadCoeffs {
    if !band.enabled {
        return BiquadCoeffs::default();
    }
    let sr = sample_rate.max(8_000.0);
    let freq = band.freq_hz.clamp(20.0, sr * 0.45);
    let q = band.q.clamp(0.1, 20.0);
    let gain_db = band.gain_db.clamp(-24.0, 24.0);

    let a = 10.0_f32.powf(gain_db / 40.0);
    let w0 = 2.0 * PI * freq / sr;
    let cos_w0 = w0.cos();
    let sin_w0 = w0.sin();
    let alpha = sin_w0 / (2.0 * q);

    let (b0, b1, b2, a0, a1, a2) = match band.filter_type {
        EqFilterType::Bell => (
            1.0 + alpha * a,
            -2.0 * cos_w0,
            1.0 - alpha * a,
            1.0 + alpha / a,
            -2.0 * cos_w0,
            1.0 - alpha / a,
        ),
        EqFilterType::LowShelf => {
            let two_sqrt_a_alpha = 2.0 * a.sqrt() * (sin_w0 / 2.0) * (2.0_f32).sqrt();
            (
                a * ((a + 1.0) - (a - 1.0) * cos_w0 + two_sqrt_a_alpha),
                2.0 * a * ((a - 1.0) - (a + 1.0) * cos_w0),
                a * ((a + 1.0) - (a - 1.0) * cos_w0 - two_sqrt_a_alpha),
                (a + 1.0) + (a - 1.0) * cos_w0 + two_sqrt_a_alpha,
                -2.0 * ((a - 1.0) + (a + 1.0) * cos_w0),
                (a + 1.0) + (a - 1.0) * cos_w0 - two_sqrt_a_alpha,
            )
        }
        EqFilterType::HighShelf => {
            let two_sqrt_a_alpha = 2.0 * a.sqrt() * (sin_w0 / 2.0) * (2.0_f32).sqrt();
            (
                a * ((a + 1.0) + (a - 1.0) * cos_w0 + two_sqrt_a_alpha),
                -2.0 * a * ((a - 1.0) + (a + 1.0) * cos_w0),
                a * ((a + 1.0) + (a - 1.0) * cos_w0 - two_sqrt_a_alpha),
                (a + 1.0) - (a - 1.0) * cos_w0 + two_sqrt_a_alpha,
                2.0 * ((a - 1.0) - (a + 1.0) * cos_w0),
                (a + 1.0) - (a - 1.0) * cos_w0 - two_sqrt_a_alpha,
            )
        }
        EqFilterType::HighPass => (
            (1.0 + cos_w0) * 0.5,
            -(1.0 + cos_w0),
            (1.0 + cos_w0) * 0.5,
            1.0 + alpha,
            -2.0 * cos_w0,
            1.0 - alpha,
        ),
        EqFilterType::LowPass => (
            (1.0 - cos_w0) * 0.5,
            1.0 - cos_w0,
            (1.0 - cos_w0) * 0.5,
            1.0 + alpha,
            -2.0 * cos_w0,
            1.0 - alpha,
        ),
    };

    let inv_a0 = if a0.abs() < 1.0e-12 { 1.0 } else { 1.0 / a0 };
    BiquadCoeffs {
        b0: b0 * inv_a0,
        b1: b1 * inv_a0,
        b2: b2 * inv_a0,
        a1: a1 * inv_a0,
        a2: a2 * inv_a0,
    }
}

/// Evaluates exact combined EQ magnitude response in dB at `freq_hz` for UI plotting & tests.
#[must_use]
pub fn eq_magnitude_db(params: &EqParams, freq_hz: f32, sample_rate: f32) -> f32 {
    let sr = sample_rate.max(8_000.0);
    let w = 2.0 * PI * freq_hz.clamp(10.0, sr * 0.49) / sr;
    let cos_w = w.cos();
    let sin_w = w.sin();
    let cos_2w = (2.0 * w).cos();
    let sin_2w = (2.0 * w).sin();

    let mut total_mag_sq = 1.0_f32;
    for band in &params.bands {
        if !band.enabled {
            continue;
        }
        let c = compute_biquad_coeffs(band, sr);
        let num_re = c.b0 + c.b1 * cos_w + c.b2 * cos_2w;
        let num_im = -(c.b1 * sin_w + c.b2 * sin_2w);
        let den_re = 1.0 + c.a1 * cos_w + c.a2 * cos_2w;
        let den_im = -(c.a1 * sin_w + c.a2 * sin_2w);
        let den_sq = (den_re * den_re + den_im * den_im).max(1.0e-12);
        total_mag_sq *= (num_re * num_re + num_im * num_im) / den_sq;
    }
    10.0 * total_mag_sq.max(1.0e-12).log10()
}
