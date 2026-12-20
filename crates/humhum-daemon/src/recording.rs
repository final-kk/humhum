use crate::service::HumhumGrpcService;
use humhum_api::client::ProjectGuard;
use humhum_api::pb::ProjectVersion;
use humhum_audio::recording::{AudioCaptureFile, CapturedTake, Recorder};
use humhum_audio::recording_monitor::{CaptureMonitor, CaptureMonitorStatus};
use humhum_compiler::CompiledTempoMap;
use humhum_schema::{
    AudioClip, Clip, ClipContent, ClipId, Command, ProjectState, TrackId, TrackKind,
    TransportCommand,
    device::{
        AudioInput, InputMonitoringStatus, InputPeak, RecordCommand, RecordedClip, RecordingStatus,
        TrackInput,
    },
};
use std::path::Path;
use tonic::Status;
pub(crate) mod audition;
mod calibration;
mod timeline;
use humhum_schema::BeatRange;
use humhum_schema::takes::{CompSegment, RecordingOptions, TakeGroup, TakeSelection};
use timeline::CaptureTimeline;

#[derive(Default)]
pub(crate) struct ProjectRecording {
    armed: Vec<TrackId>,
    active: Option<ActiveRecording>,
    pending: Option<(ActiveRecording, CapturedTake)>,
    session_id: String,
    branch: String,
    recorder: Option<Recorder>,
    monitor: Option<ActiveMonitor>,
    monitor_error: Option<String>,
    options: RecordingOptions,
}

struct ActiveMonitor {
    routes: Vec<(TrackId, TrackInput)>,
    status: CaptureMonitorStatus,
    sample_rate: u32,
}

fn track_input(track: &humhum_schema::Track) -> Option<TrackInput> {
    match track.kind {
        TrackKind::Audio => Some(track.input.unwrap_or(TrackInput::Audio {
            channels: AudioInput::Device,
        })),
        TrackKind::Instrument => Some(track.input.unwrap_or(TrackInput::Midi { channel: None })),
        TrackKind::Bus => None,
    }
}

struct ActiveRecording {
    version: ProjectVersion,
    start: f64,
    timeline: CaptureTimeline,
    inputs: Vec<(TrackId, TrackInput)>,
    tempo: CompiledTempoMap,
    tracks: Vec<(TrackId, TrackKind)>,
    restore_loop: bool,
    temporary: tempfile::TempDir,
}

impl ProjectRecording {
    pub(crate) fn is_recording(&self) -> bool {
        self.active.is_some() || self.pending.is_some()
    }

    pub(crate) fn engaged_tracks(&self) -> std::collections::HashSet<TrackId> {
        let mut tracks: std::collections::HashSet<TrackId> = self.armed.iter().copied().collect();
        if let Some(monitor) = &self.monitor {
            tracks.extend(monitor.routes.iter().map(|(id, _)| *id));
        }
        tracks
    }
    pub(crate) fn stop_monitoring(&mut self, audio: &humhum_audio::AudioEngineSlot) {
        if self.monitor.take().is_some()
            && let Err(error) = audio.stop_monitoring()
        {
            self.monitor_error = Some(error.to_string());
        }
        if self.active.is_none() {
            self.recorder = None;
        }
    }

    pub(crate) fn refresh_monitor(
        &mut self,
        core: &crate::service::DaemonCore,
        audio: &humhum_audio::AudioEngineSlot,
    ) {
        let version = core.project_version();
        if self.session_id != version.session_id || self.branch != version.branch {
            self.stop_monitoring(audio);
            return;
        }
        let state = core.store.current_state();
        self.armed.retain(|id| state.tracks.iter().any(|track| track.id == *id));
        let Some(active) = &self.monitor else {
            if self.active.is_none() && self.armed.is_empty() {
                self.recorder = None;
            }
            return;
        };
        let routes = active
            .routes
            .iter()
            .filter_map(|(id, _)| {
                state
                    .tracks
                    .iter()
                    .find(|track| track.id == *id)
                    .and_then(track_input)
                    .map(|input| (*id, input))
            })
            .collect::<Vec<_>>();
        if routes != active.routes
            && let Err(error) = self.update_monitor(routes, core, audio)
        {
            let _ = self.update_monitor(vec![], core, audio);
            self.monitor_error = Some(error.message().to_owned());
        }
    }

