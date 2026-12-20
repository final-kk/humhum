//! Hard-real-time safety utilities: NaN/Inf/denormal sanitization and parameter smoothing.

#[inline]
#[must_use]
pub fn sanitize_sample(x: f32) -> f32 {
    if !x.is_finite() || x.abs() < 1.0e-18 {
        0.0
    } else {
        x.clamp(-8.0, 8.0)
    }
}

#[inline]
#[must_use]
pub fn db_to_linear(db: f32) -> f32 {
    if !db.is_finite() || db <= -90.0 {
        0.0
    } else {
        10.0_f32.powf(db * 0.05)
    }
}

#[inline]
#[must_use]
pub fn linear_to_db(lin: f32) -> f32 {
    let abs = lin.abs();
    if !abs.is_finite() || abs <= 1.0e-5 {
        -100.0
    } else {
        20.0 * abs.log10()
    }
}

/// One-pole exponential parameter smoother preventing zipper noise without heap allocations.
#[derive(Debug, Clone, Copy)]
pub struct SmoothedParam {
    current: f32,
    target: f32,
    coeff: f32,
}

impl SmoothedParam {
    #[must_use]
    pub fn new(initial: f32, sample_rate: f32, time_ms: f32) -> Self {
        let mut s = Self {
            current: initial,
            target: initial,
            coeff: 0.99,
        };
        s.set_time(sample_rate, time_ms);
        s
    }

    pub fn set_time(&mut self, sample_rate: f32, time_ms: f32) {
        let sr = sample_rate.max(1.0);
        let tau = (time_ms.max(0.1) * 0.001) * sr;
        self.coeff = (-1.0 / tau).exp();
    }

    pub fn set_target(&mut self, target: f32) {
        if target.is_finite() {
            self.target = target;
        }
    }

    pub fn reset(&mut self, val: f32) {
        let v = if val.is_finite() { val } else { 0.0 };
        self.current = v;
        self.target = v;
    }

    #[inline]
    pub fn advance(&mut self) -> f32 {
        self.current = self.target + self.coeff * (self.current - self.target);
        if (self.current - self.target).abs() < 1.0e-6 {
            self.current = self.target;
        }
        self.current
    }

    #[inline]
    #[must_use]
    pub fn current(&self) -> f32 {
        self.current
    }
}
