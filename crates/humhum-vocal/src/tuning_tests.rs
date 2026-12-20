use super::*;
#[test]
fn bounded_override_leaves_neighbors_unchanged() {
    let r = VocalRegion {
        parameter: Param::PitchCents,
        start_beat: 1.,
        end_beat: 2.,
        mode: CurveMode::Absolute,
        points: vec![VocalPoint {
            beat: 1.,
            value: 6400.,
        }],
        fade_ms: 0,
        fade_trim_beats: None,
    };
    assert_eq!(r.sample(0.99), None);
    assert_eq!(r.sample(1.5), Some(6400.));
    assert_eq!(r.sample(2.), None);
}
#[test]
fn vibrato_has_silent_edges() {
    let v = VocalVibrato {
        rate_hz: 5.,
        depth_cents: 50.,
        attack_ms: 80,
        release_ms: 90,
        phase_deg: 90,
        ..Default::default()
    };
    assert_eq!(vibration(v, 0., 1.), 0.);
    assert_eq!(vibration(v, 1., 1.), 0.);
    assert!((vibration(v, 0.4, 1.) - 50.).abs() < 0.001);
}
#[test]
fn locks_win_over_stochastic_predictions() {
    let mut p = vec![62., 63., 64.];
    restore(&mut p, &[60., 60., 60.], &[false, true, false]);
    assert_eq!(p, [60., 63., 60.]);
}

#[test]
#[ignore = "requires locally installed ONNX banks"]
fn installed_capabilities() {
    let root = std::path::PathBuf::from(std::env::var_os("HUMHUM_TEST_BANKS").unwrap());
    let voices = list_voices_in_roots(&[root]);
    assert!(!voices.is_empty());
    for v in voices {
        let c = &v.capabilities;
        println!(
            "{} {:?} {:?} {} {} {} {} {}",
            v.voice.voice_id,
            v.parameters,
            c.speakers,
            c.pitch,
            c.pitch_retake,
            c.variance_retake,
            c.breath,
            c.seeded
        );
        assert_eq!(
            v.parameters.contains(&Param::SpeakerMix),
            c.speakers.len() > 1
        );
        assert!(c.predicted.iter().all(|k| v.parameters.contains(k)));
    }
}
