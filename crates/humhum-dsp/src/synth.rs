mod acoustic;
mod bowed;
mod drums;
mod flute;
mod keys;
mod piano;
mod plucked;
mod sustained;
mod violin;
use acoustic::{Line, Noise};
use humhum_schema::{Articulation, NativeSynthPreset as P, NoteId};

use crate::safety::sanitize_sample;
use humhum_schema::{NativeSynthConfig, NativeSynthPreset};

pub const MAX_VOICES: usize = 32;

#[cfg(test)]
mod pedal_tests {
    use super::*;

    #[test]
    fn volume_and_expression_silence_their_channel_independently() {
        let mut synth = PolySynth::new(48_000.);
        synth.note_on_channel(3, 60, 1.);
        let (mut left, mut right) = ([0.; 128], [0.; 128]);
        synth.control_change_on(3, 7, 0);
        synth.control_change_on(3, 11, 127);
        synth.render(&mut left, &mut right);
        assert!(left.iter().all(|s| *s == 0.));
        synth.control_change_on(3, 11, 0);
        synth.control_change_on(3, 7, 127);
        synth.render(&mut left, &mut right);
        assert!(left.iter().all(|s| *s == 0.));
        synth.control_change_on(3, 11, 127);
        synth.render(&mut left, &mut right);
        assert!(left.iter().any(|s| s.abs() > 0.001));
    }

    #[test]
    fn channel_program_changes_affect_future_keys_and_pressure_is_scoped() {
        let mut synth = PolySynth::new(48_000.);
        synth.update_config(&NativeSynthConfig::from_preset(
            NativeSynthPreset::ElectricPiano,
        ));
        synth.note_on_channel(2, 60, 0.8);
        synth.program_change(2, 42);
        synth.note_on_channel(2, 65, 0.8);
        synth.note_on_channel(3, 65, 0.8);
        synth.pressure(2, Some(65), 127);
        synth.pressure(3, None, 80);
        assert_eq!(synth.voices[0].midi_preset, None);
        assert_eq!(
            synth.voices[1].midi_preset,
            Some(NativeSynthPreset::SoloCello)
        );
        assert_eq!(synth.voices[1].pressure, 1.);
        assert_eq!(synth.voices[2].pressure, 0.);
        assert!(synth.channels[2].pressure > 0.6);
        assert_eq!(synth.channels[1].pressure, 0.);
    }