    fn recorder(
        &mut self,
        core: &crate::service::DaemonCore,
        audio: &humhum_audio::AudioEngineSlot,
    ) -> Result<&Recorder, Status> {
        if self.active.is_none()
            && self
                .recorder
                .as_ref()
                .is_some_and(|r| r.failure().is_some())
        {
            self.stop_monitoring(audio);
        }
        if self.recorder.is_none() {
            self.recorder = Some(
                Recorder::open(
                    core.audio_settings.clone(),
                    audio.capture_clock().map_err(internal)?,
                    #[cfg(windows)]
                    audio.asio_capture(),
                )
                .map_err(Status::failed_precondition)?,
            );
        }
        self.recorder
            .as_ref()
            .ok_or_else(|| Status::internal("Missing capture session"))
    }

    fn update_monitor(
        &mut self,
        routes: Vec<(TrackId, TrackInput)>,
        core: &crate::service::DaemonCore,
        audio: &humhum_audio::AudioEngineSlot,
    ) -> Result<(), Status> {
        if routes.is_empty() {
            if self.active.is_some()
                && let Some(recorder) = &self.recorder
            {
                recorder
                    .set_monitor(None)
                    .map_err(Status::failed_precondition)?;
            }
            self.stop_monitoring(audio);
            return Ok(());
        }
        let ids: Vec<_> = routes.iter().map(|(id, _)| *id).collect();
        let audio_routes = routes
            .iter()
            .filter_map(|(id, input)| match input {
                TrackInput::Audio { channels } => Some((*id, *channels)),
                _ => None,
            })
            .collect::<Vec<_>>();
        let wants_midi = audio_routes.len() != routes.len();
        let rate = core.current_plan.sample_rate;
        let recorder = self.recorder(core, audio)?;
        recorder
            .check_monitor(audio_routes, wants_midi, rate)
            .map_err(Status::failed_precondition)?;
        let ingress = audio
            .start_monitoring(&ids)
            .map_err(|e| Status::failed_precondition(e.to_string()))?;
        let (monitor, status) = CaptureMonitor::new(ingress, &routes);
        if let Err(error) = recorder.set_monitor(Some(monitor)) {
            audio.stop_monitoring().map_err(internal)?;
            self.monitor = None;
            self.monitor_error = Some(error.clone());
            return Err(Status::failed_precondition(error));
        }
        self.monitor = Some(ActiveMonitor {
            routes,
            status,
            sample_rate: rate,
        });
        Ok(())
    }
    fn status(
        &self,
        version: Option<ProjectVersion>,
        recording_offset_samples: i32,
    ) -> RecordingStatus {
        RecordingStatus {
            recording_offset_samples,
            calibration_measurement: None,
            options: self.options.clone(),
            created_clip_ids: Vec::new(),
            recorded_clips: Vec::new(),
            armed_track_ids: self.armed.clone(),
            monitored_track_ids: self
                .monitor
                .as_ref()
                .map(|m| m.routes.iter().map(|r| r.0).collect())
                .unwrap_or_default(),
            input_error: self
                .recorder
                .as_ref()
                .and_then(Recorder::failure)
                .or_else(|| self.monitor_error.clone()),
            monitoring: self.monitor.as_ref().map(|m| {
                let stats = m.status.handle.stats();
                InputMonitoringStatus {
                    active: stats.active,
                    sample_rate: m.sample_rate,
                    input_peaks: m
                        .status
                        .input_peaks()
                        .into_iter()
                        .map(|(track_id, peak)| InputPeak { track_id, peak })
                        .collect(),
                    queued_frames: stats.queued_frames,
                    output_buffer_frames: stats.output_buffer_frames,
                    graph_latency_samples: stats.graph_latency_samples,
                    dropped_audio_frames: stats.dropped_audio_frames,
                    dropped_midi_events: stats.dropped_midi_events,
                    underrun_frames: stats.underrun_frames,
                }
            }),
            recording: self.active.is_some(),
            pending_take: self.pending.is_some(),
            start_beat: self.active.as_ref().map(|active| active.start),
            committed_revision: version.as_ref().map(|version| version.revision),
            committed_version: version.map(Into::into),
        }
    }
}

