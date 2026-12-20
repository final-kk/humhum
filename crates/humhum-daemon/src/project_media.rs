use humhum_audio::assets::{audio_file_info, source_extrema};
use humhum_schema::media::{
    AudioMediaReport, InspectAudioMedia, MediaReference, ProjectMediaSource,
};
use humhum_schema::{ClipContent, ProjectState};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::Path;
use tonic::Status;

use humhum_paths::ProjectPaths;

pub(crate) fn resolve_for_io(
    state: &mut ProjectState,
    paths: &ProjectPaths,
) -> std::io::Result<()> {
    state.update_media_paths(|file| {
        *file = paths.media_file(file)?.to_string_lossy().into_owned();
        Ok(())
    })
}

pub(crate) fn prepared(state: &ProjectState, paths: &ProjectPaths) -> Result<ProjectState, Status> {
    let mut snapshot = state.clone();
    resolve_for_io(&mut snapshot, paths).map_err(|e| Status::invalid_argument(e.to_string()))?;
    Ok(snapshot)
}

pub(crate) fn prepare_command(
    command: &mut humhum_schema::Command,
    paths: &ProjectPaths,
    files: &mut StagedAudio,
    allow_selected: bool,
) -> Result<(), Status> {
    use humhum_schema::{Command, SoundSource};
    let bad = |e: std::io::Error| Status::invalid_argument(e.to_string());
    let mut import = |file: &mut String| -> Result<(), Status> {
        let source = Path::new(file);
        let source = if source.is_absolute() && allow_selected {
            source.to_owned()
        } else {
            paths.media_file(file).map_err(bad)?
        };
        let ext = source
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if !matches!(ext.as_str(), "wav" | "flac") {
            return Err(Status::invalid_argument("请选择 WAV 或 FLAC"));
        }
        if Path::new(file).is_absolute() {
            let name = format!("media/{}.{ext}", uuid::Uuid::new_v4());
            files
                .stage(&source, &paths.media_file(&name).map_err(bad)?)
                .map_err(bad)?;
            *file = name;
        } else {
            audio_file_info(&source).map_err(|e| Status::invalid_argument(e.to_string()))?;
        }
        Ok(())
    };
    match command {
        Command::RelinkAudioMedia(args) => import(&mut args.replacement_path)?,
        Command::AddTrack {
            source: SoundSource::Sampler(s),
            ..
        }
        | Command::SetTrackSource {
            source: SoundSource::Sampler(s),
            ..
        } => {
            for zone in &mut s.zones {
                import(&mut zone.file_path)?;
            }
        }
        Command::AddClip { clip, .. } => {
            if let ClipContent::Audio(a) = &mut clip.content {
                import(&mut a.file_path)?;
            }
        }
        Command::AddRecordedTakes { group } => {
            for clip in &mut group.takes {
                if let ClipContent::Audio(a) = &mut clip.content {
                    import(&mut a.file_path)?;
                }
            }
        }
        Command::Batch { commands } => {
            for c in commands {
                prepare_command(c, paths, files, allow_selected)?;
            }
        }
        Command::SetFrozenOutputs { .. } => {
            return Err(Status::invalid_argument(
                "use freeze_track to render or thaw an output",
            ));
        }
        _ => {}
    }
    Ok(())
}

fn package_directory(path: &str) -> Result<std::path::PathBuf, Status> {
    humhum_paths::ProjectPaths::open(Path::new(path))
        .and_then(|p| p.root().canonicalize())
        .map_err(|e| Status::invalid_argument(e.to_string()))
}

