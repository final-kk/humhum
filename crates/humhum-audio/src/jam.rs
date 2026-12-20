use humhum_compiler::CompiledPlan;
use humhum_dsp::PolySynth;
use humhum_schema::{
    GlobalContext, NativeSynthConfig, NativeSynthPreset,
    creation::{JamEvent, JamReport},
};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

const MAX_EVENTS: usize = 65_536;

#[cfg(test)]
mod tests {
    use super::*;
    use humhum_schema::{ProjectState, TempoPoint, TimeSignaturePoint};

    #[test]
    fn jam_factory_mix_matches_its_recorded_three_lanes() {
        let mut project = ProjectState::new("Native trio");
        project.global.sample_rate = 48000;
        project.global.tempo_map = vec![TempoPoint {
            beat: 0.,
            bpm: 120.,
        }];
        let plan = humhum_compiler::compile(&project, 0, &Default::default()).unwrap();
        let log = Journal::default();
        let mut player = Player::new(plan.sample_rate);
        let pattern = |bar: usize| {
            let mut p = Pattern::prepare(&project.global, bar as f64 * 4., 5, 59);
            p.roots.fill([2, 7, 0, 5][bar]);
            p
        };
        player.command(
            Message::Begin {
                id: 1,
                beat: 0.,
                pattern: pattern(0),
                generation: 1,
            },
            &plan,
            &log,
            1,
            false,
        );
        let mut left = vec![0.; 384000];
        let mut right = left.clone();
        let notes = [
            69, 72, 76, 77, 74, 70, 69, 67, 64, 67, 70, 74, 72, 69, 67, 65,
        ];
        for (beat, key) in notes.into_iter().enumerate() {
            let start = beat * 24000;
            if beat % 4 == 1 && beat < 12 {
                let bar = beat / 4 + 1;
                player.command(
                    Message::Prepare {
                        id: 1,
                        bar: bar as u32,
                        pattern: pattern(bar),
                    },
                    &plan,
                    &log,
                    1,
                    false,
                );
            }
            for (velocity, range) in [
                (100 - (beat as u8 % 4) * 7, start..start + 18240),
                (0, start + 18240..start + 24000),
            ] {
                player.command(
                    Message::Key {
                        id: 1,
                        pitch: key,
                        velocity,
                    },
                    &plan,
                    &log,
                    1,
                    false,
                );
                for (l, r) in left[range.clone()]
                    .chunks_mut(128)
                    .zip(right[range].chunks_mut(128))
                {
                    player.render(&plan, &log, l, r);
                }
            }
        }
        player.stop(&log);
        let events = log.report(48000, true).events;
        let mut replay = vec![0.; left.len()];
        let mut replay_r = replay.clone();
        for (lane, preset) in [
            NativeSynthPreset::AcousticPiano,
            NativeSynthPreset::UprightBass,
            NativeSynthPreset::DrumKit,
        ]
        .into_iter()
        .enumerate()
        {
            let mut synth = PolySynth::new(48000.);
            synth.update_config(&NativeSynthConfig::from_preset(preset));
            let mut l = vec![0.; left.len()];
            let mut r = l.clone();
            let mut pos = 0;
            for e in events.iter().filter(|e| usize::from(e.lane) == lane) {
                let end = e.frame as usize;
                synth.render(&mut l[pos..end], &mut r[pos..end]);
                if e.velocity == 0 {
                    synth.note_off(e.pitch);
                } else {
                    synth.note_on(e.pitch, f32::from(e.velocity) / 127.);
                }
                pos = end;
            }
            synth.render(&mut l[pos..], &mut r[pos..]);
            assert!(l.iter().any(|x| x.abs() > 0.02));
            for i in 0..l.len() {
                replay[i] += 0.65 * l[i];
                replay_r[i] += 0.65 * r[i];
            }
        }
        assert_eq!(left, replay);
        assert_eq!(right, replay_r);
        assert!(left.iter().chain(&right).all(|x| x.abs() < 1.));
        if let Some(dir) = std::env::var_os("HUMHUM_BAND_OUTPUT") {
            let dir = std::path::PathBuf::from(dir);
            std::fs::create_dir_all(&dir).unwrap();
            let mut wav = hound::WavWriter::create(
                dir.join("jam.wav"),
                hound::WavSpec {
                    channels: 2,
                    sample_rate: 48000,
                    bits_per_sample: 32,
                    sample_format: hound::SampleFormat::Float,
                },
            )
            .unwrap();
            for (a, b) in left.into_iter().zip(right) {
                wav.write_sample(a).unwrap();
                wav.write_sample(b).unwrap();
            }
            wav.finalize().unwrap();
            let data: String = events
                .iter()
                .map(|e| format!("{} {} {} {}\n", e.frame, e.lane, e.pitch, e.velocity))
                .collect();
            std::fs::write(dir.join("jam.txt"), data).unwrap();
        }
    }

