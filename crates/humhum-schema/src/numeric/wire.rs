use super::{Domain, Domain::*, Normalization, neighboring};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Input-only adapter. Persisted ProjectState, archived commands and ordinary
/// queries never pass through an edit decoder.
#[derive(Serialize)]
#[serde(transparent)]
pub struct EditInput<T>(pub T);

impl<'de, T: serde::de::DeserializeOwned> Deserialize<'de> for EditInput<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut v = Value::deserialize(deserializer)?;
        edit_wire(&mut v).map_err(serde::de::Error::custom)?;
        serde_json::from_value(v)
            .map(Self)
            .map_err(serde::de::Error::custom)
    }
}

// Integer fields must reach serde as integers. Never coerce fractional IDs,
// frame counters or arbitrary program parameters through f64.
fn discrete(value: &mut Value, report: &mut Normalization) {
    if value.is_f64()
        && let Some(n) = value.as_f64()
        && n.abs() < 9_007_199_254_740_992.
        && neighboring(n, n.round())
    {
        report.repaired += usize::from(n != n.round());
        *value = Value::from(n.round() as i64);
    }
}

/// Only called for edit input, never stored state, readbacks or binary references.
pub fn edit_wire(v: &mut Value) -> Result<Normalization, String> {
    let mut report = Normalization::default();
    visit(v, &mut report)?;
    Ok(report)
}

// A decimal immediately below a control tick can round up during f64 -> f32.
// Intervene only where narrowing would change the decision. Keep exact source
// echoes, including the shortest round-trip spelling emitted by serde_json.
fn guard(
    v: &mut Value,
    d: Domain,
    lo: f64,
    hi: f64,
    report: &mut Normalization,
) -> Result<(), String> {
    let Some(x) = v.as_f64() else { return Ok(()) };
    let bounded = super::bounded(x, lo, hi, d)?;
    if x != bounded {
        report.repaired += 1;
        *v = bounded.into();
        return Ok(());
    }
    if d == Native || x == f64::from(x as f32) {
        return Ok(());
    }
    let exact = d.normalize(x)?;
    let single = d.f32(x as f32)?;
    if single != exact as f32
        && (d != Velocity || (x * 127.).round() / 127. != x)
        && (x as f32).to_string().parse::<f64>() != Ok(x)
    {
        *v = exact.into();
        report.truncated += 1;
    }
    Ok(())
}

fn visit(v: &mut Value, report: &mut Normalization) -> Result<(), String> {
    match v {
        Value::Object(obj) => {
            let obj_is_event = obj.contains_key("key")
                && obj.contains_key("duration")
                && obj.contains_key("start");
            let is_cc = obj.get("action").and_then(Value::as_str) == Some("replace_cc");
            let is_midi = matches!(
                obj.get("type").and_then(Value::as_str),
                Some("control_change" | "pitch_bend" | "poly_pressure" | "channel_pressure")
            );
            let points = match obj
                .get("target")
                .and_then(|t| t.get("type"))
                .and_then(Value::as_str)
            {
                Some("pan") => Some((Pan, -1., 1.)),
                Some("volume" | "reverb_send") => Some((Decibels, -90., 12.)),
                Some("low_pass") => Some((Hertz, 20., 20000.)),
                Some("vst3_parameter") => Some((Native, 0., 1.)),
                _ if obj.contains_key("kind") && obj.contains_key("points") => Some((Unit, 0., 1.)),
                _ => None,
            };
            for (k, v) in obj {
                match k.as_str() {
                    "parameters" if v.is_object() => continue,
                    "program" if v.is_number() => discrete(v, report),
                    "metadata" | "program" => continue,
                    "value" if is_midi => discrete(v, report),
                    "points" if is_cc => {
                        if let Some(rows) = v.as_array_mut() {
                            for row in rows {
                                if let Some(value) = row.get_mut(1) {
                                    discrete(value, report);
                                }
                            }
                        }
                    }
                    "points" | "initial_value" if points.is_some() => {
                        if let Some((d, lo, hi)) = points {
                            if let Some(rows) = v.as_array_mut() {
                                for row in rows {
                                    if let Some(p) = row.get_mut("value") {
                                        guard(p, d, lo, hi, report)?;
                                    }
                                }
                            } else {
                                guard(v, d, lo, hi, report)?;
                            }
                        }
                    }
                    "pitch"
                    | "min_velocity"
                    | "max_velocity"
                    | "key"
                    | "min_semitone_gap"
                    | "count"
                    | "string"
                    | "fret"
                    | "channel"
                    | "velocity_midi"
                    | "transpose"
                    | "numerator"
                    | "denominator"
                    | "key_root_pitch_class"
                    | "root_pitch_class"
                    | "bass_pitch_class"
                    | "cc"
                    | "octave"
                    | "root"
                    | "low"
                    | "high"
                    | "duration_percent" | "depth_permille" | "phase_deg" | "asymmetry" | "link_percent"
                    | "max_preroll_ms" | "max_overlap_ms"
                    | "split_ms" | "padding_ms" | "intensity_percent" | "fade_ms" | "duration_ms"
                    | "prediction_steps" | "speedup" | "seed"
                    | "param_index"
                    | "param_id"
                    | "lookahead_samples" => discrete(v, report),
                    "velocity" if obj_is_event && v.is_number() => discrete(v, report),
                    "velocity" => guard(v, Velocity, 0., 1., report)?,
                    "volume_db" | "gain_db" | "gain_delta_db" | "makeup_db" => {
                        guard(v, Decibels, f64::MIN, f64::MAX, report)?
                    }
                    "threshold_db" => guard(v, Decibels, -60., 0., report)?,
                    "ceiling_db" => guard(v, Decibels, -24., 0., report)?,
                    "ratio" => guard(v, Ratio, 1., 20., report)?,
                    "q" => guard(v, Q, 0.1, 20., report)?,
                    "freq_hz" => guard(v, Hertz, 20., 20000., report)?,
                    "attack_ms" | "release_ms" | "decay_ms" | "fade_in_ms" | "fade_out_ms"
                    | "crossfade_ms" => guard(v, Milliseconds, 0., f64::MAX, report)?,
                    "pre_delay_ms" => guard(v, Milliseconds, 0., 120., report)?,
                    "normalized_value" => guard(v, Native, 0., 1., report)?,
                    "pan" => guard(v, Pan, -1., 1., report)?,
                    "locked_pitches" => {
                        if let Some(list) = v.as_array_mut() {
                            for n in list {
                                discrete(n, report);
                            }
                        }
                    }
                    "notes" => {
                        if let Value::Array(notes) = v {
                            for n in notes {
                                if let Value::Array(row) = n
                                    && row.len() == 4
                                {
                                    discrete(&mut row[0], report);
                                    discrete(&mut row[3], report);
                                } else {
                                    visit(n, report)?;
                                }
                            }
                        }
                    }
                    "wet" | "dry" | "room_size" | "width" | "damping" | "sustain" | "swing"
                    | "intensity" | "density" => guard(v, Unit, 0., 1., report)?,
                    _ => visit(v, report)?,
                }
            }
        }
        Value::Array(list) => {
            for item in list {
                visit(item, report)?;
            }
        }
        _ => (),
    }
    Ok(())
}
