use humhum_audio::OfflineBounceEngine;
use humhum_compiler::{RawMidiKind, compile};
use humhum_edit::creation::arrangements;
use humhum_schema::{
    BeatRange, ChordEvent, ChordEventId, ChordQuality, NativeSynthPreset, ProjectState,
    SoundSource, TempoPoint,
    creation::{ArrangementPart, ArrangementRequest},
};
use humhum_state::ProjectStore;
use std::fmt::Write;

#[test]
fn factory_arrangement_reaches_the_offline_mixer() {
    let mut project = ProjectState::new("Band");
    project.global.sample_rate = 48000;
    project.global.tempo_map = vec![TempoPoint {
        beat: 0.,
        bpm: 120.,
    }];
    project.master.dsp_chain.clear();
    use ChordQuality::*;
    for (bar, (root, quality)) in [(2, Min7), (7, Dom7), (0, Maj7), (5, Maj7)]
        .into_iter()
        .enumerate()
    {
        project.global.chord_track.push(ChordEvent {
            id: ChordEventId::new(),
            start_beat: 4. * bar as f64,
            duration_beats: 4.,
            root_pitch_class: root,
            quality,
            bass_pitch_class: None,
            label: String::new(),
        });
    }
    let req = ArrangementRequest {
        range: BeatRange {
            start_beat: 0.,
            end_beat: 16.,
        },
        parts: vec![
            ArrangementPart::Piano,
            ArrangementPart::Bass,
            ArrangementPart::Drums,
        ],
        seed: 593,
    };
    let mut choices = arrangements(&project, &req).unwrap();
    let mut store = ProjectStore::new(project);
    store.apply_command(choices.remove(1).command).unwrap();
    let state = store.current_state();
    let plan = compile(&state, 1, &Default::default()).unwrap();
    let mut events = String::new();
    for (lane, preset) in [
        NativeSynthPreset::AcousticPiano,
        NativeSynthPreset::UprightBass,
        NativeSynthPreset::DrumKit,
    ]
    .into_iter()
    .enumerate()
    {
        let track = state
            .tracks
            .iter()
            .find(|t| matches!(&t.source,SoundSource::NativeSynth(cfg) if cfg.preset==preset))
            .unwrap();
        let schedule = plan
            .track_schedules
            .iter()
            .find(|s| s.track_id == track.id)
            .unwrap();
        let mut count = 0;
        for e in &schedule.events {
            let (key, velocity) = match e.kind {
                RawMidiKind::NoteOn { pitch, velocity } => {
                    count += 1;
                    (pitch, velocity)
                }
                RawMidiKind::NoteOff { pitch } => (pitch, 0.),
                _ => continue,
            };
            writeln!(events, "{} {lane} {key} {velocity}", e.sample_offset).unwrap();
        }
        assert!(count >= 8);
    }
    let temp = tempfile::tempdir().unwrap();
    let dir = std::env::var_os("HUMHUM_BAND_OUTPUT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| temp.path().to_owned());
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("arrangement.wav");
    OfflineBounceEngine::render_excerpt(
        &plan,
        BeatRange {
            start_beat: 0.,
            end_beat: 18.,
        },
        &file,
        None,
    )
    .unwrap();
    let wave = humhum_audio::assets::load_audio_stereo(&file, None).unwrap();
    for samples in [&wave.left, &wave.right] {
        assert!(samples.iter().any(|x| x.abs() > 0.05));
        assert!(samples.iter().all(|x| x.is_finite() && x.abs() < 1.));
    }
    std::fs::write(dir.join("arrangement.txt"), events).unwrap();
}
