//! Numeric policy for authored values, never a serializer or a migration.
//! Source timestamps, plugin readback and measured quantities retain their native precision.
use crate::{BeatRange, automation::AutomationTarget};

#[derive(
    Default, Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub struct Normalization {
    pub repaired: usize,
    pub truncated: usize,
    /// First tempo repair, as [requested, applied].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tempo: Option<(f64, f64)>,
}

impl Normalization {
    pub fn control(&mut self, old: f32, new: f32) -> f32 {
        if old.to_bits() != new.to_bits() {
            if old == new || old.to_bits().abs_diff(new.to_bits()) <= 2 {
                self.repaired += 1;
            } else {
                self.truncated += 1;
            }
        }
        new
    }
}

mod controls;
pub use controls::*;
mod wire;
pub use wire::*;

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Domain {
    Bpm,
    Beat,
    Duration,
    Offset,
    Seconds,
    Milliseconds,
    Decibels,
    Pan,
    Hertz,
    Q,
    Ratio,
    Unit,
    Velocity,
    Cents,
    Continuous,
    Native,
}

impl Domain {
    pub fn decimals(self) -> Option<u32> {
        use Domain::*;
        match self {
            Bpm | Decibels | Hertz | Milliseconds | Cents => Some(3),
            Beat | Duration | Offset | Seconds => Some(9),
            Q => Some(5),
            Ratio => Some(4),
            Pan | Unit | Velocity | Continuous => Some(6),
            Native => None,
        }
    }
    pub fn bounds(self) -> (f64, f64) {
        use Domain::*;
        match self {
            Bpm => (20., 300.),
            Pan => (-1., 1.),
            Velocity | Unit => (0., 1.),
            Beat | Seconds | Duration => (0., f64::MAX),
            _ => (f64::MIN, f64::MAX),
        }
    }
    pub fn normalize(self, x: f64) -> Result<f64, String> {
        let (lo, hi) = self.bounds();
        let x = bounded(x, lo, hi, self)?;
        let y = self.decimals().map_or(x, |d| decimal(x, d, false));
        if self == Self::Duration && y <= 0. {
            return Err("duration must be positive at 1e-9 beat precision".into());
        }
        Ok(y)
    }
    pub fn f32(self, x: f32) -> Result<f32, String> {
        let (lo, hi) = self.bounds();
        self.in_range(x, lo as f32, hi as f32)
    }
    pub fn in_range(self, x: f32, lo: f32, hi: f32) -> Result<f32, String> {
        if !x.is_finite() || x < lo || x > hi {
            return Err(format!("{self:?} {x} outside {lo}..={hi}"));
        }
        if x == 0. {
            return Ok(0.);
        }
        // MIDI values are exact encoder/decoder pairs, not authored decimals.
        if self == Self::Velocity && (x * 127.).round() / 127. == x {
            return Ok(x);
        }
        Ok(self
            .decimals()
            .map_or(x, |d| decimal(f64::from(x), d, true) as f32))
    }
}

pub fn neighboring(a: f64, b: f64) -> bool {
    a.is_finite() && b.is_finite() && (a == b || a.to_bits().abs_diff(b.to_bits()) <= 2)
}

fn bounded(x: f64, lo: f64, hi: f64, domain: Domain) -> Result<f64, String> {
    if x == 0. {
        return Ok(0.);
    }
    if (lo..=hi).contains(&x) {
        return Ok(x);
    }
    // Subtraction of unit-scale values can leave a small negative residue
    // at zero, where the spacing between representable numbers is subnormal.
    if neighboring(x, lo) || (lo == 0. && (-2. * f64::EPSILON..0.).contains(&x)) {
        return Ok(lo);
    }
    if neighboring(x, hi) {
        return Ok(hi);
    }
    Err(format!("{domain:?} {x} outside {lo}..={hi}"))
}

// Compare the value to the *representable* nearest tick before truncating.
// Multiplication alone can place an exact tick just below itself (128.003 * 1000).
fn decimal(x: f64, places: u32, single: bool) -> f64 {
    let scale = 10_u32.pow(places) as f64;
    let scaled = x * scale;
    if scaled.abs() >= (1_u64 << 52) as f64 {
        return x;
    }
    let nearest = scaled.round() / scale;
    let exact = if single {
        nearest as f32 == x as f32
    } else {
        nearest == x
    };
    let noise = if single {
        (nearest as f32).to_bits().abs_diff((x as f32).to_bits()) <= 2
    } else {
        neighboring(x, nearest)
    };
    let y = if exact || (noise && (scaled - scaled.round()).abs() < 0.125) {
        nearest
    } else {
        scaled.trunc() / scale
    };
    if y == 0. { 0. } else { y }
}

/// Arithmetic between authored coordinates is exact in nanobeats. Subtracting
/// nearby large f64 values otherwise magnifies cancellation beyond two ULPs.
/// Off-grid source timestamps stay on their native timebase.
pub fn beat_sum(a: f64, b: f64) -> f64 {
    const SCALE: f64 = 1_000_000_000.;
    let tick = |x: f64| {
        let t = (x * SCALE).round();
        (t.abs() < (1_u64 << 52) as f64 && neighboring(x, t / SCALE)).then_some(t)
    };
    match (tick(a), tick(b)) {
        (Some(x), Some(y)) => (x + y) / SCALE,
        _ => a + b,
    }
}

