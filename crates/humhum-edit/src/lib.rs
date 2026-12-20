pub mod creation;
use humhum_api::HumhumClient;
use humhum_schema::profile::SetTrackProfileArgs;
use humhum_schema::vocal::{SubmitVocalScore, VocalEdits, vocal_note_id};
use humhum_schema::{command::PatchNotesArgs, edits::*, *};
use serde_json::{Value, json};
use std::{collections::HashMap, str::FromStr};

fn parse_track_id(s: &str) -> Result<TrackId, String> {
    TrackId::from_str(s).map_err(|error| error.to_string())
}
fn parse_clip_id(s: &str) -> Result<ClipId, String> {
    ClipId::from_str(s).map_err(|error| error.to_string())
}

fn decode<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, String> {
    serde_path_to_error::deserialize(value).map_err(|e| format!("{}: {}", e.path(), e.inner()))
}

fn track_by_id(state: &ProjectState, id: TrackId) -> Result<&Track, String> {
    state
        .tracks
        .iter()
        .find(|t| t.id == id)
        .ok_or_else(|| format!("unknown track {id}"))
}
fn clip_by_id(state: &ProjectState, track: TrackId, id: ClipId) -> Result<&Clip, String> {
    track_by_id(state, track)?
        .clips
        .iter()
        .find(|c| c.id == id)
        .ok_or_else(|| format!("unknown clip {id}"))
}
fn gain(volume: Option<f32>, delta: Option<f32>, previous: f32) -> Result<f32, String> {
    match (volume, delta) {
        (Some(_), Some(_)) => Err("absolute gain and gain_delta_db are mutually exclusive".into()),
        (Some(v), _) => Ok(v),
        (_, Some(d)) => {
            let db = numeric::Domain::Decibels;
            let delta = db.f32(d)?;
            if delta == 0. {
                return Ok(previous);
            }
            // Opposite-sign f32 gains can lose the low digits near zero.
            if db.f32(previous)? == previous {
                Ok(
                    (((f64::from(previous) * 1000.).round() + (f64::from(delta) * 1000.).round())
                        / 1000.) as f32,
                )
            } else {
                Ok(previous + delta)
            }
        }
        _ => Ok(previous),
    }
}
fn edit_points<T: Copy>(
    action: CurveAction,
    range: Option<BeatRange>,
    points: &mut Vec<T>,
    previous: &[T],
    beat: impl Fn(&T) -> f64,
) -> Result<(), String> {
    if matches!(action, CurveAction::ReplaceAll) && range.is_some() {
        return Err("range requires action=replace_range".into());
    }
    if matches!(action, CurveAction::ReplaceRange) {
        let range = range.ok_or("replace_range requires range")?;
        let r = numeric::range(range)?;
        let inside = |p: &T| (r.start_beat..r.end_beat).contains(&beat(p));
        for p in points.iter() {
            let t = numeric::Domain::Beat.normalize(beat(p))?;
            if !(r.start_beat..r.end_beat).contains(&t) {
                return Err("point outside replacement range".into());
            }
        }
        points.extend(previous.iter().filter(|p| !inside(p)).copied());
        points.sort_by(|a, b| beat(a).total_cmp(&beat(b)));
    }
    Ok(())
}
fn chord_command(id: ChordEventId, ch: ChordInput) -> Command {
    Command::UpsertChord {
        chord: ChordEvent {
            id,
            start_beat: ch.start_beat,
            duration_beats: ch.duration_beats,
            root_pitch_class: ch.root_pitch_class,
            quality: ch.quality,
            bass_pitch_class: ch.bass_pitch_class,
            label: ch.label,
        },
    }
}
pub fn is_edit(name: &str) -> bool {
    // Sources may need a prepared plugin installation; reference edits require desktop evidence.
    matches!(name.parse::<EditTool>(), Ok(tool) if !matches!(tool, EditTool::SetTrackSource | EditTool::InsertFromReference))
}

fn selected_notes(state: &ProjectState, args: NoteSelection) -> Result<PatchNotesArgs, String> {
    let NoteSelection { track_id, clip_id, select, set } = args;
    let clip = clip_by_id(state, track_id, clip_id)?;
    let ClipContent::Symbolic(data) = &clip.content else { return Err("expected MIDI clip".into()) };
    let range = select.range.map(numeric::range).transpose()?;
    let at=select.start_beat.map(|x|numeric::Domain::Beat.normalize(x)).transpose()?;
    let shift=set.shift_beats.map(|x|numeric::Domain::Offset.normalize(x)).transpose()?;
    let filtered = select.pitch.is_some() || select.channel.is_some() || select.start_beat.is_some()
        || range.is_some() || select.note_ids.is_some();
    if filtered == select.all.unwrap_or(false) {
        return Err("specify matching fields or select:{all:true}".into());
    }
    if set.pitch.is_some() && set.transpose.is_some() || set.start_beat.is_some() && set.shift_beats.is_some()
        || set.velocity.is_some() && set.velocity_midi.is_some() {
        return Err("choose one change per note field".into());
    }
    let velocity = match set.velocity_midi {
        Some(v @ 1..=127) => Some(f32::from(v) / 127.),
        Some(_) => return Err("velocity_midi must be 1..127".into()),
        None => set.velocity,
    };
    let ids = select.note_ids.as_ref().map(|v| v.iter().copied().collect::<std::collections::HashSet<_>>());
    let mut patches = Vec::new();
    for n in &data.notes {
        if select.pitch.is_some_and(|p| p != n.pitch) || select.channel.is_some_and(|c| c != n.channel)
            || at.is_some_and(|b| !numeric::neighboring(b,n.start_beat) && Some(n.start_beat)!=select.start_beat)
            || range.is_some_and(|r| !(r.start_beat..r.end_beat).contains(&n.start_beat))
            || ids.as_ref().is_some_and(|keys| !keys.contains(&n.id)) { continue; }
        let pitch = if let Some(delta) = set.transpose {
            let v = i32::from(n.pitch) + i32::from(delta);
            if !(0..=127).contains(&v) { return Err(format!("transposed pitch {v} outside MIDI range")); }
            Some(v as u8)
        } else { set.pitch };
        patches.push(humhum_schema::command::NotePatch {
            note_id: n.id, pitch, channel: set.channel, velocity, duration_beats: set.duration_beats,
            start_beat: shift.map(|d| numeric::beat_sum(n.start_beat,d)).or(set.start_beat),
        });
    }
    if patches.is_empty() { return Err("no matching notes in target clip".into()); }
    if ids.is_some_and(|keys| keys.len() != patches.len()) {
        return Err("some note IDs do not match the selection".into());
    }
    Ok(PatchNotesArgs { track_id, clip_id, patches })
}