impl HumhumGrpcService {
    pub(crate) fn apply_record_command(
        &self,
        action: RecordCommand,
        expected: Option<&ProjectVersion>,
        guard: Option<&ProjectGuard>,
        call_id: String,
    ) -> Result<RecordingStatus, Status> {
        let mut core = self
            .shared
            .core
            .lock()
            .map_err(|_| Status::internal("daemon state poisoned"))?;
        let mut storage = self
            .shared
            .recording
            .lock()
            .map_err(|_| Status::internal("recording state poisoned"))?;
        core.check_guard(guard)?;
        core.check_version(expected)?;
        let paths=core.paths()?;
        let version = core.project_version();
        let rate = core.current_plan.sample_rate;
        let mut recording_offset = core.audio_settings.calibration(rate);
        let state = core.store.current_state();
        if storage.session_id != version.session_id || storage.branch != version.branch {
            storage.armed.clear();
            storage.options = RecordingOptions::default();
            storage.active = None;
            storage.pending = None;
            storage.stop_monitoring(&self.shared.audio);
            storage.session_id.clone_from(&version.session_id);
            storage.branch.clone_from(&version.branch);
            storage.monitor_error = None;
        }
        storage
            .armed
            .retain(|id| state.tracks.iter().any(|track| track.id == *id));

        let mut committed = None;
        let mut recorded_clips = Vec::new();
        let mut wake_track = None;
        match action {
            RecordCommand::MeasureCalibration {
                reference_clip_id,
                recorded_clip_id,
                range,
            } => {
                let tempo = core.current_plan.tempo_map.clone();
                let mut status = storage.status(None, recording_offset);
                drop(storage);
                drop(core);
                let state=crate::project_media::prepared(&state,&paths)?;
                status.calibration_measurement = Some(calibration::measure(
                    &state,
                    &tempo,
                    reference_clip_id,
                    recorded_clip_id,
                    range,
                    recording_offset,
                )?);
                return Ok(status);
            }
            RecordCommand::SetOptions { mut options } => {
                if storage.is_recording() {
                    return Err(Status::failed_precondition(
                        "Finish this take before changing the recording range",
                    ));
                }
                humhum_schema::numeric::recording_options(&mut options)
                    .map_err(Status::invalid_argument)?;
                CaptureTimeline::new(
                    &options,
                    core.playhead_beat,
                    &core.current_plan.tempo_map,
                    &state.global.time_signatures,
                    recording_offset,
                )?;
                storage.options = options;
            }
            RecordCommand::SetCalibration { offset_samples } => {
                if storage.active.is_some() {
                    return Err(Status::failed_precondition(
                        "Finish the take before adjusting recording latency",
                    ));
                }
                let mut audio = core.audio_settings.clone();
                audio
                    .set_calibration(rate, offset_samples)
                    .map_err(Status::invalid_argument)?;
                let mut config = self
                    .shared
                    .config
                    .lock()
                    .map_err(|_| Status::internal("config poisoned"))?;
                let mut next = config.settings().clone();
                next.preferences.audio = audio.clone();
                config.update_settings(next).map_err(internal)?;
                core.audio_settings = audio;
                recording_offset = offset_samples;
            }
            RecordCommand::Status => {
                storage.refresh_monitor(&core, &self.shared.audio);
            }
            RecordCommand::Monitor { track_id, enabled } => {
                let mut routes = storage
                    .monitor
                    .as_ref()
                    .map(|m| m.routes.clone())
                    .unwrap_or_default();
                routes.retain(|(id, _)| *id != track_id);
                if enabled {
                    let input = state
                        .tracks
                        .iter()
                        .find(|t| t.id == track_id)
                        .and_then(track_input)
                        .ok_or_else(|| {
                            Status::invalid_argument(
                                "Select a monitorable audio or instrument track",
                            )
                        })?;
                    routes.push((track_id, input));
                }
                let result = storage.update_monitor(routes, &core, &self.shared.audio);
                if result.is_err() && !storage.is_recording() && storage.monitor.is_none() {
                    storage.recorder = None;
                }
                result?;
                storage.monitor_error = None;
                if enabled {
                    wake_track = Some(track_id);
                }
            }
            RecordCommand::Arm { track_id, armed } => {
                if storage.is_recording() {
                    return Err(Status::failed_precondition(
                        "stop recording before changing armed tracks",
                    ));
                }
                if !state
                    .tracks
                    .iter()
                    .any(|track| track.id == track_id && !matches!(track.kind, TrackKind::Bus))
                {
                    return Err(Status::invalid_argument(
                        "select an instrument or audio track",
                    ));
                }
                storage.armed.retain(|id| id != &track_id);
                if armed {
                    storage.armed.push(track_id);
                    wake_track = Some(track_id);
                } else if storage.armed.is_empty() && storage.monitor.is_none() {
                    storage.recorder = None;
                }
            }
            RecordCommand::Start => {
                if storage.is_recording() {
                    return Err(Status::failed_precondition("already recording"));
                }
                let tracks: Vec<_> = state
                    .tracks
                    .iter()
                    .filter(|track| storage.armed.contains(&track.id))
                    .map(|track| (track.id, track.kind))
                    .collect();
                if tracks.is_empty() {
                    return Err(Status::failed_precondition("arm at least one track"));
                }
                humhum_paths::ensure_directory(paths.root(), ".recovery").map_err(internal)?;
                let mut temporary = tempfile::tempdir_in(paths.recovery()).map_err(internal)?;
                let audio = state
                    .tracks
                    .iter()
                    .filter(|track| {
                        track.kind == TrackKind::Audio && storage.armed.contains(&track.id)
                    })
                    .map(|track| AudioCaptureFile {
                        track_id: track.id,
                        input: match track.input {
                            Some(TrackInput::Audio { channels }) => channels,
                            _ => AudioInput::Device,
                        },
                        path: temporary.path().join(format!("{}.wav", track.id)),
                    })
                    .collect();
                let want_midi = tracks
                    .iter()
                    .any(|(_, kind)| *kind == TrackKind::Instrument);
                let inputs = state
                    .tracks
                    .iter()
                    .filter(|track| storage.armed.contains(&track.id))
                    .filter_map(|t| track_input(t).map(|i| (t.id, i)))
                    .collect();
                let timeline = CaptureTimeline::new(
                    &storage.options,
                    core.playhead_beat,
                    &core.current_plan.tempo_map,
                    &state.global.time_signatures,
                    recording_offset,
                )?;
                let recorder = storage.recorder(&core, &self.shared.audio)?;
                if let Err(e) = recorder.prepare_take(audio, want_midi) {
                    if storage.monitor.is_none() {
                        storage.recorder = None;
                    }
                    return Err(Status::failed_precondition(e));
                }
                let start = timeline.entry;
                let restore_loop = core.loop_enabled;
                if let Err(error) = recorder.start(&self.shared.audio, timeline.playback) {
                    let _ = recorder.finish();
                    if storage.monitor.is_none() {
                        storage.recorder = None;
                    }
                    return Err(internal(error));
                }
                core.transport_generation = core.transport_generation.wrapping_add(1);
                temporary.disable_cleanup(true);
                storage.active = Some(ActiveRecording {
                    version,
                    start,
                    inputs,
                    timeline,
                    tempo: core.current_plan.tempo_map.clone(),
                    tracks,
                    restore_loop,
                    temporary,
                });
            }
            stop @ (RecordCommand::Stop | RecordCommand::Cancel) => {
                if let Some(mut active) = storage.active.take() {
                    if matches!(stop,RecordCommand::Cancel){active.temporary.disable_cleanup(false);}
                    let capture = storage
                        .recorder
                        .as_ref()
                        .ok_or_else(|| Status::internal("Lost capture device owner"))?
                        .finish();
                    if storage.monitor.is_none() && (storage.armed.is_empty() || capture.is_err()) {
                        storage.recorder = None;
                    }
                    let pause = self.shared.audio.send_transport(TransportCommand::Pause);
                    let restore = self.shared.audio.send_transport(TransportCommand::SetLoop {
                        enabled: active.restore_loop,
                        range: None,
                    });
                    core.transport_generation = core.transport_generation.wrapping_add(1);
                    if !matches!(stop, RecordCommand::Cancel) {
                        match capture {
                            Ok(take) => storage.pending = Some((active, take)),
                            Err(error) => {
                                let affected: Vec<_> =
                                    active.tracks.iter().map(|(id, _)| id.to_string()).collect();
                                let mut description = format!(
                                    "Recording failed for tracks [{}]: {error}",
                                    affected.join(", ")
                                );
                                if std::fs::read_dir(active.temporary.path())
                                    .is_ok_and(|mut entries| entries.next().is_some())
                                {
                                    let recovery = active.temporary.keep();
                                    description.push_str(&format!(
                                        ". Captured files are available at {}",
                                        humhum_paths::relative_to(paths.root(), &recovery).map_err(internal)?
                                    ));
                                }
                                return Err(Status::failed_precondition(description));
                            }
                        }
                    }
                    pause.map_err(internal)?;
                    restore.map_err(internal)?;
                }
                if matches!(stop, RecordCommand::Cancel) {
                    if let Some((mut take,_))=storage.pending.take(){take.temporary.disable_cleanup(false);}
                    return Ok(storage.status(None, recording_offset));
                }
                let Some((active, take)) = &storage.pending else {
                    return Ok(storage.status(None, recording_offset));
                };
                if active.version.session_id != version.session_id
                    || active.version.branch != version.branch
                {
                    return Err(Status::failed_precondition(
                        "The recording's project or branch changed during the take",
                    ));
                }
                let prepared = match prepare_recording(
                    take,
                    &state,
                    &active.tracks,
                    &active.inputs,
                    &active.tempo,
                    &active.timeline,
                    &paths.media(),
                ) {
                    Ok(prepared) => prepared,
                    Err(e) if e.code() == tonic::Code::OutOfRange => {
                        let recovery = humhum_paths::relative_to(paths.root(), active.temporary.path()).map_err(internal)?;
                        storage.pending = None;
                        return Err(Status::failed_precondition(format!("{}。录音已保留在 {recovery}",e.message())));
                    }
                    Err(e) => return Err(e),
                };
                recorded_clips = prepared.clips;
                let result: Result<_, Status> = (|| {
                    let mut candidate = core.store.clone();
                    let outcome = candidate
                        .apply_media_capture(prepared.command)
                        .map_err(internal)?;
                    let reply = self.commit_and_broadcast_locked(
                        &mut core, candidate, outcome, call_id, false,
                    )?;
                    Ok(reply.project_version)
                })();
                if result.is_ok() {
                    prepared.staged_audio.keep();
                    if let Some((mut take,_))=storage.pending.take(){take.temporary.disable_cleanup(false);}
                }
                committed = result?;
            }
        }
        let status = RecordingStatus {
            created_clip_ids: recorded_clips
                .iter()
                .flat_map(|clip| clip.comp_clip_ids.iter().copied())
                .collect(),
            recorded_clips,
            ..storage.status(committed, recording_offset)
        };
        drop(storage);
        drop(core);
        if let Some(track_id) = wake_track {
            self.wake_dormant_tracks(Some(std::collections::HashSet::from([track_id])));
        }
        Ok(status)
    }
}

