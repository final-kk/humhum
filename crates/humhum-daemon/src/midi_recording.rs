use humhum_audio::recording::CapturedMidi;
use humhum_schema::{
    NoteId, SemanticNote, SymbolicClip,
    project::{MidiChannelEvent, MidiChannelMessage},
};
use std::collections::{BTreeMap, VecDeque};

#[derive(Default)]
pub(crate) struct MidiClipBuilder {
    held: BTreeMap<(u8, u8), VecDeque<(f64, u8)>>,
    clip: SymbolicClip,
}

impl MidiClipBuilder {
    pub(crate) fn push(&mut self, beat: f64, status: u8, key: u8, value: u8) {
        if key > 127 || value > 127 {
            return;
        }
        let channel = (status & 0x0f) + 1;
        let message = match status & 0xf0 {
            0x90 if value != 0 => {
                self.held
                    .entry((channel, key))
                    .or_default()
                    .push_back((beat, value));
                return;
            }
            0x80 | 0x90 => {
                if let Some((start, velocity)) = self
                    .held
                    .get_mut(&(channel, key))
                    .and_then(VecDeque::pop_front)
                {
                    self.clip
                        .notes
                        .push(note(channel, key, start, beat, velocity));
                }
                return;
            }
            0xa0 => MidiChannelMessage::PolyPressure { key, value },
            0xc0 => MidiChannelMessage::ProgramChange { program: key },
            0xd0 => MidiChannelMessage::ChannelPressure { value: key },
            0xb0 => MidiChannelMessage::ControlChange { cc: key, value },
            0xe0 => MidiChannelMessage::PitchBend {
                value: (u16::from(value) << 7) | u16::from(key),
            },
            _ => return,
        };
        self.clip.midi_events.push(MidiChannelEvent {
            beat,
            channel,
            message,
        });
    }

    pub(crate) fn finish(mut self, end: f64) -> (SymbolicClip, f64) {
        for ((channel, pitch), held) in self.held {
            for (start, velocity) in held {
                self.clip
                    .notes
                    .push(note(channel, pitch, start, end, velocity));
            }
        }
        self.clip.notes.sort_by(|a, b| {
            a.start_beat
                .total_cmp(&b.start_beat)
                .then_with(|| a.pitch.cmp(&b.pitch))
        });
        let duration = self
            .clip
            .notes
            .iter()
            .map(|note| note.start_beat + note.duration_beats)
            .chain(self.clip.midi_events.iter().map(|event| event.beat))
            .fold(end.max(1e-6), f64::max);
        (self.clip, duration)
    }
}

fn note(channel: u8, pitch: u8, start_beat: f64, end: f64, velocity: u8) -> SemanticNote {
    SemanticNote {
        id: NoteId::new(),
        channel,
        pitch,
        start_beat,
        duration_beats: (end - start_beat).max(1e-6),
        velocity: f32::from(velocity) / 127.,
        articulation: Default::default(),
        humanize_offset_ms: 0.,
        performance: None,
    }
}

pub(crate) fn assemble_window(
    events: &[CapturedMidi],
    from: f64,
    to: f64,
    as_beat: impl Fn(f64) -> f64,
    channel: Option<u8>,
) -> SymbolicClip {
    let mut builder = MidiClipBuilder::default();
    let from_us = (from * 1_000_000.0).round() as u64;
    let to_us = (to * 1_000_000.0).round() as u64;
    let first = events.partition_point(|ev| ev.time_micros < from_us);
    let selected = |ev: &&CapturedMidi| channel.is_none_or(|c| c == (ev.status & 15) + 1);
    let mut controllers = BTreeMap::new();
    // Reconstruct keys held at punch-in and chase the most recent value of each controller.
    for event in events[..first].iter().filter(selected) {
        match event.status & 0xf0 {
            0x80 | 0x90 => builder.push(0.0, event.status, event.key, event.velocity),
            kind => {
                let key = if kind == 0xb0 || kind == 0xa0 {
                    event.key
                } else {
                    0
                };
                controllers.insert((event.status, key), *event);
            }
        }
    }
    builder.clip.notes.clear();
    for event in controllers.into_values() {
        builder.push(0.0, event.status, event.key, event.velocity);
    }
    for event in events[first..]
        .iter()
        .take_while(|ev| ev.time_micros < to_us)
        .filter(selected)
    {
        let beat = as_beat((event.time_micros as f64 * 1e-6 - from).max(0.0));
        builder.push(beat, event.status, event.key, event.velocity);
    }
    builder.finish(as_beat(to - from)).0
}
