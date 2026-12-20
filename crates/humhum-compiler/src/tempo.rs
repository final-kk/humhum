use crate::error::CompileError;
use humhum_schema::TempoPoint;

#[derive(Debug, Clone, PartialEq)]
pub struct CompiledTempoSegment {
    pub start_beat: f64,
    pub start_sec: f64,
    pub bpm: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CompiledTempoMap {
    pub sample_rate: u32,
    pub segments: Vec<CompiledTempoSegment>,
}

impl CompiledTempoMap {
    pub fn build(sample_rate: u32, tempo_map: &[TempoPoint]) -> Result<Self, CompileError> {
        if tempo_map.is_empty() {
            return Err(CompileError::InvalidTempoMap(
                "tempo_map cannot be empty".into(),
            ));
        }
        let mut sorted = tempo_map.to_vec();
        sorted.sort_by(|a, b| a.beat.total_cmp(&b.beat));

        let mut segments = Vec::with_capacity(sorted.len());
        let mut acc_sec = 0.0_f64;
        for (i, pt) in sorted.iter().enumerate() {
            if pt.bpm <= 0.0 || !pt.bpm.is_finite() {
                return Err(CompileError::InvalidTempoMap(format!(
                    "invalid bpm {}",
                    pt.bpm
                )));
            }
            if i > 0 {
                let prev = &sorted[i - 1];
                let delta_beats = (pt.beat - prev.beat).max(0.0);
                acc_sec += delta_beats * (60.0 / prev.bpm);
            }
            segments.push(CompiledTempoSegment {
                start_beat: pt.beat,
                start_sec: acc_sec,
                bpm: pt.bpm,
            });
        }
        Ok(Self {
            sample_rate,
            segments,
        })
    }

    #[must_use]
    pub fn beat_to_seconds(&self, beat: f64) -> f64 {
        let b = beat.max(0.0);
        let idx = self
            .segments
            .partition_point(|s| s.start_beat <= b)
            .saturating_sub(1);
        let seg = &self.segments[idx];
        seg.start_sec + (b - seg.start_beat) * (60.0 / seg.bpm)
    }

    #[must_use]
    pub fn seconds_to_beat(&self, seconds: f64) -> f64 {
        let sec = seconds.max(0.0);
        let idx = self
            .segments
            .partition_point(|s| s.start_sec <= sec)
            .saturating_sub(1);
        let seg = &self.segments[idx];
        seg.start_beat + (sec - seg.start_sec) * (seg.bpm / 60.0)
    }

    #[must_use]
    pub fn beat_to_sample(&self, beat: f64) -> u64 {
        let sec = self.beat_to_seconds(beat);
        (sec * f64::from(self.sample_rate)).round().max(0.0) as u64
    }

    #[must_use]
    pub fn sample_to_beat(&self, sample: u64) -> f64 {
        let sec = sample as f64 / f64::from(self.sample_rate);
        self.seconds_to_beat(sec)
    }

    #[must_use]
    pub fn bpm_at_sample(&self, sample: u64) -> f64 {
        let sec = sample as f64 / f64::from(self.sample_rate.max(1));
        let idx = self
            .segments
            .partition_point(|s| s.start_sec <= sec)
            .saturating_sub(1);
        self.segments[idx].bpm
    }
}
