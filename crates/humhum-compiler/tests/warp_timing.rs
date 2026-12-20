use humhum_compiler::compile;
use humhum_schema::{
    creation::{AudioWarp, WarpAnchor},
    *,
};
use humhum_state::ProjectStore;
use std::collections::HashMap;

#[test]
fn warp_compiles_source_frames_at_every_anchor_and_tempo_boundary() {
    let mut state = ProjectState::new("warp timing");
    state.global.tempo_map = vec![
        TempoPoint {
            beat: 0.,
            bpm: 120.,
        },
        TempoPoint { beat: 2., bpm: 60. },
    ];
    let mut store = ProjectStore::new(state);
    let id = TrackId::new();
    let clip = Clip {
        id: ClipId::new(),
        name: "pulse".into(),
        start_beat: 0.,
        duration_beats: 4.,
        muted: false,
        content: ClipContent::Audio(AudioClip {
            generation: None,
            file_path: "source.wav".into(),
            trim_start_sec: 0.,
            gain_db: 0.,
            fade_in_ms: 0.,
            fade_out_ms: 0.,
            source_window: None,
            warp: Some(AudioWarp {
                source_rate: 48000,
                semitones: 2.,
                offset_beats: 0.,
                anchors: vec![
                    WarpAnchor {
                        frame: 24000,
                        beat: 0.,
                    },
                    WarpAnchor {
                        frame: 120000,
                        beat: 4.,
                    },
                ],
            }),
        }),
    };
    let clip_id = clip.id;
    store
        .apply_command(Command::Batch {
            commands: vec![
                Command::AddTrack {
                    track_id: id,
                    name: "audio".into(),
                    color: None,
                    kind: TrackKind::Audio,
                    source: SoundSource::AudioPlayer,
                    profile_id: None,
                },
                Command::AddClip { track_id: id, clip },
            ],
        })
        .unwrap();
    let get = |store: &ProjectStore| {
        compile(&store.current_state(), 0, &HashMap::new())
            .unwrap()
            .audio_clips
    };
    let original = get(&store);
    let warp = original[0].warp.as_ref().unwrap();
    assert_eq!(
        warp.points,
        vec![(24000, 0), (72000, 48000), (120000, 144000)]
    );
    store
        .apply_command(Command::SplitClip {
            track_id: id,
            clip_id,
            split_beat: 2.,
            right_clip_id: ClipId::new(),
        })
        .unwrap();
    let cuts = get(&store);
    assert_eq!(cuts[0].asset_key(), cuts[1].asset_key());
    assert_eq!(cuts[1].trim_start_samples, 48000);
}
