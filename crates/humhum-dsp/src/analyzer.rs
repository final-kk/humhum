use crate::safety::{linear_to_db, sanitize_sample};
use humhum_schema::{MaskingHotspot, SPECTRUM_BAND_COUNT, SpectrumBand, TrackId};
use rustfft::{Fft, FftPlanner, num_complex::Complex};
use std::f32::consts::PI;
use std::sync::Arc;

/// Standard EBU R128 / ITU-R BS.1770-4 K-Weighting stereo loudness & 4x True Peak meter.
/// Zero heap allocations during `process`.
#[derive(Clone)]
pub struct LoudnessMeter {
    sample_rate: f32,
    // Stage 1: pre-filter high shelf (+4 dB around 1681 Hz)
    s1_l: BiquadState,
    s1_r: BiquadState,
    // Stage 2: RLB high-pass (~38 Hz)
    s2_l: BiquadState,
    s2_r: BiquadState,
    c1: [f64; 5],
    c2: [f64; 5],

    block_samples: usize,
    cur_count: usize,
    cur_energy_sum: f64,

    // Ring of 100ms block mean-square energies (capacity 30 = 3 seconds for short-term)
    recent_100ms: [f64; 30],
    recent_idx: usize,
    recent_len: usize,

    // Pre-allocated histogram for gated integrated LUFS (-70..+10 dB in 0.1 dB bins = 800 bins)
    // Using a fixed histogram avoids `Vec::push` on real-time paths while matching ITU gating accurately!
    hist_bins: [u64; 800],
    hist_sum_energy: [f64; 800],

    peak_filter: PeakFilter,
    peak_lin: f32,
    true_peak_lin: f32,
    max_short_term_lufs: f32,
    momentary_lufs: f32,
}

// ITU-R BS.1770-5 Annex 2. The tabulated coefficients are exact multiples of 1/8192.
const TRUE_PEAK_PHASES: [[i16; 12]; 4] = [
    [14,90,-161,272,-487,1125,7964,-838,390,-218,122,-68],
    [-239,240,-424,730,-1364,3810,6388,-1641,832,-477,271,-155],
    [-155,271,-477,832,-1641,6388,3810,-1364,730,-424,240,-239],
    [-68,122,-218,390,-838,7964,1125,-487,272,-161,90,14],
];

#[derive(Clone, Copy, Default)]
struct PeakFilter {
    history: [[f32; 2]; 12],
}

