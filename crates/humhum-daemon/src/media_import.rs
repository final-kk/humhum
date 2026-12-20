use humhum_audio::assets::audio_file_info;
use humhum_compiler::CompiledTempoMap;
use humhum_schema::{
    AudioClip, Clip, ClipContent, ClipId, Command, NativeSynthConfig,
    ProjectState, SoundSource, TimeSignaturePoint,
    TrackId, TrackKind, media::ImportMediaArgs,
};
use midly::{MetaMessage, MidiMessage, Smf, Timing, TrackEventKind};
use std::collections::BTreeMap;
use crate::midi_recording::MidiClipBuilder;
use std::path::Path;
use tonic::Status;

pub struct PreparedImport {
    pub commands: Vec<Command>,
    pub warnings: Vec<String>,
    files:crate::project_media::StagedAudio,
}
impl PreparedImport{
    pub fn keep_files(self){self.files.keep();}
}

pub fn prepare_import(
    args: &ImportMediaArgs,
    state: &ProjectState,
    media_dir: &Path,
) -> Result<PreparedImport, Status> {
    if args.paths.is_empty() || args.paths.len() > 32 || !args.start_beat.is_finite() || args.start_beat < 0.0 {
        return Err(Status::invalid_argument("import requires 1–32 files and a valid start beat"));
    }
    let mut prepared = PreparedImport { commands: vec![], warnings: vec![], files: Default::default() };
    let tempo = CompiledTempoMap::build(state.global.sample_rate, &state.global.tempo_map)
        .map_err(|error| Status::failed_precondition(error.to_string()))?;
    for input in &args.paths {
        let path = Path::new(input);
        if !path.is_absolute() || !path.is_file() {
            return Err(Status::invalid_argument("select an existing media file by absolute path"));
        }
        let extension = path.extension().and_then(std::ffi::OsStr::to_str).unwrap_or("").to_ascii_lowercase();
        if let Some(id) = args.target_track_id {
            let required = if matches!(extension.as_str(), "mid" | "midi") { TrackKind::Instrument } else { TrackKind::Audio };
            if !state.tracks.iter().any(|track| track.id == id && track.kind == required) {
                return Err(Status::invalid_argument("selected track is incompatible with the imported media"));
            }
        }
        match extension.as_str() {
            "mid" | "midi" => {
                let adopt_globals = state.tracks.is_empty() && args.target_track_id.is_none()
                    && args.start_beat == 0.0 && args.paths.len() == 1;
                let native = args.target_track_id.and_then(|id| state.tracks.iter().find(|t|t.id==id))
                    .is_none_or(|track|matches!(track.source,SoundSource::NativeSynth(_)));
                prepared.commands.extend(midi_commands(path, args, adopt_globals,native, &mut prepared.warnings)?);
            }
            "wav" | "flac" => {
                let (_, _, duration) = audio_file_info(path).map_err(|error| Status::invalid_argument(error.to_string()))?;
                if duration <= 0.0 {
                    return Err(Status::invalid_argument("audio file contains no samples"));
                }
                let media_id = ClipId::new();
                let replace = args.generated.as_ref().and_then(|g| g.replace_clip_id);
                let id = replace.unwrap_or(media_id);
                let target = media_dir.join(format!("{media_id}.{extension}"));
                prepared.files.stage(path,&target).map_err(io_status)?;
                let end_seconds = tempo.beat_to_seconds(args.start_beat) + duration;
                let mut name = media_name(path);
                let mut muted = false;
                if let Some(g) = &args.generated {
                    use sha2::{Digest,Sha256};
                    let mut hash = Sha256::new();
                    std::io::copy(&mut std::fs::File::open(&target).map_err(io_status)?, &mut hash).map_err(io_status)?;
                    if format!("{:x}", hash.finalize()) != g.generation.source_sha256 {
                        return Err(Status::invalid_argument("generated audio changed since review"));
                    }
                    name = format!("{} · {}", g.generation.model, &media_id.to_string()[..8]);
                    if let Some(clip_id) = replace {
                        let track_id = args.target_track_id.ok_or_else(||Status::invalid_argument("missing target track"))?;
                        let old = state.tracks.iter().find(|t|t.id==track_id)
                            .and_then(|t|t.clips.iter().find(|c|c.id==clip_id))
                            .filter(|c|matches!(c.content,ClipContent::Audio(_)) && c.start_beat==args.start_beat)
                            .ok_or_else(||Status::failed_precondition("original clip has changed"))?;
                        if state.take_groups.iter().any(|g| g.takes.iter().any(|c|c.id==clip_id)) {
                            return Err(Status::failed_precondition("请先将多次录音展开或选择新轨"));
                        }
                        muted = old.muted;
                        name.clone_from(&old.name);
                        prepared.commands.push(Command::DeleteClip { track_id, clip_id });
                    }
                }
                let track_id = args.target_track_id.unwrap_or_else(|| {
                    add_track(&mut prepared.commands, name.clone(), TrackKind::Audio)
                });
                prepared.commands.push(Command::AddClip { track_id, clip: Clip {
                    id, name, start_beat: args.start_beat,
                    duration_beats: (tempo.seconds_to_beat(end_seconds) - args.start_beat).max(1e-6),
                    muted,
                    content: ClipContent::Audio(AudioClip {
                        generation: args.generated.as_ref().map(|g| g.generation.clone()),
                        warp: None,
                        file_path: format!("media/{media_id}.{extension}"), trim_start_sec: 0.0,
                        gain_db: 0.0, fade_in_ms: 0.0, fade_out_ms: 0.0,
                        source_window: None,
                    }),
                }});
            }
            _ => return Err(Status::invalid_argument("import supports standard MIDI, WAV and FLAC")),
        }
    }
    Ok(prepared)
}