    #[test]
    fn damper_holds_only_released_keys_on_its_channel_until_pedal_up() {
        let mut synth = PolySynth::new(48_000.);
        synth.update_config(&NativeSynthConfig::from_preset(
            NativeSynthPreset::ElectricPiano,
        ));
        synth.control_change_on(2, 64, 127);
        synth.note_on_channel(2, 60, 0.8);
        synth.note_on_channel(3, 60, 0.8);
        synth.note_off_channel(2, 60);
        synth.note_off_channel(3, 60);
        assert_ne!(synth.voices[0].stage, EnvStage::Release);
        assert_eq!(synth.voices[1].stage, EnvStage::Release);
        synth.note_on_channel(2, 60, 0.8);
        synth.control_change_on(2, 64, 0);
        assert_eq!(synth.voices[0].stage, EnvStage::Release);
        assert_ne!(synth.voices[2].stage, EnvStage::Release);
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Performance {
    pub id: Option<NoteId>,
    pub articulation: Articulation,
    pub string: Option<u8>,
    pub fret: Option<u8>,
    pub transition_from: Option<NoteId>,
}

#[derive(Clone, Copy, Debug)]
struct Start {
    preset: P,
    rate: f32,
    hz: f32,
    key: u8,
    velocity: f32,
    brightness: f32,
    performance: Performance,
    seed: u32,
    decay: f32,
    detune: f32,
    sustain: f32,
}

#[derive(Clone, Copy)]
struct Frame {
    step: f32,
    bright: f32,
    vibrato: f32,
    pressure: f32,
    breath: f32,
    noise: f32,
    env: f32,
    releasing: bool,
    resonance: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum EnvStage {
    #[default]
    Idle,
    Attack,
    Decay,
    Sustain,
    Release,
}

// Keep even the largest voice inline in a preallocated pool. Switching
// instruments and stealing a voice must never drop heap-owned audio state.
#[derive(Debug, Clone, Default)]
#[expect(
    clippy::large_enum_variant,
    reason = "voice changes in the audio callback must not allocate or drop boxes"
)]
enum Engine {
    #[default]
    Silent,
    Pluck(plucked::Pluck),
    Bowed(bowed::Bowed),
    Violin(violin::Violin),
    Flute(flute::Flute),
    Brass(sustained::Brass),
    Keys(keys::Keys),
    Drums(drums::Drum),
}

impl Engine {
    fn start(init: &Start, line: &mut Line) -> Self {
        line.clear();
        match init.preset {
            P::AcousticPiano | P::FeltPiano => Self::Silent,
            P::DrumKit | P::SoftJazzKit => Self::Drums(drums::Drum::new(init)),
            P::UprightBass | P::PluckBass | P::AcousticGuitar | P::BluesGuitar => {
                Self::Pluck(plucked::Pluck::new(init, line))
            }
            P::SoloCello | P::SoloViolin | P::OrchestralStrings
                if init.performance.articulation == Articulation::Pizzicato =>
            {
                Self::Pluck(plucked::Pluck::new(init, line))
            }
            P::SoloViolin => Self::Violin(violin::Violin::new(init)),
            P::SoloCello | P::OrchestralStrings => Self::Bowed(bowed::Bowed::new(init)),
            P::ConcertFlute => Self::Flute(flute::Flute::new(init)),
            P::JazzBrass => Self::Brass(sustained::Brass::new(init)),
            P::ElectricPiano | P::WarmPad | P::HammondOrgan => Self::Keys(keys::Keys::new(init)),
        }
    }
    fn link(&mut self, init: &Start) -> bool {
        match self {
            Self::Pluck(v) => v.link(init),
            Self::Bowed(v) => v.link(init),
            Self::Violin(v) => v.link(init),
            Self::Flute(v) => v.link(init),
            Self::Brass(v) => v.link(init),
            _ => false,
        }
    }
}

#[derive(Debug, Clone, Default)]
struct Voice {
    active: bool,
    age: u64,
    pitch: u8,
    channel: u8,
    key_down: bool,
    played: bool,
    released_frames: u32,
    midi_preset: Option<P>,
    performance: Performance,
    pressure: f32,
    velocity: f32,
    level: f32,
    stage: EnvStage,
    env: f32,
    attack_scale: f32,
    brightness_offset: f32,
    noise: Noise,
    engine: Engine,
    line: Line,
    step: f32,
    glide: f32,
    choke: f32,
    fade: [f32; 2],
    last: [f32; 2],
    filter: [f32; 2],
}

fn bounded(x: f32, default: f32, lo: f32, hi: f32) -> f32 {
    if x.is_finite() {
        x.clamp(lo, hi)
    } else {
        default
    }
}

impl Voice {
    fn kill(&mut self) {
        self.active = false;
        self.last = [0.; 2];
        self.line.clear();
    }

