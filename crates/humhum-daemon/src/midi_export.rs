use humhum_schema::{
    ClipContent, ProjectState, ProjectVersion, TrackKind,
    media::{ExportMidiArgs, ExportMidiResult},
    project::MidiChannelMessage,
};
use midly::{
    Format, Header, MetaMessage, MidiMessage, PitchBend, Smf, Timing, TrackEvent, TrackEventKind,
};
use std::path::Path;
use tonic::Status;

const PPQ: u16 = 960;

fn tick(beat: f64) -> u64 {
    (beat * f64::from(PPQ)).round() as u64
}

fn track(mut events: Vec<(u64, TrackEventKind<'_>)>) -> Result<Vec<TrackEvent<'_>>, Status> {
    events.sort_by_key(|&(tick, _)| tick);
    let mut previous = 0;
    let mut output = Vec::with_capacity(events.len() + 1);
    for (tick, kind) in events {
        let delta = u32::try_from(tick - previous)
            .ok()
            .filter(|value| *value <= 0x0fff_ffff)
            .ok_or_else(|| {
                Status::invalid_argument("MIDI delta exceeds SMF's 28-bit tick limit")
            })?;
        output.push(TrackEvent {
            delta: delta.into(),
            kind,
        });
        previous = tick;
    }
    output.push(TrackEvent {
        delta: 0.into(),
        kind: TrackEventKind::Meta(MetaMessage::EndOfTrack),
    });
    Ok(output)
}

pub(crate) fn export(
    state: &ProjectState,
    version: ProjectVersion,
    args: ExportMidiArgs,
) -> Result<ExportMidiResult, Status> {
    let projection=humhum_music::diff::editable(state);
    let state=projection.as_ref();
    let path = Path::new(&args.path);
    let parent = path
        .parent()
        .filter(|p| path.is_absolute() && p.is_dir())
        .ok_or_else(|| {
            Status::invalid_argument("select an absolute MIDI path in an existing directory")
        })?;
    if !path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("mid") || e.eq_ignore_ascii_case("midi"))
    {
        return Err(Status::invalid_argument(
            "MIDI export needs a .mid or .midi filename",
        ));
    }
    let mut meta = Vec::new();
    for point in &state.global.tempo_map {
        let micros = (60_000_000. / point.bpm).round();
        if !(1. ..=16_777_215.).contains(&micros) {
            return Err(Status::invalid_argument("tempo is outside the SMF range"));
        }
        meta.push((
            tick(point.beat),
            TrackEventKind::Meta(MetaMessage::Tempo((micros as u32).into())),
        ));
    }
    for point in &state.global.time_signatures {
        meta.push((
            tick(point.beat),
            TrackEventKind::Meta(MetaMessage::TimeSignature(
                point.numerator,
                point.denominator.trailing_zeros() as u8,
                24,
                8,
            )),
        ));
    }
    for section in &state.global.sections {
        meta.push((tick(section.start_beat),TrackEventKind::Meta(MetaMessage::Marker(section.name.as_bytes()))));
    }
    for chord in &state.global.chord_track{
        meta.push((tick(chord.start_beat),TrackEventKind::Meta(MetaMessage::Marker(chord.label.as_bytes()))));
    }
    let mut tracks = vec![track(meta)?];
    let (mut notes, mut channel_events) = (0, 0);
    for source in state
        .tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Instrument)
    {
        let mut events = vec![(
            0,
            TrackEventKind::Meta(MetaMessage::TrackName(source.name.as_bytes())),
        )];
        for clip in source.clips.iter().filter(|clip| !clip.muted) {
            let ClipContent::Symbolic(sym) = &clip.content else {
                continue;
            };
            for event in sym
                .midi_events
                .iter()
                .filter(|event| event.beat <= clip.duration_beats)
            {
                let message = match event.message {
                    MidiChannelMessage::ControlChange { cc, value } => MidiMessage::Controller {
                        controller: cc.into(),
                        value: value.into(),
                    },
                    MidiChannelMessage::PolyPressure { key, value } => MidiMessage::Aftertouch {
                        key: key.into(),
                        vel: value.into(),
                    },
                    MidiChannelMessage::ProgramChange { program } => MidiMessage::ProgramChange {
                        program: program.into(),
                    },
                    MidiChannelMessage::ChannelPressure { value } => {
                        MidiMessage::ChannelAftertouch { vel: value.into() }
                    }
                    MidiChannelMessage::PitchBend { value } => MidiMessage::PitchBend {
                        bend: PitchBend(value.into()),
                    },
                };
                events.push((
                    tick(clip.start_beat + event.beat),
                    TrackEventKind::Midi {
                        channel: (event.channel - 1).into(),
                        message,
                    },
                ));
                channel_events += 1;
            }
            for note in sym
                .notes
                .iter()
                .filter(|note| note.start_beat < clip.duration_beats)
            {
                let channel = (note.channel - 1).into();
                let key = note.pitch.into();
                let on = tick(clip.start_beat + note.start_beat);
                let off = tick(
                    clip.start_beat
                        + (note.start_beat + note.duration_beats).min(clip.duration_beats),
                )
                .max(on.saturating_add(1));
                let vel = ((note.velocity * 127.).round() as u8).clamp(1, 127).into();
                events.push((
                    on,
                    TrackEventKind::Midi {
                        channel,
                        message: MidiMessage::NoteOn { key, vel },
                    },
                ));
                events.push((
                    off,
                    TrackEventKind::Midi {
                        channel,
                        message: MidiMessage::NoteOff { key, vel: 0.into() },
                    },
                ));
                notes += 1;
            }
        }
        tracks.push(track(events)?);
    }
    let count = tracks.len() - 1;
    if tracks.len() > usize::from(u16::MAX) {
        return Err(Status::invalid_argument("too many SMF tracks"));
    }
    let smf = Smf {
        header: Header::new(Format::Parallel, Timing::Metrical(PPQ.into())),
        tracks,
    };
    let internal = |err: std::io::Error| Status::internal(err.to_string());
    let mut staging = tempfile::NamedTempFile::new_in(parent).map_err(internal)?;
    smf.write_std(staging.as_file_mut()).map_err(internal)?;
    staging.as_file().sync_all().map_err(internal)?;
    staging.persist(path).map_err(|err| internal(err.error))?;
    Ok(ExportMidiResult {
        path: args.path,
        version,
        tracks: count,
        notes,
        channel_events,
        ticks_per_quarter: PPQ,
        tempo_points: state.global.tempo_map.len(),
        meter_points: state.global.time_signatures.len(),
    })
}
