use super::AudioClipBuffer;
use crate::AudioError;
use std::{
    fs::File,
    io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

#[derive(Debug)]
pub(super) struct Source {
    file: SourceFile,
    rate: u32,
    frames: u64,
}

#[derive(Debug)]
enum SourceFile {
    Wav(PathBuf),
    StereoFloat(tempfile::NamedTempFile),
}

pub(super) fn audio_spool(path:&Path) -> std::io::Result<tempfile::NamedTempFile>{
    match humhum_paths::ProjectPaths::for_audio(path)?{
        Some(project)=>project.audio_spool(),
        None=>tempfile::NamedTempFile::new(),
    }
}

impl Source {
    pub(super) fn stereo_float(file:tempfile::NamedTempFile,rate:u32,frames:u64)->Self {
        Self {file:SourceFile::StereoFloat(file),rate,frames}
    }
    pub fn open(path: &Path) -> Result<Self, AudioError> {
        if !path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("flac"))
        {
            let wav = hound::WavReader::open(path)?;
            return Ok(Self {
                file: SourceFile::Wav(path.to_owned()),
                rate: wav.spec().sample_rate,
                frames: u64::from(wav.duration()),
            });
        }
        // Claxon has no random-access decoder. Spool a seekable stereo stream once on the control plane.
        let mut reader =
            claxon::FlacReader::open(path).map_err(|e| AudioError::Asset(e.to_string()))?;
        let info = reader.streaminfo();
        let channels = info.channels as usize;
        let scale = 2_f32.powi(info.bits_per_sample as i32 - 1);
        let file = audio_spool(path)?;
        let mut writer = BufWriter::new(file.reopen()?);
        let mut frame = [0.0; 2];
        let mut frames = 0;
        for (i, sample) in reader.samples().enumerate() {
            let sample = sample.map_err(|e| AudioError::Asset(e.to_string()))? as f32 / scale;
            let channel = i % channels;
            if channel < 2 {
                frame[channel] = sample;
            }
            if channel + 1 == channels {
                if channels == 1 {
                    frame[1] = frame[0];
                }
                writer.write_all(&frame[0].to_le_bytes())?;
                writer.write_all(&frame[1].to_le_bytes())?;
                frames += 1;
            }
        }
        writer.flush()?;
        Ok(Self {
            file: SourceFile::StereoFloat(file),
            rate: info.sample_rate,
            frames,
        })
    }

    pub fn output_len(&self, rate: u32) -> u64 {
        (u128::from(self.frames) * u128::from(rate)).div_ceil(u128::from(self.rate)) as u64
    }

    pub fn reader(&self) -> Result<Reader, AudioError> {
        const READ_BUFFER_BYTES: usize = 256 * 1024;
        let input = match &self.file {
            SourceFile::Wav(path) => {
                let buffered = BufReader::with_capacity(READ_BUFFER_BYTES, File::open(path)?);
                ReaderInput::Wav(hound::WavReader::new(buffered)?)
            }
            SourceFile::StereoFloat(file) => {
                ReaderInput::Float(BufReader::with_capacity(READ_BUFFER_BYTES, file.reopen()?))
            }
        };
        Ok(Reader {
            input,
            next_frame: Some(0),
        })
    }
}

pub(super) struct Reader {
    input: ReaderInput,
    next_frame: Option<u64>,
}

enum ReaderInput {
    Wav(hound::WavReader<BufReader<File>>),
    Float(BufReader<File>),
}

impl Reader {
    pub fn page(
        &mut self,
        source: &Source,
        target: u32,
        start: u64,
        max: usize,
    ) -> Result<AudioClipBuffer, AudioError> {
        let count = source
            .output_len(target)
            .saturating_sub(start)
            .min(max as u64) as usize;
        let mut out = AudioClipBuffer {
            sample_rate: target,
            left: Vec::with_capacity(count),
            right: Vec::with_capacity(count),
        };
        if count == 0 {
            return Ok(out);
        }
        if source.rate == target {
            self.read(start, count, |frame| {
                out.left.push(frame[0]);
                out.right.push(frame[1]);
            })?;
            return Ok(out);
        }
        let ratio = f64::from(source.rate) / f64::from(target);
        let first = ((start as f64 * ratio).floor() as u64).min(source.frames - 1);
        let last =
            (((start + count as u64 - 1) as f64 * ratio).floor() as u64 + 1).min(source.frames - 1);
        let frames = usize::try_from(last - first + 1)
            .map_err(|_| AudioError::Asset("audio page exceeds address space".into()))?;
        let mut raw = Vec::with_capacity(frames);
        self.read(first, frames, |frame| raw.push(frame))?;
        for i in 0..count {
            let pos = (start + i as u64) as f64 * ratio;
            let near = (pos.floor() as u64).clamp(first, last);
            let far = (near + 1).min(last);
            let a = raw[(near - first) as usize];
            let b = raw[(far - first) as usize];
            let mix = (pos - near as f64) as f32;
            out.left.push(a[0] + (b[0] - a[0]) * mix);
            out.right.push(a[1] + (b[1] - a[1]) * mix);
        }
        Ok(out)
    }

