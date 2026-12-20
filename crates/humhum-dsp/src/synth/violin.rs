//! Solo bow. Project the travelling slip onto the body at the instantaneous
//! string frequency. During vibrato a partial moves through a plate resonance
//! and changes phase as well as amplitude.
use super::acoustic::{Body, Line, Noise, Phase, Resonance, loss, lowpass};
use super::{Articulation as A, Frame, Start};
use std::f32::consts::TAU;

const PARTIALS: usize = 28;

#[derive(Debug, Clone, Copy, Default)]
struct Partial {
    tilt: f32,
    sin: f32,
    cos: f32,
    ds: f32,
    dc: f32,
}

// Return the in-phase and quadrature parts of the bridge transfer. The
// response stays in absolute Hz as the hand changes the speaking length.
fn response(hz: f32) -> (f32, f32) {
    let mut re = 0.58;
    let mut im = 0.;
    for (center, width, gain) in [
        (284., 39., 0.81),
        (447., 46., 0.72),
        (545., 49., 0.83),
        (695., 86., 0.44),
        (886., 62., 0.46),
        (1080., 85., 0.74),
        (1390., 72., 0.35),
        (2140., 180., 0.47),
        (2740., 205., 1.36),
        (3320., 170., 0.64),
        (4230., 320., 0.98),
        (5580., 320., 0.57),
    ] {
        let distance = (center - hz) / width;
        let a = gain / (1. + distance * distance);
        re += a;
        im += a * distance;
    }
    (re, im)
}

#[derive(Debug, Clone)]
pub(super) struct Violin {
    rate: f32,
    phase: Phase,
    modes: [Partial; PARTIALS],
    sounding: usize,
    target: usize,
    control: u32,
    interval: u32,
    body: Body,
    sympathetic: [Resonance; 8],
    velocity: f32,
    finger: f32,
    radiation: f32,
    short: bool,
    lift: f32,
    stroke: f32,
    length: f32,
    elapsed: f32,
    pressure: f32,
    friction: f32,
    dust: f32,
    hair: f32,
    edge: f32,
    air: f32,
    noise_scale: f32,
    load: f32,
    load_loss: f32,
    hand: Phase,
    sway: Phase,
    breath: Phase,
    hand_rate: f32,
    depth: f32,
    drift: f32,
    grain: f32,
    flex: f32,
    wood: f32,
    grain_speed: f32,
    bow_arc: f32,
}

impl Violin {
    pub fn new(s: &Start) -> Self {
        let mut noise = Noise(s.seed.max(1));
        let mut v = Self {
            rate: s.rate,
            phase: Phase(0.5 + 0.4 * noise.draw()),
            modes: std::array::from_fn(|i| Partial {
                tilt: ((i + 1) as f32).powf(-0.89),
                ..Partial::default()
            }),
            sounding: 0,
            target: 0,
            control: 0,
            interval: (s.rate * 0.001).round().max(1.) as u32,
            body: Body::new(s.rate, [275., 488., 820., 1940., 3080.]),
            // Each open string can ring at its fundamental and octave.
            // Retain their state across a connected change of fingering.
            sympathetic: std::array::from_fn(|i| {
                let fundamental = [196., 293.66, 440., 659.26][i / 2];
                let octave = i % 2 != 0;
                Resonance::new(
                    s.rate,
                    if octave {
                        2. * fundamental
                    } else {
                        fundamental
                    },
                    if octave { 0.038 } else { 0.068 },
                    if octave { 0.21 } else { 0.16 },
                    if i < 4 { -0.72 } else { 0.72 },
                )
            }),
            velocity: s.velocity,
            finger: 0.,
            radiation: 1.,
            short: false,
            lift: 1.,
            stroke: 0.,
            length: 1.93 + 0.47 * noise.draw(),
            elapsed: 0.,
            pressure: 0.,
            friction: 0.,
            dust: 0.,
            hair: 0.,
            edge: lowpass(6700., s.rate),
            air: lowpass(1320., s.rate),
            noise_scale: (s.rate / 48000.).sqrt(),
            load: 1.,
            load_loss: loss(0.044, s.rate),
            hand: Phase(0.5 + 0.48 * noise.draw()),
            sway: Phase(0.5 + 0.48 * noise.draw()),
            breath: Phase(0.5 + 0.48 * noise.draw()),
            hand_rate: 5.46 + 0.39 * noise.draw(),
            depth: 0.,
            drift: 0.,
            grain: 0.,
            flex: 0.,
            wood: 0.,
            grain_speed: 0.,
            bow_arc: 0.,
        };
        v.gesture(s, false);
        v
    }