    fn play(
        &mut self,
        channel: ChannelState,
        base: &NativeSynthConfig,
        rate: f32,
        l: &mut [f32],
        r: &mut [f32],
    ) {
        self.played |= !l.is_empty();
        if !self.key_down {
            self.released_frames = self.released_frames.saturating_add(l.len() as u32);
        }
        let program = self.midi_preset.map(NativeSynthConfig::from_preset);
        let cfg = program.as_ref().unwrap_or(base);
        let ep = cfg.preset == P::ElectricPiano;
        let pressure = self.pressure.max(channel.pressure);
        let bright = bounded(cfg.brightness, 0.5, 0., 1.)
            + self.brightness_offset
            + (channel.brightness - 0.5) * if ep { 0.4 } else { 0.65 }
            + (if ep { 0.35 } else { 0.24 }) * pressure;
        let bright = bright.clamp(0., 1.);
        let drums = matches!(self.engine, Engine::Drums(_));
        let pluck = matches!(self.engine, Engine::Pluck(_));
        let short = matches!(
            self.performance.articulation,
            Articulation::Spiccato | Articulation::Staccato | Articulation::AttackMute
        );
        let sustain = if drums || pluck {
            1.
        } else {
            bounded(cfg.sustain, 0.65, 0., 1.)
        };
        let decay = 1.
            - acoustic::loss(
                bounded(cfg.decay_ms, 450., 1., 5000.) * if ep { 0.001 / 4.6 } else { 0.00045 },
                rate,
            );
        let attack = bounded(cfg.attack_ms, 10., 0.1, 3000.) * self.attack_scale;
        let attack = if drums {
            attack * 0.35
        } else if pluck {
            attack.min(7.)
        } else if short {
            attack.min(17.)
        } else {
            attack
        };
        let rise = 1. / (rate * attack * 0.001).max(1.);
        let release = bounded(cfg.release_ms, 250., 2., 5000.) * 0.001;
        let release = if self.choke > 0. {
            self.choke
        } else if short {
            release.min(0.085)
        } else {
            release
        };
        let tail = acoustic::loss(release / if ep { 5.5 } else { 6. }, rate);
        let target = (midi_to_hz(self.pitch) * channel.pitch_ratio / rate).min(0.43);
        let movement = 1. - acoustic::loss(self.glide, rate);
        let gain = channel.volume * channel.expression * channel.breath * (1. + pressure * 0.22);
        let cutoff = bounded(cfg.cutoff_hz, 4200., 70., 30000.);
        let color = if ep {
            let hz = (cutoff * (0.4 + 0.8 * bright)).clamp(200., rate * 0.42);
            (2. * (std::f32::consts::PI * hz / rate).sin()).min(0.95)
        } else {
            acoustic::lowpass(
                (cutoff * (0.58 + 0.88 * bright)).max(rate * target * 1.25),
                rate,
            )
        };
        let resonance = bounded(cfg.resonance, 0.12, 0., 1.);
        let fade_loss = acoustic::loss(0.001, rate);
        let touch = 1. - acoustic::loss(0.012, rate);
        for (left, right) in l.iter_mut().zip(r) {
            if !self.active {
                break;
            }
            match self.stage {
                EnvStage::Idle => break,
                EnvStage::Attack => {
                    self.env = (self.env + rise).min(1.);
                    if self.env >= 1. {
                        self.stage = EnvStage::Decay;
                    }
                }
                EnvStage::Decay => {
                    self.env += decay * (sustain - self.env);
                    if (self.env - sustain).abs() < 0.0001 {
                        self.stage = EnvStage::Sustain;
                    }
                }
                EnvStage::Sustain => self.env = sustain,
                EnvStage::Release => {
                    self.env *= tail;
                    if self.env * self.level < 0.00013 {
                        self.kill();
                        break;
                    }
                }
            }
            self.step += movement * (target - self.step);
            self.level += touch * (self.velocity - self.level);
            let frame = Frame {
                step: self.step,
                bright,
                vibrato: channel.vibrato,
                pressure,
                breath: channel.breath,
                noise: self.noise.draw(),
                env: self.env,
                releasing: self.stage == EnvStage::Release,
                resonance,
            };
            let (out, finished) = match &mut self.engine {
                Engine::Pluck(p) => p.tick(&frame, &mut self.line),
                Engine::Bowed(p) => p.tick(&frame, &mut self.line),
                Engine::Violin(p) => p.tick(&frame, &mut self.line),
                Engine::Flute(p) => p.tick(&frame, &mut self.line),
                Engine::Brass(p) => (p.tick(&frame, &mut self.line), p.finished()),
                Engine::Keys(p) => p.tick(&frame),
                Engine::Drums(p) => p.tick(&frame),
                Engine::Silent => break,
            };

            let amplitude = self.level * self.env;
            for (i, y) in out.into_iter().enumerate() {
                self.filter[i] += color * (y - self.filter[i]);
                self.last[i] = self.filter[i] * amplitude + self.fade[i];
                self.fade[i] = if self.fade[i].abs() > 1e-12 {
                    self.fade[i] * fade_loss
                } else {
                    0.
                };
            }
            *left = sanitize_sample(*left + self.last[0] * gain);
            *right = sanitize_sample(*right + self.last[1] * gain);
            if finished {
                self.kill();
            }
        }
    }
}

#[inline]
fn midi_to_hz(pitch: u8) -> f32 {
    440.0 * 2.0_f32.powf((f32::from(pitch) - 69.0) / 12.0)
}

#[derive(Debug, Clone, Copy)]
struct ChannelState {
    midi_preset: Option<NativeSynthPreset>,
    pressure: f32,
    expression: f32,
    breath: f32,
    volume: f32,
    brightness: f32,
    vibrato: f32,
    pitch_ratio: f32,
    sustain: bool,
    pedal: f32,
}

impl Default for ChannelState {
    fn default() -> Self {
        Self {
            midi_preset: None,
            pressure: 0.,
            expression: 1.,
            breath: 1.,
            volume: 1.,
            brightness: 0.5,
            vibrato: 0.55,
            pitch_ratio: 1.,
            sustain: false,
            pedal: 0.,
        }
    }
}

/// Unified MIDI endpoint with independent polyphony for struck strings.
#[derive(Debug, Clone)]
pub struct PolySynth {
    sample_rate: f32,
    config: NativeSynthConfig,
    piano: piano::Piano,
    voices: Box<[Voice]>,
    wave_voices: usize,
    pending_performance: Performance,
    age_counter: u64,
    channels: [ChannelState; 16],
    pending_attack_scale: f32,
    pending_brightness_offset: f32,
}

impl PolySynth {
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        Self::prepare(sample_rate, true, true)
    }

