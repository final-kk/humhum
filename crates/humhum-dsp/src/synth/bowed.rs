//! Bowed strings. Each pitch samples a body transfer curve at the actual
//! partial frequencies. Render the slow and fast bridge motion separately
//! so bow pressure can move the balance within a stroke.
use super::acoustic::{Body, Line, Noise, Phase, loss, lowpass};
use super::{Articulation as A, Frame, P, Start};
use std::f32::consts::TAU;

const N: usize = 128;
const PLAYERS: usize = 6;

#[derive(Clone, Debug)]
struct Cycle([[f32; 2]; N]);

impl Cycle {
    fn build(s: &Start, scale: f32) -> Self {
        let mut cycle = Self([[0.; 2]; N]);
        let string = f32::from(s.performance.string.unwrap_or(2).clamp(1, 6));
        let position = f32::from(s.performance.fret.unwrap_or(0).min(36));
        let contact = (0.163 - 0.063 * s.velocity + 0.008 * (string - 2.) - 0.0018 * position)
            .clamp(0.054, 0.21);
        let mut power = 0.;
        let mut seed = Noise((s.seed ^ 0xfe36736b).max(1));
        for n in 1..=36 {
            let k = n as f32;
            let freq = k * s.hz;
            if n > 1 && freq >= (s.rate * 0.37).min(9200.) {
                break;
            }
            let f = freq / scale;
            // Broad bridge and air bands, with much narrower plate modes.
            // Missing partials move across the scale as a note shifts.
            let peak = |center: f32, width: f32| 1. / (1. + ((f - center) / width).powi(2));
            let low = 1.2 * peak(282., 38.)
                + 1.91 * peak(455., 51.)
                + 1.42 * peak(552., 39.)
                + 1.37 * peak(706., 53.)
                + 0.82 * peak(939., 92.)
                + 0.96 * peak(1138., 61.);
            let bridge =
                1.92 * peak(2460., 411.) + 1.24 * peak(3270., 268.) + 0.48 * peak(4350., 520.);
            let plate = (0.8 + 0.26 * (f * 0.023).sin() + 0.17 * (f * 0.039).cos()).max(0.24);
            let shape =
                (0.68 + low * 0.87 + bridge + 0.54 * peak(1710., 145.) + 0.7 * peak(5070., 390.))
                    * plate
                    / (1. + (f / (5200. + 2600. * (1. - scale))).powi(4));
            let node = (std::f32::consts::PI * k * contact).sin();
            let force = (0.39 + 0.61 * node.abs()) * k.powf(-0.51);
            let shimmer = (1. - scale) * peak(6100., 1920.);
            let mut amp = force * (shape + shimmer * 1.46) * (1. + seed.draw() * 0.14);
            if n > 1 {
                amp *= 0.77 + 0.56 * (freq / (2400. * scale)).min(1.);
            }
            if n == 1 {
                amp = amp.clamp(0.56, 0.86);
            }
            let high = ((freq - 0.96 * s.hz) / (freq + 310. * scale)).clamp(0., 1.);
            power += amp * amp;
            // The bridge and cavity have different phase delays. A fixed
            // phase for every mode would reconstruct a train of impulses.
            let phase = 1.45 * (f * 0.009).sin() + 0.36 * k + seed.draw() * 0.37;
            let (mut a, mut b) = phase.sin_cos();
            let (sin, cos) = (TAU * k / N as f32).sin_cos();
            for x in &mut cycle.0 {
                x[0] += a * amp * (1. - high);
                x[1] += a * amp * high;
                (a, b) = (a * cos + b * sin, b * cos - a * sin);
            }
        }
        let norm = power.max(0.001).sqrt().recip();
        for x in &mut cycle.0 {
            x[0] *= norm;
            x[1] *= norm;
        }
        cycle
    }

    #[inline]
    fn sample(&self, phase: f32, pressure: f32, shift: f32) -> f32 {
        let pos = phase * N as f32;
        let i = pos as usize;
        let a = self.0[i & (N - 1)];
        let b = self.0[(i + 1) & (N - 1)];
        let t = pos - i as f32;
        let upper = (phase + shift + 1.) * N as f32;
        let j = upper as usize;
        let c = self.0[j & (N - 1)][1];
        let d = self.0[(j + 1) & (N - 1)][1];
        a[0] + t * (b[0] - a[0]) + pressure * (c + (upper - j as f32) * (d - c))
    }
}

