use humhum_schema::{
    AudioClip, Clip, ClipContent, ClipId, ProjectState, SoundSource, TrackId, TrackKind,
};
use std::{
    fs::File,
    io::{BufWriter, Write},
    path::{Path, PathBuf},
};

pub fn pcm_fixture(path: &Path, frames: u32, number: u8) {
    const ALIGN: u32 = 6;
    let mut writer = BufWriter::new(File::create(path).unwrap());
    for part in [
        b"RIFF".as_slice(),
        &(36 + frames * ALIGN).to_le_bytes(),
        b"WAVEfmt ",
        &16u32.to_le_bytes(),
        &1u16.to_le_bytes(),
        &2u16.to_le_bytes(),
        &48_000u32.to_le_bytes(),
        &(48_000 * ALIGN).to_le_bytes(),
        &(ALIGN as u16).to_le_bytes(),
        &24u16.to_le_bytes(),
        b"data",
        &(frames * ALIGN).to_le_bytes(),
    ] {
        writer.write_all(part).unwrap();
    }
    let mut pattern = Vec::with_capacity(65_536 * 6);
    for i in 0..65_536u32 {
        let v = ((((i + u32::from(number) * 17) % 521) as i32) - 260) * 5_000;
        pattern.extend_from_slice(&v.to_le_bytes()[..3]);
        pattern.extend_from_slice(&(-v).to_le_bytes()[..3]);
    }
    let mut left = frames as usize;
    while left > 0 {
        let n = left.min(65_536);
        writer.write_all(&pattern[..n * 6]).unwrap();
        left -= n;
    }
}

pub fn project(files: &[PathBuf], seconds: u32) -> ProjectState {
    let mut state = ProjectState::new("Long multitrack audio");
    state.global.sample_rate = 48_000;
    state.master.dsp_chain.clear();
    let mut template = humhum_state::create_demo_project().tracks.remove(0);
    template.source = SoundSource::AudioPlayer;
    template.kind = TrackKind::Audio;
    template.mixer = Default::default();
    template.mixer.volume_db = -24.;
    template.dsp_chain.clear();
    template.sends.clear();
    template.profile_id = None;
    state.tracks = files
        .iter()
        .enumerate()
        .map(|(i, path)| {
            let mut track = template.clone();
            track.id = TrackId::new();
            track.name = format!("Take {}", i + 1);
            track.clips = vec![Clip {
                id: ClipId::new(),
                name: track.name.clone(),
                muted: false,
                start_beat: 0.,
                duration_beats: f64::from(seconds) * 2.,
                content: ClipContent::Audio(AudioClip {
                    generation: None,
                    warp: None,
                    file_path: path.to_string_lossy().into_owned(),
                    trim_start_sec: 0.,
                    gain_db: 0.,
                    fade_in_ms: 0.,
                    fade_out_ms: 0.,
                    source_window: None,
                }),
            }];
            track
        })
        .collect();
    state
}
