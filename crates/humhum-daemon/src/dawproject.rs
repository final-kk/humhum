mod export;
mod import;

pub(crate) use export::export;
pub(crate) use import::preflight;

use humhum_schema::dawproject::{DawProjectIssue, DawProjectReport};
use humhum_schema::{
    Command, DspKind, PluginInstanceId, ProjectState, SoundSource, Vst3PluginConfig,
    Vst3PluginDescriptor,
};
use std::path::{Path, PathBuf};
use tonic::Status;

pub(crate) struct PreparedImport {
    directory: tempfile::TempDir,
    pub report: DawProjectReport,
}

impl PreparedImport {
    pub(crate) fn publish(&self, destination: &Path) -> Result<PathBuf, Status> {
        humhum_paths::ProjectPaths::at(destination).map_err(invalid)?;
        let parent = output_parent(destination)?;
        if parent.canonicalize().map_err(internal)?.ancestors().any(|p| p.join(humhum_paths::ENTRY).exists()) {
            return Err(invalid("不能将 DAWproject 导入已有工程内部"));
        }
        if destination.exists() {
            return Err(Status::already_exists(format!(
                "project already exists at {}",
                destination.display()
            )));
        }
        let (project, blobs) = humhum_state::load_project_dir(self.directory.path()).map_err(invalid)?;
        let staging = tempfile::tempdir_in(parent).map_err(internal)?;
        // Publish the initial commit with its assets before the package becomes visible.
        humhum_state::ProjectStore::with_blobs(project, blobs)
            .save_to_dir(staging.path())
            .map_err(internal)?;
        humhum_paths::write_json(&staging.path().join("settings.json"),&humhum_schema::settings::ProjectSettings::default()).map_err(internal)?;
        // Refuse replacing an existing (including empty) project directory on every platform.
        let destination = parent.join(
            destination
                .file_name()
                .ok_or_else(|| invalid("missing project name"))?,
        );
        publish_directory(staging.path(), &destination).map_err(|error| {
            if error.kind() == std::io::ErrorKind::AlreadyExists {
                Status::already_exists(format!(
                    "project already exists at {}",
                    destination.display()
                ))
            } else {
                internal(error)
            }
        })?;
        Ok(destination)
    }
}

use humhum_paths::publish_directory;

fn make_report(project: &ProjectState, issues: Vec<DawProjectIssue>) -> DawProjectReport {
    let plugins = project
        .tracks
        .iter()
        .filter(|track| matches!(track.source, SoundSource::ExternalVst3(_)))
        .count()
        + project
            .tracks
            .iter()
            .flat_map(|track| &track.dsp_chain)
            .chain(&project.master.dsp_chain)
            .filter(|slot| matches!(slot.kind, DspKind::ExternalVst3(_)))
            .count();
    DawProjectReport {
        name: project.name.clone(),
        tracks: project.tracks.len(),
        clips: project.tracks.iter().map(|track| track.clips.len()).sum(),
        automation_lanes: project.automation.len(),
        vst3_devices: plugins,
        issues,
    }
}

fn issue(
    issues: &mut Vec<DawProjectIssue>,
    object: impl Into<String>,
    feature: &str,
    detail: impl Into<String>,
) {
    issues.push(DawProjectIssue {
        object: object.into(),
        feature: feature.into(),
        detail: detail.into(),
    });
}

fn check_extension(path: &Path, extension: &str) -> Result<(), Status> {
    if path
        .extension()
        .and_then(|value| value.to_str())
        .is_some_and(|value| value.eq_ignore_ascii_case(extension))
    {
        return Ok(());
    }
    Err(invalid(format!(
        "expected the .{extension} extension for {}",
        path.display()
    )))
}

fn output_parent(path: &Path) -> Result<&Path, Status> {
    humhum_paths::require_absolute(path).map_err(invalid)?;
    let parent = path.parent().ok_or_else(|| invalid("missing output parent"))?;
    humhum_paths::reject_link(parent).map_err(invalid)?;
    if !parent.is_dir() {
        return Err(Status::not_found(format!(
            "output directory does not exist: {}",
            parent.display()
        )));
    }
    Ok(parent)
}

