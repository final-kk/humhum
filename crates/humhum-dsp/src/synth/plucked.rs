use super::acoustic::{Body, Line, Noise, loss, lowpass, saturate};
use super::{Articulation as A, Frame, P, Start};
use std::f32::consts::TAU;

#[derive(Debug, Clone)]
pub(super) struct Pluck {
    body: Body,
    preset: P,
    lp: f32,
    previous: f32,
    dispersed: f32,
    dc: f32,
    dc_filter: f32,
    scatter: f32,
    delay_correction: f32,
    loop_filter: f32,
    damping: f32,
    pickup: f32,
    muted: bool,
    touch: f32,
    stretch: f32,
    stretch_loss: f32,
    pickup_filter: f32,
    touch_loss: f32,
    force: f32,
    impact_phase: f32,
    life: u32,
    volume: f32,
    timer: u32,
    rate: f32,
}

impl Pluck {
    pub fn new(s: &Start, line: &mut Line) -> Self {
        let mut rng = Noise(s.seed.max(1));
        let a = s.performance.articulation;
        let string = f32::from(s.performance.string.unwrap_or(3).clamp(1, 8));
        let fret = f32::from(s.performance.fret.unwrap_or(0).min(36));
        let length = 2f32.powf(-fret / 12.);
        let (body, place, tone, decay, volume) = match s.preset {
            P::UprightBass => ([65., 104., 198., 333., 682.], 0.19, 3100., 0.56, 0.157),
            P::PluckBass => ([98., 160., 269., 790., 1550.], 0.167, 3540., 1.42, 0.206),
            P::AcousticGuitar => ([103., 198., 365., 528., 935.], 0.14, 6320., 1.04, 0.124),
            P::BluesGuitar => ([153., 363., 705., 1437., 2600.], 0.095, 6300., 1.78, 0.154),
            P::SoloCello => ([96., 181., 309., 505., 1030.], 0.19, 3800., 0.54, 0.163),
            _ => ([281., 447., 556., 1130., 2410.], 0.17, 5100., 0.37, 0.145),
        };
        let fingerboard = matches!(
            s.preset,
            P::UprightBass | P::SoloViolin | P::SoloCello | P::OrchestralStrings
        );
        let mute = matches!(a, A::PalmMute | A::AttackMute | A::BodyHit);
        let duration = match a {
            A::BodyHit => 0.019,
            A::AttackMute => 0.041,
            A::PalmMute => 0.114,
            A::Staccato => 0.22,
            _ => decay * (0.63 + s.decay * 0.58 + s.sustain * 0.44) * (170. / s.hz).powf(0.21),
        };
        let brilliance = (0.40 + 0.62 * s.brightness + 0.32 * s.velocity) * (1.15 - 0.055 * string);
        let cutoff = (tone * brilliance * if mute { 0.39 } else { 1. }).max(3. * s.hz);
        let lp = lowpass(cutoff, s.rate);
        let scatter = (0.78 - 0.038 * string - 0.13 * (1. - length)).clamp(0.3, 0.85);
        // Compensate the low-frequency phase delay of both passive filters.
        let delay_correction = (1. - lp) / lp + (1. - scatter) / (1. + scatter);
        let harmonic = matches!(a, A::NaturalHarmonic | A::ArtificialHarmonic);
        let period = (s.rate / s.hz).max(2.);
        let pos =
            (place / length.sqrt() + rng.draw() * 0.013 + (string - 3.) * 0.006).clamp(0.058, 0.42);
        let index = if a == A::LeftHandTap { 0.37 } else { pos };
        let mut colour = 0.;
        let history = (period * 1.25).ceil() as usize + 4;
        // Seed a displaced string with a corner at the picking finger. The
        // two slopes sum to zero mean. A touched node removes lower modes.
        for i in 0..history {
            let t = ((i as f32 - history as f32) / period).rem_euclid(1.);
            let tri = if t < index {
                t / index
            } else {
                (1. - t) / (1. - index)
            };
            colour += lp * (rng.draw() - colour);
            let shape = if harmonic {
                let n = if a == A::NaturalHarmonic { 2. } else { 3. };
                (TAU * n * t).sin() * 0.72 + (TAU * 2. * n * t).sin() * 0.12
            } else {
                // Finger pads launch a broader corner than a pick.
                let width = if matches!(s.preset, P::UprightBass | P::PluckBass) {
                    0.058
                } else {
                    0.028
                };
                let ridge = (1. - ((t - index) / width).abs()).max(0.);
                let pluck = brilliance * (0.32 + 0.41 * s.velocity) * (ridge - width);
                if fingerboard {
                    // A rolling fingertip releases the string in two stages.
                    // The short counter-pulse excites the bridge during the attack.
                    let t2 = (t + 0.81 * index).fract();
                    let roll = (1. - ((t2 - index) / (width * 0.85)).abs()).max(0.);
                    1.32 * (tri - 0.5) + 1.4 * pluck
                        - (roll - width * 0.85) * (0.32 + 0.63 * s.velocity)
                } else {
                    1.54 * (tri - 0.5) + pluck
                }
            };
            let pick = if a == A::StringSlap {
                0.45
            } else {
                0.092 * s.velocity
            };
            line.put(if a == A::BodyHit {
                0.
            } else {
                shape + colour * pick
            });
        }
        let touch = match a {
            A::BodyHit => 2.7,
            A::StringSlap => 1.1,
            A::LeftHandTap => 0.086,
            A::AttackMute => 0.82,
            _ => (0.18 + 0.27 * s.velocity) * brilliance,
        };
        Self {
            preset: s.preset,
            body: Body::new(s.rate, body),
            lp: 0.,
            previous: 0.,
            dispersed: 0.,
            dc: 0.,
            dc_filter: lowpass((0.14 * s.hz).min(28.), s.rate),
            scatter,
            delay_correction,
            loop_filter: lp,
            damping: (-1. / (duration * s.hz)).exp().min(0.99995),
            pickup: ((if fingerboard { 0.166 } else { 0.112 }) / length + string * 0.007).min(0.43),
            muted: mute,
            touch,
            stretch: s.velocity.powi(2)
                * if s.preset == P::UprightBass {
                    0.017
                } else {
                    0.007
                },
            stretch_loss: loss(0.052, s.rate),
            pickup_filter: 0.,
            touch_loss: loss(
                if a == A::BodyHit {
                    0.012
                } else if fingerboard {
                    0.032
                } else {
                    0.017
                },
                s.rate,
            ),
            force: if a == A::BodyHit { 1.55 } else { 0. },
            impact_phase: 0.,
            life: (s.rate * (duration * 10.).clamp(0.35, 22.)) as u32,
            volume,
            timer: 0,
            rate: s.rate,
        }
    }