    #[test]
    fn captures_actual_performance_across_late_and_prepared_changes_without_rt_heap() {
        let mut project = ProjectState::new("Jam");
        project.global.sample_rate = 16000;
        project.global.tempo_map = vec![
            TempoPoint {
                beat: 0.,
                bpm: 120.,
            },
            TempoPoint { beat: 4., bpm: 90. },
        ];
        project.global.time_signatures = vec![
            TimeSignaturePoint {
                beat: 0.,
                numerator: 4,
                denominator: 4,
            },
            TimeSignaturePoint {
                beat: 4.,
                numerator: 6,
                denominator: 8,
            },
        ];
        let plan = humhum_compiler::compile(&project, 0, &Default::default()).unwrap();
        let log = Journal::default();
        let mut player = Player::new(plan.sample_rate);
        let basic = Pattern::prepare(&project.global, 0., 0, 60);
        let mut response = Pattern::prepare(&project.global, 7., 4, 60);
        response.roots.fill(5);
        let (mut left, mut right) = ([0.; 128], [0.; 128]);
        let mut energy = 0.;
        crate::rt_test_alloc::without_heap(|| {
            player.command(
                Message::Begin {
                    id: 42,
                    beat: 0.,
                    pattern: basic,
                    generation: 1,
                },
                &plan,
                &log,
                1,
                false,
            );
            for i in 0..750 {
                match i {
                    17 => player.command(
                        Message::Key {
                            id: 42,
                            pitch: 71,
                            velocity: 91,
                        },
                        &plan,
                        &log,
                        1,
                        false,
                    ),
                    31 => player.command(
                        Message::Key {
                            id: 42,
                            pitch: 71,
                            velocity: 0,
                        },
                        &plan,
                        &log,
                        1,
                        false,
                    ),
                    290 => player.command(
                        Message::Prepare {
                            id: 42,
                            bar: 2,
                            pattern: response,
                        },
                        &plan,
                        &log,
                        1,
                        false,
                    ),
                    _ => {}
                }
                left.fill(0.);
                right.fill(0.);
                player.render(&plan, &log, &mut left, &mut right);
                energy += left.iter().map(|x| x.abs()).sum::<f32>();
            }
            player.stop(&log);
        });
        let report = log.report(16000, true);
        assert!(!report.active && energy > 5.);
        assert_eq!(
            (report.bar, report.repeated_bars, report.frame),
            (2, 1, 96000)
        );
        let melody: Vec<_> = report
            .events
            .iter()
            .filter(|e| e.lane == 0)
            .map(|e| (e.frame, e.pitch, e.velocity))
            .collect();
        assert_eq!(melody, [(17 * 128, 71, 91), (31 * 128, 71, 0)]);
        for (frame, pitch) in [(0, 36), (32000, 36), (64000, 41), (80000, 48)] {
            assert!(
                report
                    .events
                    .iter()
                    .any(|e| e.lane == 1 && e.frame == frame && e.pitch == pitch && e.velocity > 0)
            );
        }
    }
}

