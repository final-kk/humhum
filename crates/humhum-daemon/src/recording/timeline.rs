use humhum_audio::recording::RecordPlayback;
use humhum_compiler::CompiledTempoMap;
use humhum_schema::{BeatRange, TimeSignaturePoint, takes::RecordingOptions};
use tonic::Status;

pub(super) struct CaptureTimeline {
    pub playback: RecordPlayback,
    pub punch: Option<BeatRange>,
    pub entry: f64,
    pub offset_seconds: f64,
}

pub(super) struct Pass {
    pub from_seconds: f64,
    pub to_seconds: f64,
    pub start: f64,
    pub end: f64,
}

impl CaptureTimeline {
    pub fn new(
        options: &RecordingOptions,
        playhead: f64,
        tempo: &CompiledTempoMap,
        meters: &[TimeSignaturePoint],
        offset_samples: i32,
    ) -> Result<Self, Status> {
        let fail = |message| Status::invalid_argument(message);
        if options.count_in_bars > 16
            || !options.preroll_beats.is_finite()
            || !(0.0..=256.0).contains(&options.preroll_beats)
        {
            return Err(fail("Count-in must be 0–16 bars and preroll 0–256 beats"));
        }
        for range in [options.cycle, options.punch].into_iter().flatten() {
            if !range.start_beat.is_finite()
                || !range.end_beat.is_finite()
                || range.start_beat < 0.0
                || tempo.beat_to_sample(range.end_beat) <= tempo.beat_to_sample(range.start_beat)
            {
                return Err(fail(
                    "Recording range must span at least one sample on the project timeline",
                ));
            }
        }
        if let (Some(p), Some(c)) = (options.punch, options.cycle)
            && (p.start_beat < c.start_beat || p.end_beat > c.end_beat)
        {
            return Err(fail("The punch range must be inside the cycle"));
        }
        let entry = options
            .cycle
            .or(options.punch)
            .map_or(playhead, |r| r.start_beat);
        let start_beat = (entry - options.preroll_beats).max(0.0);
        let meter = meters
            .iter()
            .rev()
            .find(|meter| meter.beat <= start_beat)
            .ok_or_else(|| fail("Missing time signature at record entry"))?;
        let bpm = tempo.bpm_at_sample(tempo.beat_to_sample(start_beat));
        let click_period_samples = (f64::from(tempo.sample_rate) * 60.0 / bpm * 4.0
            / f64::from(meter.denominator))
        .round() as u32;
        Ok(Self {
            playback: RecordPlayback {
                start_beat,
                cycle: options.cycle,
                count_clicks: u32::from(options.count_in_bars) * u32::from(meter.numerator),
                click_period_samples,
                clicks_per_bar: meter.numerator,
            },
            punch: options.punch,
            entry,
            offset_seconds: f64::from(offset_samples) / f64::from(tempo.sample_rate),
        })
    }

    pub fn passes(&self, elapsed: f64, tempo: &CompiledTempoMap) -> Vec<Pass> {
        let click_seconds = f64::from(self.playback.count_clicks)
            * f64::from(self.playback.click_period_samples)
            / f64::from(tempo.sample_rate);
        let origin =
            tempo.beat_to_seconds(self.playback.start_beat) - click_seconds - self.offset_seconds;
        let window = self.punch.or(self.playback.cycle);
        let min_time = window.map_or_else(
            || {
                if self.entry == self.playback.start_beat && self.playback.count_clicks == 0 {
                    origin.max(0.0)
                } else {
                    tempo.beat_to_seconds(self.entry)
                }
            },
            |r| tempo.beat_to_seconds(r.start_beat),
        );
        let max_time = window.map_or(f64::INFINITY, |r| tempo.beat_to_seconds(r.end_beat));
        let cycle = self
            .playback
            .cycle
            .map(|r| tempo.beat_to_seconds(r.end_beat) - tempo.beat_to_seconds(r.start_beat));
        let mut passes = Vec::new();
        let mut iteration = 0u64;
        loop {
            let shift = iteration as f64 * cycle.unwrap_or(0.0);
            let from = (min_time - origin + shift).max(0.0);
            let to = (max_time - origin + shift).min(elapsed);
            if from >= elapsed {
                break;
            }
            if to > from {
                passes.push(Pass {
                    from_seconds: from,
                    to_seconds: to,
                    start: tempo.seconds_to_beat(origin + from - shift),
                    end: tempo.seconds_to_beat(origin + to - shift),
                });
            }
            if cycle.is_none() {
                break;
            }
            iteration += 1;
        }
        passes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use humhum_schema::TempoPoint;

    #[test]
    fn punch_three_passes_across_tempo_change_skips_count_in_and_preroll() {
        let tempo = CompiledTempoMap::build(
            48_000,
            &[
                TempoPoint {
                    beat: 0.,
                    bpm: 120.,
                },
                TempoPoint { beat: 6., bpm: 60. },
            ],
        )
        .unwrap();
        let meters = [TimeSignaturePoint {
            beat: 0.,
            numerator: 3,
            denominator: 4,
        }];
        let options = RecordingOptions {
            cycle: Some(BeatRange {
                start_beat: 4.,
                end_beat: 8.,
            }),
            punch: Some(BeatRange {
                start_beat: 5.,
                end_beat: 7.,
            }),
            count_in_bars: 1,
            preroll_beats: 2.,
        };
        let timeline = CaptureTimeline::new(&options, 0., &tempo, &meters, 0).unwrap();
        // Count 1.5s, preroll 1s, then each cycle is 3s (two beats at each tempo).
        let takes = timeline.passes(10.4, &tempo);
        assert_eq!(takes.len(), 3);
        for (i, pass) in takes.iter().enumerate() {
            assert_eq!(pass.from_seconds, 3. + 3. * i as f64);
            assert_eq!(pass.start, 5.);
        }
        assert_eq!((takes[0].to_seconds, takes[0].end), (4.5, 7.));
        assert!((takes[2].end - 6.9).abs() < 1e-9);
        assert!(timeline.passes(1., &tempo).is_empty());
    }
}