pub(crate) fn invalid(error: impl std::fmt::Display) -> Status {
    Status::invalid_argument(error.to_string())
}

pub(crate) fn internal(error: impl std::fmt::Display) -> Status {
    Status::internal(error.to_string())
}

fn valid_class_id(input: &str) -> bool {
    input.len() == 32 && input.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn amplitude_to_db(value: f32) -> f32 {
    if value <= 0.0 {
        -120.0
    } else {
        (20.0 * value.log10()).max(-120.0)
    }
}

fn db_to_amplitude(value: f32) -> f32 {
    if value <= -120.0 {
        0.0
    } else {
        10.0_f32.powf(value / 20.0)
    }
}

pub(crate) fn reconnect_plugin(
    project: &ProjectState,
    instance_id: PluginInstanceId,
    installation: &Vst3PluginDescriptor,
) -> Result<Command, Status> {
    let reconnect = |original: &Vst3PluginConfig| -> Result<Vst3PluginConfig, Status> {
        if installation.installation_id.as_ref()==Some(&original.installation_id) {
            return Err(Status::failed_precondition(
                "VST3 instance already has an installation",
            ));
        }
        if original.is_instrument != installation.is_instrument
            || !original
                .class_id
                .as_ref()
                .zip(installation.class_id.as_ref())
                .is_some_and(|(from, to)| from.eq_ignore_ascii_case(to))
        {
            return Err(invalid(
                "installation must match the VST3 ClassID and device role",
            ));
        }
        let mut bound = original.clone();
        bound.class_id.clone_from(&installation.class_id);
        bound.plugin_id.clone_from(&installation.plugin_id);
        bound.installation_id=installation.installation_id.clone().ok_or_else(||invalid("missing installation identity"))?;
        bound.plugin_path.clear();
        bound.reported_latency_samples = 0;
        Ok(bound)
    };

    for track in &project.tracks {
        if let SoundSource::ExternalVst3(config) = &track.source
            && config.instance_id == instance_id
        {
            return Ok(Command::SetTrackSource {
                track_id: track.id,
                source: SoundSource::ExternalVst3(reconnect(config)?),
            });
        }
        for slot in &track.dsp_chain {
            if let DspKind::ExternalVst3(config) = &slot.kind
                && config.instance_id == instance_id
            {
                let mut slot = slot.clone();
                slot.kind = DspKind::ExternalVst3(reconnect(config)?);
                return Ok(Command::UpdateDspSlot {
                    track_id: track.id,
                    slot,
                });
            }
        }
    }
    let mut chain = project.master.dsp_chain.clone();
    for slot in &mut chain {
        if let DspKind::ExternalVst3(config) = &slot.kind
            && config.instance_id == instance_id
        {
            slot.kind = DspKind::ExternalVst3(reconnect(config)?);
            return Ok(Command::UpdateMasterBus {
                volume_db: None,
                dsp_chain: Some(chain),
            });
        }
    }
    Err(Status::not_found(
        "VST3 instance does not exist in this project",
    ))
}

#[cfg(test)]
mod loss_report_tests {
    use super::*;
    use humhum_schema::device::{AudioInput, TrackInput};
    use humhum_schema::project::Vst3InstrumentSelection;

    #[test]
    fn reports_hardware_inputs_and_the_host_instrument_label_on_their_owners() {
        let temp = tempfile::tempdir().unwrap();
        let mut project = humhum_state::create_demo_project();
        let lead = project.tracks.first_mut().unwrap();
        lead.name = "Lead".into();
        lead.input = Some(TrackInput::Midi { channel: Some(11) });
        let instance = PluginInstanceId::new();
        lead.source = SoundSource::ExternalVst3(Vst3PluginConfig {
            instance_id: instance, plugin_id: "test".into(), installation_id:String::new(),plugin_path: String::new(),
            class_id: Some("5653544E694B386B6F6E74616B742038".into()),
            plugin_name: "Sampler".into(), vendor: "Test vendor".into(), is_instrument: true,
            reported_latency_samples: 0, state_blob: None,
            instrument_selection: Some(Vst3InstrumentSelection {
                instrument_id: "local-library-id".into(), name: "Solo strings".into(),
            }),
        });
        let mut recorder = lead.clone();
        recorder.id = humhum_schema::TrackId::new();
        recorder.name = "Stereo input".into();
        recorder.kind = humhum_schema::TrackKind::Audio;
        recorder.source = SoundSource::AudioPlayer;
        recorder.clips.clear();
        recorder.input = Some(TrackInput::Audio { channels: AudioInput::Stereo { left: 3, right: 4 } });
        project.tracks.push(recorder);
        let report = export(&project, &humhum_state::BlobStore::new(), &temp.path().join("inputs.dawproject"),temp.path()).unwrap();
        let inputs: Vec<_> = report.issues.iter().filter(|i| i.feature == "track_input").collect();
        assert_eq!(inputs.len(), 2);
        assert!(inputs.iter().any(|i| i.object.contains("Lead") && i.detail.contains("MIDI channel 11")));
        assert!(inputs.iter().any(|i| i.object.contains("Stereo input") && i.detail.contains("3") && i.detail.contains("4")));
        let label = report.issues.iter().find(|i| i.feature == "instrument_selection").unwrap();
        assert!(label.object.contains("Lead") && label.object.contains(&instance.to_string()));
        assert!(label.detail.contains("Solo strings") && label.detail.contains("VST3 preset"));
    }
}

#[cfg(test)]
mod audio_window_tests {
    use super::*;
    use humhum_schema::{AudioClip, Clip, ClipContent, ClipId, TrackKind};

    #[test]
    fn nested_audio_cut_exchanges_source_coordinates_and_fades() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("original.wav");
        let mut wav = hound::WavWriter::create(&source, hound::WavSpec {
            channels: 1, sample_rate: 48_000, bits_per_sample: 16, sample_format: hound::SampleFormat::Int,
        }).unwrap();
        for _ in 0..48_000 { wav.write_sample(123_i16).unwrap(); }
        wav.finalize().unwrap();
        let mut project = ProjectState::new("Cropped event");
        let mut track = humhum_state::create_demo_project().tracks.remove(0);
        track.kind = TrackKind::Audio;
        track.source = SoundSource::AudioPlayer;
        track.sends.clear();
        track.dsp_chain.clear();
        track.profile_id = None;
        let window = humhum_schema::project::AudioSourceWindow {
            original_trim_sec: 0.0625, leading_sec: 0.1875, trailing_sec: 0.125,
            fade_in_elapsed_sec: None,
        };
        track.clips = vec![Clip {
            id: ClipId::new(), name: "Middle".into(), start_beat: 1.0, duration_beats: 0.5, muted: false,
            content: ClipContent::Audio(AudioClip {
                generation: None,
                warp: None,
                file_path: source.to_string_lossy().into_owned(), trim_start_sec: 0.25,
                gain_db: 0.0, fade_in_ms: 400.0, fade_out_ms: 300.0, source_window: Some(window),
            }),
        }];
        project.tracks.push(track);
        let exchange = temp.path().join("take.dawproject");
        export(&project, &humhum_state::BlobStore::new(), &exchange,temp.path()).unwrap();
        let prepared = preflight(&exchange, &[],temp.path()).unwrap();
        let (reloaded, _) = humhum_state::load_project_dir(prepared.directory.path()).unwrap();
        let event = &reloaded.tracks[0].clips[0];
        assert_eq!((event.start_beat, event.duration_beats), (1.0, 0.5));
        let ClipContent::Audio(audio) = &event.content else { panic!("expected audio") };
        assert_eq!(audio.trim_start_sec, 0.25);
        assert_eq!((audio.fade_in_ms, audio.fade_out_ms), (400.0, 300.0));
        assert_eq!(audio.source_window, Some(window));
    }
}