struct PreparedRecording {
    clips: Vec<RecordedClip>,
    command: Command,
    staged_audio: StagedAudio,
}

use crate::project_media::StagedAudio;

fn prepare_recording(
    take: &CapturedTake,
    state: &ProjectState,
    armed_tracks: &[(TrackId, TrackKind)],
    inputs: &[(TrackId, TrackInput)],
    tempo: &CompiledTempoMap,
    timeline: &CaptureTimeline,
    directory: &Path,
) -> Result<PreparedRecording, Status> {
    let mut staged_audio = StagedAudio::default();
    let mut commands = Vec::new();
    let mut clips = Vec::new();
    let mut max_clip_end = 0.0_f64;
    for &(track_id, kind) in armed_tracks {
        if !state
            .tracks
            .iter()
            .any(|t| t.id == track_id && t.kind == kind)
        {
            return Err(Status::failed_precondition(format!(
                "Recorded track {track_id} changed or was removed"
            )));
        }
        let group_id = ClipId::new();
        let duration = match kind {
            TrackKind::Audio if take.audio_frames > 0 && take.audio_rate > 0 => {
                take.audio_frames as f64 / f64::from(take.audio_rate)
            }
            TrackKind::Instrument => take.elapsed.as_secs_f64(),
            _ => continue,
        };
        let passes = timeline.passes(duration, tempo);
        if passes.is_empty() {
            continue;
        }
        let audio = if kind == TrackKind::Audio {
            let captured = take
                .audio
                .iter()
                .find(|item| item.track_id == track_id)
                .ok_or_else(|| {
                    Status::data_loss(format!("Missing captured input for track {track_id}"))
                })?;
            let target=directory.join(format!("{group_id}.wav"));
            staged_audio.stage(&captured.path,&target).map_err(internal)?;
            Some(format!("media/{group_id}.wav"))
        } else {
            None
        };
        let channel = inputs.iter().find_map(|&(id, input)| match input {
            TrackInput::Midi { channel } if id == track_id => channel,
            _ => None,
        });
        let mut takes = Vec::new();
        for (index, pass) in passes.iter().enumerate() {
            let content = if let Some(path) = &audio {
                ClipContent::Audio(AudioClip {
                    generation: None,
                    warp: None,
                    file_path: path.clone(),
                    trim_start_sec: (pass.from_seconds * f64::from(take.audio_rate)).round()
                        / f64::from(take.audio_rate),
                    gain_db: 0.0,
                    fade_in_ms: 0.0,
                    fade_out_ms: 0.0,
                    source_window: None,
                })
            } else {
                let as_beat = |seconds| {
                    tempo.seconds_to_beat(tempo.beat_to_seconds(pass.start) + seconds) - pass.start
                };
                let symbolic = crate::midi_recording::assemble_window(
                    &take.midi,
                    pass.from_seconds,
                    pass.to_seconds,
                    as_beat,
                    channel,
                );
                if symbolic.notes.is_empty() && symbolic.midi_events.is_empty() {
                    continue;
                }
                ClipContent::Symbolic(symbolic)
            };
            takes.push(Clip {
                id: ClipId::new(),
                name: format!("录音 {}", index + 1),
                start_beat: pass.start,
                duration_beats: (pass.end - pass.start).max(1e-6),
                muted: false,
                content,
            });
        }
        let comp = initial_comp(&takes);
        let Some(first) = comp.first() else {
            continue;
        };
        if timeline.punch.is_some() {
            let range = BeatRange {
                start_beat: first.selection.range.start_beat,
                end_beat: comp.last().map_or(first.selection.range.end_beat, |s| {
                    s.selection.range.end_beat
                }),
            };
            let existing = state
                .tracks
                .iter()
                .filter(|t| t.id == track_id)
                .flat_map(|t| &t.clips)
                .any(|c| {
                    c.start_beat < range.end_beat
                        && c.start_beat + c.duration_beats > range.start_beat
                });
            if existing {
                commands.push(Command::EditTimelineRange {
                    operation_id: ClipId::new(),
                    edit: humhum_schema::media::EditTimelineRange {
                        track_ids: vec![track_id],
                        range,
                        operation: humhum_schema::media::RangeAction::Delete,
                    },
                });
            }
        }
        for take in &takes {
            max_clip_end = max_clip_end.max(take.start_beat + take.duration_beats);
        }
        clips.push(RecordedClip {
            track_id,
            clip_id: first.clip_id,
            comp_clip_ids: comp.iter().map(|s| s.clip_id).collect(),
            group_id,
            take_ids: takes.iter().map(|t| t.id).collect(),
        });
        commands.push(Command::AddRecordedTakes {
            group: TakeGroup {
                id: group_id,
                track_id,
                takes,
                comp,
            },
        });
    }
    if commands.is_empty() {
        return Err(Status::out_of_range(
            "No recording events were captured inside the selected range",
        ));
    }
    if let Some(explicit) = state.global.project_end_beat
        && max_clip_end > explicit
    {
        let extended = humhum_compiler::auto_playback_end_beat(
            &state.global.time_signatures,
            max_clip_end,
        );
        commands.push(Command::SetProjectEnd {
            project_end_beat: Some(extended),
        });
    }
    Ok(PreparedRecording {
        clips,
        command: Command::Batch { commands },
        staged_audio,
    })
}