fn plan_step(
    state: &ProjectState,
    profiles: &[InstrumentProfile],
    name: &str,
    args: Value,
) -> Result<(Command, Value), String> {
    match name {
        "edit_midi_events" => {
            let edit: EditMidiEvents = decode(args)?;
            let result = json!({"clip_id": edit.clip_id});
            Ok((Command::EditMidiEvents(edit), result))
        }
        "set_global_context" => {
            let a: SetGlobalContextArgs = decode(args)?;
            if a.tempo_map.is_some() && a.bpm.is_some() {
                return Err("provide bpm or tempo_map, choose one".into());
            }
            let mut cmds = Vec::new();
            if let Some(name) = a.name {
                cmds.push(Command::SetProjectMeta { name });
            }
            if let Some(tempo_map) = a.tempo_map {
                cmds.push(Command::SetTempo { tempo_map });
            } else if let Some(bpm) = a.bpm {
                cmds.push(Command::SetTempo {
                    tempo_map: vec![TempoPoint { beat: 0.0, bpm }],
                });
            }
            let edit_initial_meter = a.numerator.is_some() || a.denominator.is_some();
            if let Some(time_signatures) = a.time_signatures {
                if edit_initial_meter {
                    return Err(
                        "provide time_signatures or numerator/denominator, choose one".into(),
                    );
                }
                if time_signatures.first().map(|p| p.beat) != Some(0.0) {
                    return Err("time_signatures must start at beat 0".into());
                }
                if time_signatures
                    .windows(2)
                    .any(|pair| !pair[1].beat.is_finite() || pair[1].beat <= pair[0].beat)
                {
                    return Err(
                        "time_signatures beats must be finite and strictly increasing".into(),
                    );
                }
                cmds.push(Command::SetTimeSignature { time_signatures });
            } else if edit_initial_meter {
                let mut time_signatures = state.global.time_signatures.clone();
                if let Some(initial) = time_signatures.iter_mut().find(|p| p.beat == 0.0) {
                    initial.numerator = a.numerator.unwrap_or(initial.numerator);
                    initial.denominator = a.denominator.unwrap_or(initial.denominator);
                } else {
                    time_signatures.insert(
                        0,
                        TimeSignaturePoint {
                            beat: 0.0,
                            numerator: a.numerator.unwrap_or(4),
                            denominator: a.denominator.unwrap_or(4),
                        },
                    );
                }
                cmds.push(Command::SetTimeSignature { time_signatures });
            }
            if a.key_root_pitch_class.is_some() || a.key_mode.is_some() {
                let cur_key = state.global.key_signature;
                cmds.push(Command::SetKeySignature {
                    key_signature: KeySignature {
                        root_pitch_class: a
                            .key_root_pitch_class
                            .unwrap_or(cur_key.root_pitch_class),
                        mode: a.key_mode.unwrap_or(cur_key.mode),
                    },
                });
            }
            if let Some(loop_region) = a.loop_region {
                cmds.push(Command::SetLoopRegion { loop_region });
            }
            let command = Command::Batch { commands: cmds };
            Ok((command, json!({})))
        }
        "edit_chords" => {
            let edit: EditChordsArgs = decode(args)?;
            let mut cmds = Vec::new();
            let (changes, range) = match edit {
                EditChordsArgs::Remove { chord_id } => {
                    return Ok((Command::DeleteChord { chord_id }, json!({})));
                }
                EditChordsArgs::Upsert { chord_id, chord } => {
                    let id = chord_id.unwrap_or_default();
                    if chord_id.is_some() && !state.global.chord_track.iter().any(|c| c.id == id) {
                        return Err("unknown chord_id".into());
                    }
                    return Ok((chord_command(id, chord), json!({"chord_id":id})));
                }
                EditChordsArgs::ReplaceAll { chords } => (chords, None),
                EditChordsArgs::ReplaceRange { range, chords } => {
                    (chords, Some(numeric::range(range)?))
                }
            };
            for old in &state.global.chord_track {
                let end = numeric::beat_sum(old.start_beat, old.duration_beats);
                if let Some(r) = range {
                    if old.start_beat >= r.end_beat || end <= r.start_beat {
                        continue;
                    }
                    cmds.push(Command::DeleteChord { chord_id: old.id });
                    if old.start_beat < r.start_beat {
                        cmds.push(Command::UpsertChord {
                            chord: ChordEvent {
                                duration_beats: numeric::beat_sum(r.start_beat, -old.start_beat),
                                ..old.clone()
                            },
                        });
                    }
                    if end > r.end_beat {
                        let id = if old.start_beat < r.start_beat {
                            ChordEventId::new()
                        } else {
                            old.id
                        };
                        cmds.push(Command::UpsertChord {
                            chord: ChordEvent {
                                id,
                                start_beat: r.end_beat,
                                duration_beats: numeric::beat_sum(end, -r.end_beat),
                                ..old.clone()
                            },
                        });
                    }
                } else {
                    cmds.push(Command::DeleteChord { chord_id: old.id });
                }
            }
            for chord in changes {
                let start = numeric::Domain::Beat.normalize(chord.start_beat)?;
                let length = numeric::Domain::Duration.normalize(chord.duration_beats)?;
                if range.is_some_and(|r| {
                    start < r.start_beat || numeric::beat_sum(start, length) > r.end_beat
                }) {
                    return Err("chords must fit entirely within range".into());
                }
                cmds.push(chord_command(ChordEventId::new(), chord));
            }
            Ok((Command::Batch { commands: cmds }, json!({})))
        }
        "add_track" => {
            let a: AddTrackArgs = serde_json::from_value(args).map_err(|e| e.to_string())?;
            let track_id = TrackId::new();
            let source = match a.kind {
                TrackKind::Instrument => SoundSource::NativeSynth(
                    a.preset.map(NativeSynthConfig::from_preset).unwrap_or_default(),
                ),
                TrackKind::Audio => SoundSource::AudioPlayer,
                TrackKind::Bus => SoundSource::None,
            };
            let command = Command::AddTrack {
                track_id,
                name: a.name,
                color: a.color,
                kind: a.kind,
                source,
                profile_id: a.profile_id,
            };
            Ok((command, json!({ "track_id": track_id })))
        }
        "delete_notes" => {
            let a: DeleteNotesArgs = decode(args)?;
            Ok((
                Command::DeleteNotes {
                    track_id: a.track_id,
                    clip_id: a.clip_id,
                    note_ids: a.note_ids,
                },
                json!({"clip_id":a.clip_id}),
            ))
        }
        "patch_notes" => {
            let args = if args.get("patches").is_some() {
                decode::<PatchNotesArgs>(args)?
            } else {
                selected_notes(state, decode(args)?)?
            };
            let count = args.patches.len();
            let clip_id = args.clip_id;
            let command = args.into_command();
            Ok((command, json!({ "clip_id": clip_id, "patched": count })))
        }
        "write_notes" | "replace_notes" => {
            let input = if name == "replace_notes" || args.get("clip_id").is_some() {
                WriteNotesInput::Existing(decode(args)?)
            } else {
                WriteNotesInput::New(decode(args)?)
            };
            let (track_id, clip_id, clip_name, clip_start_beat, clip_duration_beats, notes) =
                match input {
                    WriteNotesInput::Existing(a) => {
                        (a.track_id, Some(a.clip_id), None, None, None, a.notes)
                    }
                    WriteNotesInput::New(a) => (
                        a.track_id,
                        None,
                        a.clip_name,
                        a.clip_start_beat,
                        a.clip_duration_beats,
                        a.notes,
                    ),
                };
            let track_id = parse_track_id(&track_id)?;
            let semantic_notes: Vec<SemanticNote> = notes
                .into_iter()
                .map(NoteEntry::expand)
                .collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .map(|n| SemanticNote {
                    channel: n.channel,
                    id: n.id.unwrap_or_else(NoteId::new),
                    pitch: n.pitch,
                    start_beat: n.start_beat,
                    duration_beats: n.duration_beats,
                    velocity: n.velocity,
                    articulation: n.articulation.unwrap_or_default(),
                    humanize_offset_ms: n.humanize_offset_ms.unwrap_or(0.0),
                    performance: n.performance,
                })
                .collect();

            let mut ids = std::collections::HashSet::new();
            let track = state
                .tracks
                .iter()
                .find(|track| track.id == track_id)
                .ok_or_else(|| format!("unknown track: {track_id}"))?;
            for clip in &track.clips {
                if name == "replace_notes" && clip_id.as_deref() == Some(&clip.id.to_string()) {
                    continue;
                }
                if let ClipContent::Symbolic(content) = &clip.content {
                    ids.extend(content.notes.iter().map(|note| note.id));
                }
            }
            for note in &semantic_notes {
                if !ids.insert(note.id) {
                    return Err(format!("note ID {} already exists on this track", note.id));
                }
            }
            let (clip_id, cmd) = if let Some(cid_str) = clip_id {
                let cid = parse_clip_id(&cid_str)?;
                let cmd = if name == "replace_notes" {
                    Command::ReplaceNotes {
                        track_id,
                        clip_id: cid,
                        notes: semantic_notes,
                    }
                } else {
                    Command::InsertNotes {
                        track_id,
                        clip_id: cid,
                        notes: semantic_notes,
                    }
                };
                (cid, cmd)
            } else {
                let cid = ClipId::new();
                let max_end = semantic_notes
                    .iter()
                    .map(|n| numeric::beat_sum(n.start_beat, n.duration_beats))
                    .fold(4.0_f64, f64::max);
                let clip = Clip {
                    id: cid,
                    name: clip_name.unwrap_or_else(|| "AI Clip".into()),
                    start_beat: clip_start_beat.unwrap_or(0.0),
                    duration_beats: clip_duration_beats.unwrap_or(max_end),
                    muted: false,
                    content: ClipContent::Symbolic(SymbolicClip {
                        drummer: None,
                        midi_events: Vec::new(),
                        vocal: None,
                        notes: semantic_notes,
                        expression_lanes: Vec::new(),
                    }),
                };
                (cid, Command::AddClip { track_id, clip })
            };
            Ok((cmd, json!({ "clip_id": clip_id })))
        }
        "set_track_input" => Ok((Command::SetTrackInput(decode(args)?), json!({}))),
        "edit_audio_route" => Ok((Command::EditAudioRoute(decode(args)?), json!({}))),
        "edit_take_comp" => Ok((
            Command::EditTakeComp {
                operation_id: ClipId::new(),
                edit: decode(args)?,
            },
            json!({}),
        )),
        "set_track_profile" => {
            let a: SetTrackProfileArgs = serde_json::from_value(args).map_err(|e| e.to_string())?;
            if let Some(id) = &a.profile_id
                && !profiles.iter().any(|profile| &profile.id == id)
            {
                return Err(format!("unknown instrument profile '{id}'"));
            }
            let command = Command::SetTrackProfile {
                track_id: a.track_id,
                profile_id: a.profile_id,
            };
            Ok((command, json!({})))
        }
        "set_expression_curve" => {
            let a: SetExpressionCurveArgs =
                serde_json::from_value(args).map_err(|e| e.to_string())?;
            let mut lane = a.lane;
            let clip = clip_by_id(
                state,
                parse_track_id(&a.track_id)?,
                parse_clip_id(&a.clip_id)?,
            )?;
            let ClipContent::Symbolic(symbolic) = &clip.content else {
                return Err("expression target must be a symbolic clip".into());
            };
            let prior = symbolic
                .expression_lanes
                .iter()
                .find(|l| l.kind == lane.kind);
            edit_points(
                a.action,
                a.range,
                &mut lane.points,
                prior.map(|l| l.points.as_slice()).unwrap_or_default(),
                |p| p.beat,
            )?;
            let command = Command::SetExpressionLane {
                track_id: parse_track_id(&a.track_id)?,
                clip_id: parse_clip_id(&a.clip_id)?,
                lane,
            };
            Ok((command, json!({})))
        }
        "edit_constraint" => {
            let command = match decode(args)? {
                EditConstraintArgs::Upsert { constraint } => {
                    let constraint = constraint.into_constraint();
                    let id = constraint.id();
                    return Ok((
                        Command::UpsertConstraint { constraint },
                        json!({"constraint_id":id}),
                    ));
                }
                EditConstraintArgs::Remove { constraint_id } => {
                    Command::DeleteConstraint { constraint_id }
                }
            };
            Ok((command, json!({})))
        }
        "update_mixer" => {
            let a: UpdateMixerArgs = decode(args)?;
            if a.target == "master" {
                if a.pan.is_some()
                    || a.mute.is_some()
                    || a.solo.is_some()
                    || a.output_bus_id.is_some()
                {
                    return Err("master supports volume_db or gain_delta_db".into());
                }
                let volume = gain(a.volume_db, a.gain_delta_db, state.master.volume_db)?;
                return Ok((
                    Command::UpdateMasterBus {
                        volume_db: Some(volume),
                        dsp_chain: None,
                    },
                    json!({"target":"master","volume_db":volume}),
                ));
            }
            let track_id = parse_track_id(&a.target)?;
            let track = state
                .tracks
                .iter()
                .find(|t| t.id == track_id)
                .ok_or_else(|| format!("track not found: {track_id}"))?;
            let mut mixer: MixerChannel = track.mixer.clone();
            mixer.volume_db = gain(a.volume_db, a.gain_delta_db, mixer.volume_db)?;
            if let Some(p) = a.pan {
                mixer.pan = p;
            }
            if let Some(m) = a.mute {
                mixer.mute = m;
            }
            if let Some(s) = a.solo {
                mixer.solo = s;
            }
            if let Some(bus_str) = a.output_bus_id {
                mixer.output_target = if bus_str == "master" {
                    OutputTarget::Master
                } else {
                    OutputTarget::Bus {
                        bus_id: parse_track_id(&bus_str)?,
                    }
                };
            }
            let command = Command::UpdateTrackMixer { track_id, mixer };
            Ok((command, json!({})))
        }
        "edit_send" => {
            let edit: EditSendArgs = decode(args)?;
            let track_id = match &edit {
                EditSendArgs::Remove { track_id, .. }
                | EditSendArgs::Upsert { track_id, .. }
                | EditSendArgs::ReplaceAll { track_id, .. } => *track_id,
            };
            let track = track_by_id(state, track_id)?;
            let mut sends = track.sends.clone();
            match edit {
                EditSendArgs::ReplaceAll {
                    sends: replacement, ..
                } => sends = replacement,
                EditSendArgs::Remove { target_bus, .. } => {
                    let index = sends
                        .iter()
                        .position(|s| s.target_bus == target_bus)
                        .ok_or("unknown send")?;
                    sends.remove(index);
                }
                EditSendArgs::Upsert {
                    target_bus,
                    gain_db,
                    gain_delta_db,
                    pre_fader,
                    ..
                } => {
                    let index = sends.iter().position(|s| s.target_bus == target_bus);
                    let previous = index.map(|i| &sends[i]);
                    let send = SendRoute {
                        target_bus,
                        gain_db: gain(gain_db, gain_delta_db, previous.map_or(0.0, |s| s.gain_db))?,
                        pre_fader: pre_fader
                            .unwrap_or_else(|| previous.is_some_and(|s| s.pre_fader)),
                    };
                    if let Some(i) = index {
                        sends[i] = send;
                    } else {
                        sends.push(send);
                    }
                }
            }
            Ok((Command::SetTrackSends { track_id, sends }, json!({})))
        }
        "set_automation_lane" => {
            let a: EditAutomationArgs = decode(args)?;
            let mut lane = a.lane;
            let prior = state
                .automation
                .iter()
                .find(|l| l.target == lane.target && l.track_id == lane.track_id);
            edit_points(
                a.action,
                a.range,
                &mut lane.points,
                prior.map(|l| l.points.as_slice()).unwrap_or_default(),
                |p| p.beat,
            )?;
            Ok((Command::SetAutomationLane { lane }, json!({})))
        }
        "publish_program" => {
            let input: composition::PublishProgram=decode(args)?;
            let mut keys=std::collections::HashSet::new();
            let mut notes=Vec::with_capacity(input.events.len());
            for event in input.events {
                if event.key.trim().is_empty() || event.key.len()>128 || !keys.insert(event.key.clone()) ||
                    !(1..=127).contains(&event.velocity) || !(1..=16).contains(&event.channel) {
                    return Err("Each generator event needs a unique key, velocity 1..127 and channel 1..16".into());
                }
                notes.push(SemanticNote{
                    id:humhum_music::identity::generated_note(input.clip_id,&event.key),
                    pitch:event.pitch,start_beat:event.start,duration_beats:event.duration,
                    velocity:f32::from(event.velocity)/127.,channel:event.channel,articulation:Articulation::Normal,
                    humanize_offset_ms:0.,performance:None
                });
            }
            let receipt=json!({"clip_id":input.clip_id,"revision":input.program.revision,"note_count":notes.len()});
            Ok((Command::RealizeProgram(Box::new(composition::Realization{track_id:input.track_id,
                clip_id:input.clip_id,program:input.program,notes,replace_manual:input.replace_manual})),receipt))
        }
        "edit_composition" => {
            let edit: composition::EditComposition = decode(args)?;
            let receipt = json!({"track_id":edit.track_id,"clip_id":edit.clip_id,
                "model":state.global.composition.as_ref().map(|c| c.model)});
            Ok((Command::EditComposition(Box::new(edit)),receipt))
        }
        "edit_arrangement" => {
            let edit: ArrangementEdit = decode(args)?;
            let command = match edit {
                ArrangementEdit::DuplicateTracks(edit) => {
                    let operation_id = TrackId::new();
                    let ids = edit.track_ids.iter().map(|id| {
                        let copies: Vec<_> = (0..edit.copies).map(|index|
                            humhum_schema::duplicate::copy_id(operation_id, index, *id)).collect();
                        json!({"source_track_id": id, "track_ids": copies})
                    }).collect::<Vec<_>>();
                    return Ok((Command::DuplicateTracks { operation_id, edit }, json!({"duplicates": ids})));
                }
                ArrangementEdit::AddSection(a) => {
                    let id = SectionId::new();
                    let command = Command::UpsertSection {
                        section: SectionMarker {
                            id,
                            name: a.name,
                            start_beat: a.start_beat,
                            duration_beats: a.duration_beats,
                            color: a.color.unwrap_or_else(|| "#3b82f6".into()),
                        },
                    };
                    return Ok((command, json!({"section_id": id})));
                }
                ArrangementEdit::UpdateSection { section } => {
                    if !state.global.sections.iter().any(|s| s.id == section.id) {
                        return Err("unknown section".into());
                    }
                    Command::UpsertSection { section }
                }
                ArrangementEdit::SplitClip {
                    track_id,
                    clip_id,
                    split_beat,
                } => {
                    let right_clip_id = ClipId::new();
                    return Ok((
                        Command::SplitClip {
                            track_id,
                            clip_id,
                            split_beat,
                            right_clip_id,
                        },
                        json!({"left_clip_id":clip_id,"right_clip_id":right_clip_id}),
                    ));
                }
                ArrangementEdit::InsertBars(edit) => Command::InsertBars(edit),
                ArrangementEdit::EditTimelineRange(edit) => Command::EditTimelineRange {
                    operation_id: ClipId::new(),
                    edit,
                },
                ArrangementEdit::MoveClip {
                    track_id,
                    clip_id,
                    start_beat,
                    target_track_id,
                    duration_beats,
                } => {
                    let original = clip_by_id(state, track_id, clip_id)?;
                    let start_beat = start_beat.unwrap_or(original.start_beat);
                    let target = target_track_id.unwrap_or(track_id);
                    let resize = Command::MoveResizeClip {
                        track_id: target,
                        clip_id,
                        start_beat,
                        duration_beats: duration_beats.unwrap_or(original.duration_beats),
                    };
                    if target == track_id {
                        resize
                    } else {
                        let transfer = Command::TransferClip {
                            track_id,
                            clip_id,
                            target_track_id: target,
                            start_beat,
                        };
                        if duration_beats.is_some() {
                            Command::Batch {
                                commands: vec![transfer, resize],
                            }
                        } else {
                            transfer
                        }
                    }
                }
                other => decode(json!(other))?,
            };
            Ok((command, json!({})))
        }
        _ => Err(format!(
            "tool cannot be used in an edit transaction: {name}"
        )),
    }
}

