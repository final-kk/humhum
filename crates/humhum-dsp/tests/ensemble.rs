use humhum_dsp::PolySynth;
use humhum_schema::{NativeSynthConfig, NativeSynthPreset as P};

fn synth(p: P, rate: f32) -> PolySynth {
    let mut s = PolySynth::new(rate);
    s.update_config(&NativeSynthConfig::from_preset(p));
    s
}
fn play(s: &mut PolySynth, n: usize) -> Vec<f32> {
    let mut l = vec![0.; n];
    let mut r = l.clone();
    s.render(&mut l, &mut r);
    let peak = l.iter().chain(&r).map(|v| v.abs()).fold(0_f32, f32::max);
    assert!(
        peak < 2. && l.iter().chain(&r).all(|v| v.is_finite()),
        "peak {peak}"
    );
    l
}
fn power(x: &[f32]) -> f32 {
    x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32
}

#[test]
fn open_hat_survives_short_gate_and_closes_on_the_same_channel_only() {
    let tail = |channel| {
        let mut s = synth(P::DrumKit, 48000.);
        s.note_on(46, 0.9);
        play(&mut s, 480);
        s.note_off(46);
        play(&mut s, 4300);
        s.note_on_channel(channel, 42, 0.02);
        play(&mut s, 4200);
        power(&play(&mut s, 2400))
    };
    let (closed, open) = (tail(1), tail(2));
    assert!(open > 1e-6 && open > closed * 10., "{closed} {open}");
}

#[test]
fn kick_snare_toms_and_cymbals_have_distinct_resonances() {
    let mut s = synth(P::DrumKit, 48000.);
    let mut takes = Vec::<Vec<f32>>::new();
    for key in [36, 38, 41, 43, 45, 47, 48, 50, 42, 46, 49, 51, 53] {
        s.reset();
        s.note_on(key, 0.84);
        let a = play(&mut s, 8192);
        assert!(power(&a) > 1e-6);
        assert!(!takes.contains(&a), "same drum {key}");
        takes.push(a);
    }
}

#[test]
fn melodic_instruments_have_physical_stereo_and_smooth_release() {
    for p in [
        P::UprightBass,
        P::PluckBass,
        P::BluesGuitar,
        P::ElectricPiano,
        P::HammondOrgan,
        P::JazzBrass,
        P::SoloCello,
        P::ConcertFlute,
        P::SoloViolin,
        P::OrchestralStrings,
        P::WarmPad,
    ] {
        let mut s = synth(p, 48000.);
        s.note_on(57, 0.73);
        let mut a = vec![0.; 19200];
        let mut b = a.clone();
        s.render(&mut a, &mut b);
        let cross = a.iter().zip(&b).map(|(x, y)| x * y).sum::<f32>() / a.len() as f32;
        let corr = cross / (power(&a) * power(&b)).sqrt();
        assert!(corr.abs() < 0.99999 && corr > 0.05, "{p:?} {corr}");
        s.note_off(57);
        play(&mut s, 96000);
        assert!(power(&play(&mut s, 2048)) < 1e-9, "{p:?}");
    }
}

use humhum_dsp::synth::Performance;
use humhum_schema::{Articulation as A, NoteId};

fn transition(p: P, art: A, link: bool, same: bool) -> Vec<f32> {
    let mut s = synth(p, 48000.);
    let first = NoteId::new();
    s.set_performance(Performance {
        id: Some(first),
        string: Some(2),
        fret: Some(5),
        ..Default::default()
    });
    let (old, new) = if art == A::PullOff {
        (65, 62)
    } else {
        (62, 65)
    };
    s.note_on(old, 0.86);
    play(&mut s, 9200);
    s.set_performance(Performance {
        articulation: art,
        transition_from: link.then_some(first),
        string: Some(if same { 2 } else { 1 }),
        fret: Some(8),
        ..Default::default()
    });
    s.note_on(new, 0.65);
    s.note_off(old);
    play(&mut s, 7400)
}

