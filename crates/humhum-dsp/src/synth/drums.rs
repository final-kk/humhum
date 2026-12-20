//! Independent one-shot skins, shells, wires and metal. Key-up does not
//! shorten a sounding head; pedal closure and re-strikes come from the bank.
use super::acoustic::{Noise, Phase, Resonance, loss, lowpass};
use super::{Frame, P, Start};
use std::f32::consts::TAU;

#[derive(Clone, Copy, Debug, Default)]
struct Mode {
    x: f32,
    y: f32,
    c: f32,
    s: f32,
    pan: f32,
}
impl Mode {
    fn new(rate: f32, hz: f32, decay: f32, amplitude: f32, pan: f32, phase: f32) -> Self {
        if hz > rate * 0.435 {
            return Self::default();
        }
        let (s, c) = (TAU * hz / rate).sin_cos();
        let radius = loss(decay, rate);
        let (x, y) = phase.sin_cos();
        Self {
            x: x * amplitude,
            y: y * amplitude,
            s: s * radius,
            c: c * radius,
            pan,
        }
    }
    #[inline]
    fn tick(&mut self) -> f32 {
        let x = self.x;
        self.x = x * self.c - self.y * self.s;
        self.y = x * self.s + self.y * self.c;
        x
    }
}

#[derive(Debug, Clone)]
pub(super) struct Drum {
    modes: [Mode; 18],
    count: usize,
    head: Phase,
    base: f32,
    bend: f32,
    bend_loss: f32,
    skin: f32,
    skin_loss: f32,
    snap: f32,
    snap_loss: f32,
    noise: f32,
    noise_loss: f32,
    low: f32,
    high: f32,
    lp: f32,
    hp: f32,
    shimmer: f32,
    sympathetic: [Resonance; 3],
    sweep: f32,
    sweep_loss: f32,
    brush: f32,
    pan: f32,
    metal: bool,
    wires: bool,
    frames: u32,
    rate: f32,
}

impl Drum {
    pub fn new(s: &Start) -> Self {
        let mut rng = Noise(s.seed.max(1));
        let jazz = s.preset == P::SoftJazzKit;
        let key = s.key;
        let v = s.velocity;
        let edge = (0.45 + 0.4 * s.brightness + 0.45 * v) * if jazz { 0.68 } else { 1. };
        let kick = matches!(key, 35 | 36);
        let wires = matches!(key, 38..=40);
        let hat = matches!(key, 42 | 44 | 46);
        let metal = matches!(
            key,
            42 | 44 | 46 | 49 | 51..=55 | 57 | 59 | 69 | 70 | 80 | 81
        );
        let rim = matches!(key, 37 | 56 | 58 | 75..=77);
        let tom = matches!(key, 41 | 43 | 45 | 47 | 48 | 50);
        let base = match key {
            35 => 48.,
            36 => 54.,
            37 => 418.,
            38 => 181.,
            39 => 348.,
            40 => 207.,
            41 => 81.,
            43 => 97.,
            45 => 116.,
            47 => 138.,
            48 => 162.,
            50 => 191.,
            56 => 552.,
            58 => 376.,
            60..=68 => 225. + f32::from(68 - key) * 31.,
            _ => 275. + f32::from(key % 17) * 27.,
        } * if jazz { 1.115 } else { 1. };
        let sustain = match key {
            35 | 36 => 0.128,
            37 => 0.028,
            38..=40 => {
                if jazz {
                    0.125
                } else {
                    0.09
                }
            }
            42 => 0.039,
            44 => 0.021,
            46 => 0.245,
            49 | 52 | 57 => 0.58,
            51 | 53 | 59 => 0.48,
            54 | 55 => 0.182,
            69 | 70 => 0.052,
            _ if tom => 0.163,
            _ => 0.090,
        } * (0.87 + 0.18 * v)
            * (0.61 + 1.9 * s.decay);
        let pan = match key {
            42 | 44 | 46 => -0.23,
            49 => -0.28,
            51 | 53 | 59 => 0.3,
            57 => 0.24,
            _ if tom => (136. - base) * 0.004,
            _ => 0.,
        };
        let point = rng.draw();
        let mut modes = [Mode::default(); 18];
        let count = if metal {
            18
        } else if kick {
            4
        } else {
            8
        };
        let pitch = 1. + 0.007 * point;
        if metal {
            let center = match key {
                42 | 44 | 46 => 6150.,
                51 | 59 => 3450.,
                53 => 2580.,
                55 => 5200.,
                _ => 3980.,
            };
            let spread = if key == 53 { 0.29 } else { 0.9 };
            for (i, m) in modes.iter_mut().enumerate() {
                let band = (i as f32 + 0.5 + 0.43 * rng.draw()) / 18.;
                let hz = center * 2f32.powf(spread * (3.4 * band - 1.61));
                let level = if hat {
                    0.011
                } else if key == 53 {
                    0.025
                } else {
                    0.014
                };
                *m = Mode::new(
                    s.rate,
                    hz,
                    sustain * (1.21 - 0.63 * band) * (1. + 0.2 * rng.draw()),
                    level * (1.24 - band * 0.72) * edge,
                    rng.draw() * 0.74,
                    TAU * rng.draw(),
                );
            }
        } else {
            let ratios = if wires {
                // Two tensioned heads and the air modes between them.
                [1.19, 1.62, 1.79, 2.24, 2.52, 3.33, 4.11, 5.62]
            } else if kick {
                [1.46, 2.3, 3.73, 6.81, 0., 0., 0., 0.]
            } else if rim {
                [1.32, 2.63, 3.25, 4.06, 5.17, 5.93, 7.24, 8.1]
            } else {
                [1.54, 2.09, 2.39, 2.86, 3.22, 3.77, 4.53, 5.24]
            };
            for (i, m) in modes.iter_mut().take(count).enumerate() {
                let k = i as f32;
                let weight = if kick {
                    0.116
                } else if tom {
                    0.123
                } else {
                    0.134
                };
                *m = Mode::new(
                    s.rate,
                    base * ratios[i] * pitch,
                    sustain / (1.25 + 0.44 * k),
                    weight * edge * (1. + 0.21 * rng.draw()) / (1. + 0.55 * k),
                    0.29 * rng.draw(),
                    0.37 * rng.draw(),
                );
            }
        }
        let cutoff = if metal {
            13300.
        } else if wires {
            9400.
        } else if kick {
            3400.
        } else {
            5500.
        };
        let floor = if metal {
            if hat { 3950. } else { 1750. }
        } else if wires {
            875.
        } else {
            270.
        };
        let skin = if metal {
            0.
        } else if kick {
            0.39
        } else if wires {
            if jazz { 0.129 } else { 0.176 }
        } else if rim {
            0.136
        } else {
            0.286
        };
        let noise = if hat {
            0.19
        } else if metal {
            if matches!(key, 51 | 53 | 59) {
                0.105
            } else {
                0.173
            }
        } else if wires {
            0.315
        } else if kick {
            0.106
        } else {
            0.115
        };
        Self {
            modes,
            count,
            head: Phase(0.),
            base: base * pitch / s.rate,
            bend: if kick {
                1.34 + 1.22 * v
            } else if tom {
                0.19 + 0.09 * v
            } else {
                0.095 * v
            },
            bend_loss: loss(if kick { 0.013 } else { 0.023 }, s.rate),
            skin,
            skin_loss: loss(sustain, s.rate),
            snap: (if kick {
                0.35
            } else if metal {
                0.12
            } else {
                0.27
            }) * edge,
            snap_loss: loss(if jazz { 0.006 } else { 0.003 }, s.rate),
            noise: noise * edge * (s.rate / 48000.).sqrt(),
            noise_loss: loss(
                sustain
                    * if metal {
                        0.87
                    } else if wires {
                        0.98
                    } else {
                        0.246
                    },
                s.rate,
            ),
            low: 0.,
            high: 0.,
            lp: lowpass(cutoff * edge, s.rate),
            hp: lowpass(floor, s.rate),
            shimmer: 0.,
            sympathetic: std::array::from_fn(|i| {
                let hz = if metal {
                    [1710., 3200., 5120.][i]
                } else if kick {
                    [105., 213., 485.][i]
                } else {
                    [147., 367., 814.][i]
                };
                Resonance::new(
                    s.rate,
                    hz,
                    0.014 + 0.007 * i as f32,
                    if metal { 1.2 } else { 0.56 },
                    [-0.55, 0.64, -0.4][i],
                )
            }),
            sweep: 1.,
            sweep_loss: loss(if metal { 0.099 } else { 0.024 }, s.rate),
            brush: if jazz && wires { 0.79 } else { 0. },
            pan,
            metal,
            wires,
            frames: (s.rate * sustain * 9.) as u32,
            rate: s.rate,
        }
    }