    /// Keep small reserves for unplanned live GM changes. Tracks with
    /// known program changes reserve the full bank before playback.
    #[must_use]
    pub fn prepare(sample_rate: f32, full_piano: bool, full_waveguide: bool) -> Self {
        let sample_rate = if sample_rate.is_finite() {
            sample_rate.clamp(8_000., 768_000.)
        } else {
            48_000.
        };
        let wave_voices = if full_waveguide { MAX_VOICES } else { 4 };
        Self {
            piano: piano::Piano::new(sample_rate, full_piano),
            sample_rate,
            config: NativeSynthConfig::default(),
            pending_performance: Performance::default(),
            wave_voices,
            voices: (0..MAX_VOICES)
                .map(|i| Voice {
                    line: if i < wave_voices {
                        Line::new(sample_rate)
                    } else {
                        Line::default()
                    },
                    ..Voice::default()
                })
                .collect(),
            age_counter: 0,
            channels: [ChannelState::default(); 16],
            pending_attack_scale: 1.0,
            pending_brightness_offset: 0.0,
        }
    }

    pub fn same_capacity(&self, other: &Self) -> bool {
        self.piano.full() == other.piano.full() && self.wave_voices == other.wave_voices
    }

    pub fn set_performance(&mut self, performance: Performance) {
        self.pending_performance = performance;
    }

    pub fn update_config(&mut self, config: &NativeSynthConfig) {
        if self.config.preset != config.preset {
            self.reset();
        }
        self.config = config.clone();
    }

