//! Aerophone with separate tongue, jet and resonant air paths.
use super::acoustic::{Line, Phase, loss, lowpass};
use super::{Articulation as A, Frame, Noise, Start};

#[derive(Clone, Debug)]
pub(super) struct Flute {
    jet: Phase,
    pulse: Phase,
    breath: Phase,
    dt: f32,
    time: f32,
    tone: f32,
    wind: f32,
    lip: f32,
    tongue: f32,
    onset: f32,
    hiss: f32,
    puff: f32,
    grain: f32,
    hiss_filter: f32,
    puff_filter: f32,
    pressure: f32,
    bore: f32,
    damping: f32,
    tuning: f32,
    colour: f32,
    lift: f32,
    short: bool,
}

impl Flute {
    pub fn new(s: &Start) -> Self {
        let mut rng = Noise(s.seed.max(1));
        let damping = lowpass(7300., s.rate);
        let mut flute = Self {
            jet: Phase(0.),
            pulse: Phase(0.5 + 0.43 * rng.draw()),
            breath: Phase(0.5 + 0.44 * rng.draw()),
            dt: 1. / s.rate,
            time: 0.,
            tone: 0.,
            wind: 0.,
            lip: 0.,
            tongue: 1.,
            onset: loss(0.039, s.rate),
            hiss: 0.,
            puff: 0.,
            grain: (s.rate / 48000.).sqrt(),
            hiss_filter: lowpass(5900., s.rate),
            puff_filter: lowpass(1480., s.rate),
            pressure: 0.,
            bore: 0.,
            damping,
            tuning: (1. - damping) / damping,
            colour: 0.,
            lift: 1.,
            short: false,
        };
        flute.gesture(s, false);
        flute
    }
    fn gesture(&mut self, s: &Start, link: bool) {
        self.tone = s.velocity;
        self.colour = ((s.key as f32 - 59.) / 26.).clamp(0., 1.);
        self.short = matches!(s.performance.articulation, A::Spiccato | A::Staccato);
        self.lift = 1.;
        self.tongue = if link {
            0.085
        } else if s.performance.articulation == A::Accent {
            1.25
        } else {
            1.
        };
    }
    pub fn link(&mut self, s: &Start) -> bool {
        if !matches!(s.performance.articulation, A::Slide | A::Legato) {
            return false;
        }
        self.gesture(s, true);
        true
    }
    pub fn tick(&mut self, f: &Frame, line: &mut Line) -> ([f32; 2], bool) {
        let dt = self.dt;
        self.time = (self.time + dt).min(2.);
        let ramp = ((self.time - 0.108) * 3.2).clamp(0., 1.);
        self.wind += dt * 67. * (f.noise - self.wind);
        let swell = self.breath.sine(dt * 0.82);
        let vib = self
            .pulse
            .sine((5.08 + 0.31 * swell + 1.3 * self.wind) * dt)
            * ramp
            * f.vibrato;
        self.hiss += self.hiss_filter * (f.noise - self.hiss);
        self.puff += self.puff_filter * (self.hiss - self.puff);
        let air = (self.hiss - self.puff) * self.grain;
        let drive = if f.releasing {
            0.
        } else {
            (0.17 + 0.76 * self.tone + 0.23 * f.pressure) * f.breath
        };
        self.pressure += (drive * (1. + 0.154 * vib + 0.047 * swell + 0.47 * self.wind)
            - self.pressure)
            * dt
            * 94.;
        let p = self.pressure;
        // A newly tongued note starts with air. As the edge locks to
        // the bore the pitch settles and the upper register opens.
        let pitch = 1. + 0.0096 * vib + 0.017 * self.wind + 0.0014 * swell
            - 0.033 * self.tongue
            - if f.releasing { 0.014 * (1. - p) } else { 0. };
        let step = (pitch * f.step).min(0.45);
        let length = 1. / step.max(7. * dt);
        let back = line.tap(length - self.tuning);
        self.bore += self.damping * (back - self.bore);
        let (sin, cos) = self.jet.pair(step);
        let opening = (0.44 + 0.94 * f.bright) * (1. - 0.70 * self.colour);
        let edge = (0.06 + 0.98 * p * p) * opening * (1. + 0.45 * self.tongue);
        let h2 = 2. * sin * cos;
        let h3 = sin * (3. - 4. * sin * sin);
        let h4 = 2. * h2 * (cos * cos - sin * sin);
        let h5 = 2. * cos * h4 - h3;
        let guard = |n: f32| ((0.46 - step * n) * 10.).clamp(0., 1.);
        let jet = sin
            + edge
                * (0.97 * h2 * guard(2.)
                    + 0.53 * h3 * guard(3.)
                    + p * (0.26 * h4 * guard(4.) + 0.19 * h5 * guard(5.)));
        let noise = (0.16 + 0.087 * p + 1.16 * self.tongue) * air;
        let motion = (jet * (1. - 0.73 * self.tongue) + noise) * (0.76 + 0.29 * p);
        let wave = 0.66 * self.bore + 0.34 * motion;
        line.put(wave);
        self.lip += self.puff_filter * (wave - self.lip);
        let whistle = wave + (wave - self.lip) * (0.17 + 0.38 * p);
        let width = 0.087 * (line.tap(0.38 * length) - line.tap(0.65 * length)) + 0.23 * noise;
        let mid = whistle * (1. + 0.22 * vib + 0.068 * swell) + noise * 0.66;
        self.tongue *= self.onset;
        if self.tongue < 1e-8 {
            self.tongue = 0.;
        }
        if self.short && self.time > 0.081 {
            self.lift *= 1. - 37. * dt;
        }
        let level = 0.128 * self.lift;
        (
            [(mid - width) * level, (mid + width) * level],
            self.lift < 0.00001,
        )
    }
}