fn initial_comp(takes: &[Clip]) -> Vec<CompSegment> {
    let mut edges: Vec<_> = takes
        .iter()
        .flat_map(|t| [t.start_beat, t.start_beat + t.duration_beats])
        .collect();
    edges.sort_by(f64::total_cmp);
    edges.dedup_by(|a, b| (*a - *b).abs() < 1e-10);
    let mut comp: Vec<CompSegment> = Vec::new();
    for pair in edges.windows(2) {
        let (start, end) = (pair[0], pair[1]);
        let Some(take) = takes.iter().rev().find(|t| {
            t.start_beat <= start + 1e-10 && t.start_beat + t.duration_beats >= end - 1e-10
        }) else {
            continue;
        };
        if let Some(last) = comp.last_mut()
            && last.selection.take_id == take.id
            && last.selection.range.end_beat == start
        {
            last.selection.range.end_beat = end;
        } else {
            comp.push(CompSegment {
                clip_id: ClipId::new(),
                children: vec![],
                selection: TakeSelection {
                    take_id: take.id,
                    range: BeatRange {
                        start_beat: start,
                        end_beat: end,
                    },
                    crossfade_ms: 0.,
                },
            });
        }
    }
    comp
}

fn internal(error: impl std::fmt::Display) -> Status {
    Status::internal(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use humhum_audio::recording::CapturedMidi;
    use humhum_schema::{SoundSource, TempoPoint, Track};
    use humhum_state::ProjectStore;
    use std::time::Duration;

    #[test]
    fn commits_audio_and_midi_as_one_take_across_a_tempo_change() {
        let directory = tempfile::tempdir().unwrap();
        let capture = tempfile::tempdir().unwrap();
        let source = capture.path().join("capture.wav");
        let mut writer = hound::WavWriter::create(
            &source,
            hound::WavSpec {
                channels: 2,
                sample_rate: 48_000,
                bits_per_sample: 32,
                sample_format: hound::SampleFormat::Float,
            },
        )
        .unwrap();
        for _ in 0..48_000 {
            writer.write_sample(0.25_f32).unwrap();
            writer.write_sample(-0.25_f32).unwrap();
        }
        writer.finalize().unwrap();

        let mut state = (*ProjectStore::with_demo().current_state()).clone();
        let midi_track = state.tracks[0].id;
        let audio_track = TrackId::new();
        let audio_index = state.tracks.len();
        let initial_midi_clips = state.tracks[0].clips.len();
        state.tracks.push(Track {
            id: audio_track,
            input: None,
            name: "Input".into(),
            color: "#10b981".into(),
            color_mode: None,
            kind: TrackKind::Audio,
            source: SoundSource::AudioPlayer,
            profile_id: None,
            mixer: Default::default(),
            sends: vec![],
            dsp_chain: vec![],
            clips: vec![],
        });
        state.global.tempo_map = vec![
            TempoPoint {
                beat: 0.0,
                bpm: 120.0,
            },
            TempoPoint {
                beat: 4.0,
                bpm: 60.0,
            },
        ];
        let tempo = CompiledTempoMap::build(48_000, &state.global.tempo_map).unwrap();
        let event = |time_micros, status, key, velocity| CapturedMidi {
            time_micros,
            status,
            key,
            velocity,
        };
        let prepared = prepare_recording(
            &CapturedTake {
                audio: vec![AudioCaptureFile {
                    track_id: audio_track,
                    path: source,
                    input: AudioInput::Device,
                }],
                audio_frames: 48_000,
                audio_rate: 48_000,
                midi: vec![
                    event(50_000, 0x80, 60, 0),
                    event(100_000, 0x90, 60, 96),
                    event(200_000, 0x91, 60, 64),
                    event(300_000, 0x90, 60, 0),
                    event(400_000, 0x90, 62, 100),
                    event(750_000, 0x81, 60, 0),
                ],
                elapsed: Duration::from_millis(1_500),
            },
            &state,
            &[
                (midi_track, TrackKind::Instrument),
                (audio_track, TrackKind::Audio),
            ],
            &[],
            &tempo,
            &CaptureTimeline::new(
                &RecordingOptions::default(),
                3.0,
                &tempo,
                &state.global.time_signatures,
                0,
            )
            .unwrap(),
            directory.path(),
        )
        .unwrap();
        drop(capture);

        let mut store = ProjectStore::new(state);
        store.apply_media_capture(prepared.command).unwrap();
        let recorded = store.current_state();
        let midi = recorded.tracks[0].clips.last().unwrap();
        let audio = recorded.tracks[audio_index].clips.last().unwrap();
        assert_eq!(
            prepared.clips.iter().map(|c| c.clip_id).collect::<Vec<_>>(),
            [midi.id, audio.id]
        );
        assert_eq!((midi.start_beat, midi.duration_beats), (3.0, 2.0));
        assert_eq!((audio.start_beat, audio.duration_beats), (3.0, 1.5));
        let ClipContent::Symbolic(ref symbolic) = midi.content else {
            panic!("expected recorded MIDI")
        };
        assert_eq!(symbolic.notes.len(), 3);
        for (note, (pitch, start, duration, velocity)) in symbolic.notes.iter().zip([
            (60, 0.2, 0.4, 96.0),
            (60, 0.4, 0.85, 64.0),
            (62, 0.8, 1.2, 100.0),
        ]) {
            assert_eq!(note.pitch, pitch);
            assert!((note.start_beat - start).abs() < 1e-9);
            assert!((note.duration_beats - duration).abs() < 1e-9);
            assert_eq!(note.velocity, velocity / 127.0);
        }
        let ClipContent::Audio(ref audio) = audio.content else {
            panic!("expected recorded audio")
        };
        let staged_path = prepared.staged_audio.0[0].clone();
        prepared.staged_audio.keep();
        assert_eq!(Path::new(&audio.file_path).file_name(), staged_path.file_name());
        let mut pcm = hound::WavReader::open(staged_path).unwrap();
        assert_eq!(pcm.duration(), 48_000);
        assert_eq!(
            pcm.samples::<f32>()
                .take(2)
                .collect::<Result<Vec<_>, _>>()
                .unwrap(),
            [0.25, -0.25]
        );

        store.undo().unwrap();
        assert_eq!(
            store.current_state().tracks[0].clips.len(),
            initial_midi_clips
        );
        assert!(store.current_state().tracks[audio_index].clips.is_empty());
    }
}