pub(crate) fn recover(args: humhum_schema::media::RecoverAudioAsset) -> Result<(), Status> {
    use sha2::{Digest, Sha256};
    let dir = package_directory(&args.package_path)?;
    let assets = humhum_state::ProjectStore::missing_audio_assets(&dir)
        .map_err(|e| Status::failed_precondition(e.to_string()))?;
    let asset = assets
        .into_iter()
        .find(|entry| entry.relative_path == args.relative_path)
        .ok_or_else(|| {
            Status::failed_precondition("only a currently missing referenced asset can be restored")
        })?;
    let target = humhum_paths::resolve_under(&dir, &asset.relative_path)
        .map_err(|e| Status::invalid_argument(e.to_string()))?;
    let parent = target
        .parent()
        .ok_or_else(|| Status::invalid_argument("invalid asset path"))?;
    if !parent.exists() {
        let ancestor = parent
            .parent()
            .ok_or_else(|| Status::invalid_argument("invalid asset directory"))?
            .canonicalize()
            .map_err(|e| Status::failed_precondition(e.to_string()))?;
        if !ancestor.starts_with(&dir) {
            return Err(Status::invalid_argument(
                "asset directory escapes the project bundle",
            ));
        }
        std::fs::create_dir(parent)
            .or_else(|e| {
                if e.kind() == std::io::ErrorKind::AlreadyExists {
                    Ok(())
                } else {
                    Err(e)
                }
            })
            .map_err(|e| Status::failed_precondition(e.to_string()))?;
    }
    let parent = parent
        .canonicalize()
        .map_err(|e| Status::failed_precondition(e.to_string()))?;
    if !parent.starts_with(&dir) {
        return Err(Status::invalid_argument(
            "asset directory escapes the project bundle",
        ));
    }
    let source = Path::new(&args.replacement_path);
    if !source.is_absolute()
        || source
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_lowercase)
            != target
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_lowercase)
    {
        return Err(Status::invalid_argument(
            "select an absolute source of the original audio format",
        ));
    }
    audio_file_info(source).map_err(|e| Status::invalid_argument(e.to_string()))?;
    let io_error = |error: std::io::Error| Status::failed_precondition(error.to_string());
    let mut input = std::fs::File::open(source).map_err(io_error)?;
    let mut temp = tempfile::NamedTempFile::new_in(&parent).map_err(io_error)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 65_536];
    loop {
        let n = input.read(&mut buffer).map_err(io_error)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
        temp.write_all(&buffer[..n]).map_err(io_error)?;
    }
    if asset
        .sha256
        .is_some_and(|expected| format!("{:x}", hasher.finalize()) != expected)
    {
        return Err(Status::invalid_argument(
            "replacement content hash differs from the archived media",
        ));
    }
    temp.as_file().sync_all().map_err(io_error)?;
    temp.persist_noclobber(target)
        .map_err(|e| io_error(e.error))?;
    Ok(())
}

