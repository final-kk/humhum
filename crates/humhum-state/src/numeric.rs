//! Only authored fields cross this boundary. Never sweep a snapshot: imported
//! coordinates and unmodified siblings in replacement records are authoritative.
use humhum_schema::{
    composition::{Link, Operation},
    edits::MidiEventEdit,
    numeric::{self, Domain, Domain::*},
    vocal::*,
    *,
};
use std::collections::HashMap;

pub(crate) fn vocal_domain(k: VocalParameter) -> Domain {
    match k {
        VocalParameter::PitchCents => Cents,
        VocalParameter::PitchExpression | VocalParameter::SpeakerMix => Unit,
        VocalParameter::FormantSemitones | VocalParameter::PronunciationSpeed => Continuous,
        _ => Decibels,
    }
}
type Check = Result<(), String>;

#[derive(Default)]
pub(crate) struct Changes(pub numeric::Normalization);

impl Changes {
    fn scalar(&mut self, v: &mut f64, d: Domain) -> Check {
        let y = d.normalize(*v)?;
        if y.to_bits() != v.to_bits() {
            if numeric::neighboring(*v, y) {
                self.0.repaired += 1;
            } else {
                self.0.truncated += 1;
            }
            if d == Bpm && self.0.tempo.is_none() {
                self.0.tempo = Some((*v, y));
            }
            *v = y;
        }
        Ok(())
    }
    fn control(&mut self, v: &mut f32, d: Domain) -> Check {
        *v = self.0.control(*v, d.f32(*v)?);
        Ok(())
    }
    fn span(&mut self, start: &mut f64, len: &mut f64, prev: Option<(f64, f64)>) -> Check {
        if prev.is_none_or(|p| p.0 != *start) {
            self.scalar(start, Beat)?;
        }
        if prev.is_none_or(|p| p.1 != *len) {
            self.scalar(len, Duration)?;
        }
        if !(*start + *len).is_finite() || *start + *len <= *start {
            return Err("unrepresentable beat span".into());
        }
        Ok(())
    }
    fn notes(&mut self, ns: &mut [SemanticNote], prior: Option<&SymbolicClip>) -> Check {
        let old = note_index(prior);
        for n in ns {
            let p = old.get(&n.id);
            self.span(
                &mut n.start_beat,
                &mut n.duration_beats,
                p.map(|n| (n.start_beat, n.duration_beats)),
            )?;
            if p.is_none_or(|p| p.velocity != n.velocity) {
                self.control(&mut n.velocity, Velocity)?;
            }
            if p.is_none_or(|p| p.humanize_offset_ms != n.humanize_offset_ms) {
                self.control(&mut n.humanize_offset_ms, Milliseconds)?;
            }
        }
        Ok(())
    }
    fn expression(&mut self, lane: &mut ExpressionLane, old: Option<&SymbolicClip>) -> Check {
        let prior = old.and_then(|c| c.expression_lanes.iter().find(|p| p.kind == lane.kind));
        let by_beat: HashMap<_, _> = prior
            .into_iter()
            .flat_map(|l| &l.points)
            .map(|p| (p.beat.to_bits(), p.value))
            .collect();
        let mut seen = std::collections::HashSet::new();
        for pt in &mut lane.points {
            let p = by_beat.get(&pt.beat.to_bits());
            if p.is_none() {
                self.scalar(&mut pt.beat, Beat)?;
            }
            if p != Some(&pt.value) {
                self.control(&mut pt.value, Unit)?;
            }
            if !seen.insert(pt.beat.to_bits()) {
                return Err("expression points coincide after normalization".into());
            }
        }
        Ok(())
    }
    fn drum(&mut self, recipe: &mut creation::DrumRecipe) -> Check {
        let s = &mut recipe.settings;
        for v in [&mut s.swing, &mut s.density, &mut s.intensity] {
            self.control(v, Unit)?;
        }
        for r in &mut recipe.locked_ranges {
            *r = numeric::range(*r)?;
        }
        Ok(())
    }
    fn phonemes(&mut self, ps: &mut [VocalPhoneme]) -> Check {
        for p in ps {
            if let Some(x) = &mut p.start_ms {
                self.scalar(x, Milliseconds)?;
            }
        }
        Ok(())
    }
    fn curve(&mut self, k: VocalParameter, ps: &mut [VocalPoint]) -> Check {
        let d = vocal_domain(k);
        for p in ps {
            self.scalar(&mut p.beat, Beat)?;
            self.control(&mut p.value, d)?;
        }
        Ok(())
    }
    fn region(&mut self, r: &mut VocalRegion) -> Check {
        self.scalar(&mut r.start_beat, Beat)?;
        self.scalar(&mut r.end_beat, Beat)?;
        if let Some(trim) = &mut r.fade_trim_beats {
            for b in trim {
                self.scalar(b, Beat)?;
                if *b < 0. {
                    return Err("negative vocal fade trim".into());
                }
            }
        }
        self.curve(r.parameter, &mut r.points)?;
        if r.start_beat < 0.
            || r.end_beat <= r.start_beat
            || r.fade_ms > 5000
            || (r.mode != CurveMode::Auto && r.points.is_empty())
            || r.points.len() > 8192
            || r.points.windows(2).any(|p| p[0].beat >= p[1].beat)
            || r.points.iter().any(|p| {
                p.beat < r.start_beat
                    || p.beat > r.end_beat
                    || !crate::vocal::valid_value(r.parameter, r.mode, p.value)
            })
        {
            return Err("invalid vocal region or points".into());
        }
        Ok(())
    }
    fn vibrato(&mut self, v: &mut VocalVibrato) -> Check {
        v.rate_hz = self
            .0
            .control(v.rate_hz, Hertz.in_range(v.rate_hz, 0.1, 20.)?);
        v.delay_ms = self
            .0
            .control(v.delay_ms, Milliseconds.in_range(v.delay_ms, 0., 10000.)?);
        v.depth_cents = self
            .0
            .control(v.depth_cents, Cents.in_range(v.depth_cents, 0., 400.)?);
        Ok(())
    }
    fn score(&mut self, s: &mut SubmitVocalScore) -> Check {
        match &mut s.destination {
            VocalDestination::NewClip {
                start_beat,
                duration_beats,
                ..
            }
            | VocalDestination::NewTrack {
                start_beat,
                duration_beats,
                ..
            } => self.span(start_beat, duration_beats, None)?,
            VocalDestination::ReplaceClip { .. } => (),
        }
        for n in &mut s.notes {
            self.span(&mut n.start_beat, &mut n.duration_beats, None)?;
            self.control(&mut n.velocity, Velocity)?;
            if let Some(v) = &mut n.vibrato {
                self.vibrato(v)?;
            }
        }
        for (k, ps) in &mut s.curves {
            self.curve(*k, ps)?;
        }
        if let VocalLyricsInput::Syllables { syllables } = &mut s.lyrics {
            for s in syllables {
                self.phonemes(&mut s.phonemes)?;
            }
        }
        Ok(())
    }

