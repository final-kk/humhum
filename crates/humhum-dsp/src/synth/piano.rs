//! Struck strings and a shared, channel-local soundboard. All times are in seconds.
use super::{ChannelState, midi_to_hz};
use crate::sanitize_sample;
use humhum_schema::{NativeSynthConfig, NativeSynthPreset};
use std::f32::consts::{PI, TAU};

const PACKS: usize = 18;
const POLYPHONY: usize = 96;
const HARP_BASE: u8 = 48;
const HARP_KEYS: usize = 32;

#[derive(Clone, Copy, Default)]
struct BridgeFrame {
    left: f32,
    right: f32,
    drive: f32,
    direct: [f32; HARP_KEYS],
}

#[derive(Clone, Copy, Debug)]
struct Scale {
    hz: f32,
    stiffness: f32,
    spread: f32,
    strike: f32,
    hardness: f32,
    slope: f32,
    presence: f32,
    decay: f32,
    gain: f32,
    bridge: f32,
    pan: f32,
    strings: usize,
    partials: usize,
}

impl Scale {
    fn at(key: u8) -> Self {
        let p = f32::from(key.clamp(21, 108));
        // Hand-voiced breakpoints across wound bass, tenor, plain wire and treble.
        let anchors = [21., 36., 48., 60., 69., 84., 96., 108.];
        let i = anchors.partition_point(|&k| k < p).clamp(1, 7);
        let t = (p - anchors[i - 1]) / (anchors[i] - anchors[i - 1]);
        let curve = |a: [f32; 8]| a[i - 1] + (a[i] - a[i - 1]) * t;
        let cents = curve([-22., -8., -3., -0.9, 0., 3.5, 10., 26.]);
        Self {
            hz: midi_to_hz(key.min(127)) * 2f32.powf(cents / 1200.),
            stiffness: curve([0.35, 0.14, 0.11, 0.19, 0.32, 0.85, 2.1, 5.8]) * 0.001,
            spread: curve([0.85, 0.95, 1.2, 1.05, 0.9, 0.68, 0.52, 0.35]),
            strike: curve([0.143, 0.138, 0.126, 0.119, 0.115, 0.103, 0.092, 0.081]),
            hardness: curve([0.46, 0.55, 0.74, 1., 1.18, 1.55, 2.1, 2.8]),
            slope: curve([0.52, 0.79, 1.38, 1.9, 2.55, 3.9, 4.2, 4.4]),
            presence: curve([0., 0.6, 4.8, 14., 19., 1.4, 1., 0.]),
            decay: curve([6.6, 5.4, 4.1, 2.12, 1.08, 0.29, 0.22, 0.17]),
            gain: curve([0.81, 0.87, 0.94, 0.97, 1.12, 1.13, 0.83, 0.7]),
            bridge: curve([0.45, 0.68, 0.94, 1., 0.95, 0.8, 0.66, 0.55]),
            pan: curve([-0.23, -0.19, -0.12, -0.03, 0.05, 0.15, 0.21, 0.25]),
            strings: match key {
                0..=30 => 1,
                31..=44 => 2,
                _ => 3,
            },
            partials: curve([62., 51., 37., 24., 16., 9., 5., 3.]).round() as usize,
        }
    }
}

// Four independent damped rotations. Keeping both quadratures avoids the loss of
// tuning precision of a direct-form recurrence near DC at high sample rates.
#[derive(Clone, Copy, Debug, Default)]
#[repr(align(16))]
struct Modes {
    x: [f32; 4],
    y: [f32; 4],
    cos: [f32; 4],
    sin: [f32; 4],
    side: [f32; 4],
    quadrature: [f32; 4],
    drive_x: [f32; 4],
    drive_y: [f32; 4],
    omega: [f32; 4],
    radius: [f32; 4],
    life: u32,
}

impl Modes {
    fn tune(&mut self, bend: f32) {
        for i in 0..4 {
            let (s, c) = (self.omega[i] * bend).sin_cos();
            self.cos[i] = c * self.radius[i];
            self.sin[i] = s * self.radius[i];
        }
    }

