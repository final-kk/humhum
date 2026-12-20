use super::{AudioClipBuffer, source::Source};
use crate::AudioError;
use humhum_compiler::{RawMidiKind, SampleMidiEvent};
use humhum_schema::creation::{SampleInstrument, SampleMode, SampleZone};
use std::{
    collections::HashMap,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

#[derive(Debug)]
struct Zone {
    settings: SampleZone,
    audio: Arc<AudioClipBuffer>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use humhum_schema::ClipId;

    #[test]
    fn drum_pads_key_up_and_looped_voices_use_prepared_windows_without_heap() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pad.wav");
        let mut writer = hound::WavWriter::create(
            &path,
            hound::WavSpec {
                channels: 1,
                sample_rate: 24000,
                sample_format: hound::SampleFormat::Float,
                bits_per_sample: 32,
            },
        )
        .unwrap();
        for x in [0.25_f32; 32].into_iter().chain([0.75; 256]) {
            writer.write_sample(x).unwrap();
        }
        writer.finalize().unwrap();
        let zone = |key, start, end, mode| SampleZone {
            id: ClipId::new(),
            file_path: path.to_string_lossy().into_owned(),
            low: key,
            high: key,
            root: key,
            start_frame: start,
            end_frame: Some(end),
            min_velocity: 1,
            max_velocity: 127,
            mode,
        };
        let bank = Bank::load(
            &SampleInstrument {
                zones: vec![
                    zone(36, 0, 32, SampleMode::Loop),
                    zone(38, 32, 288, SampleMode::OneShot),
                    zone(40, 32, 288, SampleMode::Gate),
                ],
            },
            48000,
        )
        .unwrap();
        let mut voices = Voices::default();
        let mut l = [0.; 128];
        let mut r = [0.; 128];
        crate::rt_test_alloc::without_heap(|| {
            voices.bind(&bank);
            voices.midi(&bank, [0x99, 36, 127]);
            for _ in 0..4 {
                voices.render(&bank, &[], 0, &mut l, &mut r);
                assert!(l.iter().all(|&x| x == 0.25));
            }
            voices.midi(&bank, [0x89, 36, 0]);
            for _ in 0..12 {
                voices.render(&bank, &[], 0, &mut l, &mut r);
            }
            assert_eq!(l, [0.; 128]);
            for (key, one_shot) in [(38, true), (40, false)] {
                voices.midi(&bank, [0x99, key, 127]);
                voices.midi(&bank, [0x89, key, 0]);
                voices.render(&bank, &[], 0, &mut l, &mut r);
                assert_eq!(l[0], 0.75);
                assert_eq!(l[127] == 0.75, one_shot);
                voices.midi(&bank, [0xb9, 123, 0]);
                voices.render(&bank, &[], 0, &mut l, &mut r);
                assert_eq!(l, [0.; 128]);
            }
        });
    }
}
#[derive(Debug)]
pub(crate) struct Bank {
    zones: Vec<Zone>,
    keys: [Vec<usize>; 128],
    rate: u32,
    generation: u64,
}
impl Bank {
    pub(super) fn load(config: &SampleInstrument, rate: u32) -> Result<Self, AudioError> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(1);
        let mut bank = Self {
            zones: vec![],
            keys: std::array::from_fn(|_| vec![]),
            rate,
            generation: SEQUENCE.fetch_add(1, Ordering::Relaxed),
        };
        let mut samples = HashMap::new();
        let mut budget = 32_000_000u64;
        for z in &config.zones {
            let key = (&z.file_path, z.start_frame, z.end_frame);
            let audio = match samples.entry(key) {
                std::collections::hash_map::Entry::Occupied(e) => Arc::clone(e.get()),
                std::collections::hash_map::Entry::Vacant(e) => {
                    let path = Path::new(&z.file_path);
                    let src = Source::open(path)?;
                    let (_, sr, _) = super::audio_file_info(path)?;
                    let frames = src.output_len(sr);
                    let end = z.end_frame.unwrap_or(frames);
                    if end > frames || z.start_frame >= end {
                        return Err(AudioError::Asset(format!(
                            "sample window exceeds {}",
                            path.display()
                        )));
                    }
                    let count = end - z.start_frame;
                    budget = budget.checked_sub(count).ok_or_else(|| {
                        AudioError::Asset(
                            "sample instrument exceeds its 32M-frame preload budget".into(),
                        )
                    })?;
                    let audio =
                        Arc::new(
                            src.reader()?
                                .page(&src, sr, z.start_frame, count as usize)?,
                        );
                    e.insert(Arc::clone(&audio));
                    audio
                }
            };
            let index = bank.zones.len();
            for key in z.low..=z.high {
                bank.keys
                    .get_mut(usize::from(key))
                    .ok_or_else(|| AudioError::Asset("invalid sample note".into()))?
                    .push(index);
            }
            bank.zones.push(Zone {
                settings: z.clone(),
                audio,
            });
        }
        Ok(bank)
    }
}