#[test]
fn links_follow_the_named_vibrating_string() {
    for p in [
        P::AcousticGuitar,
        P::BluesGuitar,
        P::UprightBass,
        P::PluckBass,
    ] {
        for art in [A::HammerOn, A::PullOff, A::Slide, A::Legato] {
            let linked = transition(p, art, true, true);
            assert!(power(&linked) > 1e-6);
            assert!(linked != transition(p, art, false, true), "{p:?} {art:?}");
            assert!(transition(p, art, true, false) == transition(p, art, false, false));
        }
    }
    for p in [
        P::SoloViolin,
        P::SoloCello,
        P::OrchestralStrings,
        P::ConcertFlute,
        P::JazzBrass,
    ] {
        assert!(transition(p, A::Legato, true, true) != transition(p, A::Legato, false, true));
    }
}

#[test]
fn strings_respond_to_hand_position_damping_and_bow_contact() {
    let take = |p, art, string, fret| {
        let mut s = synth(p, 48000.);
        s.set_performance(Performance {
            articulation: art,
            string: Some(string),
            fret: Some(fret),
            ..Default::default()
        });
        s.note_on(64, 0.85);
        play(&mut s, 24000)
    };
    let guitar = take(P::AcousticGuitar, A::Normal, 1, 0);
    assert!(guitar != take(P::AcousticGuitar, A::Normal, 2, 0));
    assert!(guitar != take(P::AcousticGuitar, A::Normal, 1, 5));
    for a in [A::AttackMute, A::PalmMute, A::BodyHit] {
        assert!(
            power(&take(P::AcousticGuitar, a, 1, 0)[18000..]) < power(&guitar[18000..]) * 0.05,
            "{a:?}"
        );
    }
    for p in [P::SoloViolin, P::SoloCello, P::OrchestralStrings] {
        let bow = take(p, A::Normal, 1, 0);
        let pizz = take(p, A::Pizzicato, 1, 0);
        let short = take(p, A::Spiccato, 1, 0);
        assert!(power(&pizz[..1000]) > power(&bow[..1000]));
        assert!(power(&short[18000..]) < 1e-7);
        assert!(power(&bow[18000..]) > 1e-5);
    }
}

const PRESETS: [P; 14] = [
    P::ElectricPiano,
    P::WarmPad,
    P::PluckBass,
    P::UprightBass,
    P::DrumKit,
    P::SoftJazzKit,
    P::BluesGuitar,
    P::AcousticGuitar,
    P::HammondOrgan,
    P::SoloViolin,
    P::SoloCello,
    P::OrchestralStrings,
    P::ConcertFlute,
    P::JazzBrass,
];

#[test]
fn resets_cc_and_stealing_are_independent_of_render_chunks() {
    for p in PRESETS {
        let mut s = synth(p, 44100.);
        let run = |s: &mut PolySynth, chunk| {
            s.reset();
            let mut output = Vec::new();
            for i in 0..45 {
                let key = 35 + i % 25;
                s.note_on_channel(3, key, 0.62);
                s.pressure(3, None, i * 2);
                s.control_change_on(3, 1, i * 2);
                s.pitch_bend(3, 8192 + u16::from(i) * 70);
                output.extend(play(s, chunk));
                output.extend(play(s, 189 - chunk));
            }
            s.control_change_on(3, 120, 0);
            assert_eq!(power(&play(s, 100)), 0.);
            output
        };
        let a = run(&mut s, 1);
        let b = run(&mut s, 119);
        assert!(a == b, "{p:?}");
    }
}

#[test]
fn sweep_sample_rates_velocities_and_extreme_keys() {
    for p in PRESETS {
        for rate in [44100., 48000., 96000.] {
            let mut s = synth(p, rate);
            let mut previous = 0.;
            for v in [0.14, 0.48, 0.82, 1.] {
                s.reset();
                let key = match p {
                    P::UprightBass | P::PluckBass => 36,
                    P::DrumKit | P::SoftJazzKit => 38,
                    _ => 60,
                };
                s.note_on(key, v);
                let level = power(&play(&mut s, (0.15 * rate) as usize));
                assert!(
                    level > previous,
                    "{p:?} rate {rate} v {v} {previous} {level}"
                );
                previous = level;
            }
            for pitch in [0, 1, 21, 108, 127] {
                s.reset();
                s.note_on(pitch, 1.);
                play(&mut s, 1500);
                s.pitch_bend(1, 16383);
                play(&mut s, 501);
            }
        }
    }
}

