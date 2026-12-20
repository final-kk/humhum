use crate::safety::{db_to_linear, linear_to_db, sanitize_sample};
use humhum_schema::{CompressorParams, LimiterParams};

/// Stereo-linked soft-knee feed-forward compressor.
#[derive(Debug, Clone)]
pub struct Compressor {
    sample_rate: f32,
    env_db: f32,
    last_gr_db: f32,
    params: CompressorParams,
}

impl Compressor {
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        Self {
            sample_rate: sample_rate.max(8_000.0),
            env_db: -100.0,
            last_gr_db: 0.0,
            params: CompressorParams::default(),
        }
    }

    pub fn update_params(&mut self, params: CompressorParams) {
        self.params = params;
    }

    pub fn reset(&mut self) {
        self.env_db = -100.0;
        self.last_gr_db = 0.0;
    }

    #[must_use]
    pub fn last_gain_reduction_db(&self) -> f32 {
        self.last_gr_db
    }

    pub fn process_in_place(&mut self, left: &mut [f32], right: &mut [f32]) {
        let n = left.len().min(right.len());
        let att_coeff = (-1.0 / (self.params.attack_ms.max(0.1) * 0.001 * self.sample_rate)).exp();
        let rel_coeff = (-1.0 / (self.params.release_ms.max(5.0) * 0.001 * self.sample_rate)).exp();
        let thresh = self.params.threshold_db;
        let ratio = self.params.ratio.max(1.0);
        let knee = self.params.knee_db.max(0.0);
        let makeup = db_to_linear(self.params.makeup_db);

        let mut max_gr = 0.0_f32;
        for i in 0..n {
            let xl = sanitize_sample(left[i]);
            let xr = sanitize_sample(right[i]);
            let peak = xl.abs().max(xr.abs());
            let in_db = linear_to_db(peak);

            if in_db > self.env_db {
                self.env_db = in_db + att_coeff * (self.env_db - in_db);
            } else {
                self.env_db = in_db + rel_coeff * (self.env_db - in_db);
            }

            let over = self.env_db - thresh;
            let gr_db = if knee > 0.0 && over > -knee * 0.5 && over < knee * 0.5 {
                let x = over + knee * 0.5;
                ((1.0 / ratio - 1.0) * x * x) / (2.0 * knee)
            } else if over >= knee * 0.5 {
                over * (1.0 / ratio - 1.0)
            } else {
                0.0
            };

            max_gr = max_gr.max(-gr_db);
            let gain = db_to_linear(gr_db) * makeup;
            left[i] = sanitize_sample(xl * gain);
            right[i] = sanitize_sample(xr * gain);
        }
        self.last_gr_db = max_gr;
    }
}

/// Hard-real-time stereo lookahead peak limiter with pre-allocated delay ring.
/// `lookahead_samples` matches the exact latency reported to the PDC graph solver.
#[derive(Debug, Clone)]
pub struct LookaheadLimiter {
    sample_rate: f32,
    delay_l: Vec<f32>,
    delay_r: Vec<f32>,
    peak_ring: Vec<f32>,
    write_idx: usize,
    gain_env: f32,
    params: LimiterParams,
}

impl LookaheadLimiter {
    pub const MAX_LOOKAHEAD: usize = 2048;

    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let cap = Self::MAX_LOOKAHEAD + 1;
        Self {
            sample_rate: sample_rate.max(8_000.0),
            delay_l: vec![0.0; cap],
            delay_r: vec![0.0; cap],
            peak_ring: vec![0.0; cap],
            write_idx: 0,
            gain_env: 1.0,
            params: LimiterParams::default(),
        }
    }

    pub fn update_params(&mut self, params: LimiterParams) {
        self.params = params;
    }

    pub fn reset(&mut self) {
        self.delay_l.fill(0.0);
        self.delay_r.fill(0.0);
        self.peak_ring.fill(0.0);
        self.write_idx = 0;
        self.gain_env = 1.0;
    }

    pub fn process_in_place(&mut self, left: &mut [f32], right: &mut [f32]) {
        let n = left.len().min(right.len());
        let cap = self.delay_l.len();
        if cap == 0 {
            return;
        }
        let lookahead = (self.params.lookahead_samples as usize).min(Self::MAX_LOOKAHEAD);
        let ceiling = db_to_linear(self.params.ceiling_db).clamp(0.01, 1.0);
        let rel_coeff = (-1.0 / (self.params.release_ms.max(5.0) * 0.001 * self.sample_rate)).exp();

        for i in 0..n {
            let xl = sanitize_sample(left[i]);
            let xr = sanitize_sample(right[i]);
            let peak = xl.abs().max(xr.abs());

            self.delay_l[self.write_idx] = xl;
            self.delay_r[self.write_idx] = xr;
            self.peak_ring[self.write_idx] = peak;

            // Scan lookahead window (bounded <= 2048; typically 64 samples).
            let mut max_peak = peak;
            for offset in 1..=lookahead {
                let idx = (self.write_idx + cap - offset) % cap;
                let p = self.peak_ring[idx];
                if p > max_peak {
                    max_peak = p;
                }
            }

            let desired_gain = if max_peak > ceiling {
                ceiling / max_peak
            } else {
                1.0
            };

            if desired_gain < self.gain_env {
                // Fast attack over lookahead length so gain arrives by the time delayed peak exits.
                let attack_steps = (lookahead as f32).max(1.0);
                let step_coeff = (-3.0 / attack_steps).exp();
                self.gain_env = desired_gain + step_coeff * (self.gain_env - desired_gain);
            } else {
                self.gain_env = desired_gain + rel_coeff * (self.gain_env - desired_gain);
            }

            let read_idx = (self.write_idx + cap - lookahead) % cap;
            let out_l = (self.delay_l[read_idx] * self.gain_env).clamp(-ceiling, ceiling);
            let out_r = (self.delay_r[read_idx] * self.gain_env).clamp(-ceiling, ceiling);

            left[i] = sanitize_sample(out_l);
            right[i] = sanitize_sample(out_r);

            self.write_idx += 1;
            if self.write_idx >= cap {
                self.write_idx = 0;
            }
        }
    }
}
