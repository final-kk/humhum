//! Small, bounded building blocks for the native instruments.
use std::f32::consts::TAU;

pub(super) fn lowpass(hz: f32, rate: f32) -> f32 {
    1. - (-TAU * hz.clamp(10., rate * 0.45) / rate).exp()
}

pub(super) fn loss(seconds: f32, rate: f32) -> f32 {
    (-1. / (seconds.max(0.0001) * rate)).exp()
}

pub(super) fn saturate(x: f32) -> f32 {
    x / (1. + x * x).sqrt()
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Noise(pub u32);
impl Noise {
    pub fn draw(&mut self) -> f32 {
        let mut n = self.0;
        n ^= n << 13;
        n ^= n >> 17;
        n ^= n << 5;
        self.0 = n;
        n as i32 as f32 / 2147483648.
    }
}

// A causal fractional travelling-wave tap. Reset only invalidates history;
// note-on cost is independent of the longest wavelength in the bank.
#[derive(Debug, Clone, Default)]
pub(super) struct Line {
    data: Box<[f32]>,
    head: usize,
    valid: usize,
}
impl Line {
    pub fn new(rate: f32) -> Self {
        Self {
            data: vec![0.; (rate / 7.).ceil() as usize + 4].into_boxed_slice(),
            ..Self::default()
        }
    }
    // Sample dispersed waves at four different effective propagation
    // distances. Difference pairs reject static deformation at both ports.
    pub fn radiation(&self, rate: f32) -> [f32; 2] {
        let a = self.tap(0.00273 * rate) - self.tap(0.00639 * rate);
        let b = self.tap(0.00413 * rate) - self.tap(0.00971 * rate);
        [0.19 * a - 0.064 * b, 0.18 * b - 0.055 * a]
    }
    pub fn clear(&mut self) {
        self.head = 0;
        self.valid = 0;
    }
    #[inline]
    pub fn put(&mut self, x: f32) {
        if let Some(s) = self.data.get_mut(self.head) {
            *s = if x.abs() > 1e-18 {
                x.clamp(-4., 4.)
            } else {
                0.
            };
            self.head += 1;
            if self.head == self.data.len() {
                self.head = 0;
            }
            self.valid = (self.valid + 1).min(self.data.len());
        }
    }
    #[inline]
    pub fn tap(&self, samples: f32) -> f32 {
        let d = samples.max(1.);
        let n = d as usize;
        if n >= self.valid {
            return 0.;
        }
        let i = if self.head >= n {
            self.head - n
        } else {
            self.head + self.data.len() - n
        };
        let j = if i == 0 { self.data.len() - 1 } else { i - 1 };
        self.data[i] + (d - n as f32) * (self.data[j] - self.data[i])
    }
}

#[derive(Clone, Copy, Default, Debug)]
pub(super) struct Resonance {
    x: f32,
    y: f32,
    c: f32,
    s: f32,
    drive: f32,
    pan: f32,
}
impl Resonance {
    pub fn new(rate: f32, hz: f32, seconds: f32, level: f32, pan: f32) -> Self {
        if hz > 0.46 * rate {
            return Self::default();
        }
        let r = loss(seconds, rate);
        let (s, c) = (TAU * hz / rate).sin_cos();
        Self {
            x: 0.,
            y: 0.,
            s: s * r,
            c: c * r,
            drive: 2. * (1. - r) * level,
            pan,
        }
    }
    #[inline]
    pub fn tick(&mut self, input: f32) -> (f32, f32) {
        let x = self.c * self.x - self.s * self.y + self.drive * input;
        self.y = self.s * self.x + self.c * self.y;
        self.x = x;
        if self.x.abs() + self.y.abs() < 1e-18 {
            self.x = 0.;
            self.y = 0.;
        }
        (self.x, self.y * self.pan)
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Body([Resonance; 5]);
impl Body {
    pub fn new(rate: f32, frequencies: [f32; 5]) -> Self {
        Self(std::array::from_fn(|i| {
            Resonance::new(
                rate,
                frequencies[i],
                [0.028, 0.019, 0.014, 0.009, 0.005][i],
                [0.72, 0.60, 0.47, 0.52, 0.42][i],
                [0.44, -0.65, 0.55, -0.74, 0.6][i],
            )
        }))
    }
    #[inline]
    pub fn radiate(&mut self, x: f32, amount: f32) -> [f32; 2] {
        let (mut mid, mut side) = (x, 0.);
        for r in &mut self.0 {
            let (a, b) = r.tick(x);
            mid += a * amount;
            side += b * amount;
        }
        [mid - side, mid + side]
    }
}

// Constant evaluation keeps the first note free of table initialisation
// and synchronisation. One full cycle, interpolated between neighbouring bins.
const SIZE: usize = 2048;
static SINE: [f32; SIZE] = {
    let step = std::f64::consts::TAU / SIZE as f64;
    let sq = step * step;
    let c = 1. - sq * (0.5 - sq / 24.);
    let s = step * (1. - sq * (1. / 6. - sq / 120.));
    let mut values = [0.; SIZE];
    let (mut x, mut y) = (1., 0.);
    let mut i = 0;
    while i < SIZE {
        values[i] = y as f32;
        (x, y) = (x * c - y * s, y * c + x * s);
        i += 1;
    }
    values
};

#[inline]
fn sample(index: usize, t: f32) -> f32 {
    let a = SINE[index & (SIZE - 1)];
    a + t * (SINE[(index + 1) & (SIZE - 1)] - a)
}

#[derive(Clone, Copy, Default, Debug)]
pub(super) struct Phase(pub f32);
impl Phase {
    #[inline]
    pub fn advance(&mut self, step: f32) -> f32 {
        let p = self.0 + step;
        self.0 = if p >= 1. { p - 1. } else { p };
        self.0
    }
    #[inline]
    pub fn sine(&mut self, step: f32) -> f32 {
        let pos = self.advance(step) * SIZE as f32;
        let index = pos as usize;
        sample(index, pos - index as f32)
    }

    #[inline]
    pub fn pair(&mut self, step: f32) -> (f32, f32) {
        let pos = self.advance(step) * SIZE as f32;
        let index = pos as usize;
        let t = pos - index as f32;
        (sample(index, t), sample(index + SIZE / 4, t))
    }
    // Cancel the discontinuity over the samples either side of the wrap.
    pub fn saw(&mut self, step: f32) -> f32 {
        if !(0.0..0.45).contains(&step) || step == 0. {
            return 0.;
        }
        let p = self.advance(step);
        let edge = if p < step {
            -(p / step - 1.).powi(2)
        } else if p > 1. - step {
            ((p - 1.) / step + 1.).powi(2)
        } else {
            0.
        };
        2. * p - 1. - edge
    }
}