fn patch_effect(patch: EffectSpec, old: Option<&DspKind>) -> Result<DspKind, String> {
    match patch {
        EffectSpec::ExternalVst3(_) => Err("use set_vst3_parameter for plugin parameters".into()),
        EffectSpec::Gain { gain_db, pan } => {
            let p = match old {
                Some(DspKind::Gain(p)) => *p,
                None => GainParams::default(),
                Some(_) => return Err("effect type does not match this node".into()),
            };
            Ok(DspKind::Gain(GainParams {
                gain_db: gain_db.unwrap_or(p.gain_db),
                pan: pan.unwrap_or(p.pan),
            }))
        }
        EffectSpec::Compressor {
            threshold_db,
            ratio,
            attack_ms,
            release_ms,
            knee_db,
            makeup_db,
        } => {
            let p = match old {
                Some(DspKind::Compressor(p)) => *p,
                None => CompressorParams::default(),
                Some(_) => return Err("effect type does not match this node".into()),
            };
            Ok(DspKind::Compressor(CompressorParams {
                threshold_db: threshold_db.unwrap_or(p.threshold_db),
                ratio: ratio.unwrap_or(p.ratio),
                attack_ms: attack_ms.unwrap_or(p.attack_ms),
                release_ms: release_ms.unwrap_or(p.release_ms),
                knee_db: knee_db.unwrap_or(p.knee_db),
                makeup_db: makeup_db.unwrap_or(p.makeup_db),
            }))
        }
        EffectSpec::Limiter {
            ceiling_db,
            release_ms,
            lookahead_samples,
        } => {
            let p = match old {
                Some(DspKind::Limiter(p)) => *p,
                None => LimiterParams::default(),
                Some(_) => return Err("effect type does not match this node".into()),
            };
            Ok(DspKind::Limiter(LimiterParams {
                ceiling_db: ceiling_db.unwrap_or(p.ceiling_db),
                release_ms: release_ms.unwrap_or(p.release_ms),
                lookahead_samples: lookahead_samples.unwrap_or(p.lookahead_samples),
            }))
        }
        EffectSpec::Reverb {
            room_size,
            damping,
            wet,
            dry,
            width,
            pre_delay_ms,
        } => {
            let p = match old {
                Some(DspKind::Reverb(p)) => *p,
                None => ReverbParams::default(),
                Some(_) => return Err("effect type does not match this node".into()),
            };
            Ok(DspKind::Reverb(ReverbParams {
                room_size: room_size.unwrap_or(p.room_size),
                damping: damping.unwrap_or(p.damping),
                wet: wet.unwrap_or(p.wet),
                dry: dry.unwrap_or(p.dry),
                width: width.unwrap_or(p.width),
                pre_delay_ms: pre_delay_ms.unwrap_or(p.pre_delay_ms),
            }))
        }
        EffectSpec::ParametricEq { bands } => {
            let p = match old {
                Some(DspKind::ParametricEq(p)) => *p,
                None => EqParams::default(),
                Some(_) => return Err("effect type does not match this node".into()),
            };
            Ok(DspKind::ParametricEq(EqParams {
                bands: bands.unwrap_or(p.bands),
            }))
        }
    }
}
pub fn plannable_source(name: &str, args: &Value) -> bool {
    name == "set_track_source" && args["source"]["type"] != "instrument"
}