    #[inline]
    fn push(&mut self, impulse: f32) {
        for i in 0..4 {
            self.x[i] += self.drive_x[i] * impulse;
            self.y[i] += self.drive_y[i] * impulse;
        }
    }

    #[inline(always)]
    fn tick(&mut self, mid: &mut [f32; 4], side: &mut [f32; 4]) {
        for i in 0..4 {
            let x = self.x[i];
            let y = self.y[i];
            mid[i] += x;
            side[i] += x * self.side[i] + y * self.quadrature[i];
            self.x[i] = x * self.cos[i] - y * self.sin[i];
            self.y[i] = y * self.cos[i] + x * self.sin[i];
        }
    }
}

// Normalised mass and compression. Scaling time by the impact speed leaves
// the quadratic spring equation invariant. The hysteresis term dissipates
// energy on rebound. Stop at separation so the hammer cannot pull the wire.
#[derive(Clone, Debug, Default)]
struct Hammer {
    compression: f32,
    speed: f32,
    step: f32,
}

impl Hammer {
    fn new(rate: f32, duration: f32) -> Self {
        Self {
            compression: 0.,
            speed: 1.,
            step: (3.3 / (duration * rate)).min(0.44),
        }
    }

    #[inline]
    fn impulse(&mut self) -> f32 {
        self.compression += self.speed * self.step;
        if self.compression <= 0. {
            self.step = 0.;
            return 0.;
        }
        let impulse = self.step * self.compression.powi(2) * (1. + 0.38 * self.speed);
        self.speed -= impulse;
        impulse * 0.56
    }
}

#[derive(Clone, Debug, Default)]
struct Strike {
    modes: [Modes; PACKS],
    count: usize,
    channel: u8,
    pitch: u8,
    age: u64,
    down: bool,
    frame: u32,
    rate: f32,
    bend: f32,
    pressure: f32,
    rise: f32,
    rise_step: f32,
    bloom: f32,
    bloom_rate: f32,
    release: f32,
    damping: f32,
    damper: f32,
    retrigger: f32,
    gain: f32,
    pan: f32,
    bridge: f32,
    hammer: Hammer,
    noise: u32,
    felt: f32,
    thud: f32,
    cloth: f32,
    low: f32,
    impact: f32,
    contact: f32,
    attack_noise: f32,
    noise_loss: f32,
    lift: f32,
    lift_loss: f32,
    last: [f32; 2],
    fade: [f32; 2],
    fade_loss: f32,
}

pub(super) struct Hit<'a> {
    pub channel: u8,
    pub pitch: u8,
    pub velocity: f32,
    pub age: u64,
    pub config: &'a NativeSynthConfig,
    pub attack: f32,
    pub brightness: f32,
    pub bend: f32,
}

fn finite(v: f32, default: f32) -> f32 {
    if v.is_finite() { v } else { default }
}