#[derive(Clone, Copy, Default)]
struct Voice {
    age: u64,
    zone: usize,
    pitch: u8,
    channel: u8,
    position: f64,
    step: f64,
    gain: f32,
    releasing: bool,
}
pub(crate) struct Voices {
    voices: [Voice; 64],
    age: u64,
    generation: u64,
}
impl Default for Voices {
    fn default() -> Self {
        Self {
            voices: [Voice::default(); 64],
            age: 0,
            generation: 0,
        }
    }
}
impl Voices {
    pub(crate) fn reset(&mut self) {
        self.voices.fill(Voice::default());
    }
    pub(crate) fn bind(&mut self, bank: &Bank) {
        if self.generation != bank.generation {
            self.reset();
            self.generation = bank.generation;
        }
    }
    pub(crate) fn silence_channels(&mut self, mask: u16) {
        for v in &mut self.voices {
            if mask & (1 << v.channel.saturating_sub(1).min(15)) != 0 {
                v.age = 0;
            }
        }
    }
    pub(crate) fn on(&mut self, bank: &Bank, channel: u8, pitch: u8, velocity: f32) {
        let vel = (velocity * 127.).round().clamp(1., 127.) as u8;
        let Some(keys) = bank.keys.get(usize::from(pitch)) else {
            return;
        };
        for &index in keys {
            let Some(z) = bank.zones.get(index) else {
                continue;
            };
            if !(z.settings.min_velocity..=z.settings.max_velocity).contains(&vel) {
                continue;
            }
            let Some(slot) = self.voices.iter_mut().min_by_key(|v| v.age) else {
                return;
            };
            self.age = self.age.wrapping_add(1).max(1);
            *slot = Voice {
                age: self.age,
                zone: index,
                pitch,
                channel,
                position: 0.,
                gain: velocity,
                releasing: false,
                step: 2f64.powf((f64::from(pitch) - f64::from(z.settings.root)) / 12.)
                    * f64::from(z.audio.sample_rate)
                    / f64::from(bank.rate),
            };
        }
    }
    pub(crate) fn off(&mut self, bank: &Bank, channel: u8, pitch: u8) {
        for v in &mut self.voices {
            if v.age != 0
                && v.pitch == pitch
                && v.channel == channel
                && bank
                    .zones
                    .get(v.zone)
                    .is_some_and(|z| z.settings.mode != SampleMode::OneShot)
            {
                v.releasing = true;
            }
        }
    }
    pub(crate) fn midi(&mut self, bank: &Bank, msg: [u8; 3]) {
        let [status, key, value] = msg;
        let ch = (status & 15) + 1;
        match status & 0xf0 {
            0x90 if value != 0 => self.on(bank, ch, key, f32::from(value) / 127.),
            0x80 | 0x90 => self.off(bank, ch, key),
            0xb0 if matches!(key, 120 | 123) => self.silence_channels(1 << (ch - 1)),
            _ => {}
        }
    }
    pub(crate) fn render(
        &mut self,
        bank: &Bank,
        events: &[SampleMidiEvent],
        start: u64,
        left: &mut [f32],
        right: &mut [f32],
    ) {
        let mut cursor = events.partition_point(|e| e.sample_offset < start);
        let release = 0.001f32.powf(1. / (bank.rate as f32 * 0.016));
        for (offset, (l, r)) in left.iter_mut().zip(right).enumerate() {
            while let Some(e) = events
                .get(cursor)
                .filter(|e| e.sample_offset == start + offset as u64)
            {
                match e.kind {
                    RawMidiKind::NoteOn { pitch, velocity } => {
                        self.on(bank, e.channel, pitch, velocity)
                    }
                    RawMidiKind::NoteOff { pitch } => self.off(bank, e.channel, pitch),
                    RawMidiKind::ControlChange { cc: 120 | 123, .. } => {
                        self.silence_channels(1 << e.channel.saturating_sub(1).min(15))
                    }
                    _ => {}
                }
                cursor += 1;
            }
            let (mut a, mut b) = (0., 0.);
            for v in self.voices.iter_mut().filter(|v| v.age != 0) {
                let Some(z) = bank.zones.get(v.zone) else {
                    v.age = 0;
                    continue;
                };
                let n = z.audio.len();
                if v.position >= n as f64 {
                    if z.settings.mode == SampleMode::Loop && n != 0 {
                        v.position %= n as f64;
                    } else {
                        v.age = 0;
                        continue;
                    }
                }
                let i = v.position as usize;
                let j = if i + 1 < n {
                    i + 1
                } else if z.settings.mode == SampleMode::Loop {
                    0
                } else {
                    i
                };
                if let (Some(x), Some(y), Some(p), Some(q)) = (
                    z.audio.left.get(i),
                    z.audio.left.get(j),
                    z.audio.right.get(i),
                    z.audio.right.get(j),
                ) {
                    let f = (v.position - i as f64) as f32;
                    a += (x + (y - x) * f) * v.gain;
                    b += (p + (q - p) * f) * v.gain;
                }
                v.position += v.step;
                if v.releasing {
                    v.gain *= release;
                    if v.gain < 0.0001 {
                        v.age = 0;
                    }
                }
            }
            *l = humhum_dsp::sanitize_sample(a);
            *r = humhum_dsp::sanitize_sample(b);
        }
    }
}