async fn source_step(
    client: &mut impl EditServices,
    args: Value,
) -> Result<(Command, Value), String> {
    let input: SetTrackSourceArgs = decode(args)?;
    let track_id = input.track_id;
    let mut receipt = json!({"track_id":track_id});
    let mut profile = None;
    let source=match input.source{
        TrackSourceInput::Instrument{..}=>return Err("apply a searched sound in a single set_track_source call; its adapter prepares and commits the installation".into()),
        TrackSourceInput::Plugin{selector,profile_id}=>{
            let cfg=resolve_vst3_config(client, selector).await?;
            receipt["instance_id"]=json!(cfg.instance_id);
            receipt["plugin_name"]=json!(cfg.plugin_name);
            receipt["installation_id"]=json!(cfg.installation_id);
            profile=profile_id;
            SoundSource::ExternalVst3(cfg)
        }
        TrackSourceInput::NativeSynth{preset}=>SoundSource::NativeSynth(NativeSynthConfig::from_preset(preset)),
        TrackSourceInput::Vocal{voice}=>SoundSource::Vocal(voice),
        TrackSourceInput::None=>SoundSource::None,
        TrackSourceInput::AudioPlayer=>SoundSource::AudioPlayer,
    };
    let command = Command::SetTrackSource { track_id, source };
    if let Some(id) = profile {
        Ok((
            Command::Batch {
                commands: vec![
                    command,
                    Command::SetTrackProfile {
                        track_id,
                        profile_id: Some(id),
                    },
                ],
            },
            receipt,
        ))
    } else {
        Ok((command, receipt))
    }
}

