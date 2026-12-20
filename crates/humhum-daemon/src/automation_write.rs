use humhum_compiler::CompiledTempoMap;
use humhum_schema::automation::{
    AutomationInterpolation, AutomationLane, AutomationMode, AutomationPoint, AutomationTarget,
    LiveAutomationValue,
};
use humhum_schema::{BeatRange, TrackId};
use uuid::Uuid;

#[derive(Clone)]
struct Stroke {
    points: Vec<AutomationPoint>,
    end: f64,
}

#[derive(Clone)]
pub(crate) struct Pass {
    pub id: Uuid,
    pub mode: AutomationMode,
    pub lane: AutomationLane,
    pub initial: f32,
    pub version: humhum_api::pb::ProjectVersion,
    strokes: Vec<Stroke>,
    active: bool,
    touched: bool,
    last_value: f32,
    last_beat: f64,
}

fn point(beat: f64, value: f32, interpolation: AutomationInterpolation) -> AutomationPoint {
    AutomationPoint {
        beat,
        value,
        interpolation,
    }
}

fn at(points: &[AutomationPoint], beat: f64, fallback: f32) -> AutomationPoint {
    let i = points.partition_point(|p| p.beat <= beat);
    match (i.checked_sub(1).and_then(|i| points.get(i)), points.get(i)) {
        (Some(a), Some(b)) if a.interpolation == AutomationInterpolation::Linear => point(
            beat,
            a.value + (b.value - a.value) * ((beat - a.beat) / (b.beat - a.beat)) as f32,
            a.interpolation,
        ),
        (Some(p), _) | (_, Some(p)) => point(beat, p.value, p.interpolation),
        _ => point(beat, fallback, AutomationInterpolation::Hold),
    }
}

pub(crate) fn bounds(target: AutomationTarget) -> std::ops::RangeInclusive<f32> {
    match target {
        AutomationTarget::Volume | AutomationTarget::ReverbSend { .. } => -90.0..=12.0,
        AutomationTarget::Pan => -1.0..=1.0,
        AutomationTarget::LowPass => 20.0..=20_000.,
        AutomationTarget::Vst3Parameter { .. } => 0.0..=1.0,
    }
}

impl Pass {
    pub fn new(
        mode: AutomationMode,
        track_id: Option<TrackId>,
        target: AutomationTarget,
        points: Vec<AutomationPoint>,
        initial: f32,
        version: humhum_api::pb::ProjectVersion,
    ) -> Self {
        Self {
            id: Uuid::new_v4(),
            mode,
            lane: AutomationLane {
                track_id,
                target,
                points,
            },
            initial,
            version,
            strokes: Vec::new(),
            active: false,
            touched: false,
            last_value: initial,
            last_beat: 0.,
        }
    }

    pub fn live(&self) -> Option<LiveAutomationValue> {
        self.active.then_some(LiveAutomationValue {
            track_id: self.lane.track_id,
            target: self.lane.target,
            value: self.last_value,
        })
    }

    fn begin(&mut self, beat: f64, value: f32) {
        self.strokes.push(Stroke {
            points: vec![point(beat, value, AutomationInterpolation::Hold)],
            end: beat,
        });
        self.active = true;
        self.last_value = value;
        self.last_beat = beat;
    }

    pub fn start_playback(&mut self, beat: f64) {
        if self.mode == AutomationMode::Write && !self.active {
            self.begin(beat, at(&self.lane.points, beat, self.initial).value);
        }
    }

    pub fn observe(&mut self, beat: f64, cycle: Option<BeatRange>) {
        if !self.active {
            return;
        }
        if beat < self.last_beat
            && let Some(range) = cycle
        {
            if let Some(stroke) = self.strokes.last_mut() {
                stroke.end = range.end_beat;
            }
            self.begin(range.start_beat, self.last_value);
        }
        if let Some(stroke) = self.strokes.last_mut() {
            stroke.end = stroke.end.max(beat);
        }
        self.last_beat = beat;
    }