#[test]
fn ordinary_legato_can_continue_one_unambiguous_bow_only() {
    let take = |articulation, chord| {
        let mut s = synth(P::SoloViolin, 48000.);
        s.note_on(65, 0.65);
        if chord {
            s.note_on(69, 0.66);
        }
        play(&mut s, 12000);
        s.note_off(65);
        s.set_performance(Performance {
            articulation,
            ..Default::default()
        });
        s.note_on(67, 0.8);
        play(&mut s, 256)
    };
    assert!(take(A::Legato, false) != take(A::Normal, false));
    assert!(take(A::Legato, true) == take(A::Normal, true));
}

#[test]
fn controllers_change_a_sounding_voice_and_dont_leak_to_another_channel() {
    for p in [
        P::SoloCello,
        P::SoloViolin,
        P::ConcertFlute,
        P::JazzBrass,
        P::OrchestralStrings,
    ] {
        let run = |channel, cc| {
            let mut s = synth(p, 48000.);
            s.note_on(64, 0.73);
            play(&mut s, 19000);
            s.control_change_on(channel, cc, 15);
            play(&mut s, 5000)
        };
        for cc in [1, 2, 11, 74] {
            let other = run(2, cc);
            assert!(other == run(1, 99));
            assert!(run(1, cc) != other, "{p:?} {cc}");
        }
    }
}

// Compare colour after the onset, with gain divided out. Use band energy
// rather than individual bins so vibrato and split ranks stay in the band.
fn upper_share(p: P, key: u8, v: f32, cutoff: f32) -> f32 {
    let mut s = synth(p, 48000.);
    s.note_on(key, v);
    play(&mut s, 13440);
    let audio = play(&mut s, 21600);
    let k = 1. - (-std::f32::consts::TAU * cutoff / 48000.).exp();
    let mut low = [0.; 3];
    let mut sum = 0.;
    for &x in &audio {
        let mut y = x;
        for z in &mut low {
            *z += k * (y - *z);
            y -= *z;
        }
        sum += y * y;
    }
    sum / (audio.len() as f32 * power(&audio))
}

#[test]
fn stronger_bowing_changes_the_sustained_spectrum() {
    for (voice, key, hz) in [
        (P::SoloCello, 50, 1150.),
        (P::SoloViolin, 69, 2150.),
        (P::OrchestralStrings, 60, 1550.),
    ] {
        let soft = upper_share(voice, key, 0.34, hz);
        let forte = upper_share(voice, key, 0.82, hz);
        assert!(
            forte > soft * 1.9 && forte > 0.002,
            "{voice:?} {soft} {forte}"
        );
    }
}

fn partial(audio: &[f32], hz: f32) -> f32 {
    let mut x = 0.;
    let mut y = 0.;
    for (i, v) in audio.iter().enumerate() {
        let (s, c) = (i as f32 * std::f32::consts::TAU * hz / 48000.).sin_cos();
        x += s * v;
        y += c * v;
    }
    x.hypot(y)
}

#[test]
fn flute_pressure_opens_the_octave() {
    let ratio = |v| {
        let mut s = synth(P::ConcertFlute, 48000.);
        s.note_on(69, v);
        play(&mut s, 14400);
        let x = play(&mut s, 3600);
        partial(&x, 880.) / partial(&x, 440.)
    };
    let (soft, hard) = (ratio(0.3), ratio(0.88));
    assert!(hard > soft * 2. && hard > 0.2, "{soft} {hard}");
}

#[test]
fn electric_piano_has_a_harmonic_tine_and_a_rounder_sustain() {
    let mut s = synth(P::ElectricPiano, 48000.);
    s.note_on(60, 0.82);
    let x = play(&mut s, 24000);
    let hz = 261.62555;
    let tine = |a: &[f32]| partial(a, hz * 14.) / partial(a, hz * 3.);
    assert!(tine(&x[300..3600]) > 0.14);
    assert!(tine(&x[18000..]) < 0.18);
    assert!(partial(&x[300..3600], hz * 6.37) < partial(&x[300..3600], hz * 14.) * 0.14);
}