pub(crate) struct Journal {
    pub id: AtomicU32,
    pub active: AtomicBool,
    pub bar: AtomicU32,
    pub next_beat: AtomicU64,
    pub attacks: AtomicU32,
    pub last_key: AtomicU32,
    repeated: AtomicU32,
    frame: AtomicU32,
    full: AtomicBool,
    count: AtomicU32,
    entries: Box<[AtomicU64]>,
}

impl Default for Journal {
    fn default() -> Self {
        Self {
            id: 0.into(),
            active: false.into(),
            bar: 0.into(),
            next_beat: 0.into(),
            attacks: 0.into(),
            last_key: 60.into(),
            repeated: 0.into(),
            frame: 0.into(),
            full: false.into(),
            count: 0.into(),
            entries: (0..MAX_EVENTS).map(|_| AtomicU64::new(0)).collect(),
        }
    }
}
impl Journal {
    pub fn report(&self, rate: u32, take: bool) -> JamReport {
        let active = self.active.load(Ordering::Acquire);
        let count = self.count.load(Ordering::Acquire) as usize;
        let events = if take && !active {
            self.entries
                .iter()
                .take(count)
                .map(|s| {
                    let bits = s.load(Ordering::Relaxed);
                    JamEvent {
                        frame: (bits >> 24) as u32,
                        lane: (bits >> 16) as u8,
                        pitch: (bits >> 8) as u8,
                        velocity: bits as u8,
                    }
                })
                .collect()
        } else {
            Vec::new()
        };
        JamReport {
            active,
            bar: self.bar.load(Ordering::Acquire),
            repeated_bars: self.repeated.load(Ordering::Relaxed),
            frame: self.frame.load(Ordering::Acquire),
            sample_rate: rate,
            full: self.full.load(Ordering::Relaxed),
            events,
        }
    }
    fn record(&self, frame: u32, lane: u8, pitch: u8, velocity: u8) -> bool {
        let index = self.count.load(Ordering::Relaxed);
        let Some(slot) = self.entries.get(index as usize) else {
            self.full.store(true, Ordering::Release);
            return false;
        };
        slot.store(
            (u64::from(frame) << 24)
                | (u64::from(lane) << 16)
                | (u64::from(pitch) << 8)
                | u64::from(velocity),
            Ordering::Relaxed,
        );
        self.count.store(index + 1, Ordering::Release);
        true
    }
}