#[derive(Clone, Copy, Debug)]
struct Desk {
    phase: Phase,
    vibrato: Phase,
    sway: Phase,
    tuning: f32,
    speed: f32,
    pan: f32,
    delay: f32,
    stroke: f32,
    duration: f32,
}

#[derive(Clone, Debug)]
pub(super) struct Bowed {
    cycle: Cycle,
    previous: Cycle,
    join: f32,
    rate: f32,
    time: f32,
    desks: [Desk; PLAYERS],
    count: usize,
    body: Body,
    speed: f32,
    attack: f32,
    contact: f32,
    drag: f32,
    dust: f32,
    air: f32,
    grain: f32,
    fibre: f32,
    drift: f32,
    edge: f32,
    lift: f32,
    short: bool,
    radiation: f32,
    bow_speed: f32,
    unload: f32,
}

impl Bowed {
    fn scale(s: &Start) -> f32 {
        match s.preset {
            P::SoloCello => 0.386,
            P::OrchestralStrings => 0.4 + 0.60 * ((s.key as f32 - 45.) / 20.).clamp(0., 1.),
            _ => 1.,
        }
    }
    pub fn new(s: &Start) -> Self {
        let mut rng = Noise(s.seed.max(1));
        let scale = Self::scale(s);
        let group = s.preset == P::OrchestralStrings;
        let desks = std::array::from_fn(|i| {
            let pan = if group {
                [-0.63, 0.56, 0.18, -0.22, 0.73, -0.49][i]
            } else {
                0.
            };
            let spread = if group {
                [-0.78, 0.42, -0.22, 0.97, -0.52, 0.13][i] * s.detune
            } else {
                0.
            };
            Desk {
                phase: Phase(0.5 + 0.46 * rng.draw()),
                vibrato: Phase(0.5 + 0.46 * rng.draw()),
                sway: Phase(0.5 + 0.46 * rng.draw()),
                tuning: 2f32.powf(spread / 1200.),
                speed: (4.5 + 1.36 * scale + 0.42 * rng.draw()) / s.rate,
                pan,
                delay: if group { 0.008 * i as f32 } else { 0. },
                stroke: 0.,
                duration: (1.96 + 0.52 * rng.draw()) * s.rate,
            }
        });
        let mut b = Self {
            rate: s.rate,
            radiation: 1.,
            bow_speed: 0.,
            unload: 1.,
            cycle: Cycle::build(s, scale),
            previous: Cycle([[0.; 2]; N]),
            join: 0.,
            time: 0.,
            desks,
            count: if group { PLAYERS } else { 1 },
            body: Body::new(s.rate, [287., 474., 881., 1620., 2910.].map(|f| f * scale)),
            speed: s.velocity,
            attack: loss(0.032, s.rate),
            contact: 1.,
            drag: 0.,
            dust: 0.,
            air: 0.,
            grain: lowpass(6100. * scale.sqrt(), s.rate),
            fibre: lowpass(1130. * scale, s.rate),
            drift: 0.,
            edge: 0.,
            lift: 1.,
            short: false,
        };
        b.gesture(s, false);
        b
    }
    fn gesture(&mut self, s: &Start, linked: bool) {
        self.short = matches!(s.performance.articulation, A::Spiccato | A::Staccato);
        self.lift = 1.;
        self.unload = 1.;
        // Below the lowest open string the body is a less efficient radiator.
        // Keep transposed notes playable without a level jump at the boundary.
        let bottom: u8 = match s.preset {
            P::SoloCello => 36,
            _ => 28,
        };
        self.radiation = 1. / (1. + 0.035 * f32::from(bottom.saturating_sub(s.key)));
        self.speed = s.velocity;
        self.contact = if linked {
            0.31
        } else if self.short || s.performance.articulation == A::Accent {
            1.36
        } else {
            1.
        };
    }
    pub fn link(&mut self, s: &Start) -> bool {
        if !matches!(s.performance.articulation, A::Legato | A::Slide) {
            return false;
        }
        let scale = Self::scale(s);
        self.previous = std::mem::replace(&mut self.cycle, Cycle::build(s, scale));
        self.join = 1.;
        self.gesture(s, true);
        true
    }
    pub fn tick(&mut self, f: &Frame, line: &mut Line) -> ([f32; 2], bool) {
        let dt = 1. / self.rate;
        self.time = (self.time + dt).min(2.);
        self.dust += self.grain * (f.noise - self.dust);
        self.air += self.fibre * (self.dust - self.air);
        self.drift += 85. * dt * (f.noise - self.drift);
        let rough = (self.dust - self.air) * (self.rate / 48000.).sqrt();
        let group = self.count > 1;
        let ramp = ((self.time - 0.06) * 4.).clamp(0., 1.);
        let drive = (self.speed * 0.79 + 0.43 * f.bright + 0.31 * f.pressure) * f.breath;
        if f.releasing || self.short && self.time > 0.046 {
            self.unload += (0.07 - self.unload) * (dt * 32.);
        }
        let speed = drive * (1. - 0.57 * self.contact + 0.10 * (self.time.min(1.) * TAU).sin());
        self.bow_speed += (speed - self.bow_speed) * dt * 39.;
        let pressure = (0.06 + 1.55 * drive * self.bow_speed) * self.unload;
        let mut mid = 0.;
        let mut side = 0.;
        let mut scrape = self.contact;
        for player in self.desks.iter_mut().take(self.count) {
            let sway = player.sway.sine(0.86 * dt);
            let vibrato = player
                .vibrato
                .sine(player.speed * (1. + 0.083 * sway + 0.36 * self.drift));
            let depth = ramp * (0.36 + 1.32 * f.vibrato) * (0.0138 + 0.003 * sway);
            let inflection = depth * (vibrato + 0.14 * (2. * vibrato * vibrato - 1.));
            let tune = 1. + inflection + 0.0021 * sway + 0.026 * self.drift - 0.022 * self.contact;
            let phase = player
                .phase
                .advance((tune * f.step * player.tuning).min(0.46));
            let weight = ((self.time - player.delay) * 46.).clamp(0., 1.);
            player.stroke += 1.;
            if player.stroke > player.duration {
                player.stroke = 0.;
            }
            let crossing =
                (1. - player.stroke.min(player.duration - player.stroke) * 28. * dt).max(0.);
            scrape += crossing * 0.37;
            let bow = pressure * (1. + 0.22 * sway + 0.29 * ramp * vibrato + 0.25 * self.contact);
            // The higher bridge modes respond to small changes in string
            // length with a larger phase excursion than the main plates.
            let shift = 0.021 * sway + 0.019 * ramp * vibrato + 0.11 * self.drift;
            let mut x = self.cycle.sample(phase, bow, shift);
            if self.join > 0. {
                x += self.join * (self.previous.sample(phase, bow, shift) - x);
            }
            x *= weight * (1. - 0.29 * crossing) * (1. + 0.049 * vibrato * ramp + 0.062 * sway);
            mid += x;
            side += x * player.pan;
        }
        self.join = (self.join - dt * 55.).max(0.);
        self.contact *= self.attack;
        if self.contact < 1e-8 {
            self.contact = 0.;
        }
        if self.short && self.time > 0.064 {
            self.lift *= 1. - 44. * dt;
        }
        let scale = if group { 0.41 } else { 1. };
        mid *= scale;
        side *= scale;
        // Relative speed at the hair contact changes the noise coupled
        // into the string. The reflected component follows the played pitch.
        let back = line.tap(1. / f.step.max(7. * dt));
        let velocity = drive - 0.44 * back;
        let friction = velocity / (1. + velocity * velocity);
        self.drag += self.grain * (back - self.drag);
        let bite = if group { 0.52 } else { 1. };
        let hair = rough * (0.106 + 0.20 * friction + 1.13 * scrape) * (1. + 0.54 * mid) * bite;
        let scratch = 0.18 * (self.dust - self.air) * (self.drag - mid);
        line.put(0.55 * self.drag + 0.45 * mid + hair);
        self.edge += self.fibre * (mid - self.edge);
        let signal = 0.78 * mid
            + 0.22 * self.drag
            + hair
            + scratch
            + (mid - self.edge) * 0.27 * (pressure - 1.);
        let [left, right] = self.body.radiate(signal, 0.63 + f.resonance);
        let [a, b] = line.radiation(self.rate);
        let level = (if group { 0.087 } else { 0.121 }) * self.lift * self.radiation;
        // Longer reflections in the plates decorrelate upper partials
        // during a moving stroke without putting a room on the track.
        let x = line.tap(self.rate * 0.0147);
        let y = line.tap(self.rate * 0.0211);
        (
            [
                (left - side + 0.57 * a + 0.19 * x - 0.08 * y) * level,
                (right + side + 0.57 * b + 0.19 * y - 0.08 * x) * level,
            ],
            self.lift < 0.00001,
        )
    }
}