    pub fn link(&mut self, s: &Start) -> bool {
        let a = s.performance.articulation;
        if !matches!(a, A::HammerOn | A::PullOff | A::Legato | A::Slide) {
            return false;
        }
        self.force = match a {
            A::HammerOn => 0.47,
            A::PullOff => -0.63,
            A::Legato => 0.10,
            _ => 0.,
        };
        self.touch = if a == A::Slide { 0.15 } else { 0.06 };
        self.touch_loss = loss(if a == A::Slide { 0.049 } else { 0.005 }, s.rate);
        self.impact_phase = 0.;
        self.pickup =
            (0.135 * 2f32.powf(f32::from(s.performance.fret.unwrap_or(0).min(36)) / 12.)).min(0.44);
        self.timer = 0;
        true
    }

    pub fn tick(&mut self, f: &Frame, line: &mut Line) -> ([f32; 2], bool) {
        let period = (1. - self.stretch) / f.step.max(7. / self.rate);
        self.stretch *= self.stretch_loss;
        if self.stretch < 1e-8 {
            self.stretch = 0.;
        }
        let x = line.tap((period - self.delay_correction).max(1.));
        self.lp += self.loop_filter * (x - self.lp);
        let wave = self.previous + self.scatter * (self.lp - self.dispersed);
        self.dispersed = wave;
        self.previous = self.lp;
        let mut impact = 0.;
        if self.force != 0. {
            impact = self.force * (self.impact_phase * TAU).sin();
            self.impact_phase += f.step;
            if self.impact_phase >= 1. {
                self.force = 0.;
            }
        }
        line.put(self.damping * wave + impact);
        self.pickup_filter += self.loop_filter * (f.noise - self.pickup_filter);
        let finger = self.touch * (0.46 * f.noise + 1.09 * self.pickup_filter);
        self.touch *= self.touch_loss;
        if self.touch < 1e-10 {
            self.touch = 0.;
        }
        let electric = matches!(self.preset, P::PluckBass | P::BluesGuitar);
        let vibration = if electric {
            let sense = 1.18 * x - 0.93 * line.tap(period * self.pickup);
            let drive = if self.preset == P::PluckBass {
                1.3
            } else {
                1.35 + 1.7 * f.bright
            };
            saturate((sense + 0.29 * finger) * drive) * 0.86 + 0.21 * sense
        } else {
            let bridge = x - line.tap(period * self.pickup);
            let high = x - line.tap((period - 0.00034 * self.rate).max(1.));
            if matches!(
                self.preset,
                P::SoloCello | P::SoloViolin | P::OrchestralStrings | P::UprightBass
            ) {
                let fingerboard = (x.abs() - 0.71).max(0.) * x.signum();
                0.31 * x
                    + 0.9 * bridge
                    + (0.85 + 0.69 * f.bright) * high
                    + 0.65 * finger
                    + impact * 0.4
                    + 0.31 * fingerboard
            } else {
                0.4 * x + 1.04 * bridge + (0.68 + f.bright) * high + finger + impact * 0.4
            }
        };
        self.dc += self.dc_filter * (vibration - self.dc);
        let mut signal = (vibration - self.dc) * self.volume;
        if self.muted {
            signal *= 0.87;
        }
        self.timer = self.timer.saturating_add(1);
        let remain = self.life.saturating_sub(self.timer);
        signal *= (remain as f32 / (self.rate * 0.025)).min(1.);
        let depth = if electric {
            0.30 + f.resonance
        } else {
            0.86 + 1.1 * f.resonance
        };
        let [l, r] = self.body.radiate(signal, depth);
        let [a, b] = line.radiation(self.rate);
        let gain = self.volume * (remain as f32 / (self.rate * 0.025)).min(1.);
        ([l + gain * a, r + gain * b], remain == 0)
    }
}