pub fn range(mut r: BeatRange) -> Result<BeatRange, String> {
    r.start_beat = Domain::Beat.normalize(r.start_beat)?;
    r.end_beat = Domain::Beat.normalize(r.end_beat)?;
    if r.start_beat >= r.end_beat {
        return Err("invalid beat range after normalization".into());
    }
    Ok(r)
}

/// Apply before building the capture timeline. Recorded sample boundaries
/// themselves never pass through this function.
pub fn recording_options(options: &mut crate::takes::RecordingOptions) -> Result<(), String> {
    let pre = bounded(options.preroll_beats, 0., 256., Domain::Beat)?;
    options.preroll_beats = Domain::Beat.normalize(pre)?;
    options.punch = options.punch.map(range).transpose()?;
    options.cycle = options.cycle.map(range).transpose()?;
    Ok(())
}

/// A plugin owns its discrete control lattice. Match the playback automation
/// convention; continuous parameters are passed through bit-for-bit.
pub fn plugin_value(x: f32, steps: u32) -> Result<f32, String> {
    let value = Domain::Native.in_range(x, 0., 1.)?;
    if steps == 0 {
        Ok(value)
    } else {
        let n = steps as f32;
        Ok((value * n).round() / n)
    }
}

pub fn automation(target: AutomationTarget, x: f32) -> Result<f32, String> {
    use AutomationTarget::*;
    match target {
        Volume | ReverbSend { .. } => Domain::Decibels.in_range(x, -90., 12.),
        Pan => Domain::Pan.f32(x),
        LowPass => Domain::Hertz.in_range(x, 20., 20000.),
        Vst3Parameter { .. } => Domain::Native.in_range(x, 0., 1.),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shared_js_fixtures() {
        let cases: Vec<(f64, u32, f64)> =
            serde_json::from_str(include_str!("vectors.json")).unwrap();
        for (x, d, expected) in cases {
            assert_eq!(decimal(x, d, false), expected);
        }
    }

    #[test]
    fn discrete_and_continuous_plugins_keep_their_native_scales() {
        assert_eq!(plugin_value(0.31, 3), Ok(1. / 3.));
        assert_eq!(plugin_value(0.12345678, 0), Ok(0.12345678));
        assert!(plugin_value(1.01, 3).is_err());
    }
    #[test]
    fn recording_inputs_are_checked_before_mapping_to_samples() {
        let mut opts = crate::takes::RecordingOptions {
            preroll_beats: 0.3 - 0.2,
            punch: Some(BeatRange {
                start_beat: 0.1 + 0.2,
                end_beat: 1.3333333339,
            }),
            ..Default::default()
        };
        recording_options(&mut opts).unwrap();
        assert_eq!(opts.preroll_beats, 0.1);
        assert_eq!(
            opts.punch.unwrap(),
            BeatRange {
                start_beat: 0.3,
                end_beat: 1.333333333
            }
        );
        opts.preroll_beats = 256.0000000001;
        assert!(recording_options(&mut opts).is_err());
        opts.preroll_beats = 1.;
        opts.cycle = Some(BeatRange {
            start_beat: 1.,
            end_beat: 1.0000000001,
        });
        assert!(recording_options(&mut opts).is_err());
    }
    #[test]
    fn legal_ticks_are_fixed_points() {
        for i in 20000..=300000 {
            let x = i as f64 / 1000.;
            assert_eq!(Domain::Bpm.normalize(x), Ok(x));
        }
        for i in 0..=1000000 {
            let x = i as f32 / 1e6;
            assert_eq!(Domain::Unit.f32(x), Ok(x));
        }
        for i in 0..=127 {
            let x = i as f32 / 127.;
            assert_eq!(Domain::Velocity.f32(x), Ok(x));
        }
    }
    #[test]
    fn authored_arithmetic_and_native_timebases() {
        assert_eq!(Domain::Beat.normalize(0.3 - 0.2 - 0.1), Ok(0.));
        assert!(Domain::Beat.normalize(-1e-12).is_err());
        assert_eq!(beat_sum(1234.8, -1234.7), 0.1);
        assert_eq!(beat_sum(1. / 3., 1.), 1. / 3. + 1.);
        let mut beat = 0.;
        for _ in 0..10000 {
            beat = beat_sum(beat, 0.1);
        }
        assert_eq!(beat, 1000.);
        for division in [3, 5, 7] {
            for bar in 0..1000 {
                let at = |i| {
                    Domain::Beat
                        .normalize((bar * division + i) as f64 / f64::from(division))
                        .unwrap()
                };
                let mut pos = at(0);
                for i in 0..division {
                    pos = beat_sum(pos, beat_sum(at(i + 1), -at(i)));
                }
                assert_eq!(pos, (bar + 1) as f64);
            }
        }
    }
    #[test]
    fn idempotent_on_f32_and_f64() {
        for i in 1..=10000 {
            let x = (i as f64).sin() * 100.0;
            for d in [
                Domain::Decibels,
                Domain::Continuous,
                Domain::Q,
                Domain::Ratio,
                Domain::Offset,
            ] {
                let y = d.normalize(x).unwrap();
                let z = d.f32(x as f32).unwrap();
                assert_eq!(d.normalize(y), Ok(y));
                assert_eq!(d.f32(z), Ok(z));
            }
        }
        let mut x = 128.003;
        for _ in 0..10000 {
            x = Domain::Bpm.normalize(x).unwrap();
        }
        assert_eq!(x, 128.003);
    }
}