    pub fn reset(&mut self) {
        self.piano.reset();
        self.age_counter = 0;
        self.channels.fill(ChannelState::default());
        for v in &mut self.voices {
            v.kill();
            v.age = 0;
            v.stage = EnvStage::Idle;
        }
        self.pending_performance = Performance::default();
        self.pending_attack_scale = 1.0;
        self.pending_brightness_offset = 0.0;
    }

    pub fn set_voice_hint(&mut self, attack_scale: f32, brightness_offset: f32) {
        if !attack_scale.is_finite() || !brightness_offset.is_finite() {
            return;
        }
        self.pending_attack_scale = attack_scale.clamp(0.1, 4.0);
        self.pending_brightness_offset = brightness_offset.clamp(-1.0, 1.0);
    }

    pub fn control_change_on(&mut self, channel: u8, cc: u8, value: u8) {
        let Some(state) = channel
            .checked_sub(1)
            .and_then(|ch| self.channels.get_mut(usize::from(ch)))
        else {
            return;
        };
        let norm = f32::from(value.min(127)) / 127.0;
        match cc {
            2 => state.breath = norm,
            7 => state.volume = norm,
            11 => state.expression = norm,
            1 => state.brightness = norm,
            74 => state.vibrato = norm,
            120 | 123 => {
                self.piano.release(Some(channel), cc == 120);
                for voice in &mut self.voices {
                    if voice.active && voice.channel == channel {
                        voice.key_down = false;
                        if cc == 120 {
                            voice.kill();
                        } else if !state.sustain {
                            voice.stage = EnvStage::Release;
                        }
                    }
                }
            }
            64 => {
                state.pedal = norm;
                state.sustain = value >= 64;
                if !state.sustain {
                    for voice in &mut self.voices {
                        if voice.active
                            && voice.channel == channel
                            && !voice.key_down
                            && !matches!(voice.engine, Engine::Drums(_))
                        {
                            voice.stage = EnvStage::Release;
                        }
                    }
                }
            }
            _ => {}
        }
    }

    pub fn program_change(&mut self, channel: u8, program: u8) {
        if let Some(state) = channel
            .checked_sub(1)
            .and_then(|ch| self.channels.get_mut(usize::from(ch)))
        {
            state.midi_preset = NativeSynthPreset::for_midi_program(program);
        }
    }

    pub fn pressure(&mut self, channel: u8, key: Option<u8>, value: u8) {
        let intensity = f32::from(value.min(127)) / 127.;
        if let Some(pitch) = key {
            self.piano.pressure(channel, pitch, intensity);
            for voice in &mut self.voices {
                if voice.active && voice.pitch == pitch && voice.channel == channel {
                    voice.pressure = intensity;
                }
            }
        } else if let Some(state) = channel
            .checked_sub(1)
            .and_then(|ch| self.channels.get_mut(usize::from(ch)))
        {
            state.pressure = intensity;
        }
    }

    pub fn pitch_bend(&mut self, channel: u8, value: u16) {
        if let Some(state) = channel
            .checked_sub(1)
            .and_then(|ch| self.channels.get_mut(usize::from(ch)))
        {
            let bend = (f32::from(value.min(16_383)) - 8192.) / 8192.;
            state.pitch_ratio = 2_f32.powf(bend / 6.);
        }
    }

    pub fn note_on(&mut self, pitch: u8, velocity: f32) {
        self.note_on_channel(1, pitch, velocity);
    }