    fn gesture(&mut self, s: &Start, linked: bool) {
        let string = f32::from(s.performance.string.unwrap_or(2).clamp(1, 4));
        let fret = f32::from(s.performance.fret.unwrap_or(0).min(36));
        self.finger = (0.005 * (string - 2.) - 0.0015 * fret).clamp(-0.032, 0.014);
        self.velocity = s.velocity;
        self.radiation = 1. / (1. + 0.045 * f32::from(55u8.saturating_sub(s.key)));
        self.short = matches!(s.performance.articulation, A::Spiccato | A::Staccato);
        self.lift = 1.;
        self.elapsed = 0.;
        self.control = 0;
        self.bow_arc = if linked { 0.61 } else { 0. };
        self.load = if linked {
            0.37
        } else if self.short || s.performance.articulation == A::Accent {
            1.35
        } else {
            1.
        };
        // Allow the new finger to settle without restarting the bow.
        if linked {
            self.depth *= 0.31;
        }
    }

    pub fn link(&mut self, s: &Start) -> bool {
        if !matches!(s.performance.articulation, A::Legato | A::Slide) {
            return false;
        }
        self.gesture(s, true);
        true
    }

    fn retune(&mut self, hz: f32, force: f32, position: f32) {
        let limit = (0.44 * self.rate).min(9200.).max(hz);
        let count = ((limit / hz) as usize).clamp(1, PARTIALS);
        let inv = 1. / self.interval as f32;
        let mut energy = 0.;
        let mut upper = 0.;
        // Low partials sustain the note. The bowing point suppresses
        // short waves near a node and moves the gaps with bow speed.
        for (i, m) in self.modes.iter_mut().take(count).enumerate() {
            let n = (i + 1) as f32;
            let f = n * hz;
            let (mut a, mut b) = response(f);
            let phase = TAU * n * position;
            let notch = 0.75 + 0.25 * (phase * 0.5).sin();
            // Two paths across the plates give different timbres on adjacent
            // notes and move through peaks and dips during finger motion.
            let path = TAU * f * 0.00373;
            let (s, c) = path.sin_cos();
            let (s2, c2) = (f * 0.00913 + n * (self.flex + 0.12 * self.load)).sin_cos();
            let x = 0.82 + 0.17 * c + 0.19 * c2;
            let y = 0.17 * s - 0.19 * s2;
            (a, b) = (a * x - b * y, b * x + a * y);
            let tilt = (1. - 1. / n) * (f / (f + 510.));
            let opening = 1. + tilt * (force - 1.);
            let cutoff = if i == 0 {
                1.
            } else {
                ((limit - f) / (0.16 * limit)).clamp(0., 1.)
            };
            let edge =
                0.94 + 0.48 * (f / 4400.).min(1.) - 0.19 / (1. + ((f - 2400.) / 810.).powi(2));
            let gain = m.tilt * notch * opening * cutoff * edge;
            // Attenuate the lowest string below the air mode, allowing
            // the second and third partials to carry its pitch.
            let weight = 0.65 + 0.39 * ((hz - 190.) / 155.).clamp(0., 1.);
            // Frequency-dependent plate delay breaks the phase alignment of
            // a sustained harmonic stack. Bow migration changes it gently.
            let (p, q) = (1.53 * (f * 0.0047).sin() + 0.77 * s2 + phase * 0.41).sin_cos();
            (a, b) = ((a * q - b * p) * gain, (a * p + b * q) * gain);
            if i == 0 {
                let mag = a.hypot(b).max(0.001);
                let size = mag.clamp(0.91, 1.11) * weight;
                a *= size / mag;
                b *= size / mag;
            }
            let power = a * a + b * b;
            energy += power;
            if i > 0 {
                upper += power;
            }
            m.ds = a;
            m.dc = b;
        }
        // The fundamental is sustained by sticking. Higher modes draw from
        // the same finite slip energy even as they cross the bridge hill.
        let scale = (1. / (0.58 + 0.55 * upper)).sqrt();
        let level = 1. / (0.83 * (energy - upper + upper * scale * scale) + 0.39).sqrt();
        for (i, m) in self
            .modes
            .iter_mut()
            .take(count.max(self.sounding))
            .enumerate()
        {
            let (a, b) = if i < count {
                {
                    let w = if i == 0 { level } else { level * scale };
                    (m.ds * w, m.dc * w)
                }
            } else {
                (0., 0.)
            };
            m.ds = (a - m.sin) * inv;
            m.dc = (b - m.cos) * inv;
        }
        // Finish fading departing partials over the next control interval.
        self.sounding = count.max(self.target);
        self.target = count;
        self.control = self.interval;
    }