    pub fn tick(&mut self, f: &Frame) -> ([f32; 2], bool) {
        let mut mid = 0.;
        let mut side = 0.;
        for m in self.modes.iter_mut().take(self.count) {
            let x = m.tick();
            mid += x;
            side += x * m.pan;
        }
        if !self.metal {
            mid += self.skin * self.head.sine(self.base * (1. + self.bend));
            self.skin *= self.skin_loss;
            self.bend *= self.bend_loss;
        }
        self.low += self.lp * (f.noise - self.low);
        self.high += self.hp * (self.low - self.high);
        let air = self.low - self.high;
        let tension = if self.wires {
            0.67 + 1.95 * mid.abs().min(0.6)
        } else {
            1.
        };
        let opening = 1. - self.brush * self.sweep;
        let wash = air * self.noise * tension * opening;
        self.sweep *= self.sweep_loss;
        if self.sweep < 1e-9 {
            self.sweep = 0.;
        }
        if self.metal {
            side += 0.36 * self.shimmer;
            self.shimmer = wash;
            mid *= 0.75 + 0.44 * self.sweep;
        }
        let surface = wash + self.snap * air * opening;
        let coupled = surface + mid * if self.metal { 0.35 } else { 0.68 };
        for r in &mut self.sympathetic {
            let (x, y) = r.tick(coupled);
            mid += x;
            side += y;
        }
        mid += surface;
        self.snap *= self.snap_loss;
        self.noise *= self.noise_loss;
        if self.snap < 1e-10 {
            self.snap = 0.;
        }
        if self.bend < 1e-10 {
            self.bend = 0.;
        }
        self.frames = self.frames.saturating_sub(1);
        if self.frames & 127 == 0 {
            for m in self.modes.iter_mut().take(self.count) {
                if m.x.abs() + m.y.abs() < 1e-16 {
                    m.x = 0.;
                    m.y = 0.;
                }
            }
        }
        side += mid * self.pan;
        let tail = 0.9 * (self.frames as f32 / (0.012 * self.rate)).min(1.);
        ([(mid - side) * tail, (mid + side) * tail], self.frames == 0)
    }
}