impl PeakFilter {
    fn push(&mut self, left: f32, right: f32) -> f32 {
        self.history.rotate_right(1);
        self.history[0] = [left, right];
        let mut peak = 0.0_f32;
        for phase in &TRUE_PEAK_PHASES {
            let mut l = 0.;
            let mut r = 0.;
            for (&weight, &[xl, xr]) in phase.iter().zip(&self.history) {
                l += f32::from(weight) * xl;
                r += f32::from(weight) * xr;
            }
            peak = peak.max(l.abs()).max(r.abs());
        }
        peak / 8192.
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct BiquadState {
    z1: f64,
    z2: f64,
}

impl BiquadState {
    #[inline]
    fn tick(&mut self, x: f64, c: &[f64; 5]) -> f64 {
        let y = c[0] * x + self.z1;
        self.z1 = c[1] * x - c[3] * y + self.z2;
        self.z2 = c[2] * x - c[4] * y;
        y
    }
}

fn k_weighting_stage1(sr: f64) -> [f64; 5] {
    let f0 = 1_681.974_450_955_533_f64;
    let g = 3.999_843_853_973_347_f64;
    let q = 0.707_175_236_955_419_6_f64;
    let k = (std::f64::consts::PI * f0 / sr).tan();
    let vh = 10.0_f64.powf(g / 20.0);
    let vb = vh.powf(0.499_666_774_154_541_6);
    let a0 = 1.0 + k / q + k * k;
    let b0 = (vh + vb * k / q + k * k) / a0;
    let b1 = 2.0 * (k * k - vh) / a0;
    let b2 = (vh - vb * k / q + k * k) / a0;
    let a1 = 2.0 * (k * k - 1.0) / a0;
    let a2 = (1.0 - k / q + k * k) / a0;
    [b0, b1, b2, a1, a2]
}

fn k_weighting_stage2(sr: f64) -> [f64; 5] {
    let f0 = 38.135_470_876_024_44_f64;
    let q = 0.500_327_037_323_877_3_f64;
    let k = (std::f64::consts::PI * f0 / sr).tan();
    let a0 = 1.0 + k / q + k * k;
    let b0 = 1.0 / a0;
    let b1 = -2.0 / a0;
    let b2 = 1.0 / a0;
    let a1 = 2.0 * (k * k - 1.0) / a0;
    let a2 = (1.0 - k / q + k * k) / a0;
    [b0, b1, b2, a1, a2]
}

impl LoudnessMeter {
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let sr = f64::from(sample_rate.max(8_000.0));
        let block_samples = ((sr * 0.1).round() as usize).max(64);
        Self {
            sample_rate: sample_rate.max(8_000.0),
            s1_l: BiquadState::default(),
            s1_r: BiquadState::default(),
            s2_l: BiquadState::default(),
            s2_r: BiquadState::default(),
            c1: k_weighting_stage1(sr),
            c2: k_weighting_stage2(sr),
            block_samples,
            cur_count: 0,
            cur_energy_sum: 0.0,
            recent_100ms: [0.0; 30],
            recent_idx: 0,
            recent_len: 0,
            hist_bins: [0; 800],
            hist_sum_energy: [0.0; 800],
            peak_filter: PeakFilter::default(),
            peak_lin: 0.0,
            true_peak_lin: 0.0,
            max_short_term_lufs: -70.0,
            momentary_lufs: -70.0,
        }
    }

    pub fn reset(&mut self) {
        self.s1_l = BiquadState::default();
        self.s1_r = BiquadState::default();
        self.s2_l = BiquadState::default();
        self.s2_r = BiquadState::default();
        self.cur_count = 0;
        self.cur_energy_sum = 0.0;
        self.recent_100ms.fill(0.0);
        self.recent_idx = 0;
        self.recent_len = 0;
        self.hist_bins.fill(0);
        self.hist_sum_energy.fill(0.0);
        self.peak_filter = PeakFilter::default();
        self.peak_lin = 0.0;
        self.true_peak_lin = 0.0;
        self.max_short_term_lufs = -70.0;
        self.momentary_lufs = -70.0;
    }

    pub fn process(&mut self, left: &[f32], right: &[f32]) {
        for (&l, &r) in left.iter().zip(right) {
            self.true_peak_lin = self.true_peak_lin.max(self.peak_filter.push(sanitize_sample(l), sanitize_sample(r)));
        }
        self.process_loudness(left, right);
    }

    /// For meters whose callers only consume loudness and sample peak.
    pub fn process_loudness(&mut self, left: &[f32], right: &[f32]) {
        let n = left.len().min(right.len());
        for i in 0..n {
            let xl = sanitize_sample(left[i]);
            let xr = sanitize_sample(right[i]);

            let abs_l = xl.abs();
            let abs_r = xr.abs();
            self.peak_lin = self.peak_lin.max(abs_l).max(abs_r);

            let kl = self.s2_l.tick(self.s1_l.tick(f64::from(xl), &self.c1), &self.c2);
            let kr = self.s2_r.tick(self.s1_r.tick(f64::from(xr), &self.c1), &self.c2);
            self.cur_energy_sum += kl * kl + kr * kr;
            self.cur_count += 1;

            if self.cur_count >= self.block_samples {
                let mean_sq = self.cur_energy_sum / (self.cur_count as f64);
                self.push_100ms_block(mean_sq);
                self.cur_energy_sum = 0.0;
                self.cur_count = 0;
            }
        }
    }

    fn push_100ms_block(&mut self, mean_sq: f64) {
        self.recent_100ms[self.recent_idx] = mean_sq;
        self.recent_idx = (self.recent_idx + 1) % 30;
        if self.recent_len < 30 {
            self.recent_len += 1;
        }

        // Momentary (last 4 x 100ms = 400ms)
        let mom_count = self.recent_len.min(4);
        let mut mom_sum = 0.0;
        for k in 0..mom_count {
            let idx = (self.recent_idx + 30 - 1 - k) % 30;
            mom_sum += self.recent_100ms[idx];
        }
        let mom_mean = if mom_count > 0 {
            mom_sum / (mom_count as f64)
        } else {
            0.0
        };
        let mom_lufs = energy_to_lufs(mom_mean);
        self.momentary_lufs = mom_lufs as f32;

        // Record 400ms gated histogram entry once >= 400ms elapsed
        if mom_count == 4 && mom_lufs > -70.0 {
            let bin = (((mom_lufs + 70.0) * 10.0).floor() as isize).clamp(0, 799) as usize;
            self.hist_bins[bin] += 1;
            self.hist_sum_energy[bin] += mom_mean;
        }

        // Short-term (last 30 x 100ms = 3s)
        if self.recent_len == 30 {
            let st_sum: f64 = self.recent_100ms.iter().take(self.recent_len).sum();
            let st_lufs = energy_to_lufs(st_sum / (self.recent_len as f64)) as f32;
            if st_lufs > self.max_short_term_lufs {
                self.max_short_term_lufs = st_lufs;
            }
        }
    }

    #[must_use]
    pub fn momentary_lufs(&self) -> f32 {
        self.momentary_lufs
    }

    #[must_use]
    pub fn short_term_lufs_max(&self) -> f32 {
        self.max_short_term_lufs
    }

    #[must_use]
    pub fn peak_dbfs(&self) -> f32 {
        linear_to_db(self.peak_lin)
    }

    #[must_use]
    pub fn true_peak_dbtp(&self) -> f32 {
        let mut tail = self.peak_filter;
        let mut peak = self.true_peak_lin.max(self.peak_lin);
        for _ in 0..11 { peak = peak.max(tail.push(0., 0.)); }
        linear_to_db(peak)
    }

    #[must_use]
    pub fn sample_rate(&self) -> f32 {
        self.sample_rate
    }

    #[must_use]
    pub fn integrated_lufs(&self) -> f32 {
        // Pass 1: absolute gate (-70 LUFS already enforced when pushing bins)
        let mut total_blocks = 0u64;
        let mut total_energy = 0.0_f64;
        for b in 0..800 {
            total_blocks += self.hist_bins[b];
            total_energy += self.hist_sum_energy[b];
        }
        if total_blocks == 0 {
            // Fallback for short audio < 400ms
            if self.recent_len > 0 {
                let sum: f64 = self.recent_100ms.iter().take(self.recent_len).sum();
                return energy_to_lufs(sum / (self.recent_len as f64)) as f32;
            }
            if self.cur_count > 0 {
                return energy_to_lufs(self.cur_energy_sum / (self.cur_count as f64)) as f32;
            }
            return -70.0;
        }
        let ungated_lufs = energy_to_lufs(total_energy / (total_blocks as f64));
        let rel_gate = ungated_lufs - 10.0;
        let min_bin = (((rel_gate + 70.0) * 10.0).ceil() as isize).clamp(0, 799) as usize;

        let mut gated_blocks = 0u64;
        let mut gated_energy = 0.0_f64;
        for b in min_bin..800 {
            gated_blocks += self.hist_bins[b];
            gated_energy += self.hist_sum_energy[b];
        }
        if gated_blocks == 0 {
            ungated_lufs as f32
        } else {
            energy_to_lufs(gated_energy / (gated_blocks as f64)) as f32
        }
    }
}

#[inline]
fn energy_to_lufs(mean_sq_sum: f64) -> f64 {
    if mean_sq_sum <= 1.0e-12 {
        -70.0
    } else {
        (-0.691 + 10.0 * mean_sq_sum.log10()).max(-70.0)
    }
}

/// Pre-allocated 2048-pt Hann-window FFT collapsing into 64 log-spaced bands (20Hz..20kHz).
pub struct SpectrumAnalyzer {
    sample_rate: f32,
    fft_size: usize,
    fft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    ring: Vec<f32>,
    write_idx: usize,
    samples_since_fft: usize,
    fft_buf: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
    band_centers_hz: [f32; SPECTRUM_BAND_COUNT],
    band_bin_ranges: [(usize, usize); SPECTRUM_BAND_COUNT],
    bands_db: [f32; SPECTRUM_BAND_COUNT],
    avg_bands_lin: [f64; SPECTRUM_BAND_COUNT],
    avg_frames: u64,
}

impl SpectrumAnalyzer {
    pub const FFT_SIZE: usize = 2048;

    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let sr = sample_rate.max(8_000.0);
        let fft_size = Self::FFT_SIZE;
        let mut planner = FftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(fft_size);
        let scratch_len = fft.get_inplace_scratch_len();

