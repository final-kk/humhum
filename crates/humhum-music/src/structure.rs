use humhum_schema::{
    ChordEvent, Clip, ClipContent, ClipId, ProjectState, SectionMarker, SemanticNote, Track,
    TrackId,
};

pub fn clip(project: &ProjectState, id: ClipId) -> Result<(&Track, &Clip), String> {
    project
        .tracks
        .iter()
        .find_map(|t| t.clips.iter().find(|c| c.id == id).map(|c| (t, c)))
        .ok_or_else(|| format!("Missing clip {id}. Check the relation or detach it."))
}

pub fn notes(clip: &Clip) -> Result<&[SemanticNote], String> {
    match &clip.content {
        ClipContent::Symbolic(s) => Ok(&s.notes),
        _ => Err(format!("Clip {} is audio, not a symbolic phrase", clip.id)),
    }
}

pub fn target(project: &ProjectState, track: TrackId, id: ClipId) -> Result<&Clip, String> {
    let (t, c) = clip(project, id)?;
    if t.id != track {
        return Err(format!("Clip {id} does not belong to track {track}"));
    }
    Ok(c)
}

pub fn chord_at(project: &ProjectState, beat: f64) -> Option<&ChordEvent> {
    project
        .global
        .chord_track
        .iter()
        .find(|c| (c.start_beat..c.start_beat + c.duration_beats).contains(&beat))
}

pub fn sections_at(project: &ProjectState, beat: f64) -> impl Iterator<Item = &SectionMarker> {
    project
        .global
        .sections
        .iter()
        .filter(move |s| (s.start_beat..s.start_beat + s.duration_beats).contains(&beat))
}

pub fn chord_intervals(quality: humhum_schema::ChordQuality) -> &'static [u8] {
    use humhum_schema::ChordQuality;
    match quality {
        ChordQuality::Major => &[0, 4, 7],
        ChordQuality::Minor => &[0, 3, 7],
        ChordQuality::Maj7 => &[0, 4, 7, 11],
        ChordQuality::Min7 => &[0, 3, 7, 10],
        ChordQuality::Dom7 => &[0, 4, 7, 10],
        ChordQuality::Sus2 => &[0, 2, 7],
        ChordQuality::Sus4 => &[0, 5, 7],
        ChordQuality::Dim => &[0, 3, 6],
        ChordQuality::Aug => &[0, 4, 8],
    }
}
