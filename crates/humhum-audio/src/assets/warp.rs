use super::{AudioClipBuffer, source::Source};
use crate::AudioError;
use humhum_compiler::plan::CompiledWarp;
use std::{
    ffi::c_void,
    io::{BufWriter, Write},
    path::Path,
    ptr::NonNull,
};

unsafe extern "C" {
    fn hh_stretch_new(rate: i32, pitch: f32, input: *mut i32, output: *mut i32) -> *mut c_void;
    fn hh_stretch_delete(s: *mut c_void);
    fn hh_stretch_seek(
        s: *mut c_void,
        left: *const f32,
        right: *const f32,
        n: i32,
        ratio: f64,
    ) -> bool;
    fn hh_stretch_process(
        s: *mut c_void,
        left: *const f32,
        right: *const f32,
        n: i32,
        out_l: *mut f32,
        out_r: *mut f32,
        m: i32,
    ) -> bool;
}

struct Stretch(NonNull<c_void>);
impl Drop for Stretch {
    fn drop(&mut self) {
        unsafe {
            hh_stretch_delete(self.0.as_ptr());
        }
    }
}
fn fail(message: &str) -> AudioError {
    AudioError::Asset(format!("audio warp: {message}"))
}

pub(super) fn render(path: &Path, rate: u32, warp: &CompiledWarp) -> Result<Source, AudioError> {
    let source = Source::open(path)?;
    let (_, actual_rate, _) = super::audio_file_info(path)?;
    if actual_rate != warp.source_rate {
        return Err(fail("source sample rate changed; check the warp anchors"));
    }
    let rescale = |frame: u64| {
        ((u128::from(frame) * u128::from(rate) + u128::from(actual_rate) / 2)
            / u128::from(actual_rate)) as u64
    };
    let points: Vec<_> = warp
        .points
        .iter()
        .map(|&(source, target)| (rescale(source), target))
        .collect();
    let (&(first, 0), &(last, len)) = (
        points.first().ok_or_else(|| fail("missing first anchor"))?,
        points.last().ok_or_else(|| fail("missing last anchor"))?,
    ) else {
        return Err(fail("first target must be zero"));
    };
    if points.len() < 2
        || last > source.output_len(rate) + 1
        || points
            .windows(2)
            .any(|p| p[0].0 >= p[1].0 || p[0].1 >= p[1].1)
    {
        return Err(fail("anchors must be distinct and inside the source file"));
    }
    let mut reader = source.reader()?;
    let mut load = |pos: u64, count: usize| -> Result<AudioClipBuffer, AudioError> {
        let mut buf = reader.page(
            &source,
            rate,
            pos,
            count.min(last.saturating_sub(pos) as usize),
        )?;
        buf.left.resize(count, 0.);
        buf.right.resize(count, 0.);
        Ok(buf)
    };
    let (mut il, mut ol) = (0, 0);
    // The C++ object is exclusively owned here; all buffers live until the synchronous call returns.
    let s = Stretch(
        NonNull::new(unsafe { hh_stretch_new(rate as i32, warp.semitones, &mut il, &mut ol) })
            .ok_or_else(|| fail("initialization failed"))?,
    );
    let input_delay = il as u64;
    let output_delay = ol as u64;
    let head = load(first, input_delay as usize)?;
    let ratio = (points[1].0 - first) as f64 / points[1].1 as f64;
    if !unsafe {
        hh_stretch_seek(
            s.0.as_ptr(),
            head.left.as_ptr(),
            head.right.as_ptr(),
            il,
            ratio,
        )
    } {
        return Err(fail("seek failed"));
    }
    let file = super::source::audio_spool(path)?;
    let mut writer = BufWriter::new(file.reopen()?);
    let mut input = first + input_delay;
    let mut time = 0;
    let mut segment = 0;
    let (mut left, mut right) = ([0.; 512], [0.; 512]);
    while time < len + output_delay {
        while segment + 2 < points.len() && time >= points[segment + 1].1 {
            segment += 1;
        }
        let (a, b) = (points[segment], points[segment + 1]);
        let boundary = if b.1 <= time { len + output_delay } else { b.1 };
        let next = (time + 512).min(boundary);
        let position = |t: u64| {
            a.0 + (((t - a.1) as u128 * u128::from(b.0 - a.0) + u128::from(b.1 - a.1) / 2)
                / u128::from(b.1 - a.1)) as u64
        };
        let input_end = position(next).saturating_add(input_delay);
        let consume =
            usize::try_from(input_end - input).map_err(|_| fail("stretch ratio out of range"))?;
        if consume > 65536 {
            return Err(fail("stretch ratio exceeds 128:1"));
        }
        let buf = load(input, consume)?;
        let n = (next - time) as usize;
        if !unsafe {
            hh_stretch_process(
                s.0.as_ptr(),
                buf.left.as_ptr(),
                buf.right.as_ptr(),
                consume as i32,
                left.as_mut_ptr(),
                right.as_mut_ptr(),
                n as i32,
            )
        } {
            return Err(fail("processing failed"));
        }
        for i in output_delay.saturating_sub(time).min(n as u64) as usize..n {
            if !left[i].is_finite() || !right[i].is_finite() {
                return Err(fail("non-finite output"));
            }
            writer.write_all(&left[i].to_le_bytes())?;
            writer.write_all(&right[i].to_le_bytes())?;
        }
        input = input_end;
        time = next;
    }
    writer.flush()?;
    drop(writer);
    Ok(Source::stereo_float(file, rate, len))
}
