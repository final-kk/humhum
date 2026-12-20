use crate::safety::sanitize_sample;
use humhum_schema::ReverbParams;

const COMB_TUNINGS_44K: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
const ALLPASS_TUNINGS_44K: [usize; 4] = [556, 441, 341, 225];
const STEREO_SPREAD_44K: usize = 23;
const INPUT_GAIN: f32 = 0.016;
const ALLPASS_FEEDBACK: f32 = 0.5;

#[inline]
fn undenormal(x: f32) -> f32 {
    if !x.is_finite() || x.abs() < 1.0e-24 {
        0.0
    } else {
        x
    }
}

#[derive(Debug, Clone)]
struct CombFilter {
    buffer: Vec<f32>,
    idx: usize,
    filter_store: f32,
}

impl CombFilter {
    fn new(size: usize) -> Self {
        Self {
            buffer: vec![0.0; size.max(8)],
            idx: 0,
            filter_store: 0.0,
        }
    }

    fn reset(&mut self) {
        self.buffer.fill(0.0);
        self.idx = 0;
        self.filter_store = 0.0;
    }

    #[inline]
    fn process(&mut self, input: f32, feedback: f32, damp1: f32, damp2: f32) -> f32 {
        let output = self.buffer[self.idx];
        self.filter_store = undenormal(output * damp2 + self.filter_store * damp1);
        self.buffer[self.idx] = undenormal(input + self.filter_store * feedback);
        self.idx += 1;
        if self.idx >= self.buffer.len() {
            self.idx = 0;
        }
        output
    }
}

#[derive(Debug, Clone)]
struct AllpassFilter {
    buffer: Vec<f32>,
    idx: usize,
}

impl AllpassFilter {
    fn new(size: usize) -> Self {
        Self {
            buffer: vec![0.0; size.max(8)],
            idx: 0,
        }
    }

    fn reset(&mut self) {
        self.buffer.fill(0.0);
        self.idx = 0;
    }

    #[inline]
    fn process(&mut self, input: f32) -> f32 {
        let buf_out = self.buffer[self.idx];
        let output = buf_out - input;
        self.buffer[self.idx] = undenormal(input + buf_out * ALLPASS_FEEDBACK);
        self.idx += 1;
        if self.idx >= self.buffer.len() {
            self.idx = 0;
        }
        output
    }
}

/// Hard-real-time zero-allocation stereo Schroeder/Freeverb algorithmic reverb.
/// All delay buffers are pre-allocated in `new()`.
#[derive(Debug, Clone)]
pub struct StereoReverb {
    sample_rate: f32,
    params: ReverbParams,
    pre_l: Vec<f32>,
    pre_r: Vec<f32>,
    pre_write_idx: usize,
    pre_delay_samples: usize,
    combs_l: [CombFilter; 8],
    combs_r: [CombFilter; 8],
    allpasses_l: [AllpassFilter; 4],
    allpasses_r: [AllpassFilter; 4],
}

impl StereoReverb {
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let sr = sample_rate.max(8_000.0);
        let scale = sr / 44_100.0;
        let scaled = |len: usize| -> usize { ((len as f32) * scale).round().max(8.0) as usize };
        let spread = ((STEREO_SPREAD_44K as f32) * scale).round().max(1.0) as usize;
        let max_pre_delay = (0.125 * sr).ceil() as usize + 16;

        let combs_l = std::array::from_fn(|i| CombFilter::new(scaled(COMB_TUNINGS_44K[i])));
        let combs_r = std::array::from_fn(|i| CombFilter::new(scaled(COMB_TUNINGS_44K[i]) + spread));
        let allpasses_l = std::array::from_fn(|i| AllpassFilter::new(scaled(ALLPASS_TUNINGS_44K[i])));
        let allpasses_r =
            std::array::from_fn(|i| AllpassFilter::new(scaled(ALLPASS_TUNINGS_44K[i]) + spread));

        let mut rev = Self {
            sample_rate: sr,
            params: ReverbParams::default(),
            pre_l: vec![0.0; max_pre_delay],
            pre_r: vec![0.0; max_pre_delay],
            pre_write_idx: 0,
            pre_delay_samples: 0,
            combs_l,
            combs_r,
            allpasses_l,
            allpasses_r,
        };
        rev.update_params(ReverbParams::default());
        rev
    }

    pub fn update_params(&mut self, params: ReverbParams) {
        self.params = params;
        let max_pre = self.pre_l.len().saturating_sub(1);
        let desired = ((params.pre_delay_ms.clamp(0.0, 120.0) * 0.001) * self.sample_rate)
            .round() as usize;
        self.pre_delay_samples = desired.min(max_pre);
    }

    pub fn reset(&mut self) {
        self.pre_l.fill(0.0);
        self.pre_r.fill(0.0);
        self.pre_write_idx = 0;
        for c in &mut self.combs_l {
            c.reset();
        }
        for c in &mut self.combs_r {
            c.reset();
        }
        for a in &mut self.allpasses_l {
            a.reset();
        }
        for a in &mut self.allpasses_r {
            a.reset();
        }
    }

    pub fn process_in_place(&mut self, l: &mut [f32], r: &mut [f32]) {
        let n = l.len().min(r.len());
        let cap = self.pre_l.len();
        if n == 0 || cap == 0 {
            return;
        }

        let feedback = 0.70 + 0.25 * self.params.room_size.clamp(0.0, 1.0);
        let damp1 = self.params.damping.clamp(0.0, 1.0) * 0.45;
        let damp2 = 1.0 - damp1;
        let wet = self.params.wet.clamp(0.0, 1.0) * 2.2;
        let dry = self.params.dry.clamp(0.0, 1.0);
        let width = self.params.width.clamp(0.0, 1.0);
        let wet1 = wet * (width * 0.5 + 0.5);
        let wet2 = wet * ((1.0 - width) * 0.5);
        let pre_delay = self.pre_delay_samples;

        for i in 0..n {
            let in_l = sanitize_sample(l[i]);
            let in_r = sanitize_sample(r[i]);

            self.pre_l[self.pre_write_idx] = in_l;
            self.pre_r[self.pre_write_idx] = in_r;
            let read_idx = (self.pre_write_idx + cap - pre_delay) % cap;
            let delayed_mono = (self.pre_l[read_idx] + self.pre_r[read_idx]) * 0.5 * INPUT_GAIN;

            self.pre_write_idx += 1;
            if self.pre_write_idx >= cap {
                self.pre_write_idx = 0;
            }

            let mut acc_l = 0.0_f32;
            let mut acc_r = 0.0_f32;
            for c in &mut self.combs_l {
                acc_l += c.process(delayed_mono, feedback, damp1, damp2);
            }
            for c in &mut self.combs_r {
                acc_r += c.process(delayed_mono, feedback, damp1, damp2);
            }

            for a in &mut self.allpasses_l {
                acc_l = a.process(acc_l);
            }
            for a in &mut self.allpasses_r {
                acc_r = a.process(acc_r);
            }

            l[i] = sanitize_sample(acc_l * wet1 + acc_r * wet2 + in_l * dry);
            r[i] = sanitize_sample(acc_r * wet1 + acc_l * wet2 + in_r * dry);
        }
    }
}
