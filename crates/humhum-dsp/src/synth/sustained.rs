//! Lip excitation and reflected pressure in a brass bore.
use super::acoustic::{Body, Line, Phase, loss, lowpass, saturate};
use super::{Articulation as A, Frame, Start};

#[derive(Clone, Debug)]
pub(super) struct Brass {
    body: Body,
    rate: f32,
    velocity: f32,
    clock: f32,
    short: bool,
    lift: f32,
    contact: f32,
    contact_loss: f32,
    feedback: f32,
    bridge: f32,
    corner: f32,
    filter: f32,
    correction: f32,
    noise_floor: f32,
    air: f32,
    air_filter: f32,
    carrier: Phase,
    vibrato: Phase,
    drift: Phase,
    flutter: f32,
    stress: f32,
    dc: f32,
    dc_filter: f32,
}

impl Brass {
    pub fn new(s: &Start) -> Self {
        let formants = [266., 544., 1050., 1730., 3050.];
        let (tone, air) = (5100., 3200.);
        let mut noise = super::Noise(s.seed.max(1));
        // Keep the existing brass modulation phases.
        noise.draw();
        let filter = lowpass(tone, s.rate);
        let mut p = Self {
            body: Body::new(s.rate, formants),
            rate: s.rate,
            velocity: s.velocity,
            clock: 0.,
            short: false,
            lift: 1.,
            contact: 1.,
            contact_loss: loss(0.039, s.rate),
            feedback: 0.,
            bridge: 0.,
            corner: lowpass(1030., s.rate),
            filter,
            correction: (1. - filter) / filter,
            noise_floor: 0.,
            air: 0.,
            air_filter: lowpass(air, s.rate),
            carrier: Phase(0.),
            vibrato: Phase(0.1 * noise.draw().abs()),
            drift: Phase(0.5 + 0.44 * noise.draw()),
            flutter: 0.,
            stress: 0.,
            dc: 0.,
            dc_filter: lowpass((s.hz * 0.09).min(46.), s.rate),
        };
        p.gesture(s);
        p
    }
    fn gesture(&mut self, s: &Start) {
        self.short = matches!(s.performance.articulation, A::Spiccato | A::Staccato);
        self.velocity = s.velocity;
        self.lift = 1.;
        self.contact = match s.performance.articulation {
            A::Accent => 1.46,
            A::Spiccato => 1.72,
            _ => 1.,
        };
        let string = f32::from(s.performance.string.unwrap_or(2).clamp(1, 6));
        let fret = f32::from(s.performance.fret.unwrap_or(0).min(36));
        self.stress = (1.08 - 0.071 * string + 0.01 * fret).clamp(0.56, 1.43);
    }
    pub fn link(&mut self, s: &Start) -> bool {
        if !matches!(s.performance.articulation, A::Slide | A::Legato) {
            return false;
        }
        self.gesture(s);
        self.contact = 0.14;
        true
    }

    pub fn finished(&self) -> bool {
        self.short && self.lift == 0.
    }
    pub fn tick(&mut self, f: &Frame, line: &mut Line) -> [f32; 2] {
        let drift = self.drift.sine(0.67 / self.rate);
        let vib = self.vibrato.sine((5.53 + 0.21 * drift) / self.rate);
        let ramp = ((self.clock - 0.064) * 3.9).clamp(0., 1.);
        self.flutter += (f.noise - self.flutter) * (138. / self.rate);
        let depth = 0.0045;
        let step = (f.step
            * (1. + ramp * vib * f.vibrato * depth + 0.00115 * drift + self.flutter * 0.0058
                - self.contact * 0.017))
            .min(0.44);
        let ret = line.tap(1. / step.max(7. / self.rate) - self.correction);
        self.feedback += self.filter * (ret - self.feedback);
        self.air += self.air_filter * (f.noise - self.air);
        self.noise_floor += self.air_filter * 0.36 * (self.air - self.noise_floor);
        let friction = (self.air - self.noise_floor) * (self.rate / 48000.).sqrt();
        let drive = (0.32 + 0.58 * self.velocity + 0.27 * f.pressure) * f.breath;
        let brightness = (f.bright * 0.57 + drive * 0.48) * self.stress;

        let (flow, quadrature) = self.carrier.pair(step);
        let second = if step < 0.22 {
            2. * flow * quadrature
        } else {
            0.
        };
        let third = if step < 0.146 {
            flow * (3. - 4. * flow * flow)
        } else {
            0.
        };
        let back = self.feedback;
        let pressure = drive * (0.53 + 0.47 * f.env) * (1. + vib * f.vibrato * 0.054 * ramp);
        let (source, gain) = {
            // A pressured lip opens only for positive excursions past
            // the rest gap; reflected pressure modulates that aperture.
            let gap = (flow - 0.13 * back - 0.32 * pressure).max(0.);
            let lip = saturate(gap * (1.3 + 3.8 * pressure * brightness));
            (
                1.64 * (lip - 0.31) + 0.38 * pressure * second + 0.23 * brightness * third,
                0.198,
            )
        };
        // Fade nonlinear overtones out on extreme transpositions.
        let source = flow + (source - flow) * ((0.19 - step) * 10.).clamp(0., 1.);
        let breath = friction * (0.055 + 0.41 * self.contact);
        let wave = 0.68 * back + 0.32 * pressure * (source + breath);
        line.put(wave);
        let side = 0.118 * wave * quadrature + 0.11 * breath;
        self.bridge += self.corner * (wave - self.bridge);
        let bell = wave + (0.62 + brightness) * (wave - self.bridge);
        let out = gain * (bell + 0.72 * breath);
        self.dc += self.dc_filter * (out - self.dc);
        let [l, r] = self
            .body
            .radiate((out - self.dc) * self.lift, 0.68 + 0.85 * f.resonance);
        self.clock = (self.clock + 1. / self.rate).min(2.);
        self.contact *= self.contact_loss;
        if self.contact < 1e-10 {
            self.contact = 0.;
        }
        if self.short && self.clock > 0.059 {
            self.lift *= 1. - 42. / self.rate;
            if self.lift < 1e-8 {
                self.lift = 0.;
            }
        }
        let width = 0.18 * side * self.lift;
        let [a, b] = line.radiation(self.rate);
        let spread = 0.12 * self.lift;
        let arc = 0.955 + 0.063 * drift + 0.064 * vib * ramp - 0.14 * self.contact;
        [
            (l - width + a * spread) * arc,
            (r + width + b * spread) * arc,
        ]
    }
}
