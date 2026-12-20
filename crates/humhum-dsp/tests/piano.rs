use humhum_dsp::PolySynth;
use humhum_schema::{NativeSynthConfig, NativeSynthPreset};

fn piano() -> PolySynth {
    let mut s = PolySynth::new(48000.);
    s.update_config(&NativeSynthConfig::from_preset(
        NativeSynthPreset::AcousticPiano,
    ));
    s
}

fn play(s: &mut PolySynth, n: usize) -> Vec<f32> {
    let mut l = vec![0.; n];
    let mut r = l.clone();
    s.render(&mut l, &mut r);
    assert!(l.iter().chain(&r).all(|v| v.is_finite()));
    l
}
fn energy(x: &[f32]) -> f32 {
    x.iter().map(|v| v * v).sum()
}

#[test]
fn pedal_is_continuous_and_can_catch_a_releasing_string() {
    let tail = |v, delay| {
        let mut s = piano();
        s.note_on(60, 0.82);
        play(&mut s, 15360);
        s.note_off(60);
        play(&mut s, delay);
        s.control_change_on(1, 64, v);
        play(&mut s, 12000 - delay);
        energy(&play(&mut s, 4096))
    };
    let levels = [0, 45, 63, 64, 96, 127].map(|v| tail(v, 0));
    assert!(levels.windows(2).all(|a| a[1] > a[0]), "{levels:?}");
    assert!(tail(127, 2100) > levels[0] * 5.);
    assert!(tail(127, 2100) < levels[5]);
}

#[test]
fn reset_and_arbitrary_block_splits_repeat_identically() {
    let mut s = piano();
    let run = |s: &mut PolySynth, n| {
        s.note_on(42, 0.82);
        s.note_on(65, 0.6);
        let mut a = play(s, n);
        a.extend(play(s, 7200 - n));
        s.note_off(42);
        s.note_on(42, 0.82);
        s.pitch_bend(1, 12000);
        a.extend(play(s, 1024));
        a
    };
    let a = run(&mut s, 1);
    s.reset();
    assert_eq!(a, run(&mut s, 3893));
}

#[test]
fn radiation_is_more_than_a_panned_mono_signal() {
    let mut s = piano();
    s.note_on(60, 0.82);
    let mut l = [0.; 8192];
    let mut r = l;
    s.render(&mut l, &mut r);
    let correlation =
        l.iter().zip(r).map(|(a, b)| a * b).sum::<f32>() / (energy(&l) * energy(&r)).sqrt();
    assert!((0.5..0.9999).contains(&correlation), "{correlation}");
}

#[test]
fn full_keyboard_responds_to_velocity_and_boundaries_stay_finite() {
    for rate in [44100., 48000., 96000.] {
        let mut s = PolySynth::new(rate);
        for p in [
            NativeSynthPreset::AcousticPiano,
            NativeSynthPreset::FeltPiano,
        ] {
            s.update_config(&NativeSynthConfig::from_preset(p));
            for key in [0, 21, 33, 46, 55, 60, 69, 76, 84, 96, 108, 127] {
                let mut previous = 0.;
                for velocity in [0.12, 0.4, 0.65, 0.82, 1.] {
                    s.reset();
                    s.note_on(key, velocity);
                    let sample = play(&mut s, (rate * 0.032) as usize);
                    let level = energy(&sample);
                    assert!(level > previous, "{p:?} key {key} v {velocity} at {rate}");
                    previous = level;
                }
            }
            s.reset();
            s.note_on(255, 1.);
            s.note_on(60, f32::NAN);
            assert_eq!(energy(&play(&mut s, 128)), 0.);
        }
    }
}

#[test]
fn program_switch_preserves_channel_releases_and_controller_scope() {
    let mut s = piano();
    s.note_on_channel(1, 60, 0.9);
    s.program_change(1, 4);
    s.note_on_channel(1, 60, 0.75);
    s.note_off_channel(1, 60);
    s.control_change_on(1, 120, 0);
    assert_eq!(energy(&play(&mut s, 512)), 0.);
    s.program_change(2, 0);
    s.note_on_channel(2, 60, 0.8);
    s.control_change_on(2, 64, 127);
    s.note_off_channel(2, 60);
    s.control_change_on(1, 64, 0);
    play(&mut s, 18000);
    assert!(energy(&play(&mut s, 512)) > 0.001);
    s.control_change_on(2, 120, 0);
    assert_eq!(energy(&play(&mut s, 512)), 0.);
}

