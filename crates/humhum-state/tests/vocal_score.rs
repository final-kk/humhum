use humhum_schema::{ClipContent, ClipId, Command, TrackId, vocal::vocal_note_id};
use humhum_state::ProjectStore;
use serde_json::json;

#[test]
fn submitting_and_editing_a_vocal_score_share_clip_state() {
    let mut store = ProjectStore::with_demo();
    let track_id = TrackId::new();
    let clip_id = ClipId::new();
    let submit = json!({
        "type": "submit_vocal_score",
        "destination": {
            "type": "new_track", "track_id": track_id, "track_name": "歌手",
            "voice": {"backend":"diffsinger","voice_id":"test","language":"zh"},
            "clip_id":clip_id, "clip_name":"歌声", "start_beat":2, "duration_beats":4
        },
        "notes": [
            {"note_key":"a","pitch":60,"start_beat":0,"duration_beats":1,"velocity":0.8},
            {"note_key":"b","pitch":62,"start_beat":1,"duration_beats":1,"velocity":0.8}
        ],
        "lyrics":{"type":"text","text":"你好"}
    });
    let command: Command = serde_json::from_value(submit.clone()).unwrap();
    store.apply_command(command).unwrap();
    let note_id = vocal_note_id(clip_id, "a");
    let second_id = vocal_note_id(clip_id, "b");
    let patch = json!({
        "type":"apply_vocal_edits","track_id":track_id,"clip_id":clip_id,
        "edits":[
            {"type":"set_syllable","syllable":{"note_ids":[note_id],"text":"你","pronunciation":"ni","pronunciation_locked":true}},
            {"type":"set_curve","parameter":"pitch_cents","points":[{"beat":0,"value":0},{"beat":2,"value":30}]}
        ]
    });
    store
        .apply_command(serde_json::from_value(patch).unwrap())
        .unwrap();
    let before = store.current_state();
    let paint = |start: f64, end: f64, mode: &str| {
        serde_json::from_value::<Command>(json!({
        "type":"apply_vocal_edits","track_id":track_id,"clip_id":clip_id,
        "edits":[{"type":"paint","region":{"parameter":"pitch_cents","fade_ms":30,"start_beat":start,"end_beat":end,"mode":mode,"points":[{"beat":start,"value":6400}]}}]
    })).unwrap()
    };
    store.apply_command(paint(0., 2., "absolute")).unwrap();
    let edited = store.apply_command(paint(0.5, 1.5, "auto")).unwrap().state;
    let ClipContent::Symbolic(c) = &edited
        .tracks
        .iter()
        .find(|t| t.id == track_id)
        .unwrap()
        .clips[0]
        .content
    else {
        panic!()
    };
    let regions = &c.vocal.as_ref().unwrap().tuning.regions;
    assert_eq!(regions.len(), 2);
    assert_eq!(regions[0].fade_trim_beats, Some([0., 1.5]));
    assert_eq!(regions[1].fade_trim_beats, Some([1.5, 0.]));
    assert_eq!(regions[0].sample(0.49), Some(6400.));
    assert_eq!(regions[0].sample(0.5), None);
    assert_eq!(regions[1].sample(1.5), Some(6400.));
    assert!(store.apply_command(paint(1., 1., "absolute")).is_err());
    store.undo().unwrap();
    assert_eq!(store.undo().unwrap().state, before);
    let moved = store
        .apply_command(Command::InsertBars(humhum_schema::media::InsertBars {
            inserts: vec![humhum_schema::media::BarInsertion { at: 2, count: 1 }],
            crossing: Default::default(),
            extend_sections: false,
            extend_vocals: false,
        }))
        .unwrap()
        .state;
    let clip = &moved
        .tracks
        .iter()
        .find(|t| t.id == track_id)
        .unwrap()
        .clips[0];
    let ClipContent::Symbolic(data) = &clip.content else {
        panic!()
    };
    let v = data.vocal.as_ref().unwrap();
    assert_eq!(v.syllables[1].note_ids, [second_id]);
    assert_eq!(v.syllables[1].text, "好");
    assert!(v.syllables[0].pronunciation_locked);
    assert_eq!(
        v.curves[&humhum_schema::vocal::VocalParameter::PitchCents][1].beat,
        6.
    );
    assert_eq!(store.undo().unwrap().state, before);
    let before_replace = store.revision();
    let destructive = Command::ReplaceNotes {
        track_id,
        clip_id,
        notes: vec![],
    };
    let error = store.apply_command(destructive).unwrap_err();
    assert!(error.to_string().contains("2 syllable bindings"));
    assert_eq!(store.revision(), before_replace);
    let right_clip_id = ClipId::new();
    store
        .apply_command(Command::SplitClip {
            track_id,
            clip_id,
            split_beat: 3.0,
            right_clip_id,
        })
        .unwrap();
    let state = store.current_state();
    let track = state
        .tracks
        .iter()
        .find(|track| track.id == track_id)
        .unwrap();
    let get_score = |id| {
        let clip = track.clips.iter().find(|clip| clip.id == id).unwrap();
        let ClipContent::Symbolic(score) = &clip.content else {
            panic!("expected vocal score")
        };
        score.vocal.as_ref().unwrap()
    };
    assert_eq!(
        get_score(clip_id).syllables[0].pronunciation.as_deref(),
        Some("ni")
    );
    assert_eq!(get_score(right_clip_id).syllables[0].note_ids, [second_id]);
    let points =
        &get_score(right_clip_id).curves[&humhum_schema::vocal::VocalParameter::PitchCents];
    assert_eq!(points[0].beat, 0.0);
    assert_eq!(points[0].value, 15.0);

    let revision = store.revision();
    let mut malformed = submit;
    malformed["lyrics"]["text"] = json!("错");
    assert!(
        store
            .apply_command(serde_json::from_value(malformed).unwrap())
            .is_err()
    );
    assert_eq!(store.revision(), revision);
}
