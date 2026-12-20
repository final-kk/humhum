use crate::error::StateError;
use humhum_schema::{
    Clip, ClipContent, ClipId, Command, CrossTrackConstraint, DspKind, DspSlot, OutputTarget,
    PluginInstanceId, ProjectState, SoundSource, Track, TrackId, TrackKind, Vst3PluginConfig,
};
use std::collections::{HashMap, HashSet};

/// Scoped validation for high-frequency edits that mutate only one entity and cannot violate
/// project-wide routing or cross-track invariants. Falls back to `validate_project` otherwise.
pub fn validate_scoped(
    prev: &ProjectState,
    next: &ProjectState,
    cmd: &Command,
) -> Result<(), StateError> {
    match cmd {
        Command::UpdateTrackMixer { track_id, mixer } => {
            if let Some(prev_track) = prev.tracks.iter().find(|t| t.id == *track_id)
                && prev_track.mixer.output_target == mixer.output_target
            {
                if !mixer.volume_db.is_finite() {
                    return Err(StateError::Validation(format!(
                        "track {} volume_db must be finite",
                        prev_track.name
                    )));
                }
                if !(-1.0..=1.0).contains(&mixer.pan) || !mixer.pan.is_finite() {
                    return Err(StateError::Validation(format!(
                        "track {} pan {} out of range -1..=1",
                        prev_track.name, mixer.pan
                    )));
                }
                return Ok(());
            }
            validate_project(next)
        }
        Command::UpdateMasterBus {
            volume_db,
            dsp_chain: None,
        } => {
            if let Some(v) = volume_db
                && !v.is_finite()
            {
                return Err(StateError::Validation(
                    "master volume_db must be finite".into(),
                ));
            }
            Ok(())
        }
        Command::UpdateDspSlot { track_id, slot }
            if !matches!(&slot.kind, DspKind::ExternalVst3(_)) =>
        {
            let prev_is_native = prev
                .tracks
                .iter()
                .find(|t| t.id == *track_id)
                .and_then(|t| t.dsp_chain.iter().find(|s| s.id == slot.id))
                .is_some_and(|s| !matches!(&s.kind, DspKind::ExternalVst3(_)));
            if prev_is_native {
                let mut seen = HashSet::new();
                return validate_dsp_slot(slot, &mut seen);
            }
            validate_project(next)
        }
        Command::MoveResizeClip {
            track_id, clip_id, ..
        } => {
            crate::takes::validate(next)?;
            if let Some(track) = next.tracks.iter().find(|t| t.id == *track_id)
                && let Some(clip) = track.clips.iter().find(|c| c.id == *clip_id)
            {
                return validate_clip(clip, track, None);
            }
            validate_project(next)
        }
        Command::UpsertNotes {
            track_id, clip_id, ..
        }
        | Command::PatchNotes {
            track_id, clip_id, ..
        }
        | Command::DeleteNotes {
            track_id, clip_id, ..
        } => {
            if let Some(track) = next.tracks.iter().find(|t| t.id == *track_id)
                && let Some(clip) = track.clips.iter().find(|c| c.id == *clip_id)
            {
                return validate_clip(clip, track, None);
            }
            validate_project(next)
        }
        _ => validate_project(next),
    }
}