async fn effect_step(
    client: &mut impl EditServices,
    state: &ProjectState,
    name: &str,
    args: Value,
) -> Result<(Command, Value), String> {
    let target = args["target"]
        .as_str()
        .ok_or("specify target track ID or master")?;
    let track = if target == "master" {
        None
    } else {
        Some(parse_track_id(target)?)
    };
    let chain = match track {
        Some(id) => &track_by_id(state, id)?.dsp_chain,
        None => &state.master.dsp_chain,
    };
    let mut slots = chain.clone();
    let find = |chain: &[DspSlot], node: DspNodeId| {
        chain
            .iter()
            .position(|s| s.id == node)
            .ok_or_else(|| format!("unknown effect {node}"))
    };
    let mut receipt = json!({"target":target});
    let track_command = if name == "update_effect" {
        let patch: UpdateEffectArgs = decode(args)?;
        let index = find(&slots, patch.node_id)?;
        let slot = &mut slots[index];
        if patch.enabled.is_none() && patch.params.is_none() {
            return Err("provide enabled or params".into());
        }
        if let Some(enabled) = patch.enabled {
            slot.enabled = enabled;
        }
        if let Some(params) = patch.params {
            if matches!(slot.kind, DspKind::ExternalVst3(_)) {
                return Err("use set_vst3_parameter with the native parameter ID".into());
            }
            let mut fields = json!(params);
            fields["type"] = json!(slot.kind)["type"].clone();
            slot.kind = patch_effect(decode(fields)?, Some(&slot.kind))?;
        }
        receipt["node_id"] = json!(slot.id);
        track.map(|track_id| Command::UpdateDspSlot {
            track_id,
            slot: slot.clone(),
        })
    } else {
        match decode(args)? {
            EditEffectChainArgs::Insert {
                effect,
                before_node_id,
                enabled,
                ..
            } => {
                let kind = match effect {
                    EffectSpec::ExternalVst3(selector) => {
                        let config = resolve_vst3_config(client, selector).await?;
                        receipt["instance_id"] = json!(config.instance_id);
                        receipt["installation_id"] = json!(config.installation_id);
                        receipt["plugin_name"] = json!(config.plugin_name);
                        DspKind::ExternalVst3(config)
                    }
                    native => patch_effect(native, None)?,
                };
                let slot = DspSlot {
                    id: DspNodeId::new(),
                    kind,
                    enabled: enabled.unwrap_or(true),
                };
                receipt["node_id"] = json!(slot.id);
                let index = before_node_id
                    .map(|id| find(&slots, id))
                    .transpose()?
                    .unwrap_or(slots.len());
                slots.insert(index, slot.clone());
                track.map(|track_id| Command::InsertDspSlot {
                    track_id,
                    index: Some(index),
                    slot,
                })
            }
            EditEffectChainArgs::Remove { node_id, .. } => {
                slots.remove(find(&slots, node_id)?);
                track.map(|track_id| Command::RemoveDspSlot { track_id, node_id })
            }
            EditEffectChainArgs::Move {
                node_id,
                before_node_id,
                ..
            } => {
                let index = find(&slots, node_id)?;
                if Some(node_id) != before_node_id {
                    let node = slots.remove(index);
                    let pos = before_node_id
                        .map(|id| find(&slots, id))
                        .transpose()?
                        .unwrap_or(slots.len());
                    slots.insert(pos, node);
                }
                track.map(|track_id| Command::ReorderDspChain {
                    track_id,
                    ordered_node_ids: slots.iter().map(|s| s.id).collect(),
                })
            }
        }
    };
    Ok((
        track_command.unwrap_or(Command::UpdateMasterBus {
            volume_db: None,
            dsp_chain: Some(slots),
        }),
        receipt,
    ))
}