impl Strike {
    fn start(&mut self, hit: Hit<'_>, scale: Scale, rate: f32, motion: f32) {
        let cfg = hit.config;
        let felt = cfg.preset == NativeSynthPreset::FeltPiano;
        let v = (hit.velocity - motion.clamp(-0.06, 0.06)).clamp(0.01, 1.);
        let brightness = (finite(cfg.brightness, 0.55) + hit.brightness).clamp(0., 1.);
        let hard = scale.hardness * (0.65 + 0.65 * brightness) * if felt { 0.73 } else { 1. };
        let contact = (0.000285 / (hard * v.cbrt())).min(0.52 / scale.hz);
        self.hammer = Hammer::new(rate, contact);
        let cutoff = finite(cfg.cutoff_hz, 4600.).clamp(300., 20000.);
        let decay = scale.decay
            * (finite(cfg.decay_ms, 2100.) / 2100.).clamp(0.15, 3.)
            * (0.92 + 2. * finite(cfg.sustain, 0.04).clamp(0., 1.));
        let split = scale.spread * finite(cfg.detune_cents, 1.4).clamp(-12., 12.);
        let mut energy = 0.;
        let mut used = 0;
        self.modes.fill(Modes::default());
        for n in 1..=scale.partials {
            let k = n as f32;
            let f = scale.hz * k * ((1. + scale.stiffness * k * k) / (1. + scale.stiffness)).sqrt();
            if f > rate * 0.425 {
                break;
            }
            // Project a point force onto the wire. A small finite footprint
            // and the second termination break up deep strike-position nulls.
            let position =
                (PI * k * scale.strike).sin() + 0.13 * (PI * k * (scale.strike + 0.037)).sin();
            let z = f / cutoff;
            let radiation = 1. / (1. + (78. / f).powi(6)).sqrt();
            let texture = 1. + 0.22 * (0.027 * f).sin() + 0.15 * (0.057 * f + k).cos();
            let upper = (k - 1.) / (k + 2.);
            let bite = 1. + upper * (v.powi(2) * (1. + brightness) - 1.);
            let edge = (f / 2900.).ln() / 0.33;
            let lobe = (-0.5 * edge * edge).exp();
            let projection =
                1. + 2.2 * f / (f + 950.) * upper + lobe * upper * v.sqrt() * scale.presence;
            let weight = position * radiation * texture * projection * bite
                / (k.powf(scale.slope + if felt { 0.35 } else { 0. }) * (1. + z * z));
            energy += weight * weight;
            let slow = (1. + 0.025 * (k - 1.)) / decay
                + (1. - 1. / k) * (0.00019 * f + 0.000000041 * f * f);
            let branches = if n <= 6 {
                scale.strings.max(2)
            } else if n <= 10 {
                2
            } else {
                1
            };
            // Bridge impedance and path length affect both quadratures.
            let phase = 0.00061 * TAU * f + 1.35 * (0.021 * f).sin() - z.atan();
            let width_phase = 0.37 * (0.008 * f + 0.4 * k).sin();
            for b in 0..branches {
                let Some(group) = self.modes.get_mut(used / 4) else {
                    break;
                };
                let i = used % 4;
                let (share, offset, loss, width) = match (branches, b) {
                    (1, _) => (1., 0., 1.3, 0.),
                    (2, 0) => (0.68, 0., 1.55, -0.14),
                    (2, _) => (
                        0.32,
                        if scale.strings == 1 { 0.31 } else { 0.79 },
                        0.76,
                        0.32,
                    ),
                    (_, 0) => (0.54, 0., 1.95, 0.),
                    (_, 1) => (0.25, -0.64, 0.8, -0.55),
                    _ => (0.21, 0.95, 0.95, 0.59),
                };
                let freq = f * 2f32
                    .powf(offset * split * (1. + 0.27 * (k * 1.8 + 0.006 * f).cos()) / 1200.);
                let alpha = (slow * loss
                    + if b == 0 {
                        scale.bridge * (1.52 + 0.0005 * f + 0.0033 * scale.hz)
                    } else {
                        0.
                    })
                    * (1. + 0.32 * (f * 0.021).cos());
                let (s, c) = (phase + offset * (0.24 + 0.65 * (0.017 * f).sin())).sin_cos();
                let amp = weight * share;
                group.drive_x[i] = amp * c;
                group.drive_y[i] = amp * s;
                group.side[i] = width + 0.24 * (f * 0.0061 + k).sin();
                group.quadrature[i] = width_phase;
                group.omega[i] = TAU * freq / rate;
                group.radius[i] = (-alpha / rate).exp();
                group.life = group.life.max((rate * 11. / alpha) as u32);
                used += 1;
            }
        }
        self.count = used.div_ceil(4);
        for m in self.modes.iter_mut().take(self.count) {
            m.tune(hit.bend)
        }
        self.fade = if self.channel == hit.channel {
            self.last
        } else {
            [0.; 2]
        };
        self.fade_loss = (-800. / rate).exp();
        self.last = [0.; 2];
        self.age = hit.age;
        self.down = true;
        self.channel = hit.channel;
        self.pitch = hit.pitch;
        self.pressure = 0.;
        self.frame = 0;
        self.rate = rate;
        self.bend = hit.bend;
        self.pan = scale.pan;
        self.bridge = scale.bridge * (0.7 + 3.75 * finite(cfg.resonance, 0.08).clamp(0., 1.));
        self.gain = scale.gain * (0.043 * v + 0.096 * v.powf(1.8)) / energy.sqrt().max(0.001);
        self.rise = 0.;
        self.rise_step = 1.
            / (rate
                * (0.001 * finite(cfg.attack_ms, 3.).clamp(0.2, 300.) * hit.attack
                    + 0.071 / scale.hz.sqrt()));
        // The low modes take longer to radiate through the bridge than
        // the upper partials of the initial pressure wave.
        self.bloom = 0.87;
        self.bloom_rate = (-(54. + 0.15 * scale.hz) / rate).exp();
        self.release = 6.9 / (0.001 * finite(cfg.release_ms, 520.).clamp(20., 5000.))
            * (0.74 + 0.0045 * f32::from(hit.pitch));
        self.damping = 1.;
        self.damper = 0.;
        self.retrigger = 1.;
        self.noise =
            0x992538ab ^ (hit.age as u32).wrapping_mul(0xa3d7131d) ^ (u32::from(hit.pitch) << 12);
        self.felt = 0.;
        self.thud = 0.;
        self.cloth = 0.;
        self.low = 0.;
        self.impact = v * (0.26 + 0.26 * v) * rate / 48000.;
        self.lift = 0.;
        self.contact = 1. - (-TAU * 0.43 / (contact * rate)).exp();
        self.attack_noise = (0.065 * v + 0.167 * v.powi(2))
            * (700. / scale.hz).clamp(0.4, 1.)
            * (rate / 48000.).sqrt();
        self.noise_loss = (-1. / (rate * (0.076 + contact * 3.))).exp();
        self.lift_loss = (-88. / rate).exp();
    }

