use crate::AudioError;
use humhum_compiler::{CompiledNodeKind, CompiledPlan, RawMidiKind, SampleMidiEvent};
use humhum_schema::{TrackId, agent::PhraseNote};

const MAX_NOTES: usize = 128;
const MAX_EVENTS: usize = 2 * MAX_NOTES;

#[derive(Clone, Copy)]
pub(crate) struct PhraseStart {
    pub id: u128,
    pub generation: u64,
    pub track_id: TrackId,
    pub total_frames: u64,
}

pub(crate) struct PhrasePlayback {
    start: Option<PhraseStart>,
    events: [SampleMidiEvent; MAX_EVENTS],
    count: usize,
    elapsed: u64,
}

impl Default for PhrasePlayback {
    fn default() -> Self {
        let empty = SampleMidiEvent {
            channel: 1,
            sample_offset: 0,
            kind: RawMidiKind::NoteOff { pitch: 0 },
        };
        Self {
            start: None,
            events: [empty; MAX_EVENTS],
            count: 0,
            elapsed: 0,
        }
    }
}

impl PhrasePlayback {
    pub fn begin(&mut self, start: PhraseStart) {
        self.start = Some(start);
        self.count = 0;
        self.elapsed = 0;
    }

    pub fn clear(&mut self) {
        self.start = None;
    }

    pub fn current(&self) -> Option<PhraseStart> {
        self.start
    }

    pub fn push(&mut self, event: SampleMidiEvent) {
        if self.start.is_some()
            && let Some(slot) = self.events.get_mut(self.count)
        {
            *slot = event;
            self.count += 1;
        }
    }

    pub fn for_track(&self, track: TrackId) -> Option<(&[SampleMidiEvent], u64)> {
        self.start.filter(|start| start.track_id == track)?;
        self.events
            .get(..self.count)
            .map(|events| (events, self.elapsed))
    }

    pub fn advance(&mut self, frames: u64) {
        if let Some(start) = self.start {
            self.elapsed = self.elapsed.saturating_add(frames);
            if self.elapsed >= start.total_frames {
                self.clear();
            }
        }
    }
}

pub(crate) fn prepare(
    plan: &CompiledPlan,
    track_id: TrackId,
    anchor: f64,
    duration: f64,
    notes: &[PhraseNote],
) -> Result<(Vec<SampleMidiEvent>, u64), AudioError> {
    if !plan
        .track_metas
        .iter()
        .any(|meta| meta.track_id == track_id && meta.is_audible)
        || !plan.nodes.iter().any(|node| match node.kind {
            CompiledNodeKind::Synth {
                track_id: id,
                muted: false,
                ..
            }
            | CompiledNodeKind::Sampler {track_id:id,muted:false,..}
            | CompiledNodeKind::Vst3Instrument {
                track_id: id,
                muted: false,
                slot_idx: Some(_),
                ..
            } => id == track_id,
            _ => false,
        })
    {
        return Err(AudioError::InvalidPhrase("请选择可发声的乐器轨进行试听。"));
    }
    if notes.is_empty()
        || notes.len() > MAX_NOTES
        || !anchor.is_finite()
        || anchor < 0.0
        || !duration.is_finite()
        || duration <= 0.0
        || !(anchor + duration).is_finite()
    {
        return Err(AudioError::InvalidPhrase(
            "试听需要有效的拍范围和 1–128 个音符。",
        ));
    }
    let base = plan.tempo_map.beat_to_sample(anchor);
    let at = |beat: f64| {
        plan.tempo_map
            .beat_to_sample(anchor + beat)
            .saturating_sub(base)
    };
    let end = at(duration);
    let sample_rate = u64::from(plan.sample_rate);
    if end == 0 || end > 20 * sample_rate {
        return Err(AudioError::InvalidPhrase("乐句试听最长为 20 秒。"));
    }
    let mut events = Vec::with_capacity(notes.len() * 2);
    for note in notes {
        if note.pitch > 127
            || !note.velocity.is_finite()
            || !(0.0..=1.0).contains(&note.velocity)
            || !note.start_beat.is_finite()
            || note.start_beat < 0.0
            || note.start_beat >= duration
            || !note.duration_beats.is_finite()
            || note.duration_beats <= 0.0
        {
            return Err(AudioError::InvalidPhrase(
                "乐句包含超出试听范围或参数无效的音符。",
            ));
        }
        if note.velocity == 0.0 {
            continue;
        }
        let pitch = note.pitch;
        let start = at(note.start_beat).min(end.saturating_sub(1));
        let stop = at((note.start_beat + note.duration_beats).min(duration)).max(start + 1);
        events.push(SampleMidiEvent {
            channel: 1,
            sample_offset: start,
            kind: RawMidiKind::NoteOn {
                pitch,
                velocity: note.velocity,
            },
        });
        events.push(SampleMidiEvent {
            channel: 1,
            sample_offset: stop,
            kind: RawMidiKind::NoteOff { pitch },
        });
    }
    if events.is_empty() {
        return Err(AudioError::InvalidPhrase("乐句没有可发声的音符。"));
    }
    events.sort_by_key(|event| {
        (
            event.sample_offset,
            !matches!(event.kind, RawMidiKind::NoteOff { .. }),
        )
    });
    Ok((events, end + sample_rate / 2))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_on_and_off_use_the_full_tempo_map() {
        let mut project = humhum_state::create_demo_project();
        project.global.tempo_map = vec![
            humhum_schema::TempoPoint {
                beat: 0.0,
                bpm: 120.0,
            },
            humhum_schema::TempoPoint {
                beat: 1.0,
                bpm: 60.0,
            },
        ];
        let track = project.tracks[0].id;
        let plan =
            humhum_compiler::compile(&project, 1, &std::collections::HashMap::new()).unwrap();
        let note = PhraseNote {
            pitch: 60,
            velocity: 0.7,
            start_beat: 0.25,
            duration_beats: 0.5,
        };
        let (events, length) = prepare(&plan, track, 0.5, 1.0, &[note]).unwrap();
        assert_eq!(events[0].sample_offset, 6_000);
        assert_eq!(events[1].sample_offset, 24_000);
        assert_eq!(length, 60_000);
        assert!(prepare(&plan, track, 0.0, 24.0, &[]).is_err());
    }
}