        let mut window = vec![0.0_f32; fft_size];
        for (i, w) in window.iter_mut().enumerate() {
            *w = 0.5 * (1.0 - ((2.0 * PI * (i as f32)) / ((fft_size - 1) as f32)).cos());
        }

        let mut band_centers_hz = [0.0_f32; SPECTRUM_BAND_COUNT];
        let mut band_bin_ranges = [(1usize, 1usize); SPECTRUM_BAND_COUNT];
        let min_f = 20.0_f32;
        let max_f = (sr * 0.48).min(20_000.0);
        let max_bin = fft_size / 2;

        for b in 0..SPECTRUM_BAND_COUNT {
            let t0 = (b as f32) / (SPECTRUM_BAND_COUNT as f32);
            let t1 = ((b + 1) as f32) / (SPECTRUM_BAND_COUNT as f32);
            let tc = (t0 + t1) * 0.5;
            let f_low = min_f * (max_f / min_f).powf(t0);
            let f_high = min_f * (max_f / min_f).powf(t1);
            let f_mid = min_f * (max_f / min_f).powf(tc);
            band_centers_hz[b] = f_mid;

            let bin_lo = ((f_low * (fft_size as f32) / sr).floor() as usize).clamp(1, max_bin - 1);
            let bin_hi = ((f_high * (fft_size as f32) / sr).ceil() as usize).clamp(bin_lo + 1, max_bin);
            band_bin_ranges[b] = (bin_lo, bin_hi);
        }