#[test]
fn upright_pizzicato_keeps_bridge_detail_after_the_pluck() {
    let mut s = synth(P::UprightBass, 48000.);
    s.note_on(40, 0.75);
    play(&mut s, 7500);
    let x = play(&mut s, 5800);
    let h = 82.40689;
    let wood = (3..=8)
        .map(|k| partial(&x, k as f32 * h).powi(2))
        .sum::<f32>()
        .sqrt();
    let ratio = wood / partial(&x, h);
    assert!(ratio > 0.25 && ratio < 1.6, "{ratio}");
}

// Measure the centre of the first partial in short windows. A straight
// bow should not retain a periodic pitch swing when vibrato is set to zero.
fn pitch_span(control: u8) -> f32 {
    let mut s = synth(P::SoloViolin, 48000.);
    s.control_change_on(1, 74, control);
    s.note_on(69, 0.73);
    play(&mut s, 17280);
    let x = play(&mut s, 48000);
    let mut pitches = Vec::new();
    for w in x.as_chunks::<2400>().0 {
        let mut p = 0.;
        let mut sum = 0.;
        for hz in (410..=470).step_by(2) {
            let weight = partial(w, hz as f32).powi(2);
            p += weight * hz as f32;
            sum += weight;
        }
        pitches.push(p / sum);
    }
    pitches.sort_by(f32::total_cmp);
    1200. * (pitches[18] / pitches[1]).log2()
}

#[test]
fn solo_violin_controls_vibrato_from_straight_to_expressive() {
    let (flat, normal, wide) = (pitch_span(0), pitch_span(70), pitch_span(115));
    assert!(
        flat < 7. && (10.0..29.).contains(&normal) && wide > normal && wide < 46.,
        "vibrato span in cents: {flat} {normal} {wide}"
    );
}

#[test]
fn solo_violin_high_line_keeps_a_fundamental_and_bow_detail() {
    // First four pitches from the exposed solo. Sample an exact grid of
    // DFT bins so the shares include sidebands from finger motion.
    for (key, velocity, cc) in [
        (69, 0.77, 43),
        (72, 0.64, 74),
        (76, 0.73, 101),
        (77, 0.78, 115),
    ] {
        let mut s = synth(P::SoloViolin, 48000.);
        s.control_change_on(1, 74, cc);
        s.note_on(key, velocity);
        play(&mut s, 5760);
        let x = play(&mut s, 9600);
        let fundamental = 440. * 2_f32.powf((key as f32 - 69.) / 12.);
        let mut shares = [0.; 3];
        for w in x.as_chunks::<960>().0 {
            for i in 1..=140 {
                let hz = i as f32 * 50.;
                let e = partial(w, hz).powi(2);
                if (hz - fundamental).abs() < 105. {
                    shares[0] += e;
                }
                if (1450.0..3600.).contains(&hz) {
                    shares[1] += e;
                }
                if hz >= 3600. {
                    shares[2] += e;
                }
            }
        }
        let [root, mid, air] = shares.map(|e| 2. * e / (power(&x) * 960. * x.len() as f32));
        assert!(
            root > 0.27 && mid < 0.39 && air > 0.003,
            "key {key}: {root} {mid} {air}"
        );
    }
}

#[test]
fn solo_violin_bow_contact_does_not_leave_a_broadband_hiss() {
    let mut s = synth(P::SoloViolin, 48000.);
    s.control_change_on(1, 74, 0);
    s.note_on(69, 0.73);
    let x = play(&mut s, 19200);
    // A4 spans exactly 22 bins. Leave room for pitch settling and the
    // Hann main lobe so this only measures energy between harmonics.
    let floor_db = |start: usize| {
        let mut w = x[start..start + 2400].to_vec();
        for (i, v) in w.iter_mut().enumerate() {
            *v *= 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / 2400.).cos();
        }
        let between = (70..=350)
            .filter(|i| (7..=15).contains(&(i % 22)))
            .map(|i| partial(&w, i as f32 * 20.).powi(2))
            .sum::<f32>();
        10. * (2. * between / (2400_f32.powi(2) * power(&w))).log10()
    };
    let (onset, held) = (floor_db(1440), floor_db(16800));
    assert!(
        onset < -32. && held < -47.,
        "onset {onset} dB, held {held} dB"
    );
}