struct SmfTimebase {
    // Tick, cumulative beat, beats per tick. SMPTE ticks measure elapsed time through tempo changes.
    segments: Vec<(u64, f64, f64)>,
}

impl SmfTimebase {
    fn new(smf: &Smf<'_>) -> Result<Self, Status> {
        let ticks_per_second = match smf.header.timing {
            Timing::Metrical(ticks) if ticks.as_int() > 0 => {
                return Ok(Self {segments:vec![(0,0.,1. / f64::from(ticks.as_int()))]});
            }
            Timing::Timecode(fps, subframe) if subframe > 0 => {
                f64::from(fps.as_f32()) * f64::from(subframe)
            }
            _ => return Err(Status::invalid_argument("MIDI has an invalid time division")),
        };
        let mut changes = BTreeMap::from([(0, 500_000)]);
        for track in &smf.tracks {
            let mut tick = 0;
            for event in track {
                tick += u64::from(event.delta.as_int());
                if let TrackEventKind::Meta(MetaMessage::Tempo(micros))=event.kind && micros.as_int()>0 {
                    changes.insert(tick,micros.as_int());
                }
            }
        }
        let (mut previous,mut beat, mut slope) = (0,0.,0.);
        let segments = changes.into_iter().map(|(tick,micros)|{
            beat += (tick-previous) as f64 * slope;
            slope = 1_000_000. / (f64::from(micros) * ticks_per_second);
            previous = tick;
            (tick, beat, slope)
        }).collect();
        Ok(Self {segments})
    }

    fn beat(&self,tick:u64)->f64 {
        let i=self.segments.partition_point(|(from,_,_)|*from<=tick);
        let (from,beat,slope)=self.segments[i-1];
        beat + (tick-from) as f64 * slope
    }
}

