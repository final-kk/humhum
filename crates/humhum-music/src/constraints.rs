use humhum_schema::{
    Articulation, ClipContent, CrossTrackConstraint, NoteId, ProjectState, SemanticNote, Track,
    TrackId,
};
use std::collections::HashMap;

/// Resolved symbolic notes per track after applying deterministic cross-track constraints.
pub fn resolve_track_notes(state: &ProjectState) -> HashMap<TrackId, Vec<(f64, SemanticNote)>> {
    let mut map: HashMap<TrackId, Vec<(f64, SemanticNote)>> =
        HashMap::with_capacity(state.tracks.len());

    for track in &state.tracks {
        let mut notes = Vec::new();
        for clip in &track.clips {
            if !clip.muted
                && let ClipContent::Symbolic(sym) = &clip.content
            {
                for note in &sym.notes {
                    if note.start_beat >= clip.duration_beats {
                        continue;
                    }
                    let abs_start = clip.start_beat + note.start_beat;
                    let mut abs_note = note.clone();
                    abs_note.start_beat = abs_start;
                    abs_note.duration_beats = abs_note
                        .duration_beats
                        .min(clip.duration_beats - note.start_beat);
                    notes.push((clip.duration_beats, abs_note));
                }
            }
        }
        notes.sort_by(|a, b| {
            a.1.start_beat
                .total_cmp(&b.1.start_beat)
                .then_with(|| a.1.pitch.cmp(&b.1.pitch))
        });
        map.insert(track.id, notes);
    }

    for constraint in &state.constraints {
        match constraint {
            CrossTrackConstraint::BassFollowChordRoot {
                track_id,
                octave,
                rhythm_step_beats,
                ..
            } => {
                apply_bass_follow_chord_root(
                    state,
                    *track_id,
                    *octave,
                    *rhythm_step_beats,
                    &mut map,
                );
            }
            CrossTrackConstraint::RegisterAvoidance {
                target_track_id,
                reference_track_id,
                min_semitone_gap,
                ..
            } => {
                apply_register_avoidance(
                    *target_track_id,
                    *reference_track_id,
                    *min_semitone_gap,
                    &mut map,
                );
            }
        }
    }

    map
}

fn find_chord_root_at(state: &ProjectState, beat: f64) -> Option<u8> {
    crate::structure::chord_at(state, beat)
        .map(|c| c.bass_pitch_class.unwrap_or(c.root_pitch_class))
}

fn apply_bass_follow_chord_root(
    state: &ProjectState,
    track_id: TrackId,
    octave: i8,
    rhythm_step_beats: f64,
    map: &mut HashMap<TrackId, Vec<(f64, SemanticNote)>>,
) {
    if state.global.chord_track.is_empty() {
        return;
    }
    let Some(track) = state.tracks.iter().find(|t| t.id == track_id) else {
        return;
    };
    let base_midi = ((i16::from(octave) + 1) * 12).clamp(12, 72);

    let entry = map.entry(track_id).or_default();
    if entry.is_empty() {
        if track.clips.iter().any(|clip| matches!(&clip.content, ClipContent::Symbolic(content) if !content.notes.is_empty())) {
            return;
        }
        // Generate rhythmic bass root pattern if the track has no authored notes yet.
        let step = rhythm_step_beats.max(0.25);
        for chord in &state.global.chord_track {
            let root_pc = i16::from(chord.bass_pitch_class.unwrap_or(chord.root_pitch_class));
            let pitch = (base_midi + root_pc).clamp(0, 127) as u8;
            // Moving or reharmonizing the same chord preserves each generated onset.
            let origin = uuid::Uuid::new_v5(&track_id.as_uuid(), chord.id.as_uuid().as_bytes());
            let mut index = 0_u64;
            let mut b = chord.start_beat;
            let end = chord.start_beat + chord.duration_beats;
            while b + 1e-6 < end {
                let dur = (step * 0.85).min(end - b);
                entry.push((
                    chord.duration_beats,
                    SemanticNote {
                        channel: 1,
                        id: NoteId::from_uuid(uuid::Uuid::new_v5(&origin, &index.to_le_bytes())),
                        pitch,
                        start_beat: b,
                        duration_beats: dur,
                        velocity: 0.84,
                        articulation: Articulation::Normal,
                        humanize_offset_ms: 0.0,
                        performance: None,
                    },
                ));
                index += 1;
                let next = b + step;
                if next <= b {
                    break;
                }
                b = next;
            }
        }
    } else {
        // Snap existing bass notes' pitch classes to the chord root while preserving octave jumps.
        let clip_hint = first_symbolic_clip_duration(track).unwrap_or(16.0);
        for (dur_hint, note) in entry.iter_mut() {
            if *dur_hint <= 0.0 {
                *dur_hint = clip_hint;
            }
            if let Some(pc) = find_chord_root_at(state, note.start_beat) {
                let target_base = (base_midi + i16::from(pc)).clamp(0, 127);
                let orig_oct_offset = ((i16::from(note.pitch) - base_midi) / 12).clamp(0, 2);
                note.pitch = (target_base + orig_oct_offset * 12).clamp(0, 127) as u8;
            }
        }
    }
}

fn first_symbolic_clip_duration(track: &Track) -> Option<f64> {
    track
        .clips
        .iter()
        .find(|c| matches!(c.content, ClipContent::Symbolic(_)))
        .map(|c| c.duration_beats)
}

fn apply_register_avoidance(
    target_track_id: TrackId,
    reference_track_id: TrackId,
    min_semitone_gap: u8,
    map: &mut HashMap<TrackId, Vec<(f64, SemanticNote)>>,
) {
    let ref_intervals: Vec<(f64, f64, i16)> = match map.get(&reference_track_id) {
        Some(list) => list
            .iter()
            .map(|(_, n)| {
                (
                    n.start_beat,
                    n.start_beat + n.duration_beats,
                    i16::from(n.pitch),
                )
            })
            .collect(),
        None => return,
    };
    if ref_intervals.is_empty() {
        return;
    }
    let gap = i16::from(min_semitone_gap);

    if let Some(target_notes) = map.get_mut(&target_track_id) {
        for (_, note) in target_notes.iter_mut() {
            let n_start = note.start_beat;
            let n_end = n_start + note.duration_beats;
            let overlapping: Vec<i16> = ref_intervals
                .iter()
                .filter(|&&(rs, re, _)| rs < n_end && n_start < re)
                .map(|&(_, _, rp)| rp)
                .collect();
            if overlapping.is_empty() {
                continue;
            }
            let orig = i16::from(note.pitch);
            let min_dist = |cand: i16| -> i16 {
                overlapping
                    .iter()
                    .map(|&rp| (cand - rp).abs())
                    .min()
                    .unwrap_or(127)
            };
            if min_dist(orig) >= gap {
                continue;
            }
            // Choose the smallest octave shift within comfortable MIDI register 24..=108.
            let mut best_pitch = orig;
            let mut best_dist = min_dist(orig);
            for oct_shift in [-12_i16, 12, -24, 24, -36, 36] {
                let cand = orig + oct_shift;
                if !(24..=108).contains(&cand) {
                    continue;
                }
                let d = min_dist(cand);
                if d >= gap {
                    best_pitch = cand;
                    break;
                }
                if d > best_dist {
                    best_dist = d;
                    best_pitch = cand;
                }
            }
            note.pitch = best_pitch.clamp(0, 127) as u8;
        }
    }
}
