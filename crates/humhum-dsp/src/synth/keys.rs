use super::acoustic::{Phase, loss, saturate};
use super::{Frame, P, Start};
use std::f32::consts::TAU;

#[derive(Debug, Clone)]
pub(super) enum Keys {
    Piano(Tines),
    Pad(Pad),
    Organ(Organ),
}
impl Keys {
    pub fn new(s: &Start) -> Self {
        match s.preset {
            P::ElectricPiano => Self::Piano(Tines::new(s)),
            P::HammondOrgan => Self::Organ(Organ::new(s)),
            _ => Self::Pad(Pad::new(s)),
        }
    }
    pub fn tick(&mut self, f: &Frame) -> ([f32; 2], bool) {
        match self {
            Self::Piano(p) => (p.tick(f), false),
            Self::Organ(p) => (p.tick(f), false),
            Self::Pad(p) => (p.tick(f), false),
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct Tines {
    carrier: Phase,
    tine: Phase,
    touch: f32,
}

impl Tines {
    fn new(s: &Start) -> Self {
        Self {
            carrier: Phase(0.),
            tine: Phase(0.),
            touch: 1.4 * s.velocity,
        }
    }

    fn tick(&mut self, f: &Frame) -> [f32; 2] {
        // Keep humhum's original unison FM and fourteen-times tine. Taper
        // the modulator and drop the tine before their sidebands fold back.
        let phase = self.carrier.advance(f.step) * TAU;
        let (m, q) = phase.sin_cos();
        let index = (1.6 * f.bright.max(0.05) + self.touch)
            * (0.25 + 0.75 * f.env)
            * ((0.45 / f.step - 1.) / 4.).clamp(0., 1.);
        let tine = if f.step * 14. < 0.46 {
            self.tine.sine(f.step * 14.) * 0.14 * f.env * f.env
        } else {
            0.
        };
        let mid = ((phase + m * index).sin() + tine) * 0.28;
        let side = 0.009 * q * f.env;
        [mid - side, mid + side]
    }
}

#[derive(Debug, Clone)]
pub(super) struct Pad {
    phase: [Phase; 6],
    motion: [Phase; 3],
    base: [f32; 6],
    rate: f32,
    memory: [f32; 2],
    band: [f32; 2],
}
impl Pad {
    fn new(s: &Start) -> Self {
        let mut seed = super::Noise(s.seed.max(1));
        Self {
            phase: std::array::from_fn(|_| Phase(0.5 + 0.49 * seed.draw())),
            motion: [Phase(0.08), Phase(0.41), Phase(0.72)],
            base: [-1., 1., -0.43, 0.46, 0.14, -0.16].map(|n| 2f32.powf(n * s.detune / 1200.)),
            rate: s.rate,
            memory: [0.; 2],
            band: [0.; 2],
        }
    }
    fn tick(&mut self, f: &Frame) -> [f32; 2] {
        let (mut mid, mut side) = (0., 0.);
        for (layer, lfo) in self.motion.iter_mut().enumerate() {
            let drift = lfo.sine([0.119, 0.183, 0.263][layer] / self.rate);
            let octave = [1., 1., 2.][layer];
            let level = [0.068, 0.052, 0.029 * f.bright][layer];
            for j in 0..2 {
                let i = 2 * layer + j;
                let pan = if j == 0 { -1. } else { 1. };
                let delta =
                    f.step * octave * self.base[i] * (1. + pan * drift * 0.0026 * f.vibrato);
                let x = self.phase[i].saw(delta) * level;
                mid += x;
                side += x * pan * (0.48 + drift * 0.19);
            }
        }
        let mut out = [mid - side, mid + side];
        let k = ((670. + 3600. * f.bright * f.env) * TAU / self.rate).min(0.7);
        for (i, x) in out.iter_mut().enumerate() {
            let high = *x - self.memory[i] - (1.5 - 0.78 * f.resonance) * self.band[i];
            self.band[i] += k * high;
            self.memory[i] += k * self.band[i];
            *x = self.memory[i];
        }
        out
    }
}

#[derive(Debug, Clone)]
pub(super) struct Organ {
    wheels: [Phase; 9],
    horn: Phase,
    drum: Phase,
    rate: f32,
    click: f32,
    click_loss: f32,
    percussion: f32,
    fall: f32,
    speed: f32,
}
impl Organ {
    fn new(s: &Start) -> Self {
        Self {
            wheels: std::array::from_fn(|i| {
                Phase((0.179 * i as f32 + 0.119 * f32::from(s.key)).fract())
            }),
            horn: Phase(0.),
            drum: Phase(0.35),
            rate: s.rate,
            click: 0.052,
            click_loss: loss(0.0032, s.rate),
            percussion: 0.095,
            fall: loss(0.105, s.rate),
            speed: 0.78,
        }
    }
    fn tick(&mut self, f: &Frame) -> [f32; 2] {
        self.speed += (0.74 + 5.6 * f.vibrato.powi(3) - self.speed) * (4.5 / self.rate);
        let horn = self.horn.sine(self.speed / self.rate);
        let drum = self.drum.sine((0.46 + self.speed * 0.66) / self.rate);
        let mut bass = 0.;
        let mut treble = 0.;
        // Different angular velocities for the bass drum and the HF horn.
        // Modulating the read phase gives opposite Doppler shifts at the mics.
        let mut side = 0.;
        for (i, wheel) in self.wheels.iter_mut().enumerate() {
            let harmonic = [0.5, 1.5, 1., 2., 3., 4., 5., 6., 8.][i];
            let step = f.step * harmonic;
            if step > 0.44 {
                continue;
            }
            let (s, c) = wheel.pair(step);
            let level = [0.052, 0.047, 0.104, 0.083, 0.063, 0.039, 0.02, 0.018, 0.01][i]
                * if i > 2 { f.bright } else { 1. }
                + if i == 4 { self.percussion } else { 0. };

            let low = step * self.rate < 770.;
            let rotor = if low { drum } else { horn };
            if low {
                bass += level * s;
            } else {
                treble += level * s;
            }
            side += level * c * rotor * (0.00019 * step * self.rate).min(0.41);
        }
        let mid = bass + treble + self.click * f.noise;
        side += 0.31 * bass * drum + 0.46 * treble * horn;
        self.click *= self.click_loss;
        self.percussion *= self.fall;
        if self.click < 1e-9 {
            self.click = 0.;
        }
        if self.percussion < 1e-9 {
            self.percussion = 0.;
        }
        [0.72 * saturate(mid - side), 0.72 * saturate(mid + side)]
    }
}