    fn read(
        &mut self,
        first: u64,
        count: usize,
        mut push: impl FnMut([f32; 2]),
    ) -> Result<(), AudioError> {
        // A failed or partial read must not leave the next request using a stale position.
        let seek = self.next_frame.take() != Some(first);
        match &mut self.input {
            ReaderInput::Float(reader) => {
                if seek {
                    reader.seek(SeekFrom::Start(first * 8))?;
                }
                let mut bytes = [0; 8];
                for _ in 0..count {
                    reader.read_exact(&mut bytes)?;
                    push([
                        f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
                        f32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]),
                    ]);
                }
            }
            ReaderInput::Wav(reader) => {
                let spec = reader.spec();
                if seek {
                    reader.seek(first.try_into().map_err(|_| {
                        AudioError::Asset("RIFF seek exceeds 32-bit frame range".into())
                    })?)?;
                }
                match spec.sample_format {
                    hound::SampleFormat::Float => {
                        read_frames(reader.samples::<f32>(), spec.channels, count, push)?
                    }
                    hound::SampleFormat::Int => {
                        let scale = 2_f32.powi(i32::from(spec.bits_per_sample) - 1);
                        read_frames(
                            reader.samples::<i32>().map(|x| x.map(|v| v as f32 / scale)),
                            spec.channels,
                            count,
                            push,
                        )?;
                    }
                }
            }
        }
        self.next_frame = Some(first + count as u64);
        Ok(())
    }
}

fn read_frames(
    mut iter: impl Iterator<Item = Result<f32, hound::Error>>,
    channels: u16,
    count: usize,
    mut push: impl FnMut([f32; 2]),
) -> Result<(), AudioError> {
    for _ in 0..count {
        let mut frame = [0.; 2];
        for index in 0..channels {
            let sample = iter
                .next()
                .ok_or_else(|| AudioError::Asset("truncated WAV".into()))??;
            if index < 2 {
                frame[usize::from(index)] = sample;
            }
        }
        if channels == 1 {
            frame[1] = frame[0];
        }
        push(frame);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streaming_scratch_stays_in_the_source_project(){
        let dir=tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(humhum_paths::ENTRY),"{}").unwrap();
        for name in ["media", "history/assets",".cache/vocal"]{
            let source=dir.path().join(name).join("input.flac");
            let spool=audio_spool(&source).unwrap();
            assert_eq!(spool.path().parent().unwrap(),dir.path().join(".temp"));
            let file=spool.path().to_owned();
            drop(spool);
            assert!(!file.exists());
        }
    }

    #[test]
    fn same_rate_reads_adjacent_pages_without_lookahead_and_can_seek_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sequential.wav");
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut wav = hound::WavWriter::create(&path, spec).unwrap();
        for i in 0..37_i16 {
            wav.write_sample(i).unwrap();
            wav.write_sample(-i).unwrap();
        }
        wav.finalize().unwrap();
        let source = Source::open(&path).unwrap();
        let mut reader = source.reader().unwrap();
        for start in [0, 8, 16, 9, 28, 36, 8] {
            let page = reader.page(&source, spec.sample_rate, start, 8).unwrap();
            let end = (start + 8).min(37);
            assert_eq!(reader.next_frame, Some(end));
            assert_eq!(page.len() as u64, end - start);
            for (i, (&left, &right)) in page.left.iter().zip(&page.right).enumerate() {
                let value = (start + i as u64) as f32 / 32_768.0;
                assert_eq!((left, right), (value, -value));
            }
        }
    }
}