    pub fn note_on_channel(&mut self, channel: u8, pitch: u8, velocity: f32) {
        if !(1..=16).contains(&channel) || pitch > 127 || !velocity.is_finite() {
            return;
        }
        let vel = velocity.clamp(0.01, 1.0);
        self.age_counter = self.age_counter.wrapping_add(1);

        let performance = std::mem::take(&mut self.pending_performance);
        let attack = std::mem::replace(&mut self.pending_attack_scale, 1.);
        let brightness = std::mem::take(&mut self.pending_brightness_offset);
        let ch = self.channels[usize::from(channel - 1)];
        let program = ch.midi_preset.map(NativeSynthConfig::from_preset);
        let config = program.as_ref().unwrap_or(&self.config);
        if config.preset.is_acoustic_piano() {
            self.piano.strike(piano::Hit {
                channel,
                pitch,
                velocity: vel,
                age: self.age_counter,
                config,
                attack,
                brightness: brightness + (ch.brightness - 0.5) * 0.4,
                bend: ch.pitch_ratio,
            });
            return;
        }

        let start = Start {
            preset: config.preset,
            rate: self.sample_rate,
            hz: midi_to_hz(pitch),
            key: pitch,
            velocity: vel,
            brightness: (bounded(config.brightness, 0.5, 0., 1.)
                + brightness
                + (ch.brightness - 0.5) * 0.65)
                .clamp(0., 1.),
            performance,
            seed: 0x895b269d
                ^ u32::from(pitch).wrapping_mul(0x7feb352d)
                ^ (self.age_counter as u32).wrapping_mul(0x846ca68b),
            decay: bounded(config.decay_ms, 450., 1., 5000.) * 0.001,
            detune: bounded(config.detune_cents, 3., -40., 40.),
            sustain: bounded(config.sustain, 0.5, 0., 1.),
        };
        let drum = matches!(config.preset, P::DrumKit | P::SoftJazzKit);
        let linkable = matches!(
            performance.articulation,
            Articulation::Legato
                | Articulation::HammerOn
                | Articulation::PullOff
                | Articulation::Slide
        );
        let mut source = None;
        let mut legato_candidate = None;
        let mut ambiguous = false;
        for (i, old) in self.voices.iter_mut().enumerate() {
            if !old.active || old.channel != channel {
                continue;
            }
            if drum && matches!(old.engine, Engine::Drums(_)) {
                if matches!(pitch, 42 | 44 | 46) && matches!(old.pitch, 42 | 44 | 46) {
                    old.choke = if pitch == 46 { 0.086 } else { 0.029 };
                    old.stage = EnvStage::Release;
                } else if pitch == old.pitch {
                    old.choke = if matches!(pitch, 49 | 51 | 52 | 53 | 55 | 57 | 59) {
                        0.72
                    } else {
                        0.23
                    };
                    old.stage = EnvStage::Release;
                }
                continue;
            }
            if old.midi_preset.unwrap_or(self.config.preset) != config.preset {
                continue;
            }
            let compatible = performance
                .string
                .zip(old.performance.string)
                .is_none_or(|(a, b)| a == b);
            // A plain legato marking can bridge adjacent notes in a single
            // melodic line. Fingered parts use explicit note links so a new
            // attack at the same string position is always possible.
            if performance.articulation == Articulation::Legato
                && performance.transition_from.is_none()
                && performance.string.is_none()
                && performance.fret.is_none()
                && old.played
                && compatible
                && old.released_frames == 0
                && config.preset.uses_waveguide()
            {
                ambiguous |= legato_candidate.replace(i).is_some();
            }
            let direction = match performance.articulation {
                Articulation::HammerOn => old.pitch < pitch,
                Articulation::PullOff => old.pitch > pitch,
                _ => true,
            };
            if linkable
                && compatible
                && direction
                && performance.transition_from.is_some()
                && performance.transition_from == old.performance.id
            {
                source = Some(i);
            } else if config.preset.uses_waveguide()
                && performance.string.is_some()
                && performance.string == old.performance.string
            {
                old.choke = 0.042;
                old.stage = EnvStage::Release;
            }
        }
        if !ambiguous
            && let Some(i) = legato_candidate
            && self.voices[i].pitch != pitch
        {
            source = Some(i);
        }
        let limit = if config.preset.uses_waveguide() {
            self.wave_voices
        } else {
            MAX_VOICES
        };
        let Some(i) = source.or_else(|| {
            self.voices
                .iter()
                .take(limit)
                .enumerate()
                .min_by_key(|(_, v)| {
                    (
                        v.active,
                        v.active && v.stage != EnvStage::Release,
                        if v.active {
                            (v.env * v.velocity * 12.) as u8
                        } else {
                            0
                        },
                        v.age,
                    )
                })
                .map(|(i, _)| i)
        }) else {
            return;
        };
        let Some(v) = self.voices.get_mut(i) else {
            return;
        };
        let linked = source.is_some() && v.engine.link(&start);
        if !linked {
            v.fade = if v.active && v.channel == channel {
                v.last
            } else {
                [0.; 2]
            };
            v.filter = [0.; 2];
            v.last = [0.; 2];
            v.engine = Engine::start(&start, &mut v.line);
            v.level = vel;
            v.step = (start.hz * ch.pitch_ratio / self.sample_rate).min(0.43);
            v.env = 0.;
            v.stage = EnvStage::Attack;
            v.noise = Noise(start.seed.max(1));
        } else {
            v.stage = EnvStage::Attack;
        }
        v.glide = match (linked, performance.articulation) {
            (true, Articulation::Slide) => 0.043,
            (true, Articulation::Legato) if matches!(v.engine, Engine::Bowed(_)) => 0.006,
            (true, Articulation::Legato) if matches!(v.engine, Engine::Violin(_)) => 0.0042,
            (true, Articulation::Legato) if matches!(v.engine, Engine::Flute(_)) => 0.003,
            (true, Articulation::Legato) => 0.012,
            _ => 0.0016,
        };
        v.choke = 0.;
        v.active = true;
        v.age = self.age_counter;
        v.pitch = pitch;
        v.channel = channel;
        v.key_down = true;
        v.played = false;
        v.released_frames = 0;
        v.midi_preset = ch.midi_preset;
        v.velocity = vel;
        v.performance = performance;
        v.pressure = 0.;
        v.attack_scale = attack;
        v.brightness_offset = brightness;
    }