        Self {
            sample_rate: sr,
            fft_size,
            fft,
            window,
            ring: vec![0.0; fft_size],
            write_idx: 0,
            samples_since_fft: 0,
            fft_buf: vec![Complex::new(0.0, 0.0); fft_size],
            scratch: vec![Complex::new(0.0, 0.0); scratch_len],
            band_centers_hz,
            band_bin_ranges,
            bands_db: [-90.0; SPECTRUM_BAND_COUNT],
            avg_bands_lin: [0.0; SPECTRUM_BAND_COUNT],
            avg_frames: 0,
        }
    }

    pub fn reset(&mut self) {
        self.ring.fill(0.0);
        self.write_idx = 0;
        self.samples_since_fft = 0;
        self.bands_db.fill(-90.0);
        self.avg_bands_lin.fill(0.0);
        self.avg_frames = 0;
    }

    pub fn process(&mut self, left: &[f32], right: &[f32]) {
        let n = left.len().min(right.len());
        let hop = self.fft_size / 4;
        for i in 0..n {
            let mono = 0.5 * (sanitize_sample(left[i]) + sanitize_sample(right[i]));
            self.ring[self.write_idx] = mono;
            self.write_idx += 1;
            if self.write_idx >= self.fft_size {
                self.write_idx = 0;
            }
            self.samples_since_fft += 1;
            if self.samples_since_fft >= hop {
                self.samples_since_fft = 0;
                self.compute_fft_frame();
            }
        }
    }

    pub fn flush(&mut self) {
        self.compute_fft_frame();
    }