    fn release_key(&mut self) {
        if self.down {
            self.lift = 0.0009 * self.damping;
            self.down = false;
        }
    }

    fn render(&mut self, ch: &ChannelState, bus: &mut [BridgeFrame]) {
        let direct = self.pitch.checked_sub(HARP_BASE).map(usize::from);
        if self.bend != ch.pitch_ratio {
            self.bend = ch.pitch_ratio;
            for m in self.modes.iter_mut().take(self.count) {
                m.tune(self.bend)
            }
        }
        let closed = if self.down {
            0.
        } else {
            (1. - ch.pedal).powi(2) * ((89. - f32::from(self.pitch)) / 5.).clamp(0., 1.)
        };
        let target = closed * self.release / self.rate;
        let smoothing = 1. - (-175. / self.rate).exp();
        let wood = 1. - (-TAU * 438. / self.rate).exp();
        let bass = 1. - (-TAU * 105. / self.rate).exp();
        let pressure = 1. + 0.17 * ch.pressure.max(self.pressure);
        for sample in bus {
            if self.count == 0 {
                break;
            }
            let mut impulse = 0.;
            if self.hammer.step != 0. {
                impulse = self.hammer.impulse();
                for m in self.modes.iter_mut().take(self.count) {
                    m.push(impulse);
                }
            }
            let mut mid = [0.; 4];
            let mut side = [0.; 4];
            let mut modes = self.modes.iter_mut().take(self.count);
            if self.bloom > 1e-5 {
                for m in modes.by_ref().take(2) {
                    m.tick(&mut mid, &mut side);
                }
                for i in 0..4 {
                    mid[i] *= 1. - self.bloom;
                    side[i] *= 1. - self.bloom;
                }
                self.bloom *= self.bloom_rate;
            }
            for m in modes {
                m.tick(&mut mid, &mut side);
            }
            self.rise = (self.rise + self.rise_step).min(1.);
            self.damper += smoothing * (target - self.damper);
            self.damping *= (1. - self.damper) * self.retrigger;
            let envelope = self.rise * (2. - self.rise) * self.damping;
            let mut noise = 0.;
            if self.attack_noise + self.lift > 1e-7 {
                let mut x = self.noise;
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                self.noise = x;
                self.felt += self.contact * (x as i32 as f32 / 2147483648. - self.felt);
                self.cloth += self.contact * (self.felt - self.cloth);
                self.thud += wood
                    * (self.cloth * self.attack_noise + impulse * self.impact * 1.55 - self.thud);
                self.low += bass * (self.thud - self.low);
                noise += (self.thud - self.low) * 1.6
                    + self.cloth * (0.06 * self.attack_noise * envelope + self.lift);
                self.attack_noise *= self.noise_loss;
                self.lift *= self.lift_loss;
                if self.attack_noise < 1e-9 {
                    self.attack_noise = 0.;
                }
            }
            let gain = pressure * self.gain * envelope;
            let center = mid.iter().sum::<f32>() * gain + noise;
            let width = side.iter().sum::<f32>() * gain + center * self.pan;
            self.last = [center - width + self.fade[0], center + width + self.fade[1]];
            sample.left += self.last[0];
            sample.right += self.last[1];
            let drive = center * self.bridge;
            sample.drive += drive;
            if let Some(input) = direct.and_then(|i| sample.direct.get_mut(i)) {
                *input += drive;
            }
            self.frame += 1;
            if self.frame < (self.rate * 0.025) as u32 {
                self.fade[0] *= self.fade_loss;
                self.fade[1] *= self.fade_loss;
            } else {
                self.fade = [0.; 2]
            }
            if self.frame & 63 == 0 {
                // Some split components die much earlier than their pack.
                // Flush both quadratures together, never at a zero crossing.
                if self.frame > self.rate as u32 {
                    for modes in self.modes.iter_mut().take(self.count) {
                        for i in 0..4 {
                            if modes.x[i].abs() + modes.y[i].abs() < 1e-16 {
                                modes.x[i] = 0.;
                                modes.y[i] = 0.;
                            }
                        }
                    }
                }
                while self.count > 0 && self.modes[self.count - 1].life < self.frame {
                    self.count -= 1;
                }
                if self.damping < 0.00001 || self.frame > (self.rate * 36.) as u32 {
                    self.count = 0
                }
                if self.count == 0 {
                    self.last = [0.; 2];
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Resonator {
    x: f32,
    y: f32,
    cos: f32,
    sin: f32,
    send: f32,
    side: f32,
}

impl Resonator {
    fn new(rate: f32, hz: f32, loss: f32, side: f32) -> Self {
        let (s, c) = (TAU * hz / rate).sin_cos();
        let r = (-loss / rate).exp();
        Self {
            cos: c * r,
            sin: s * r,
            send: 2. * (1. - r),
            side,
            ..Self::default()
        }
    }
    #[inline]
    fn excite(&mut self, input: f32) {
        let x = self.x * self.cos - self.y * self.sin + self.send * input;
        self.y = self.y * self.cos + self.x * self.sin;
        self.x = x;
        if self.x.abs() + self.y.abs() < 1e-20 {
            self.x = 0.;
            self.y = 0.;
        }
    }
}

// Short travelling paths inside the instrument. Each return mixes into
// all four paths through a norm-preserving Householder reflection. The
// individual path losses keep the loop contractive even at DC.
#[derive(Clone, Debug)]
struct Path {
    delay: Box<[f32]>,
    cursor: usize,
    loss: f32,
    filter: f32,
}

impl Path {
    fn new(rate: f32, time: f32) -> Self {
        Self {
            delay: vec![0.; (rate * time).round().max(1.) as usize].into_boxed_slice(),
            cursor: 0,
            loss: (-35. * time).exp(),
            filter: 0.,
        }
    }

    fn read(&mut self, color: f32) -> f32 {
        let value = self.delay[self.cursor];
        self.filter += color * (value - self.filter);
        if self.filter.abs() < 1e-20 {
            self.filter = 0.;
        }
        self.filter * self.loss
    }

    fn write(&mut self, value: f32) {
        self.delay[self.cursor] = value;
        self.cursor += 1;
        if self.cursor >= self.delay.len() {
            self.cursor = 0;
        }
    }
}

#[derive(Clone, Debug)]
struct Board {
    paths: [Path; 4],
    color: f32,
    wood: [Resonator; 6],
    harp: [Resonator; HARP_KEYS],
    tail: u32,
}

impl Board {
    fn new(rate: f32) -> Self {
        Self {
            paths: [0.00291, 0.00533, 0.00871, 0.01231].map(|t| Path::new(rate, t)),
            color: 1. - (-TAU * 5150. / rate).exp(),
            wood: std::array::from_fn(|i| {
                Resonator::new(
                    rate,
                    [97., 151., 232., 391., 643., 1137.][i],
                    21. + i as f32 * 11.,
                    if i % 2 == 0 { 0.62 } else { -0.53 },
                )
            }),
            harp: std::array::from_fn(|i| {
                Resonator::new(
                    rate,
                    Scale::at(HARP_BASE + i as u8).hz,
                    4.8,
                    (i as f32 * 2.1).cos() * 0.7,
                )
            }),
            tail: 0,
        }
    }

    fn clear(&mut self) {
        self.tail = 0;
        for path in &mut self.paths {
            path.filter = 0.;
            path.cursor = 0;
            path.delay.fill(0.);
        }
        for r in self.wood.iter_mut().chain(&mut self.harp) {
            r.x = 0.;
            r.y = 0.;
        }
    }

    fn radiate(&mut self, sample: &BridgeFrame, pedal: f32, open: u32) -> [f32; 2] {
        let drive = sample.drive;
        let [a, b, c, d] = self.paths.each_mut().map(|p| p.read(self.color));
        let reflection = 0.5 * (a + b + c + d);
        let launch = 0.24 * drive;
        for (path, signal) in
            self.paths
                .iter_mut()
                .zip([a + launch, b - launch, c + launch, d + launch])
        {
            path.write(signal - reflection);
        }
        let mut mid = 0.52 * (a - b + c + d);
        let mut side = 0.51 * (a + b + c - d);
        for r in &mut self.wood {
            r.excite(drive);
            mid += r.x * 0.19;
            side += r.y * r.side * 0.19;
        }
        // Couple distinct strings in the middle register. Remove the local
        // force so a held note never doubles itself through its own resonance.
        for (i, (r, own)) in self.harp.iter_mut().zip(&sample.direct).enumerate() {
            let amount = if open & (1 << i) != 0 { 1. } else { pedal };
            r.excite((drive - *own) * amount);
            mid += r.x * 0.11;
            side += r.y * r.side * 0.13;
        }
        [sample.left + mid - side, sample.right + mid + side]
    }
}

#[derive(Debug, Clone)]
pub(super) struct Piano {
    rate: f32,
    keys: Box<[Scale]>,
    strikes: Box<[Strike]>,
    boards: Box<[Board]>,
}

impl Piano {
    pub fn new(rate: f32, full: bool) -> Self {
        Self {
            rate,
            keys: (0..128).map(Scale::at).collect(),
            strikes: vec![Strike::default(); if full { POLYPHONY } else { 8 }].into_boxed_slice(),
            boards: vec![Board::new(rate); 16].into_boxed_slice(),
        }
    }

    pub fn full(&self) -> bool {
        self.strikes.len() == POLYPHONY
    }

    pub fn reset(&mut self) {
        for voice in &mut self.strikes {
            voice.count = 0;
            voice.age = 0;
            voice.down = false;
            voice.last = [0.; 2];
        }
        for board in &mut self.boards {
            board.clear()
        }
    }

    pub fn strike(&mut self, hit: Hit<'_>) {
        let Some(&scale) = self.keys.get(usize::from(hit.pitch)) else {
            return;
        };
        let mut motion = 0.;
        for voice in &mut self.strikes {
            if voice.count > 0 && voice.pitch == hit.pitch && voice.channel == hit.channel {
                // Project the rotating state back onto the force axis at the
                // contact point, without the listener's stereo radiation.
                let mut velocity = 0.;
                for m in voice.modes.iter().take(voice.count) {
                    for i in 0..4 {
                        velocity += m.x[i] * m.drive_x[i] + m.y[i] * m.drive_y[i];
                    }
                }
                motion += velocity * voice.gain.powi(2) * voice.damping * 6.;
                // Transfer residual motion through the collision, and shorten
                // the previous ring even with the sustain pedal fully open.
                voice.retrigger = (-14. / self.rate).exp();
            }
        }
        let Some(slot) = self
            .strikes
            .iter_mut()
            .min_by_key(|s| (s.count != 0, s.count != 0 && s.down, s.age))
        else {
            return;
        };
        slot.start(hit, scale, self.rate, motion);
    }

    pub fn release_oldest_before(&mut self, channel: u8, pitch: u8, before: Option<u64>) -> bool {
        if let Some(key) = self
            .strikes
            .iter_mut()
            .filter(|s| s.down && s.pitch == pitch && s.channel == channel)
            .min_by_key(|s| s.age)
            && before.is_none_or(|age| key.age < age)
        {
            key.release_key();
            return true;
        }
        false
    }

    pub fn release(&mut self, channel: Option<u8>, kill: bool) {
        for v in &mut self.strikes {
            if channel.is_none_or(|c| c == v.channel) {
                if kill {
                    v.count = 0;
                    v.down = false;
                    v.last = [0.; 2];
                } else {
                    v.release_key()
                }
            }
        }
        if kill
            && let Some(c) = channel
            && let Some(b) = self.boards.get_mut(usize::from(c.saturating_sub(1)))
        {
            b.clear()
        }
    }

    pub fn pressure(&mut self, ch: u8, key: u8, value: f32) {
        for v in &mut self.strikes {
            if v.channel == ch && v.pitch == key {
                v.pressure = value
            }
        }
    }

    pub fn render(&mut self, channels: &[ChannelState; 16], l: &mut [f32], r: &mut [f32]) {
        let mut active = 0u16;
        let mut open = [0u32; 16];
        for v in &self.strikes {
            if let Some(index) = v.channel.checked_sub(1).map(usize::from)
                && let Some(mask) = open.get_mut(index)
            {
                if v.count != 0 {
                    active |= 1 << index;
                }
                if v.down
                    && let Some(note) = v.pitch.checked_sub(HARP_BASE)
                    && usize::from(note) < HARP_KEYS
                {
                    *mask |= 1 << note;
                }
            }
        }
        for (i, (board, ch)) in self.boards.iter_mut().zip(channels).enumerate() {
            let sounding = active & (1 << i) != 0;
            if !sounding && board.tail == 0 {
                continue;
            }
            let gain = ch.volume * ch.expression;
            for (left, right) in l.chunks_mut(64).zip(r.chunks_mut(64)) {
                let mut bus = [BridgeFrame::default(); 64];
                let len = left.len().min(right.len());
                if sounding {
                    for voice in &mut self.strikes {
                        if voice.count != 0 && usize::from(voice.channel) == i + 1 {
                            voice.render(ch, &mut bus[..len]);
                        }
                    }
                }
                for ((a, b), s) in left.iter_mut().zip(right).zip(&bus) {
                    if s.drive != 0. || s.left != 0. || s.right != 0. {
                        board.tail = (self.rate * 3.) as u32
                    }
                    if board.tail == 0 {
                        continue;
                    }
                    let [x, y] = board.radiate(s, ch.pedal, open[i]);
                    *a = sanitize_sample(*a + x * gain);
                    *b = sanitize_sample(*b + y * gain);
                    board.tail -= 1;
                    if board.tail == 0 {
                        board.clear()
                    }
                }
            }
        }
    }
}