    pub fn note_off(&mut self, pitch: u8) {
        self.note_off_channel(1, pitch);
    }

    pub fn note_off_channel(&mut self, channel: u8, pitch: u8) {
        let Some(state) = channel
            .checked_sub(1)
            .and_then(|ch| self.channels.get(usize::from(ch)))
        else {
            return;
        };
        let first = self
            .voices
            .iter_mut()
            .filter(|v| v.active && v.channel == channel && v.pitch == pitch && v.key_down)
            .min_by_key(|v| v.age);
        if self
            .piano
            .release_oldest_before(channel, pitch, first.as_ref().map(|v| v.age))
        {
            return;
        }
        if let Some(voice) = first {
            voice.key_down = false;
            if !state.sustain && !matches!(voice.engine, Engine::Drums(_)) {
                voice.stage = EnvStage::Release;
            }
        }
    }

    pub fn release_all_notes(&mut self) {
        self.piano.release(None, false);
        for channel in &mut self.channels {
            channel.sustain = false;
            channel.pedal = 0.;
        }
        for voice in &mut self.voices {
            if voice.active {
                voice.key_down = false;
                voice.stage = EnvStage::Release;
            }
        }
    }

    pub fn render(&mut self, out_l: &mut [f32], out_r: &mut [f32]) {
        let n = out_l.len().min(out_r.len());
        out_l[..n].fill(0.0);
        out_r[..n].fill(0.0);
        self.piano
            .render(&self.channels, &mut out_l[..n], &mut out_r[..n]);

        for v in &mut self.voices {
            if v.active
                && let Some(&ch) = self.channels.get(usize::from(v.channel.saturating_sub(1)))
            {
                v.play(
                    ch,
                    &self.config,
                    self.sample_rate,
                    &mut out_l[..n],
                    &mut out_r[..n],
                )
            }
        }
    }
}