/// Validates all structural, musical, and graph-acyclicity invariants on `ProjectState`.
pub fn validate_project(state: &ProjectState) -> Result<(), StateError> {
    humhum_composition::validate(state).map_err(StateError::Validation)?;
    crate::takes::validate(state)?;
    crate::freeze::validate(state)?;
    if !(8_000..=192_000).contains(&state.global.sample_rate) {
        return Err(StateError::Validation(format!(
            "unsupported sample_rate: {}",
            state.global.sample_rate
        )));
    }
    if state.global.tempo_map.is_empty() {
        return Err(StateError::Validation(
            "tempo_map must contain at least one point".to_string(),
        ));
    }
    for (idx, point) in state.global.tempo_map.iter().enumerate() {
        if !(20.0..=300.0).contains(&point.bpm) || !point.bpm.is_finite() {
            return Err(StateError::Validation(format!(
                "invalid BPM {} at tempo_map[{idx}]",
                point.bpm
            )));
        }
        if point.beat < 0.0 || !point.beat.is_finite() {
            return Err(StateError::Validation("negative or non-finite beat in tempo_map".into()));
        }
        if idx == 0 && point.beat != 0.0 {
            return Err(StateError::Validation(
                "first tempo_map point must start at beat 0.0".to_string(),
            ));
        }
        if idx > 0 && point.beat <= state.global.tempo_map[idx - 1].beat {
            return Err(StateError::Validation(
                "tempo_map points must be strictly ascending by beat".to_string(),
            ));
        }
    }

    for (i, event) in state.global.imported_midi_tempo.iter().enumerate() {
        if !(1..=0xff_ffff).contains(&event.micros_per_quarter) || !event.beat.is_finite()
            || event.beat < 0. || (i > 0 && event.beat <= state.global.imported_midi_tempo[i - 1].beat) {
            return Err(StateError::Validation("invalid MIDI conductor event".into()));
        }
    }

    if state.global.time_signatures.is_empty() {
        return Err(StateError::Validation(
            "time_signatures must contain at least one entry".to_string(),
        ));
    }
    let mut prev = None;
    for ts in &state.global.time_signatures {
        if !ts.beat.is_finite() || prev.map_or(ts.beat != 0., |last| ts.beat <= last) {
            return Err(StateError::Validation(
                "time_signatures must start at beat 0 and strictly increase".into(),
            ));
        }
        prev = Some(ts.beat);
        if ts.numerator == 0 || !ts.denominator.is_power_of_two() || ts.denominator == 0 {
            return Err(StateError::Validation(format!(
                "invalid time signature {}/{}",
                ts.numerator, ts.denominator
            )));
        }
    }

    if state.global.key_signature.root_pitch_class > 11 {
        return Err(StateError::Validation(
            "key_signature root_pitch_class must be 0..=11".to_string(),
        ));
    }

    if let Some(loop_region) = state.global.loop_region
        && (!loop_region.start_beat.is_finite()
            || !loop_region.end_beat.is_finite()
            || loop_region.start_beat < 0.0
            || loop_region.end_beat <= loop_region.start_beat)
    {
        return Err(StateError::Validation("invalid loop_region range".into()));
    }

    if let Some(project_end_beat) = state.global.project_end_beat
        && (!project_end_beat.is_finite() || project_end_beat <= 0.0)
    {
        return Err(StateError::Validation("invalid project_end_beat".into()));
    }

    for s in &state.global.sections {
        if !valid_span(s.start_beat, s.duration_beats) {
            return Err(StateError::Validation("invalid section beat span".into()));
        }
    }
    for chord in &state.global.chord_track {
        if chord.root_pitch_class > 11 {
            return Err(StateError::Validation(
                "chord root_pitch_class must be 0..=11".into(),
            ));
        }
        if let Some(bass) = chord.bass_pitch_class
            && bass > 11
        {
            return Err(StateError::Validation(
                "chord bass_pitch_class must be 0..=11".into(),
            ));
        }
        if !valid_span(chord.start_beat, chord.duration_beats) {
            return Err(StateError::Validation(
                "chord duration_beats must be > 0".into(),
            ));
        }
    }

    let mut seen_plugins: HashSet<PluginInstanceId> = HashSet::new();
    humhum_schema::numeric::volume(state.master.volume_db).map_err(StateError::Validation)?;
    validate_dsp_chain(&state.master.dsp_chain, &mut seen_plugins)?;

    let mut track_map: HashMap<TrackId, TrackKind> = HashMap::with_capacity(state.tracks.len());
    let mut clip_ids = HashSet::new();
    for track in &state.tracks {
        if let Some(input) = track.input {
            use humhum_schema::device::TrackInput;
            match (track.kind, input) {
                (TrackKind::Audio, TrackInput::Audio { channels }) => {
                    channels.channels(u16::MAX).map_err(StateError::Validation)?;
                }
                (TrackKind::Instrument, TrackInput::Midi { channel })
                    if channel.is_none_or(|value| (1..=16).contains(&value)) => {}
                _ => return Err(StateError::Validation(format!("Invalid recording input for track '{}'", track.name))),
            }
        }
        if track_map.insert(track.id, track.kind).is_some() {
            return Err(StateError::Validation(format!(
                "duplicate track id {}",
                track.id
            )));
        }
        humhum_schema::numeric::volume(track.mixer.volume_db).map_err(StateError::Validation)?;
        if let SoundSource::NativeSynth(cfg) = &track.source {
            humhum_schema::numeric::synth(&mut Default::default(), &mut cfg.clone(), None)
                .map_err(StateError::Validation)?;
        }
        if !(-1.0..=1.0).contains(&track.mixer.pan) {
            return Err(StateError::Validation(format!(
                "track {} pan {} out of range -1..=1",
                track.name, track.mixer.pan
            )));
        }
        if let SoundSource::Sampler(s)=&track.source {
            let mut ids=HashSet::new();
            if track.kind!=TrackKind::Instrument || s.zones.is_empty() || s.zones.len()>128 ||
                s.zones.iter().any(|z|!ids.insert(z.id) || z.file_path.trim().is_empty() || z.root>127 || z.high>127 ||
                    z.low>z.high || z.min_velocity==0 || z.min_velocity>z.max_velocity || z.max_velocity>127 ||
                    z.end_frame.is_some_and(|end|end<=z.start_frame)) {
                return Err(StateError::Validation("invalid sampler key, velocity or sample window".into()));
            }
        }
        if let SoundSource::ExternalVst3(cfg) = &track.source {
            validate_vst3_config(cfg, &mut seen_plugins)?;
        }
        if let SoundSource::Vocal(voice) = &track.source
            && (track.kind != TrackKind::Instrument || voice.voice_id.trim().is_empty()
                || voice.language.trim().is_empty())
        {
            return Err(StateError::Validation("invalid singer track configuration".into()));
        }
        validate_dsp_chain(&track.dsp_chain, &mut seen_plugins)?;

        for clip in track.clips.iter().chain(state.take_groups.iter().filter(|group| group.track_id == track.id).flat_map(|group| &group.takes)) {
            validate_clip(clip, track, Some(&mut clip_ids))?;
        }
    }

    use humhum_schema::automation::AutomationTarget;
    let mut automation_keys = HashSet::new();
    for lane in &state.automation {
        let track = lane.track_id.map(|id| state.tracks.iter().find(|track| track.id == id)
            .ok_or(StateError::TrackNotFound(id))).transpose()?;
        if track.is_none() && !matches!(lane.target, AutomationTarget::Vst3Parameter { .. }) {
            return Err(StateError::Validation("mixer automation requires a track".into()));
        }
        if !automation_keys.insert((lane.track_id, lane.target)) || lane.points.len() > 8192 {
            return Err(StateError::Validation("duplicate automation lane or too many points".into()));
        }
        let bounds = match lane.target {
            AutomationTarget::Volume => -90.0..=12.0,
            AutomationTarget::Pan => -1.0..=1.0,
            AutomationTarget::LowPass => 20.0..=20_000.0,
            AutomationTarget::ReverbSend { bus_id } => {
                if !track.is_some_and(|track| track.sends.iter().any(|send| send.target_bus == bus_id)) {
                    return Err(StateError::Validation("automation send requires an existing send route".into()));
                }
                -90.0..=12.0
            }
            AutomationTarget::Vst3Parameter { instance_id, .. } => {
                if seen_plugins.contains(&instance_id) {
                    let insert_matches = |slot: &humhum_schema::DspSlot| {
                        matches!(&slot.kind, DspKind::ExternalVst3(config) if config.instance_id == instance_id)
                    };
                    let owns_instance = track.map_or_else(
                        || state.master.dsp_chain.iter().any(insert_matches),
                        |track| matches!(&track.source, SoundSource::ExternalVst3(config) if config.instance_id == instance_id)
                            || track.dsp_chain.iter().any(insert_matches),
                    );
                    if !owns_instance { return Err(StateError::Validation("VST3 automation target belongs to another track".into())); }
                }
                0.0..=1.0
            }
        };
        let mut previous = -1.0;
        for point in &lane.points {
            if !point.beat.is_finite() || point.beat < 0.0 || point.beat <= previous || !bounds.contains(&point.value) {
                return Err(StateError::Validation("invalid automation point".into()));
            }
            previous = point.beat;
        }
    }
    // Validate routing references and check bus/send graph acyclicity via DFS.
    let mut adj: HashMap<TrackId, Vec<TrackId>> = HashMap::with_capacity(state.tracks.len());
    for track in &state.tracks {
        let mut edges = Vec::new();
        if let OutputTarget::Bus { bus_id } = track.mixer.output_target {
            if bus_id == track.id {
                return Err(StateError::RoutingCycle(track.id));
            }
            match track_map.get(&bus_id) {
                Some(TrackKind::Bus) => edges.push(bus_id),
                Some(_) => {
                    return Err(StateError::Validation(format!(
                        "output_target {bus_id} is not a Bus track"
                    )));
                }
                None => return Err(StateError::TrackNotFound(bus_id)),
            }
        }
        for send in &track.sends {
            humhum_schema::numeric::volume(send.gain_db).map_err(StateError::Validation)?;
            if send.target_bus == track.id {
                return Err(StateError::RoutingCycle(track.id));
            }
            match track_map.get(&send.target_bus) {
                Some(TrackKind::Bus) => edges.push(send.target_bus),
                Some(_) => {
                    return Err(StateError::Validation(format!(
                        "send target {} is not a Bus track",
                        send.target_bus
                    )));
                }
                None => return Err(StateError::TrackNotFound(send.target_bus)),
            }
        }
        adj.insert(track.id, edges);
    }

    use humhum_schema::routing::{AudioRoute, MAX_OUTPUT_PAIRS, MAX_PLUGIN_BUSES};
    let mut owners = HashMap::new();
    for track in &state.tracks {
        if let SoundSource::ExternalVst3(config) = &track.source {
            owners.insert(config.instance_id, Some(track.id));
        }
        for slot in &track.dsp_chain {
            if let DspKind::ExternalVst3(config) = &slot.kind { owners.insert(config.instance_id, Some(track.id)); }
        }
    }
    for slot in &state.master.dsp_chain {
        if let DspKind::ExternalVst3(config) = &slot.kind { owners.insert(config.instance_id, None); }
    }
    let mut routes = HashSet::new();
    let check_plugin = |id, bus: u16| {
        if !(1..MAX_PLUGIN_BUSES).contains(&usize::from(bus)) {
            return Err(StateError::Validation(format!("invalid VST3 auxiliary bus {bus}")));
        }
        owners.get(&id).copied().ok_or_else(|| StateError::Validation(format!("unknown routed VST3 instance {id}")))
    };
    let check_source = |id, gain: f32| {
        if !track_map.contains_key(&id) { return Err(StateError::TrackNotFound(id)); }
        if !(-90.0..=12.0).contains(&gain) { return Err(StateError::Validation("route gain must be in -90..=12 dB".into())); }
        Ok(())
    };
    for &route in &state.audio_routes {
        if !routes.insert(route.key()) { return Err(StateError::Validation("duplicate audio route".into())); }
        match route {
            AudioRoute::PluginOutput { instance_id, bus_index, target_bus } => {
                let owner = check_plugin(instance_id, bus_index)?.ok_or_else(|| StateError::Validation(
                    "routing a master insert output to a bus would feed back into the master".into()))?;
                if track_map.get(&target_bus) != Some(&TrackKind::Bus) { return Err(StateError::Validation(format!("auxiliary target {target_bus} must be a bus track"))); }
                adj.entry(owner).or_default().push(target_bus);
            }
            AudioRoute::Sidechain { source_track, instance_id, bus_index, gain_db, .. } => {
                check_source(source_track, gain_db)?;
                if let Some(owner) = check_plugin(instance_id, bus_index)? {
                    adj.entry(source_track).or_default().push(owner);
                }
            }
            AudioRoute::Cue { source_track, output_pair, gain_db, .. } => {
                check_source(source_track, gain_db)?;
                if !(2..=MAX_OUTPUT_PAIRS).contains(&output_pair) {
                    return Err(StateError::Validation(format!("cue output pair must be in 2..={MAX_OUTPUT_PAIRS}")));
                }
            }
        }
    }
    let mut state_visit: HashMap<TrackId, u8> = HashMap::new(); // 0=unvisited, 1=visiting, 2=done
    for track in &state.tracks {
        if state_visit.get(&track.id).copied().unwrap_or(0) == 0 {
            dfs_cycle(track.id, &adj, &mut state_visit)?;
        }
    }

    for c in &state.constraints {
        match c {
            CrossTrackConstraint::BassFollowChordRoot {
                track_id,
                rhythm_step_beats,
                ..
            } => {
                if !track_map.contains_key(track_id) {
                    return Err(StateError::TrackNotFound(*track_id));
                }
                if *rhythm_step_beats <= 0.0 || !rhythm_step_beats.is_finite() {
                    return Err(StateError::Validation(
                        "constraint rhythm_step_beats must be > 0".into(),
                    ));
                }
            }
            CrossTrackConstraint::RegisterAvoidance {
                target_track_id,
                reference_track_id,
                ..
            } => {
                if !track_map.contains_key(target_track_id) {
                    return Err(StateError::TrackNotFound(*target_track_id));
                }
                if !track_map.contains_key(reference_track_id) {
                    return Err(StateError::TrackNotFound(*reference_track_id));
                }
                if target_track_id == reference_track_id {
                    return Err(StateError::Validation(
                        "RegisterAvoidance target and reference cannot be identical".into(),
                    ));
                }
            }
        }
    }

    Ok(())
}