#[test]
fn velocity_and_felt_change_spectral_balance_at_equal_energy() {
    let brightness = |preset, velocity| {
        let mut s = piano();
        s.update_config(&NativeSynthConfig::from_preset(preset));
        s.note_on(60, velocity);
        let x = play(&mut s, 7200);
        x.windows(2)
            .map(|pair| (pair[1] - pair[0]).powi(2))
            .sum::<f32>()
            / energy(&x)
    };
    let hard = brightness(NativeSynthPreset::AcousticPiano, 0.9);
    assert!(hard > brightness(NativeSynthPreset::AcousticPiano, 0.3) * 1.2);
    assert!(hard > brightness(NativeSynthPreset::FeltPiano, 0.9) * 1.2);
}

#[test]
#[ignore = "offline 88 x 127 velocity sweep per preset, run with --release"]
fn every_velocity_increases_stereo_attack_energy() {
    let mut s = piano();
    for preset in [
        NativeSynthPreset::AcousticPiano,
        NativeSynthPreset::FeltPiano,
    ] {
        s.update_config(&NativeSynthConfig::from_preset(preset));
        let mut reversals = 0;
        let mut worst = 0_f32;
        for key in 21..=108 {
            let mut previous = 0.;
            for velocity in 1..=127 {
                s.reset();
                s.note_on(key, velocity as f32 / 127.);
                let mut l = [0.; 5760];
                let mut r = l;
                s.render(&mut l, &mut r);
                let level = energy(&l) + energy(&r);
                assert!(level.is_finite() && level > 0.);
                if level <= previous {
                    reversals += 1;
                    worst = worst.max(10. * (previous / level).log10());
                }
                previous = level;
            }
        }
        println!("{preset:?} reversals {reversals}, worst {worst:.5} dB");
        assert_eq!(reversals, 0);
    }
}

#[test]
fn sustained_bass_keeps_upper_partials_and_treble_keeps_its_fundamental() {
    // The second spectral moment in Hz via first differences. Only sample the
    // held tone so an arbitrary noisy attack cannot satisfy the bass test.
    let bandwidth = |key| {
        let mut s = piano();
        s.note_on(key, 0.78);
        play(&mut s, 8640);
        let x = play(&mut s, 5760);
        let derivative: f32 = x.windows(2).map(|w| (w[0] - w[1]).powi(2)).sum();
        48000. / std::f32::consts::TAU * (derivative / energy(&x)).sqrt()
    };
    let low = [24, 28, 33, 36].map(bandwidth);
    let high = [74, 77, 81].map(bandwidth);
    assert!(low.iter().all(|&v| v > 210.), "{low:?}");
    for (hz, fundamental) in high.into_iter().zip([587., 698., 880.]) {
        assert!(hz < 1.55 * fundamental, "{high:?}");
    }
}

#[test]
fn low_strings_build_up_after_the_first_contact() {
    for key in [33, 40, 48] {
        let mut s = piano();
        s.note_on(key, 0.82);
        let x = play(&mut s, 3840);
        assert!(energy(&x[..384]) * 12. < energy(&x[960..]), "key {key}");
    }
}

#[test]
fn a_held_key_can_pick_up_an_octave_played_below_it() {
    // Keep the sympathetic bank closed except for C4. An added quiet C4
    // should pick up C3's octave while it's held, never its own direct sound.
    let play_pair = |high, low| {
        let mut s = piano();
        if high {
            s.note_on(60, 0.01);
        } else {
            // Match the strike ordinal so the hammer noise cancels, too.
            s.note_on_channel(2, 60, 0.01);
            s.control_change_on(2, 120, 0);
        }
        if low {
            s.note_on(48, 0.9);
        }
        play(&mut s, 9600)
    };
    let high = play_pair(true, false);
    let low = play_pair(false, true);
    let pair = play_pair(true, true);
    let delta: Vec<_> = pair
        .iter()
        .zip(high)
        .zip(low)
        .map(|((a, b), c)| a - b - c)
        .collect();
    assert!(energy(&delta[4800..]) > 1e-5);
}