fn midi_commands(
    path: &Path,
    args: &ImportMediaArgs,
    adopt_globals: bool,
    native: bool,
    warnings: &mut Vec<String>,
) -> Result<Vec<Command>, Status> {
    let bytes = std::fs::read(path).map_err(io_status)?;
    let smf = Smf::parse(&bytes).map_err(|error| Status::invalid_argument(error.to_string()))?;
    if smf.header.format == midly::Format::Sequential {
        return Err(Status::invalid_argument(
            "SMF format 2 contains independent sequences; import separate type 0 or 1 files",
        ));
    }
    let mut skipped = BTreeMap::<&str, usize>::new();
    let mut unmapped = std::collections::BTreeSet::new();
    let timebase = SmfTimebase::new(&smf)?;
    let mut commands = Vec::new();
    let mut tempi = BTreeMap::new();
    let mut signatures = BTreeMap::new();
    let file_name = media_name(path);
    for (index, track) in smf.tracks.iter().enumerate() {
        let mut name = format!("{file_name} {}", index + 1);
        let mut tick = 0_u64;
        let mut builder = MidiClipBuilder::default();
        for event in track {
            tick += u64::from(event.delta.as_int());
            match event.kind {
                TrackEventKind::Meta(MetaMessage::TrackName(text)) if !text.is_empty() => {
                    name = String::from_utf8_lossy(text).trim().to_owned();
                }
                TrackEventKind::Meta(MetaMessage::Tempo(value))
                    if adopt_globals && value.as_int() > 0 =>
                {
                    tempi.insert(tick, value.as_int());
                }
                TrackEventKind::Meta(MetaMessage::TimeSignature(num, exponent, ..))
                    if adopt_globals && num > 0 && exponent <= 5 =>
                {
                    signatures.insert(tick, (num, 1 << exponent));
                }
                TrackEventKind::Midi { channel, message } => {
                    let channel = channel.as_int();
                    let (status, key, value) = match message {
                        MidiMessage::NoteOn { key, vel } => (0x90, key.as_int(), vel.as_int()),
                        MidiMessage::NoteOff { key, vel } => {
                            if vel.as_int() != 0 { *skipped.entry("nonzero note release velocities").or_default() += 1; }
                            (0x80, key.as_int(), vel.as_int())
                        },
                        MidiMessage::Aftertouch { key, vel } => (0xa0, key.as_int(), vel.as_int()),
                        MidiMessage::Controller { controller, value } => {
                            (0xb0, controller.as_int(), value.as_int())
                        }
                        MidiMessage::ProgramChange { program } => {
                            if native
                                && humhum_schema::NativeSynthPreset::for_midi_program(
                                    program.as_int(),
                                )
                                .is_none()
                            {
                                unmapped.insert(program.as_int());
                            }
                            (0xc0, program.as_int(), 0)
                        }
                        MidiMessage::ChannelAftertouch { vel } => (0xd0, vel.as_int(), 0),
                        MidiMessage::PitchBend { bend } => {
                            let raw = bend.0.as_int();
                            (0xe0, (raw & 127) as u8, (raw >> 7) as u8)
                        }
                    };
                    builder.push(timebase.beat(tick), status | channel, key, value);
                }
                TrackEventKind::SysEx(_) | TrackEventKind::Escape(_) => {
                    *skipped.entry("system exclusive/escape events").or_default() += 1
                }
                TrackEventKind::Meta(MetaMessage::EndOfTrack | MetaMessage::TrackName(_)) => {}
                TrackEventKind::Meta(MetaMessage::Tempo(_) | MetaMessage::TimeSignature(..)) => {
                    *skipped
                        .entry("conductor events (existing project tempo and meter kept)")
                        .or_default() += 1;
                }
                TrackEventKind::Meta(_) => *skipped.entry("other meta events").or_default() += 1,
            }
        }
        let (symbolic, duration_beats) = builder.finish(timebase.beat(tick));
        if symbolic.notes.is_empty() && symbolic.midi_events.is_empty() {
            continue;
        }
        let track_id = args
            .target_track_id
            .unwrap_or_else(|| add_track(&mut commands, name.clone(), TrackKind::Instrument));
        commands.push(Command::AddClip {
            track_id,
            clip: Clip {
                id: ClipId::new(),
                name,
                start_beat: args.start_beat,
                duration_beats,
                muted: false,
                content: ClipContent::Symbolic(symbolic),
            },
        });
    }
    if !tempi.is_empty() {
        commands.push(Command::ImportMidiTempo {
            events: tempi.into_iter()
                .map(|(tick, micros_per_quarter)| humhum_schema::project::MidiTempoEvent {
                    beat: timebase.beat(tick), micros_per_quarter,
                })
                .collect(),
        });
    }
    if !signatures.is_empty() {
        signatures.entry(0).or_insert((4, 4));
        commands.push(Command::SetTimeSignature {
            time_signatures: signatures
                .into_iter()
                .map(|(tick, (numerator, denominator))| TimeSignaturePoint {
                    beat: timebase.beat(tick),
                    numerator,
                    denominator,
                })
                .collect(),
        });
    }
    for (kind, count) in skipped {
        warnings.push(format!("{file_name}: {count} {kind} omitted"));
    }
    if !unmapped.is_empty() {
        let programs: Vec<_> = unmapped.into_iter().collect();
        warnings.push(format!("{file_name}: MIDI programs {programs:?} preserved; native playback uses the assigned track preset for these programs"));
    }
    if commands.is_empty() {
        return Err(Status::invalid_argument(format!(
            "MIDI file contains no importable events. {}",
            warnings.join(". ")
        )));
    }
    Ok(commands)
}

fn add_track(commands: &mut Vec<Command>, name: String, kind: TrackKind) -> TrackId {
    let track_id = TrackId::new();
    let (source, profile_id) = if kind == TrackKind::Audio {
        (SoundSource::AudioPlayer, None)
    } else {
        (SoundSource::NativeSynth(NativeSynthConfig::default()), Some("native_keys".into()))
    };
    commands.push(Command::AddTrack { track_id, name, color: None, kind, source, profile_id });
    track_id
}

fn media_name(path: &Path) -> String {
    path.file_stem().and_then(std::ffi::OsStr::to_str).unwrap_or("Imported media").into()
}

fn io_status(error: std::io::Error) -> Status {
    Status::internal(error.to_string())
}

#[cfg(test)]
mod timebase_tests {
    use super::*;
    #[test]
    fn smpte_ticks_follow_time_at_each_tempo() {
        let smf=Smf {header:midly::Header::new(midly::Format::SingleTrack,Timing::Timecode(midly::Fps::Fps25,40)),
            tracks:vec![vec![midly::TrackEvent{delta:1000.into(),kind:TrackEventKind::Meta(MetaMessage::Tempo(1_000_000.into()))}]]};
        let time=SmfTimebase::new(&smf).unwrap();
        assert_eq!([time.beat(500),time.beat(1000),time.beat(3000)],[1.,2.,4.]);
    }
}