    pub fn touch(&mut self, beat: f64, value: f32, begin: bool) -> Result<(), &'static str> {
        if !bounds(self.lane.target).contains(&value) {
            return Err("automation value is outside the parameter range");
        }
        if !begin && !self.touched {
            return Err("touch the control before moving it");
        }
        if self
            .strokes
            .iter()
            .map(|s| s.points.len() + 3)
            .sum::<usize>()
            >= 8100
        {
            return Err("automation lane point limit reached");
        }
        if !self.active {
            self.begin(beat, value);
        }
        let stroke = self.strokes.last_mut().ok_or("no active gesture")?;
        if beat < stroke.points.last().map_or(beat, |p| p.beat) {
            return Err("playhead moved backwards during a gesture");
        }
        if let Some(last) = stroke.points.last_mut() {
            if last.beat == beat {
                last.value = value;
            } else if last.value != value {
                last.interpolation = if begin {
                    AutomationInterpolation::Hold
                } else {
                    AutomationInterpolation::Linear
                };
                stroke
                    .points
                    .push(point(beat, value, AutomationInterpolation::Hold));
            }
        }
        stroke.end = beat;
        self.last_beat = beat;
        self.last_value = value;
        self.touched = true;
        Ok(())
    }

    pub fn release(&mut self, beat: f64) -> Result<(), &'static str> {
        if !self.touched {
            return Err("control is not touched");
        }
        self.observe(beat, None);
        self.touched = false;
        if self.mode == AutomationMode::Touch {
            self.active = false;
        }
        Ok(())
    }

    pub fn recorded(&self, tempo: &CompiledTempoMap) -> Option<AutomationLane> {
        if self.strokes.is_empty() {
            return None;
        }
        let mut result = self.lane.clone();
        for stroke in &self.strokes {
            let start = stroke.points.first()?.beat;
            let end = tempo.sample_to_beat(
                tempo
                    .beat_to_sample(stroke.end)
                    .max(tempo.beat_to_sample(start) + 1),
            );
            let guard = tempo.sample_to_beat(tempo.beat_to_sample(start).saturating_sub(1));
            let mut repair = Vec::new();
            if guard < start {
                let mut left = at(&result.points, guard, self.initial);
                left.interpolation = AutomationInterpolation::Hold;
                repair.push(left);
            }
            let right = at(&result.points, end, self.initial);
            result.points.retain(|p| p.beat < guard || p.beat > end);
            repair.extend(stroke.points.iter().copied().take_while(|p| p.beat < end));
            repair.push(right);
            result.points.extend(repair);
            result.points.sort_by(|a, b| a.beat.total_cmp(&b.beat));
        }
        Some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn touch_restores_the_old_ramp_latch_holds_to_stop_and_write_starts_without_touch() {
        let tempo = CompiledTempoMap::build(
            48000,
            &[humhum_schema::TempoPoint {
                beat: 0.,
                bpm: 120.,
            }],
        )
        .unwrap();
        for mode in [
            AutomationMode::Touch,
            AutomationMode::Latch,
            AutomationMode::Write,
        ] {
            let mut pass = Pass::new(
                mode,
                None,
                AutomationTarget::Volume,
                vec![
                    point(0., -20., AutomationInterpolation::Linear),
                    point(10., 0., AutomationInterpolation::Hold),
                ],
                -20.,
                Default::default(),
            );
            pass.start_playback(1.);
            assert_eq!(pass.live().is_some(), mode == AutomationMode::Write);
            pass.touch(2., -6., true).unwrap();
            pass.touch(3., -4., false).unwrap();
            pass.release(4.).unwrap();
            pass.observe(7., None);
            let lane = pass.recorded(&tempo).unwrap();
            assert!(
                (at(&lane.points, 1.5, 0.).value
                    - if mode == AutomationMode::Write {
                        -18.
                    } else {
                        -17.
                    })
                .abs()
                    < 0.002
            );
            assert_eq!(at(&lane.points, 3.5, 0.).value, -4.);
            assert_eq!(
                at(&lane.points, 5., 0.).value,
                if mode == AutomationMode::Touch {
                    -10.
                } else {
                    -4.
                }
            );
            assert_eq!(at(&lane.points, 8., 0.).value, -4.);
        }
    }
}
