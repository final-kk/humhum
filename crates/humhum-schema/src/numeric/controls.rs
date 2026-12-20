use super::{Domain::*, Normalization};
use crate::{LiveParamCommand as Live, *};

pub fn volume(x: f32) -> Result<f32, String> {
    let y = Decibels.f32(x)?;
    if !10_f32.powf(y / 20.).is_finite() {
        return Err("volume_db overflows linear gain".into());
    }
    Ok(y)
}

// An editor may submit an entire slot after changing one knob. Never quantize
// other values, including values loaded from external DAWs.
macro_rules! knobs {
    ($report:ident,$p:ident,$old:ident, $($k:ident : $domain:ident $(, $lo:expr, $hi:expr)?);+ $(;)?) => {
        $(if $old.is_none_or(|o|o.$k!=$p.$k){
            $p.$k=$report.control($p.$k,knobs!(@value $domain,$p.$k $(,$lo,$hi)?)
                .map_err(|e|format!("{}: {e}",stringify!($k)))?);
        })+
    };
    (@value $d:ident,$v:expr)=>{$d.f32($v)};
    (@value $d:ident,$v:expr,$l:expr,$h:expr)=>{$d.in_range($v,$l,$h)};
}

pub fn synth(
    report: &mut Normalization,
    p: &mut NativeSynthConfig,
    old: Option<&NativeSynthConfig>,
) -> Result<(), String> {
    knobs!(report,p,old,attack_ms:Milliseconds,0.,f32::MAX; decay_ms:Milliseconds,0.,f32::MAX;
        sustain:Unit; release_ms:Milliseconds,0.,f32::MAX; cutoff_hz:Hertz,0.,f32::MAX;
        resonance:Continuous; detune_cents:Cents; brightness:Continuous);
    Ok(())
}

fn eq(report: &mut Normalization, p: &mut EqParams, prev: Option<&EqParams>) -> Result<(), String> {
    for (i, b) in p.bands.iter_mut().enumerate() {
        let old = prev.map(|o| &o.bands[i]);
        knobs!(report,b,old,freq_hz:Hertz,20.,20000.;gain_db:Decibels,-24.,24.;q:Q,0.1,20.);
    }
    Ok(())
}
fn compressor(
    report: &mut Normalization,
    p: &mut CompressorParams,
    old: Option<&CompressorParams>,
) -> Result<(), String> {
    knobs!(report,p,old,threshold_db:Decibels,-60.,0.;ratio:Ratio,1.,20.;attack_ms:Milliseconds,0.1,500.;
        release_ms:Milliseconds,5.,2000.;knee_db:Decibels,0.,f32::MAX;makeup_db:Decibels);
    volume(p.makeup_db)?;
    Ok(())
}
fn limiter(
    report: &mut Normalization,
    ceiling: &mut f32,
    release: &mut f32,
    old: Option<&LimiterParams>,
) -> Result<(), String> {
    if old.is_none_or(|p| p.ceiling_db != *ceiling) {
        *ceiling = report.control(*ceiling, Decibels.in_range(*ceiling, -24., 0.)?);
    }
    if old.is_none_or(|p| p.release_ms != *release) {
        *release = report.control(*release, Milliseconds.in_range(*release, 0., f32::MAX)?);
    }
    Ok(())
}
fn reverb(
    report: &mut Normalization,
    p: &mut ReverbParams,
    old: Option<&ReverbParams>,
) -> Result<(), String> {
    knobs!(report,p,old,room_size:Unit;damping:Unit;wet:Unit;dry:Unit;width:Unit;pre_delay_ms:Milliseconds,0.,120.);
    Ok(())
}

pub fn dsp(
    report: &mut Normalization,
    kind: &mut DspKind,
    prev: Option<&DspKind>,
) -> Result<(), String> {
    use DspKind::*;
    macro_rules! previous {
        ($variant:ident) => {
            if let Some($variant(p)) = prev {
                Some(p)
            } else {
                None
            }
        };
    }
    match kind {
        ParametricEq(p) => eq(report, p, previous!(ParametricEq)),
        Compressor(p) => compressor(report, p, previous!(Compressor)),
        Limiter(p) => limiter(
            report,
            &mut p.ceiling_db,
            &mut p.release_ms,
            previous!(Limiter),
        ),
        Reverb(p) => reverb(report, p, previous!(Reverb)),
        Gain(p) => {
            let old = previous!(Gain);
            knobs!(report,p,old,gain_db:Decibels,-60.,24.;pan:Pan);
            Ok(())
        }
        ExternalVst3(_) => Ok(()),
    }
}
pub fn live(cmd: &mut Live) -> Result<(), String> {
    let report = &mut Normalization::default();
    match cmd {
        Live::SetTrackVolume { volume_db, .. } | Live::SetMasterVolume { volume_db } => {
            *volume_db = volume(*volume_db)?
        }
        Live::SetTrackPan { pan, .. } => *pan = Pan.f32(*pan)?,
        Live::SetEq { params, .. } => eq(report, params, None)?,
        Live::SetCompressor { params, .. } => compressor(report, params, None)?,
        Live::SetReverb { params, .. } => reverb(report, params, None)?,
        Live::SetLimiter {
            ceiling_db,
            release_ms,
            ..
        } => limiter(report, ceiling_db, release_ms, None)?,
        Live::ClearAll | Live::ClearDsp { .. } | Live::ClearMaster | Live::ClearTrack { .. } => (),
    }
    Ok(())
}
