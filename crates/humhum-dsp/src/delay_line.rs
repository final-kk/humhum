use crate::safety::sanitize_sample;

/// Fixed-capacity stereo integer-sample delay line for exact PDC compensation.
/// Pre-allocated once during initialization; zero allocations during `process`.
#[derive(Debug, Clone)]
pub struct PdcDelayLine {
    buf_l: Vec<f32>,
    buf_r: Vec<f32>,
    write_idx: usize,
    delay_samples: usize,
}

impl PdcDelayLine {
    #[must_use]
    pub fn new(max_delay_samples: usize) -> Self {
        let cap = max_delay_samples.max(64) + 1;
        Self {
            buf_l: vec![0.0; cap],
            buf_r: vec![0.0; cap],
            write_idx: 0,
            delay_samples: 0,
        }
    }

    pub fn set_delay_samples(&mut self, delay: usize) {
        let max_valid = self.buf_l.len().saturating_sub(1);
        self.delay_samples = delay.min(max_valid);
    }

    #[must_use]
    pub fn delay_samples(&self) -> usize {
        self.delay_samples
    }

    pub fn reset(&mut self) {
        self.buf_l.fill(0.0);
        self.buf_r.fill(0.0);
        self.write_idx = 0;
    }

    pub fn process(&mut self, in_l: &[f32], in_r: &[f32], out_l: &mut [f32], out_r: &mut [f32]) {
        let n = in_l.len().min(in_r.len()).min(out_l.len()).min(out_r.len());
        let cap = self.buf_l.len();
        if cap == 0 {
            return;
        }
        if self.delay_samples == 0 {
            for i in 0..n {
                out_l[i] = sanitize_sample(in_l[i]);
                out_r[i] = sanitize_sample(in_r[i]);
            }
            return;
        }

        let delay = self.delay_samples;
        for i in 0..n {
            let xl = sanitize_sample(in_l[i]);
            let xr = sanitize_sample(in_r[i]);
            self.buf_l[self.write_idx] = xl;
            self.buf_r[self.write_idx] = xr;

            let read_idx = (self.write_idx + cap - delay) % cap;
            out_l[i] = self.buf_l[read_idx];
            out_r[i] = self.buf_r[read_idx];

            self.write_idx += 1;
            if self.write_idx >= cap {
                self.write_idx = 0;
            }
        }
    }
}