fn dfs_cycle(
    node: TrackId,
    adj: &HashMap<TrackId, Vec<TrackId>>,
    visit: &mut HashMap<TrackId, u8>,
) -> Result<(), StateError> {
    visit.insert(node, 1);
    if let Some(neighbors) = adj.get(&node) {
        for &next in neighbors {
            match visit.get(&next).copied().unwrap_or(0) {
                1 => return Err(StateError::RoutingCycle(next)),
                0 => dfs_cycle(next, adj, visit)?,
                _ => {}
            }
        }
    }
    visit.insert(node, 2);
    Ok(())
}

fn validate_vst3_config(
    cfg: &Vst3PluginConfig,
    seen_plugins: &mut HashSet<PluginInstanceId>,
) -> Result<(), StateError> {
    if !seen_plugins.insert(cfg.instance_id) {
        return Err(StateError::Validation(format!(
            "duplicate VST3 plugin instance_id {}",
            cfg.instance_id
        )));
    }
    if cfg.plugin_id.trim().is_empty() {
        return Err(StateError::Validation(
            "VST3 plugin_id cannot be empty".into(),
        ));
    }
    if cfg.installation_id.contains(['/', '\\', ':']) {
        return Err(StateError::Validation("VST3 installation must be selected by identity".into()));
    }
    if cfg.installation_id.trim().is_empty()
        && !(cfg.installation_id.is_empty() && cfg.class_id.as_ref().is_some_and(|id| {
            id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit())
        }))
    {
        return Err(StateError::Validation("an unresolved VST3 plugin requires a valid ClassID".into()));
    }
    if cfg.plugin_name.trim().is_empty() {
        return Err(StateError::Validation(
            "VST3 plugin_name cannot be empty".into(),
        ));
    }
    if let Some(hash) = &cfg.state_blob
        && !humhum_schema::is_valid_blob_hash(hash)
    {
        return Err(StateError::Validation(format!(
            "VST3 plugin '{}' has invalid state_blob SHA-256 reference '{hash}'",
            cfg.plugin_name
        )));
    }
    Ok(())
}