    pub fn tick(&mut self, f: &Frame, line: &mut Line) -> ([f32; 2], bool) {
        let dt = 1. / self.rate;
        self.elapsed = (self.elapsed + dt).min(1.);
        self.stroke += dt;
        if self.stroke >= self.length {
            self.stroke = 0.;
            self.load = 0.61;
        }
        let turn = (1. - self.stroke.min(self.length - self.stroke) * 24.).max(0.);
        self.drift += (f.noise - self.drift) * (82. * dt);
        self.grain += (f.noise - self.grain) * dt * 960.;
        let motion = self.sway.sine(0.83 * dt);
        let slow = self.breath.sine(0.47 * dt);
        let free = if f.releasing || self.short {
            0.
        } else {
            ((self.elapsed - 0.105) * 4.6).clamp(0., 1.)
        };
        self.depth += (free * f.vibrato - self.depth) * (dt * 26.);
        let speed = self.hand_rate + 0.26 * motion + 0.19 * slow - 0.51 * (1. - free);
        let roll = self.hand.sine(speed * dt);
        self.flex = 0.19 * motion + 0.11 * roll * self.depth + 0.42 * self.drift;
        let bend = self.depth * (0.0113 + 0.0022 * slow + 0.0018 * motion);
        let pitch = 1.
            + bend * (roll + 0.10 * (2. * roll * roll - 1.))
            + 0.00048 * slow
            + 0.015 * self.drift
            + 0.017 * self.grain * (0.28 + self.load)
            - 0.008 * self.load;
        let step = (f.step * pitch).clamp(7. * dt, 0.45);
        let drive = (0.68 * self.velocity + 0.51 * f.bright + 0.28 * f.pressure) * f.breath;
        let release = f.releasing || (self.short && self.elapsed > 0.048);
        let load = if release {
            0.08
        } else {
            drive * (1. - 0.47 * self.load - 0.31 * turn + 0.055 * slow)
        };
        self.pressure += (load - self.pressure) * dt * 38.;
        if self.control == 0 {
            let force = (0.04 + 1.58 * self.pressure.powi(2))
                * (1. + 0.16 * motion + 0.26 * roll * self.depth + 0.79 * self.drift);
            let position =
                (0.155 - 0.064 * self.pressure + 0.009 * motion + self.finger).clamp(0.048, 0.21);
            self.retune(step * self.rate, force, position);
        }
        self.control -= 1;
        let (s, c) = self.phase.pair(step);
        let (mut sin, mut cos) = (s, c);
        let mut bridge = 0.;
        let mut torsion = 0.;
        for m in self.modes.iter_mut().take(self.sounding) {
            m.sin += m.ds;
            m.cos += m.dc;
            bridge += sin * m.sin + cos * m.cos;
            torsion += (cos * m.sin - sin * m.cos) * (1. - m.tilt);
            (sin, cos) = (sin * c + cos * s, cos * c - sin * s);
        }
        self.grain_speed += dt * 155. * (self.grain - self.grain_speed);
        bridge += torsion
            * (0.33 * roll * self.depth
                + 0.19 * motion
                + 2.14 * self.grain_speed
                + 1.5 * self.load);
        self.dust += self.edge * (f.noise - self.dust);
        self.hair += self.air * (self.dust - self.hair);
        let back = line.tap(1. / step);
        self.friction += self.edge * (back - self.friction);
        let relative = drive - 0.48 * self.friction;
        let slip = relative / (1. + relative * relative);
        // Rosin excites the string as the bow catches. Once it settles,
        // irregularities in bow motion still modulate the harmonics.
        let contact = if release { 0. } else { self.load * self.load };
        let scrape = (self.dust - self.hair) * self.noise_scale * contact * slip;
        line.put(0.43 * bridge + 0.57 * self.friction + scrape);
        self.bow_arc += (1. - self.bow_arc) * dt * (if self.short { 128. } else { 23. });
        let arc = 0.29 + 0.8 * self.bow_arc - 0.11 * self.elapsed;
        let source = (0.74 * bridge + 0.26 * self.friction) * (1. - 0.54 * self.load) * arc;
        self.wood += self.air * (source - self.wood);
        let direct = self.wood + (source - self.wood) * (0.70 + 0.26 * self.pressure);
        let far = line.tap(self.rate * 0.0361) - 0.74 * line.tap(self.rate * 0.0209);
        let near = line.tap(self.rate * 0.0264) - 0.72 * line.tap(self.rate * 0.0493);
        let (a, b) = (line.tap(self.rate * 0.0089), line.tap(self.rate * 0.0132));
        let [mut l, mut r] = self.body.radiate(direct, 0.43 + f.resonance);
        for mode in &mut self.sympathetic {
            let (mid, side) = mode.tick(direct);
            l += mid - side;
            r += mid + side;
        }
        self.load *= self.load_loss;
        if self.load < 1e-8 {
            self.load = 0.;
        }
        if self.short && self.elapsed > 0.059 {
            self.lift *= 1. - 46. * dt;
        }
        let gain = 0.146
            * self.radiation
            * self.lift
            * (1. - 0.26 * turn + 0.061 * slow + 0.053 * motion + 0.061 * roll * self.depth);
        (
            [
                (l + 0.21 * a - 0.08 * b + 0.254 * far + 0.13 * near) * gain,
                (r + 0.22 * b - 0.07 * a + 0.254 * near + 0.13 * far) * gain,
            ],
            self.lift < 1e-5,
        )
    }
}