fn meter(points: &[humhum_schema::TimeSignaturePoint], beat: f64) -> (f64, f64) {
    let i = points.partition_point(|p| p.beat <= beat + 1e-8);
    let Some(m) = i.checked_sub(1).and_then(|j| points.get(j)) else {
        return (4., 1.);
    };
    let unit = 4. / f64::from(m.denominator.max(1));
    let length = unit * f64::from(m.numerator.max(1));
    let remain = length - (beat - m.beat + 1e-8).rem_euclid(length) + 1e-8;
    let bar = points
        .get(i)
        .map_or(remain, |next| remain.min(next.beat - beat));
    (
        bar,
        if m.denominator == 8 && m.numerator >= 6 && m.numerator.is_multiple_of(3) {
            unit * 3.
        } else {
            unit
        },
    )
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Pattern {
    roots: [u8; 32],
    busy: bool,
    answer: u8,
}
impl Pattern {
    pub fn prepare(global: &GlobalContext, beat: f64, attacks: u32, last: u32) -> Self {
        let (length, _) = meter(&global.time_signatures, beat);
        let roots = std::array::from_fn(|i| {
            let at = beat + length * i as f64 / 32.;
            let chord = global
                .chord_track
                .iter()
                .rev()
                .find(|c| c.start_beat <= at && at < c.start_beat + c.duration_beats);
            chord.map_or(global.key_signature.root_pitch_class, |c| {
                c.bass_pitch_class.unwrap_or(c.root_pitch_class)
            })
        });
        Self {
            roots,
            busy: attacks >= 3,
            answer: if last >= 67 { 0 } else { 7 },
        }
    }
}
#[derive(Clone, Copy)]
pub(crate) enum Message {
    Begin {
        id: u32,
        beat: f64,
        pattern: Pattern,
        generation: u64,
    },
    Prepare {
        id: u32,
        bar: u32,
        pattern: Pattern,
    },
    Key {
        id: u32,
        pitch: u8,
        velocity: u8,
    },
    Stop {
        id: u32,
    },
}

pub(crate) struct Player {
    pub generation: u64,
    id: u32,
    frame: u32,
    base: u64,
    begin: f64,
    end: f64,
    unit: f64,
    tick: u32,
    next_frame: u32,
    bar: u32,
    lease: u32,
    pattern: Pattern,
    queued: Option<(u32, Pattern)>,
    synths: Vec<PolySynth>,
    held: [[bool; 128]; 3],
}
impl Player {
    pub fn new(rate: u32) -> Self {
        let synths = [
            NativeSynthPreset::AcousticPiano,
            NativeSynthPreset::UprightBass,
            NativeSynthPreset::DrumKit,
        ]
        .into_iter()
        .map(|p| {
            let mut s = PolySynth::prepare(rate as f32, p.is_acoustic_piano(), p.uses_waveguide());
            s.update_config(&NativeSynthConfig::from_preset(p));
            s
        })
        .collect();
        Self {
            generation: 0,
            id: 0,
            frame: 0,
            base: 0,
            begin: 0.,
            end: 0.,
            unit: 1.,
            tick: 0,
            next_frame: 0,
            bar: 0,
            lease: 0,
            pattern: Pattern::default(),
            queued: None,
            synths,
            held: [[false; 128]; 3],
        }
    }
    pub fn running(&self) -> bool {
        self.id != 0
    }
    pub fn stop(&mut self, log: &Journal) {
        if !self.running() {
            return;
        }
        self.id = 0;
        for synth in &mut self.synths {
            synth.reset();
        }
        self.held = [[false; 128]; 3];
        log.frame.store(self.frame, Ordering::Release);
        log.active.store(false, Ordering::Release);
    }
    fn event(&mut self, log: &Journal, lane: u8, key: u8, velocity: u8) {
        let Some(held) = self
            .held
            .get_mut(usize::from(lane))
            .and_then(|row| row.get_mut(usize::from(key)))
        else {
            return;
        };
        let Some(synth) = self.synths.get_mut(usize::from(lane)) else {
            return;
        };
        // A retrigger closes the first note at the same sample, including repeated hardware note-ons.
        if *held {
            if !log.record(self.frame, lane, key, 0) {
                self.stop(log);
                return;
            }
            synth.note_off(key);
            *held = false;
        }
        if velocity > 0 {
            if !log.record(self.frame, lane, key, velocity) {
                self.stop(log);
                return;
            }
            synth.note_on(key, f32::from(velocity) / 127.);
            *held = true;
        }
    }
    fn new_bar(&mut self, plan: &CompiledPlan, log: &Journal) {
        let (len, unit) = meter(&plan.time_signatures, self.begin);
        self.end = self.begin + len;
        self.unit = unit / 4.;
        self.tick = 0;
        log.next_beat.store(self.end.to_bits(), Ordering::Relaxed);
        log.attacks.store(0, Ordering::Relaxed);
        log.bar.store(self.bar, Ordering::Release);
    }
    pub fn command(
        &mut self,
        msg: Message,
        plan: &CompiledPlan,
        log: &Journal,
        generation: u64,
        playing: bool,
    ) {
        match msg {
            Message::Begin {
                id,
                beat,
                pattern,
                generation: g,
            } if !self.running() && !playing && g == generation => {
                self.generation = g;
                self.id = id;
                self.frame = 0;
                self.base = plan.tempo_map.beat_to_sample(beat);
                self.begin = beat;
                self.pattern = pattern;
                self.queued = None;
                self.next_frame = 0;
                self.bar = 0;
                self.lease = 0;
                log.count.store(0, Ordering::Relaxed);
                log.frame.store(0, Ordering::Relaxed);
                log.full.store(false, Ordering::Relaxed);
                log.repeated.store(0, Ordering::Relaxed);
                log.last_key.store(60, Ordering::Relaxed);
                self.new_bar(plan, log);
                log.active.store(true, Ordering::Release);
                log.id.store(id, Ordering::Release);
            }
            Message::Prepare { id, bar, pattern } if self.id == id => {
                self.lease = self.frame;
                if bar == self.bar + 1 {
                    self.queued = Some((bar, pattern));
                }
            }
            Message::Key {
                id,
                pitch,
                velocity,
            } if self.id == id => {
                self.event(log, 0, pitch, velocity);
                if velocity > 0 {
                    log.attacks.fetch_add(1, Ordering::Relaxed);
                    log.last_key.store(u32::from(pitch), Ordering::Relaxed);
                }
            }
            Message::Stop { id } if self.id == id => self.stop(log),
            _ => {}
        }
    }
    fn step(&mut self, plan: &CompiledPlan, log: &Journal) {
        let mut at = self.begin + self.unit * f64::from(self.tick);
        if at >= self.end - 1e-7 {
            self.begin = self.end;
            self.bar += 1;
            if let Some((_, p)) = self.queued.take().filter(|(bar, _)| *bar == self.bar) {
                self.pattern = p;
            } else {
                log.repeated.fetch_add(1, Ordering::Relaxed);
            }
            self.new_bar(plan, log);
            at = self.begin;
        }
        for lane in 1..3 {
            for key in 0..128 {
                if self.held.get(lane).and_then(|r| r.get(key)) == Some(&true) {
                    self.event(log, lane as u8, key as u8, 0);
                }
            }
        }
        if !self.running() {
            return;
        }
        let tick = self.tick;
        if tick.is_multiple_of(4) {
            let chord_slot = (((at - self.begin) / (self.end - self.begin)) * 32.).floor() as usize;
            let root = self
                .pattern
                .roots
                .get(chord_slot.min(31))
                .copied()
                .unwrap_or(0);
            let upbeat = (tick / 4) % 2 == 1;
            self.event(
                log,
                1,
                36 + root
                    + if upbeat && self.pattern.busy {
                        self.pattern.answer
                    } else {
                        0
                    },
                if upbeat { 76 } else { 92 },
            );
            self.event(log, 2, if upbeat { 38 } else { 36 }, 100);
        }
        if tick.is_multiple_of(if self.pattern.busy { 2 } else { 4 }) {
            self.event(log, 2, 42, if tick.is_multiple_of(4) { 76 } else { 52 });
        }
        self.tick += 1;
        let beat = (self.begin + f64::from(self.tick) * self.unit).min(self.end);
        self.next_frame = plan
            .tempo_map
            .beat_to_sample(beat)
            .saturating_sub(self.base)
            .min(u64::from(u32::MAX)) as u32;
    }
    pub fn render(
        &mut self,
        plan: &CompiledPlan,
        log: &Journal,
        left: &mut [f32],
        right: &mut [f32],
    ) {
        let mut offset = 0;
        while self.running() && offset < left.len().min(right.len()) {
            if self.frame.saturating_sub(self.lease) > plan.sample_rate.saturating_mul(12) {
                self.stop(log);
                break;
            }
            if self.frame >= self.next_frame {
                self.step(plan, log);
            }
            let len = (self.next_frame.saturating_sub(self.frame) as usize)
                .clamp(1, 128)
                .min(left.len().min(right.len()) - offset);
            let (mut l, mut r) = ([0.; 128], [0.; 128]);
            for synth in &mut self.synths {
                synth.render(&mut l[..len], &mut r[..len]);
                for ((out_l, out_r), (a, b)) in left
                    .iter_mut()
                    .zip(right.iter_mut())
                    .skip(offset)
                    .zip(l.iter().zip(&r))
                    .take(len)
                {
                    *out_l = humhum_dsp::sanitize_sample(*out_l + a * 0.65);
                    *out_r = humhum_dsp::sanitize_sample(*out_r + b * 0.65);
                }
            }
            offset += len;
            self.frame = self.frame.saturating_add(len as u32);
        }
        if self.running() {
            log.frame.store(self.frame, Ordering::Release);
        }
    }
}