fn valid_span(start: f64, len: f64) -> bool {
    start >= 0. && len > 0. && (start + len).is_finite() && start + len > start
}

fn validate_clip(
    clip: &Clip,
    track: &Track,
    clip_ids: Option<&mut HashSet<ClipId>>,
) -> Result<(), StateError> {
    if let Some(ids) = clip_ids
        && !ids.insert(clip.id)
    {
        return Err(StateError::Validation(format!("duplicate clip id {}", clip.id)));
    }
    if clip.start_beat < 0.0 || !clip.start_beat.is_finite() {
        return Err(StateError::Validation("clip start_beat must be >= 0".into()));
    }
    if !valid_span(clip.start_beat, clip.duration_beats) {
        return Err(StateError::Validation(
            "clip duration_beats must be > 0".into(),
        ));
    }
    if let ClipContent::Audio(audio) = &clip.content {
        if let Some(w) = &audio.warp
            && (w.source_rate == 0
                || !(-48.0..=48.0).contains(&w.semitones)
                || !w.offset_beats.is_finite()
                || w.offset_beats < 0.
                || w.anchors.len() < 2
                || w.anchors.first().is_none_or(|a| a.beat != 0.)
                || w.anchors
                    .last()
                    .is_none_or(|a| a.beat + 1e-8 < w.offset_beats + clip.duration_beats)
                || w.anchors.iter().any(|a| !a.beat.is_finite())
                || w.anchors
                    .windows(2)
                    .any(|p| p[0].frame >= p[1].frame || p[0].beat >= p[1].beat))
        {
            return Err(StateError::Validation(
                "warp needs increasing source frames and beats covering the clip and a valid pitch"
                    .into(),
            ));
        }
        if !audio.trim_start_sec.is_finite()
            || audio.trim_start_sec < 0.0
            || !audio.gain_db.is_finite()
            || !10_f32.powf(audio.gain_db / 20.).is_finite()
            || !audio.fade_in_ms.is_finite()
            || audio.fade_in_ms < 0.0
            || !audio.fade_out_ms.is_finite()
            || audio.fade_out_ms < 0.0
        {
            return Err(StateError::Validation(
                "audio event trim, gain or fades are invalid".into(),
            ));
        }
        if let Some(window) = audio.source_window {
            let offsets = [
                window.original_trim_sec,
                window.leading_sec,
                window.trailing_sec,
            ];
            let trim = window.original_trim_sec + window.leading_sec;
            if offsets.iter().any(|v| !v.is_finite() || *v < 0.0)
                || window
                    .fade_in_elapsed_sec
                    .is_some_and(|v| !v.is_finite() || v < 0.0)
                || !trim.is_finite()
                || (trim - audio.trim_start_sec).abs() > 1e-8 * trim.max(1.0)
            {
                return Err(StateError::Validation(
                    "audio source window is inconsistent with its trim".into(),
                ));
            }
        }
    }
    if let ClipContent::Symbolic(sym) = &clip.content {
        if let Some(recipe) = &sym.drummer {
            let s = recipe.settings;
            if [s.density, s.intensity, s.swing]
                .iter()
                .any(|v| !(0.0..=1.0).contains(v))
                || recipe.locked_pitches.iter().any(|p| *p > 127)
                || recipe.locked_ranges.iter().any(|r| {
                    !r.start_beat.is_finite()
                        || !r.end_beat.is_finite()
                        || r.start_beat < 0.
                        || r.end_beat <= r.start_beat
                })
            {
                return Err(StateError::Validation(
                    "invalid drummer settings or lock range".into(),
                ));
            }
        }
        if let Some(vocal) = &sym.vocal {
            if !matches!(track.source, SoundSource::Vocal(_)) {
                return Err(StateError::Validation(
                    "vocal clip requires a singer track".into(),
                ));
            }
            crate::vocal::validate_score(vocal, &sym.notes)?;
        }
        for note in &sym.notes {
            if !(1..=16).contains(&note.channel) {
                return Err(StateError::Validation(
                    "MIDI note channel must be 1..=16".into(),
                ));
            }
            if note.pitch > 127 {
                return Err(StateError::Validation(format!(
                    "invalid MIDI pitch {}",
                    note.pitch
                )));
            }
            if note.start_beat < 0.0 || !note.start_beat.is_finite() {
                return Err(StateError::Validation(
                    "note start_beat must be >= 0".into(),
                ));
            }
            if !note.humanize_offset_ms.is_finite() {
                return Err(StateError::Validation(
                    "invalid note humanize_offset_ms".into(),
                ));
            }
            if !valid_span(note.start_beat, note.duration_beats) {
                return Err(StateError::Validation(
                    "note duration_beats must be > 0".into(),
                ));
            }
            if !(0.0..=1.0).contains(&note.velocity) || !note.velocity.is_finite() {
                return Err(StateError::Validation(format!(
                    "note velocity {} out of 0..=1",
                    note.velocity
                )));
            }
        }
        for event in &sym.midi_events {
            use humhum_schema::project::MidiChannelMessage;
            let valid_data = match event.message {
                MidiChannelMessage::ControlChange { cc, value } => cc <= 127 && value <= 127,
                MidiChannelMessage::PitchBend { value } => value <= 16_383,
                MidiChannelMessage::PolyPressure { key, value } => key <= 127 && value <= 127,
                MidiChannelMessage::ProgramChange { program } => program <= 127,
                MidiChannelMessage::ChannelPressure { value } => value <= 127,
            };
            if !valid_data
                || !(1..=16).contains(&event.channel)
                || !event.beat.is_finite()
                || event.beat < 0.
            {
                return Err(StateError::Validation(
                    "invalid MIDI event data, channel or beat".into(),
                ));
            }
        }
        for lane in &sym.expression_lanes {
            for pt in &lane.points {
                if !pt.beat.is_finite() || pt.beat < 0.0 || !(0.0..=1.0).contains(&pt.value) {
                    return Err(StateError::Validation(
                        "expression point out of valid range".into(),
                    ));
                }
            }
        }
    }
    Ok(())
}