    fn compute_fft_frame(&mut self) {
        let n = self.fft_size;
        let norm = 2.0 / (n as f32 * 0.5); // Hann coherent gain compensation
        for i in 0..n {
            let r_idx = (self.write_idx + i) % n;
            self.fft_buf[i] = Complex::new(self.ring[r_idx] * self.window[i], 0.0);
        }
        self.fft.process_with_scratch(&mut self.fft_buf, &mut self.scratch);

        self.avg_frames += 1;
        for b in 0..SPECTRUM_BAND_COUNT {
            let (lo, hi) = self.band_bin_ranges[b];
            let mut max_mag = 0.0_f32;
            for c in &self.fft_buf[lo..hi] {
                let mag = c.norm() * norm;
                if mag > max_mag {
                    max_mag = mag;
                }
            }
            let db = linear_to_db(max_mag).clamp(-90.0, 6.0);
            self.bands_db[b] = self.bands_db[b] * 0.45 + db * 0.55;
            self.avg_bands_lin[b] += f64::from(max_mag * max_mag);
        }
    }

    #[must_use]
    pub fn bands_db(&self) -> &[f32; SPECTRUM_BAND_COUNT] {
        &self.bands_db
    }

    #[must_use]
    pub fn band_centers_hz(&self) -> &[f32; SPECTRUM_BAND_COUNT] {
        &self.band_centers_hz
    }

    #[must_use]
    pub fn to_spectrum_bands(&self) -> Vec<SpectrumBand> {
        let frames = self.avg_frames.max(1) as f64;
        (0..SPECTRUM_BAND_COUNT)
            .map(|b| {
                let rms = (self.avg_bands_lin[b] / frames).sqrt() as f32;
                let db = if self.avg_frames == 0 {
                    self.bands_db[b]
                } else {
                    linear_to_db(rms).clamp(-90.0, 6.0)
                };
                SpectrumBand {
                    center_hz: self.band_centers_hz[b],
                    magnitude_db: db,
                }
            })
            .collect()
    }

    #[must_use]
    pub fn dominant_freq_hz(&self) -> f32 {
        let mut best_idx = 0usize;
        let mut best_val = f64::MIN;
        for (b, &val) in self.avg_bands_lin.iter().enumerate() {
            if val > best_val {
                best_val = val;
                best_idx = b;
            }
        }
        self.band_centers_hz[best_idx]
    }

    #[must_use]
    pub fn sample_rate(&self) -> f32 {
        self.sample_rate
    }
}

/// Energy-normalized cross-correlation over an entire programme or selected range.
#[derive(Default)]
pub struct ProgrammeCorrelation {
    cross: f64,
    left_energy: f64,
    right_energy: f64,
}

impl ProgrammeCorrelation {
    pub fn process(&mut self, left: &[f32], right: &[f32]) {
        for (&l, &r) in left.iter().zip(right) {
            let l = f64::from(sanitize_sample(l));
            let r = f64::from(sanitize_sample(r));
            self.cross += l * r;
            self.left_energy += l * l;
            self.right_energy += r * r;
        }
    }

    #[must_use]
    pub fn correlation(&self) -> Option<f32> {
        let denominator = (self.left_energy * self.right_energy).sqrt();
        (denominator > 0.).then(|| (self.cross / denominator).clamp(-1., 1.) as f32)
    }
}

/// Sliding stereo phase correlation estimator (-1.0..=1.0).
#[derive(Debug, Clone, Copy)]
pub struct CorrelationMeter {
    sum_lr: f64,
    sum_ll: f64,
    sum_rr: f64,
    decay: f64,
}