    pub(crate) fn command(&mut self, state: &ProjectState, cmd: &mut Command) -> Check {
        use Command::*;
        let track = |id: TrackId| state.tracks.iter().find(|t| t.id == id);
        let clip =
            |t: TrackId, c: ClipId| track(t).and_then(|t| t.clips.iter().find(|p| p.id == c));
        let symbolic = |t, c| {
            clip(t, c).and_then(|c| {
                if let ClipContent::Symbolic(s) = &c.content {
                    Some(s)
                } else {
                    None
                }
            })
        };
        match cmd {
            SetTempo { tempo_map } => {
                let old = &state.global.tempo_map;
                for p in tempo_map.iter_mut() {
                    let prev = old
                        .binary_search_by(|v| v.beat.total_cmp(&p.beat))
                        .ok()
                        .map(|i| &old[i]);
                    if prev.is_none() {
                        self.scalar(&mut p.beat, Beat)?;
                    }
                    if prev.is_none_or(|o| !numeric::neighboring(o.bpm, p.bpm)) {
                        self.scalar(&mut p.bpm, Bpm)?;
                    } else if let Some(o) = prev {
                        p.bpm = o.bpm;
                    }
                }
                check_map(tempo_map.iter().map(|p| p.beat), "tempo_map")?;
            }
            SetTimeSignature { time_signatures } => {
                for p in time_signatures.iter_mut() {
                    if !state
                        .global
                        .time_signatures
                        .iter()
                        .any(|o| o.beat == p.beat)
                    {
                        self.scalar(&mut p.beat, Beat)?;
                    }
                }
                check_map(time_signatures.iter().map(|p| p.beat), "time_signatures")?;
            }
            SetLoopRegion { loop_region } => {
                if let Some(r) = loop_region {
                    let p = state.global.loop_region;
                    if p.is_none_or(|o| o.start_beat != r.start_beat) {
                        self.scalar(&mut r.start_beat, Beat)?;
                    }
                    if p.is_none_or(|o| o.end_beat != r.end_beat) {
                        self.scalar(&mut r.end_beat, Beat)?;
                    }
                    if r.end_beat <= r.start_beat {
                        return Err("invalid loop_region range".into());
                    }
                }
            }
            SetProjectEnd { project_end_beat } => {
                if let Some(x) = project_end_beat
                    && Some(*x) != state.global.project_end_beat
                {
                    self.scalar(x, Duration)?;
                }
            }
            UpsertChord { chord: c } => {
                let old = state.global.chord_track.iter().find(|o| o.id == c.id);
                self.span(
                    &mut c.start_beat,
                    &mut c.duration_beats,
                    old.map(|o| (o.start_beat, o.duration_beats)),
                )?;
            }
            UpsertSection { section: s } => {
                let old = state.global.sections.iter().find(|o| o.id == s.id);
                self.span(
                    &mut s.start_beat,
                    &mut s.duration_beats,
                    old.map(|o| (o.start_beat, o.duration_beats)),
                )?;
            }
            UpsertConstraint {
                constraint:
                    CrossTrackConstraint::BassFollowChordRoot {
                        rhythm_step_beats, ..
                    },
            } => {
                self.scalar(rhythm_step_beats, Duration)?;
            }
            AddTrack {
                source, track_id, ..
            }
            | SetTrackSource { source, track_id } => {
                if let SoundSource::NativeSynth(p) = source {
                    let old = track(*track_id).and_then(|t| {
                        if let SoundSource::NativeSynth(p) = &t.source {
                            Some(p)
                        } else {
                            None
                        }
                    });
                    numeric::synth(&mut self.0, p, old)?;
                }
            }
            UpdateTrackMixer { track_id, mixer } => {
                let old = track(*track_id).map(|t| &t.mixer);
                if old.is_none_or(|p| p.volume_db != mixer.volume_db) {
                    self.control(&mut mixer.volume_db, Decibels)?;
                    numeric::volume(mixer.volume_db)?;
                }
                if old.is_none_or(|p| p.pan != mixer.pan) {
                    self.control(&mut mixer.pan, Pan)?;
                }
            }
            UpdateMasterBus {
                volume_db,
                dsp_chain,
            } => {
                if let Some(v) = volume_db
                    && *v != state.master.volume_db
                {
                    self.control(v, Decibels)?;
                    numeric::volume(*v)?;
                }
                if let Some(slots) = dsp_chain {
                    for s in slots {
                        slot(&mut self.0, s, &state.master.dsp_chain)?;
                    }
                }
            }
            InsertDspSlot {
                slot: s, track_id, ..
            }
            | UpdateDspSlot { slot: s, track_id } => slot(
                &mut self.0,
                s,
                track(*track_id).map_or(&[], |t| &t.dsp_chain),
            )?,
            SetTrackSends { track_id, sends } => {
                for s in sends {
                    if !track(*track_id).is_some_and(|t| {
                        t.sends
                            .iter()
                            .any(|old| old.target_bus == s.target_bus && old.gain_db == s.gain_db)
                    }) {
                        s.gain_db = self.0.control(s.gain_db, numeric::volume(s.gain_db)?);
                    }
                }
            }
            EditAudioRoute(a) => match &mut a.route {
                routing::AudioRoute::Sidechain { gain_db, .. }
                | routing::AudioRoute::Cue { gain_db, .. } => {
                    *gain_db = self
                        .0
                        .control(*gain_db, Decibels.in_range(*gain_db, -90., 12.)?)
                }
                routing::AudioRoute::PluginOutput { .. } => (),
            },
            SetAutomationLane { lane } => {
                let prior = state
                    .automation
                    .iter()
                    .find(|l| l.track_id == lane.track_id && l.target == lane.target);
                let mut last = -1.;
                for p in &mut lane.points {
                    let old = prior.and_then(|l| {
                        l.points
                            .binary_search_by(|o| o.beat.total_cmp(&p.beat))
                            .ok()
                            .map(|i| &l.points[i])
                    });
                    if old.is_none() {
                        self.scalar(&mut p.beat, Beat)?;
                    }
                    if old.is_none_or(|o| o.value != p.value) {
                        p.value = self
                            .0
                            .control(p.value, numeric::automation(lane.target, p.value)?);
                    }
                    if p.beat <= last {
                        return Err("invalid automation point order after normalization".into());
                    }
                    last = p.beat;
                }
            }
            AddClip { clip: c, .. } => {
                self.span(&mut c.start_beat, &mut c.duration_beats, None)?;
                match &mut c.content {
                    ClipContent::Symbolic(s) => {
                        self.notes(&mut s.notes, None)?;
                        for e in &mut s.midi_events {
                            self.scalar(&mut e.beat, Beat)?;
                        }
                        for l in &mut s.expression_lanes {
                            self.expression(l, None)?;
                        }
                        if let Some(r) = &mut s.drummer {
                            self.drum(r)?;
                        }
                        if let Some(v) = &mut s.vocal {
                            for r in &mut v.tuning.regions { self.region(r)?; }
                            for (k, ps) in &mut v.curves {
                                self.curve(*k, ps)?;
                            }
                            for s in &mut v.syllables {
                                self.phonemes(&mut s.phonemes)?;
                            }
                            for v in v.vibrato.values_mut() {
                                self.vibrato(v)?;
                            }
                        }
                    }
                    ClipContent::Audio(a) => {
                        if let Some(w) = &mut a.warp {
                            w.semitones = self
                                .0
                                .control(w.semitones, Continuous.in_range(w.semitones, -48., 48.)?);
                        }
                        a.gain_db = self.0.control(a.gain_db, numeric::volume(a.gain_db)?);
                        for x in [&mut a.fade_in_ms, &mut a.fade_out_ms] {
                            *x = self.0.control(*x, Milliseconds.in_range(*x, 0., f32::MAX)?);
                        }
                    }
                }
            }
            MoveResizeClip {
                track_id,
                clip_id,
                start_beat,
                duration_beats,
            } => self.span(
                start_beat,
                duration_beats,
                clip(*track_id, *clip_id).map(|c| (c.start_beat, c.duration_beats)),
            )?,
            TransferClip { start_beat, .. } => self.scalar(start_beat, Beat)?,
            SplitClip { split_beat, .. } => self.scalar(split_beat, Beat)?,
            InsertNotes {
                track_id,
                clip_id,
                notes,
            }
            | UpsertNotes {
                track_id,
                clip_id,
                notes,
            }
            | ReplaceNotes {
                track_id,
                clip_id,
                notes,
            } => self.notes(notes, symbolic(*track_id, *clip_id))?,
            PatchNotes {
                patches,
                track_id,
                clip_id,
            } => {
                let old = note_index(symbolic(*track_id, *clip_id));
                for p in patches {
                    let n = old.get(&p.note_id);
                    if let Some(x) = &mut p.start_beat
                        && n.is_none_or(|o| o.start_beat != *x)
                    {
                        self.scalar(x, Beat)?;
                    }
                    if let Some(x) = &mut p.duration_beats
                        && n.is_none_or(|o| o.duration_beats != *x)
                    {
                        self.scalar(x, Duration)?;
                    }
                    if let Some(x) = &mut p.velocity
                        && n.is_none_or(|o| o.velocity != *x)
                    {
                        self.control(x, Velocity)?;
                    }
                }
            }
            SetExpressionLane {
                lane,
                track_id,
                clip_id,
            } => self.expression(lane, symbolic(*track_id, *clip_id))?,
            EditMidiEvents(e) => {
                let old = symbolic(e.track_id, e.clip_id);
                if let MidiEventEdit::ReplaceRange { range, .. } = &mut e.edit {
                    *range = numeric::range(*range)?;
                }
                match &mut e.edit {
                    MidiEventEdit::ReplaceCc { range, points, .. } => {
                        if let Some(r) = range {
                            *r = numeric::range(*r)?;
                        }
                        for (t, _) in points {
                            self.scalar(t, Beat)?;
                        }
                    }
                    MidiEventEdit::ReplaceRange { events, .. }
                    | MidiEventEdit::ReplaceAll { events } => {
                        let kept = old
                            .into_iter()
                            .flat_map(|s| &s.midi_events)
                            .map(|m| m.beat.to_bits())
                            .collect::<std::collections::HashSet<_>>();
                        for e in events {
                            if !kept.contains(&e.beat.to_bits()) {
                                self.scalar(&mut e.beat, Beat)?;
                            }
                        }
                    }
                }
            }
            SetDrumRecipe { recipe, .. } => self.drum(recipe)?,
            EditAudioEvent(e) => {
                let c = &mut e.changes;
                for t in [&mut c.left_beat, &mut c.right_beat].into_iter().flatten() {
                    self.scalar(t, Beat)?;
                }
                if let Some(x) = &mut c.source_start_sec {
                    self.scalar(x, Seconds)?;
                }
                if let Some(x) = &mut c.gain_db {
                    *x = self.0.control(*x, numeric::volume(*x)?);
                }
                for x in [&mut c.fade_in_ms, &mut c.fade_out_ms]
                    .into_iter()
                    .flatten()
                {
                    *x = self.0.control(*x, Milliseconds.in_range(*x, 0., f32::MAX)?);
                }
            }
            EditTimelineRange { edit, .. } => {
                edit.range = numeric::range(edit.range)?;
                if let media::RangeAction::CopyTo { destination_beat }
                | media::RangeAction::MoveTo { destination_beat } = &mut edit.operation
                {
                    self.scalar(destination_beat, Beat)?;
                }
            }
            SetAudioWarp {
                track_id,
                clip_id,
                warp,
                duration_beats,
            } => {
                // A duration linked to a source anchor (or restored from
                // frames on unwarp) must not drift away from the source.
                let source_duration = warp.as_ref().and_then(|w| w.anchors.last().map(|a| a.beat));
                let prior = clip(*track_id, *clip_id);
                let unwarp = warp.is_none()
                    && prior.is_some_and(
                        |c| matches!(&c.content,ClipContent::Audio(a) if a.warp.is_some()),
                    );
                if let Some(len) = duration_beats
                    && !unwarp
                    && source_duration != Some(*len)
                    && prior.is_none_or(|c| c.duration_beats != *len)
                {
                    self.scalar(len, Duration)?;
                }
                if let Some(w) = warp {
                    w.semitones = self
                        .0
                        .control(w.semitones, Continuous.in_range(w.semitones, -48., 48.)?);
                }
            }
            EditTakeComp { edit, .. } => {
                // Preserve existing splice points and take boundaries, which
                // can represent a particular sample, even when changing take.
                let mut edges = std::collections::HashSet::new();
                if let Some(group) = state.take_groups.iter().find(|g| g.id == edit.group_id) {
                    for take in &group.takes {
                        edges.insert(take.start_beat.to_bits());
                        edges.insert((take.start_beat + take.duration_beats).to_bits());
                    }
                    for seg in &group.comp {
                        edges.insert(seg.selection.range.start_beat.to_bits());
                        edges.insert(seg.selection.range.end_beat.to_bits());
                    }
                }
                let items = match &mut edit.edit {
                    takes::CompEdit::Select { selection } => std::slice::from_mut(selection),
                    takes::CompEdit::ReplaceAll { selections } => selections.as_mut_slice(),
                };
                for s in items {
                    for t in [&mut s.range.start_beat, &mut s.range.end_beat] {
                        if !edges.contains(&t.to_bits()) {
                            self.scalar(t, Beat)?;
                        }
                    }
                    if s.range.end_beat <= s.range.start_beat {
                        return Err("take selection must have positive length".into());
                    }
                    s.crossfade_ms = self.0.control(
                        s.crossfade_ms,
                        Milliseconds.in_range(s.crossfade_ms, 0., f32::MAX)?,
                    );
                }
            }
            SubmitVocalScore(s) => self.score(s)?,
            ApplyVocalEdits(v) => {
                for e in &mut v.edits {
                    match e {
                        VocalEdit::SetSyllable { syllable } => {
                            self.phonemes(&mut syllable.phonemes)?
                        }
                        VocalEdit::SetCurve { parameter, points } => {
                            self.curve(*parameter, points)?
                        }
                        VocalEdit::SetVibrato { value, .. } => {
                            if let Some(v) = value {
                                self.vibrato(v)?;
                            }
                        }
                        VocalEdit::Paint{region}=>self.region(region)?,
                        VocalEdit::SetSetup{..}|VocalEdit::SetBreath{..}|VocalEdit::SetTake{..}|VocalEdit::DeleteSyllable { .. } => (),
                    }
                }
            }
            EditComposition(e) => match &mut e.operation {
                Operation::Transform { shift_beats, .. } => self.scalar(shift_beats, Offset)?,
                Operation::Bind { links } => {
                    for l in links {
                        if let Link::Section { offset_beats, .. } = l {
                            self.scalar(offset_beats, Offset)?;
                        }
                    }
                }
                _ => (),
            },
            RealizeProgram(r) => self.notes(&mut r.notes, symbolic(r.track_id, r.clip_id))?,
            // Batch children are normalized against their own pre-step snapshot.
            Batch { .. }
            | ImportMidiTempo { .. }
            | AddRecordedTakes { .. }
            | StartComposition { .. }
            | InsertBars(_)
            | CrossfadeEvents(_)
            | RelinkAudioMedia(_)
            | SetProjectMeta { .. }
            | SetKeySignature { .. }
            | DeleteSection { .. }
            | DeleteChord { .. }
            | UpdateTrackMeta { .. }
            | DuplicateTracks { .. }
            | AssignTrackColors { .. }
            | SetTrackInput(_)
            | SetTrackProfile { .. }
            | DeleteTrack { .. }
            | RemoveDspSlot { .. }
            | ReorderDspChain { .. }
            | RenameClip { .. }
            | SetClipMuted { .. }
            | DeleteClip { .. }
            | DeleteNotes { .. }
            | UpsertConstraint {
                constraint: CrossTrackConstraint::RegisterAvoidance { .. },
            }
            | DeleteConstraint { .. }
            | SetFrozenOutputs { .. }
            | UpdateVst3StateBlob { .. } => (),
        }
        Ok(())
    }
}
fn slot(report: &mut numeric::Normalization, s: &mut DspSlot, old: &[DspSlot]) -> Check {
    numeric::dsp(
        report,
        &mut s.kind,
        old.iter().find(|p| p.id == s.id).map(|p| &p.kind),
    )
}
fn note_index(c: Option<&SymbolicClip>) -> HashMap<NoteId, &SemanticNote> {
    c.into_iter()
        .flat_map(|c| &c.notes)
        .map(|n| (n.id, n))
        .collect()
}
fn check_map(mut beats: impl Iterator<Item = f64>, key: &str) -> Check {
    let mut last = 0.;
    if beats.next() != Some(0.) {
        return Err(format!("{key} must start at beat 0"));
    }
    for t in beats {
        if t <= last {
            return Err(format!(
                "{key} must remain strictly ascending after normalization"
            ));
        }
        last = t;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authored_take_boundary_changes_without_moving_the_source_edge() {
        let mut state = crate::create_demo_project();
        let t = &state.tracks[0];
        let mut take = t.clips[0].clone();
        take.start_beat = 1. / 7.;
        let group_id = ClipId::new();
        let mut cmd = Command::EditTakeComp {
            operation_id: ClipId::new(),
            edit: takes::EditTakeComp {
                group_id,
                edit: takes::CompEdit::Select {
                    selection: takes::TakeSelection {
                        take_id: take.id,
                        range: BeatRange {
                            start_beat: take.start_beat,
                            end_beat: 1.33333333399,
                        },
                        crossfade_ms: 8.1239,
                    },
                },
            },
        };
        state.take_groups.push(takes::TakeGroup {
            id: group_id,
            track_id: t.id,
            takes: vec![take],
            comp: vec![],
        });
        Changes::default().command(&state, &mut cmd).unwrap();
        let Command::EditTakeComp { edit, .. } = cmd else {
            panic!()
        };
        let takes::CompEdit::Select { selection } = edit.edit else {
            panic!()
        };
        assert_eq!(selection.range.start_beat, 1. / 7.);
        assert_eq!(selection.range.end_beat, 1.333333333);
        assert_eq!(selection.crossfade_ms, 8.123);
    }
}