fn validate_dsp_chain(
    chain: &[DspSlot],
    seen_plugins: &mut HashSet<PluginInstanceId>,
) -> Result<(), StateError> {
    for slot in chain {
        validate_dsp_slot(slot, seen_plugins)?;
    }
    Ok(())
}

fn validate_dsp_slot(
    slot: &DspSlot,
    seen_plugins: &mut HashSet<PluginInstanceId>,
) -> Result<(), StateError> {
    match &slot.kind {
        DspKind::ParametricEq(eq) => {
            for b in &eq.bands {
                if !(20.0..=20_000.0).contains(&b.freq_hz) || !b.freq_hz.is_finite() {
                    return Err(StateError::Validation(format!(
                        "EQ band freq_hz {} out of 20..=20000",
                        b.freq_hz
                    )));
                }
                if !(-24.0..=24.0).contains(&b.gain_db) || !b.gain_db.is_finite() {
                    return Err(StateError::Validation(format!(
                        "EQ band gain_db {} out of -24..=24",
                        b.gain_db
                    )));
                }
                if !(0.1..=20.0).contains(&b.q) || !b.q.is_finite() {
                    return Err(StateError::Validation(format!(
                        "EQ band Q {} out of 0.1..=20",
                        b.q
                    )));
                }
            }
        }
        DspKind::Compressor(c) => {
            if !c.knee_db.is_finite() || c.knee_db < 0. || !c.makeup_db.is_finite() {
                return Err(StateError::Validation(
                    "invalid compressor knee or makeup".into(),
                ));
            }
            if !(-60.0..=0.0).contains(&c.threshold_db) {
                return Err(StateError::Validation(
                    "compressor threshold out of range".into(),
                ));
            }
            if !(1.0..=20.0).contains(&c.ratio) {
                return Err(StateError::Validation(
                    "compressor ratio out of 1..=20".into(),
                ));
            }
            if !(0.1..=500.0).contains(&c.attack_ms) || !(5.0..=2000.0).contains(&c.release_ms) {
                return Err(StateError::Validation(
                    "compressor attack/release out of range".into(),
                ));
            }
        }
        DspKind::Limiter(l) => {
            if !l.release_ms.is_finite() || l.release_ms < 0. {
                return Err(StateError::Validation("invalid limiter release".into()));
            }
            if !(-24.0..=0.0).contains(&l.ceiling_db) {
                return Err(StateError::Validation(
                    "limiter ceiling_db out of -24..=0".into(),
                ));
            }
            if l.lookahead_samples > 2048 {
                return Err(StateError::Validation(
                    "limiter lookahead_samples must be <= 2048".into(),
                ));
            }
        }
        DspKind::Gain(g) => {
            if !(-60.0..=24.0).contains(&g.gain_db) || !(-1.0..=1.0).contains(&g.pan) {
                return Err(StateError::Validation("gain slot out of range".into()));
            }
        }
        DspKind::Reverb(r) => {
            for (name, v) in [
                ("room_size", r.room_size),
                ("damping", r.damping),
                ("wet", r.wet),
                ("dry", r.dry),
                ("width", r.width),
            ] {
                if !(0.0..=1.0).contains(&v) || !v.is_finite() {
                    return Err(StateError::Validation(format!(
                        "reverb {name} {v} out of 0..=1"
                    )));
                }
            }
            if !(0.0..=120.0).contains(&r.pre_delay_ms) || !r.pre_delay_ms.is_finite() {
                return Err(StateError::Validation(format!(
                    "reverb pre_delay_ms {} out of 0..=120",
                    r.pre_delay_ms
                )));
            }
        }
        DspKind::ExternalVst3(cfg) => {
            validate_vst3_config(cfg, seen_plugins)?;
        }
    }
    Ok(())
}