impl CorrelationMeter {
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let tau_samples = f64::from(sample_rate.max(8_000.0)) * 0.15;
        Self {
            sum_lr: 0.0,
            sum_ll: 0.0,
            sum_rr: 0.0,
            decay: (-1.0 / tau_samples).exp(),
        }
    }

    pub fn reset(&mut self) {
        self.sum_lr = 0.0;
        self.sum_ll = 0.0;
        self.sum_rr = 0.0;
    }

    pub fn process(&mut self, left: &[f32], right: &[f32]) {
        let n = left.len().min(right.len());
        let d = self.decay;
        let alpha = 1.0 - d;
        for i in 0..n {
            let l = f64::from(sanitize_sample(left[i]));
            let r = f64::from(sanitize_sample(right[i]));
            self.sum_lr = self.sum_lr * d + l * r * alpha;
            self.sum_ll = self.sum_ll * d + l * l * alpha;
            self.sum_rr = self.sum_rr * d + r * r * alpha;
        }
    }

    #[must_use]
    pub fn correlation(&self) -> f32 {
        let denom = (self.sum_ll * self.sum_rr).sqrt();
        if denom < 1.0e-12 {
            1.0
        } else {
            (self.sum_lr / denom).clamp(-1.0, 1.0) as f32
        }
    }
}

impl std::fmt::Debug for SpectrumAnalyzer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SpectrumAnalyzer")
            .field("sample_rate", &self.sample_rate)
            .field("fft_size", &self.fft_size)
            .finish()
    }
}

impl std::fmt::Debug for LoudnessMeter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoudnessMeter")
            .field("sample_rate", &self.sample_rate)
            .field("momentary_lufs", &self.momentary_lufs)
            .finish()
    }
}

/// Offline cross-track spectral masking analyzer comparing per-track 64-band spectra.
pub struct MaskingAnalyzer;

impl MaskingAnalyzer {
    #[must_use]
    pub fn analyze(
        tracks: &[(TrackId, String, [f32; SPECTRUM_BAND_COUNT])],
        centers_hz: &[f32; SPECTRUM_BAND_COUNT],
        independent: impl Fn(TrackId, TrackId) -> bool,
    ) -> Vec<MaskingHotspot> {
        let mut hotspots = Vec::new();
        for i in 0..tracks.len() {
            for j in (i + 1)..tracks.len() {
                let (id_a, ref name_a, ref spec_a) = tracks[i];
                let (id_b, ref name_b, ref spec_b) = tracks[j];
                if !independent(id_a, id_b) {
                    continue;
                }

                // Group contiguous colliding bands into cohesive frequency hotspot regions.
                let mut b = 0usize;
                while b < SPECTRUM_BAND_COUNT {
                    let clash = spec_a[b] > -42.0
                        && spec_b[b] > -42.0
                        && (spec_a[b] - spec_b[b]).abs() <= 6.5;
                    if !clash {
                        b += 1;
                        continue;
                    }
                    let start = b;
                    let mut peak_sev = 0.0_f32;
                    while b < SPECTRUM_BAND_COUNT
                        && spec_a[b] > -42.0
                        && spec_b[b] > -42.0
                        && (spec_a[b] - spec_b[b]).abs() <= 6.5
                    {
                        let min_lvl = spec_a[b].min(spec_b[b]);
                        let closeness = 1.0 - ((spec_a[b] - spec_b[b]).abs() / 6.5);
                        let level_weight = ((min_lvl + 42.0) / 30.0).clamp(0.0, 1.0);
                        peak_sev = peak_sev.max((closeness * 0.5 + level_weight * 0.5).clamp(0.05, 1.0));
                        b += 1;
                    }
                    let end = b - 1;
                    let f_lo = centers_hz[start] * 0.92;
                    let f_hi = centers_hz[end] * 1.08;
                    let center = ((f_lo * f_hi).sqrt()).round();
                    if peak_sev >= 0.25 {
                        hotspots.push(MaskingHotspot {
                            track_a_id: id_a,
                            track_a_name: name_a.clone(),
                            track_b_id: id_b,
                            track_b_name: name_b.clone(),
                            freq_low_hz: f_lo.round(),
                            freq_high_hz: f_hi.round(),
                            severity: peak_sev,
                            suggestion: format!(
                                "Spectral overlap near {center:.0} Hz between '{name_a}' and '{name_b}'. Compare in context before changing EQ."
                            ),
                        });
                    }
                }
            }
        }
        hotspots.sort_by(|a, b| b.severity.total_cmp(&a.severity));
        hotspots.truncate(12);
        hotspots
    }
}