pub use humhum_schema::edits::PlannedGroup;

fn resolve_ids(
    value: &mut Value,
    key: &str,
    aliases: &HashMap<String, String>,
) -> Result<(), String> {
    match value {
        Value::Object(fields) => {
            for (name, item) in fields {
                resolve_ids(item, name, aliases)?;
            }
        }
        Value::Array(items) => {
            for item in items {
                resolve_ids(item, key, aliases)?;
            }
        }
        Value::String(id)
            if key.ends_with("_id")
                || key.ends_with("_ids")
                || matches!(key, "target" | "transition_from" | "target_bus" | "bus_id" | "source_track") =>
        {
            if let Some(alias) = id.strip_prefix('$') {
                *id = aliases
                    .get(alias)
                    .ok_or_else(|| format!("unknown preceding alias: {alias}"))?
                    .clone();
            }
        }
        _ => {}
    }
    Ok(())
}

pub async fn plan_group<F, Fut>(
    client: &mut impl EditServices,
    state: &mut ProjectState,
    profiles: &[InstrumentProfile],
    steps: Vec<EditStep>,
    mut reference: F,
) -> Result<PlannedGroup, String>
where
    F: FnMut(Value) -> Fut,
    Fut: std::future::Future<Output = Result<(Command, Value), String>>,
{
    if !(1..=1024).contains(&steps.len()) {
        return Err("provide 1–1024 edit steps".into());
    }
    let mut commands = Vec::new();
    let mut results = Vec::new();
    let mut aliases = HashMap::new();
    let mut errors = Vec::new();
    for (index, step) in steps.into_iter().enumerate() {
        let tool = step.tool.name();
        let mut args = Value::Object(step.args);
        let mut staging = false;
        let prepare: Result<(), String> = async {
            resolve_ids(&mut args, "", &aliases)?;
            let wire = numeric::edit_wire(&mut args)?;
            let (mut command, mut result) = if tool == "insert_from_reference" {
                reference(args).await?
            } else if tool == "set_track_source" {
                source_step(client, args).await?
            } else if matches!(tool, "edit_effect_chain" | "update_effect") {
                effect_step(client, state, tool, args).await?
            } else if let Some(command) = vocal_write_command(tool, args.clone())? {
                let mut receipt = vocal_write_ids(&command);
                receipt["render_scheduled"] = json!(true);
                (command, receipt)
            } else {
                plan_step(state, profiles, tool, args)?
            };
            if let Some(alias) = step.alias {
                if alias.is_empty()
                    || !alias
                        .bytes()
                        .all(|ch| ch.is_ascii_alphanumeric() || ch == b'_')
                    || aliases.contains_key(&alias)
                {
                    return Err(format!("invalid or duplicate alias: {alias}"));
                }
                let (primary, fields): (&str, &[&str]) = match &command {
                    Command::AddTrack { .. } => ("track_id", &["track_id"]),
                    Command::AddClip { clip, .. } => {
                        result["clip_id"] = json!(clip.id);
                        ("clip_id", &["clip_id"])
                    }
                    Command::UpsertSection { .. } if result["section_id"].is_string() => {
                        ("section_id", &["section_id"])
                    }
                    Command::UpsertConstraint { .. } => ("constraint_id", &["constraint_id"]),
                    Command::SplitClip { .. } => {
                        ("right_clip_id", &["left_clip_id", "right_clip_id"])
                    }
                    Command::SubmitVocalScore(score)
                        if !matches!(
                            score.destination,
                            humhum_schema::vocal::VocalDestination::ReplaceClip { .. }
                        ) =>
                    {
                        ("clip_id", &["clip_id", "track_id"])
                    }
                    _ if tool == "edit_effect_chain" && result["node_id"].is_string() => {
                        ("node_id", &["node_id", "instance_id"])
                    }
                    _ => return Err("as requires an edit with named results".into()),
                };
                for field in fields {
                    if let Some(id) = result[*field].as_str() {
                        aliases.insert(format!("{alias}.{field}"), id.into());
                    }
                }
                aliases.insert(
                    alias.clone(),
                    result[primary].as_str().ok_or("missing created ID")?.into(),
                );
                result["as"] = json!(alias);
            }
            staging = true;
            let mut normalized = humhum_state::store::stage_edit(state, &mut command)
                .map_err(|error| error.to_string())?;
            normalized.repaired += wire.repaired;
            normalized.truncated += wire.truncated;
            if normalized.repaired + normalized.truncated > 0 {
                result["normalization"] = json!(normalized);
            }
            if let Some(report) = check_vocal_submission(client, &command, &commands).await? {
                result["diagnostics"] = report;
            }
            match command {
                Command::Batch { commands: nested } => commands.extend(nested),
                other => commands.push(other),
            }
            results.push(result);
            Ok(())
        }
        .await;
        if let Err(error) = prepare {
            errors.push(format!("step {} ({}): {error}", index + 1, tool));
            // A failed state mutation may leave the disposable planning copy incomplete.
            if staging { break; }
        }
    }
    if !errors.is_empty() { return Err(errors.join("\n")); }
    Ok(PlannedGroup { commands, results })
}