pub(crate) fn inspect(
    paths: Option<&ProjectPaths>,
    project: &ProjectState,
    query: InspectAudioMedia,
) -> Result<AudioMediaReport, Status> {
    let resolve = |file: &str| {
        paths
            .ok_or_else(|| Status::failed_precondition("请打开工程"))?
            .media_file(file)
            .map_err(|e| Status::invalid_argument(e.to_string()))
    };
    let clips = project
        .tracks
        .iter()
        .map(|track| (track.id, &track.clips))
        .chain(
            project
                .take_groups
                .iter()
                .map(|group| (group.track_id, &group.takes)),
        )
        .flat_map(|(track_id, events)| {
            events.iter().filter_map(move |clip| {
                let ClipContent::Audio(audio) = &clip.content else {
                    return None;
                };
                Some((track_id, clip.id, audio.file_path.as_str()))
            })
        });
    match query {
        InspectAudioMedia::Fingerprint { clip_id } => {
            use sha2::{Digest, Sha256};
            let (_, _, path) = clips
                .into_iter()
                .find(|(_, id, _)| *id == clip_id)
                .ok_or_else(|| Status::not_found("unknown audio event"))?;
            let mut file = std::fs::File::open(resolve(path)?)
                .map_err(|e| Status::failed_precondition(e.to_string()))?;
            let mut digest = Sha256::new();
            let bytes = std::io::copy(&mut file, &mut digest)
                .map_err(|e| Status::failed_precondition(e.to_string()))?;
            Ok(AudioMediaReport::Fingerprint {
                clip_id,
                bytes,
                sha256: format!("{:x}", digest.finalize()),
            })
        }
        InspectAudioMedia::MissingInPackage { package_path } => {
            let dir = package_directory(&package_path)?;
            let assets = humhum_state::ProjectStore::missing_audio_assets(&dir)
                .map_err(|e| Status::failed_precondition(e.to_string()))?;
            Ok(AudioMediaReport::MissingInPackage { assets })
        }
        InspectAudioMedia::List { cursor, limit } => {
            if !(1..=128).contains(&limit) {
                return Err(Status::invalid_argument("limit must be 1–128"));
            }
            let mut assets = BTreeMap::<_, Vec<_>>::new();
            for (track_id, clip_id, path) in clips {
                assets
                    .entry(path)
                    .or_default()
                    .push(MediaReference { track_id, clip_id });
            }
            let total = assets.len();
            let end = cursor.saturating_add(limit);
            let sources = assets
                .into_iter()
                .skip(cursor)
                .take(limit)
                .map(|(path, references)| {
                    let mut source = ProjectMediaSource {
                        source_path: path.into(),
                        references,
                        channels: None,
                        sample_rate: None,
                        frames: None,
                        error: None,
                    };
                    match resolve(path).and_then(|p| {
                        audio_file_info(&p).map_err(|e| Status::invalid_argument(e.to_string()))
                    }) {
                        Ok((channels, rate, duration)) => {
                            source.channels = Some(channels);
                            source.sample_rate = Some(rate);
                            source.frames = Some((duration * f64::from(rate)).round() as u64);
                        }
                        Err(error) => source.error = Some(error.to_string()),
                    }
                    source
                })
                .collect();
            Ok(AudioMediaReport::List {
                sources,
                next_cursor: (end < total).then_some(end),
            })
        }
        InspectAudioMedia::Waveform {
            clip_id,
            start_frame,
            frame_count,
            bins,
        } => {
            if !(1..=4096).contains(&bins) {
                return Err(Status::invalid_argument("bins must be 1–4096"));
            }
            let (_, _, path) = clips
                .into_iter()
                .find(|(_, id, _)| *id == clip_id)
                .ok_or_else(|| Status::not_found("unknown audio event"))?;
            let path = &resolve(path)?;
            let (_, sample_rate, duration) = audio_file_info(path)
                .map_err(|error| Status::failed_precondition(error.to_string()))?;
            let source_frames = (duration * f64::from(sample_rate)).round() as u64;
            let remaining = source_frames.saturating_sub(start_frame);
            let count = frame_count.unwrap_or(remaining).min(remaining);
            if count == 0 {
                return Err(Status::invalid_argument(
                    "waveform range is empty or beyond end of file",
                ));
            }
            let extrema = source_extrema(path, start_frame, count, bins)
                .map_err(|error| Status::failed_precondition(error.to_string()))?;
            Ok(AudioMediaReport::Waveform {
                clip_id,
                sample_rate,
                source_frames,
                start_frame,
                frame_count: count,
                extrema,
            })
        }
    }
}

/// Published media becomes history-owned only after the edit commits.
#[derive(Default)]
pub(crate) struct StagedAudio(pub(crate) Vec<std::path::PathBuf>);

impl StagedAudio {
    pub(crate) fn stage(
        &mut self,
        source: &std::path::Path,
        target: &std::path::Path,
    ) -> std::io::Result<()> {
        let parent = target
            .parent()
            .ok_or_else(|| std::io::Error::other("missing media directory"))?;
        std::fs::create_dir_all(parent)?;
        humhum_paths::reject_link(parent)?;
        let mut staged = tempfile::Builder::new()
            .suffix(
                if target
                    .extension()
                    .is_some_and(|s| s.eq_ignore_ascii_case("flac"))
                {
                    ".flac"
                } else {
                    ".wav"
                },
            )
            .tempfile_in(parent)?;
        let mut input = std::fs::File::open(source)?;
        let expected = input.metadata()?.len();
        if expected == 0 || std::io::copy(&mut input, &mut staged)? != expected {
            return Err(std::io::Error::other("音频文件复制不完整"));
        }
        staged.as_file().sync_all()?;
        let (_, _, duration) =
            humhum_audio::assets::audio_file_info(staged.path()).map_err(std::io::Error::other)?;
        if !duration.is_finite() || duration <= 0.0 {
            return Err(std::io::Error::other("无效的音频长度"));
        }
        staged.persist_noclobber(target).map_err(|e| e.error)?;
        self.0.push(target.to_owned());
        Ok(())
    }

    pub(crate) fn keep(mut self) {
        self.0.clear();
    }
}

impl Drop for StagedAudio {
    fn drop(&mut self) {
        for path in &self.0 {
            if let Err(error) = std::fs::remove_file(path) {
                tracing::warn!(%error,path=%path.display(),"could not roll back uncommitted media")
            }
        }
    }
}