pub fn single_step(tool: &str, args: Value) -> Result<EditStep, String> {
    let Value::Object(args) = args else {
        return Err("expected tool argument object".into());
    };
    let tool = tool.parse::<EditTool>().map_err(|error| format!("unknown edit: {error}"))?;
    Ok(EditStep {
        tool,
        args,
        alias: None,
    })
}

pub enum PluginQuery {
    List,
    Scan,
}

pub trait EditServices {
    fn plugins(
        &mut self,
        query: PluginQuery,
    ) -> impl std::future::Future<Output = Result<Vec<Vst3PluginDescriptor>, String>> + Send;
    fn check_score(
        &mut self,
        score: &vocal::SubmitVocalScore,
        preceding: &[Command],
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send;
}

impl EditServices for HumhumClient {
    async fn plugins(&mut self, query: PluginQuery) -> Result<Vec<Vst3PluginDescriptor>, String> {
        match query {
            PluginQuery::List => self.list_vst3_plugins().await,
            PluginQuery::Scan => self.scan_vst3_plugins(Vec::new()).await,
        }
        .map_err(|e| e.to_string())
    }
    async fn check_score(
        &mut self,
        score: &vocal::SubmitVocalScore,
        preceding: &[Command],
    ) -> Result<Value, String> {
        self.vocal_operation(&vocal::VocalAction::CheckScore {
            score: score.clone(),
            preceding: preceding.to_vec(),
        })
        .await
        .map(|(reply, _)| reply)
        .map_err(|err| err.to_string())
    }
}
async fn resolve_vst3_config(
    client: &mut impl EditServices,
    selector: Vst3SelectorArgs,
) -> Result<humhum_schema::Vst3PluginConfig, String> {
    let Vst3SelectorArgs {
        plugin_id,
        plugin_name,
        class_id,
        installation_id,
    } = selector;
    let name_only = plugin_id.is_none() && class_id.is_none() && installation_id.is_none();
    if name_only && plugin_name.is_none() {
        return Err(String::from(
            "Select a plugin by name, ID, or installation.",
        ));
    }
    let cached = client.plugins(PluginQuery::List).await?;
    let catalog = if cached.is_empty() {
        client.plugins(PluginQuery::Scan).await?
    } else {
        cached
    };
    let exact_id = plugin_id
        .as_ref()
        .is_some_and(|id| catalog.iter().any(|item| item.plugin_id == *id || item.catalog_id() == *id));
    let mut candidates = catalog.into_iter().filter(|item| {
        installation_id
            .as_ref()
            .is_none_or(|id| item.installation_id.as_ref() == Some(id))
            && class_id.as_ref().is_none_or(|id| {
                item.class_id
                    .as_ref()
                    .is_some_and(|cid| cid.eq_ignore_ascii_case(id))
            })
            && plugin_id.as_ref().is_none_or(|id| {
                item.plugin_id == *id || item.catalog_id() == *id || (!exact_id && item.name.eq_ignore_ascii_case(id))
            })
            && (!name_only
                || plugin_name
                    .as_ref()
                    .is_none_or(|name| item.name.eq_ignore_ascii_case(name)))
    });
    let desc = candidates.next().ok_or_else(|| String::from(
        "The selector did not match an installed VST3 component. Check the module or refresh the plugin catalog."
    ))?;
    if candidates.next().is_some() {
        return Err(String::from(
            "The selector matches multiple VST3 components. Use a class_id or installation_id.",
        ));
    }
    Ok(humhum_schema::Vst3PluginConfig {
        instance_id: humhum_schema::PluginInstanceId::new(),
        plugin_id: desc.plugin_id,
        installation_id: desc.installation_id.ok_or("Scan this installation before selecting it")?,
        plugin_path: String::new(),
        class_id: desc.class_id,
        plugin_name: plugin_name.unwrap_or(desc.name),
        vendor: desc.vendor,
        is_instrument: desc.is_instrument,
        reported_latency_samples: 0,
        state_blob: None,
        instrument_selection: None,
    })
}

pub fn vocal_write_command(name: &str, arguments: Value) -> Result<Option<Command>, String> {
    match name {
        "submit_vocal_score" => serde_json::from_value::<SubmitVocalScore>(arguments)
            .map(|score| Some(Command::SubmitVocalScore(score))),
        "edit_vocal_score" => serde_json::from_value::<VocalEdits>(arguments)
            .map(|patch| Some(Command::ApplyVocalEdits(patch))),
        _ => return Ok(None),
    }
    .map_err(|error| error.to_string())
}

pub async fn check_vocal_submission(
    client: &mut impl EditServices,
    command: &Command,
    preceding: &[Command],
) -> Result<Option<Value>, String> {
    let Command::SubmitVocalScore(score) = command else {
        return Ok(None);
    };
    let report = client.check_score(score, preceding).await?;
    if report["failure_count"]
        .as_u64()
        .is_some_and(|count| count > 0)
    {
        return Err(format!("vocal score check failed: {}", report["failures"]));
    }
    Ok(Some(report))
}

pub fn vocal_write_ids(command: &Command) -> Value {
    match command {
        Command::SubmitVocalScore(score) => {
            let (track, clip) = score.destination.ids();
            let ids = score
                .notes
                .iter()
                .map(|note| (&note.note_key, vocal_note_id(clip, &note.note_key)))
                .collect::<std::collections::BTreeMap<_, _>>();
            json!({"track_id":track,"clip_id":clip,"note_ids":ids})
        }
        Command::ApplyVocalEdits(patch) => {
            json!({"track_id":patch.track_id,"clip_id":patch.clip_id})
        }
        _ => Value::Null,
    }
}

#[test]
fn agent_instrument_default_and_explicit_presets() {
    let project = ProjectState::new("Empty");
    assert!(project.tracks.is_empty());
    for (preset, expected) in [
        (None, NativeSynthPreset::AcousticPiano),
        (Some("felt_piano"), NativeSynthPreset::FeltPiano),
        (Some("electric_piano"), NativeSynthPreset::ElectricPiano),
    ] {
        let mut args = json!({"kind":"instrument","name":"Keys"});
        if let Some(value) = preset { args["preset"] = json!(value); }
        let (cmd, _) = plan_step(&project, &[], "add_track", args).unwrap();
        let Command::AddTrack { source, .. } = cmd else { panic!("expected track") };
        assert_eq!(source, SoundSource::NativeSynth(NativeSynthConfig::from_preset(expected)));
    }
}

#[cfg(test)]
mod numeric_tests {
    use super::*;
    #[test]
    fn half_open_selection_precedes_patch_generation() {
        let mut state = humhum_state::create_demo_project();
        let t = &mut state.tracks[0];
        let c = &mut t.clips[0];
        let ClipContent::Symbolic(s) = &mut c.content else {
            panic!()
        };
        s.notes.truncate(2);
        s.notes[0].start_beat = 0.2;
        s.notes[1].start_beat = 0.3;
        let first = s.notes[0].id;
        let args = json!({"track_id":t.id,"clip_id":c.id,"select":{"range":{"start_beat":0.0,"end_beat":0.1+0.2}},"set":{"shift_beats":0.1}});
        let (command, _) = plan_step(&state, &[], "patch_notes", args).unwrap();
        let Command::PatchNotes { patches, .. } = command else {
            panic!()
        };
        assert_eq!(patches.len(), 1);
        assert_eq!(patches[0].note_id, first);
        assert_eq!(patches[0].start_beat, Some(0.3));
    }

    #[test]
    fn relative_gain_has_no_walk() {
        let mut db = -12.345;
        for _ in 0..10000 {
            db = gain(None, Some(12.3), db).unwrap();
            db = gain(None, Some(-12.3), db).unwrap();
        }
        assert_eq!(db, -12.345);
        assert_eq!(gain(None, Some(0.0009), db).unwrap(), db);
    }
}

#[cfg(test)]
mod duplicate_tests {
    use super::*;

    #[test]
    fn arrangement_receipt_matches_staged_track_ids() {
        let mut project = humhum_state::create_demo_project();
        let source = project.tracks[0].id;
        let args = json!({"type":"duplicate_tracks","track_ids":[source],"placement":"each","copies":2});
        let (mut command, result) = plan_step(&project, &[], "edit_arrangement", args).unwrap();
        humhum_state::store::stage_edit(&mut project, &mut command).unwrap();
        assert_eq!(result["duplicates"][0]["source_track_id"], json!(source));
        assert_eq!(result["duplicates"][0]["track_ids"], json!([project.tracks[1].id, project.tracks[2].id]));
        assert_eq!(project.tracks[0].clips.len(), project.tracks[1].clips.len());
    }
}
