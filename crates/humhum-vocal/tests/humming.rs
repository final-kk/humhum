use humhum_vocal::humming::{RATE, transcribe};
use std::path::PathBuf;

#[test]
#[ignore = "requires the release ONNX Runtime DLL"]
fn repeated_pitch_breath_and_octave_are_editable_separate_notes() {
    let lib = PathBuf::from(std::env::var_os("HUMHUM_ORT_DLL").expect("specify release runtime"));
    let mut pcm = vec![0.; RATE / 4];
    for pitch in [60, 60, 67, 72] {
        let hz = 440. * 2f32.powf((pitch as f32 - 69.) / 12.);
        for i in 0..RATE / 2 {
            let t = i as f32 / RATE as f32;
            let phase = std::f32::consts::TAU * hz * t + 0.13 * (t * 31.).sin();
            let envelope = (t * 45.).min(1.) * ((0.5 - t) * 24.).min(1.);
            pcm.push(
                envelope
                    * (0.42 * phase.sin() + 0.15 * (2. * phase).sin() + 0.08 * (3. * phase).sin()),
            );
        }
        pcm.resize(pcm.len() + RATE / 8, 0.);
    }
    let notes = transcribe(&pcm, &lib, || false).unwrap();
    eprintln!("detected {notes:?}");
    assert_eq!(
        notes.iter().map(|n| n.pitch).collect::<Vec<_>>(),
        [60, 60, 67, 72]
    );
    for (i, n) in notes.iter().enumerate() {
        let at = 0.25 + i as f64 * 0.625;
        assert!((n.start_sec - at).abs() < 0.09 && (n.end_sec - at - 0.5).abs() < 0.12);
    }
}

#[test]
#[ignore = "requires a mono 22050 Hz WAV and the release ONNX Runtime DLL"]
fn transcribes_recorded_singing() {
    let lib = PathBuf::from(std::env::var_os("HUMHUM_ORT_DLL").unwrap());
    let mut wav = hound::WavReader::open(std::env::var_os("HUMHUM_SINGING_WAV").unwrap()).unwrap();
    assert_eq!(
        (wav.spec().channels, wav.spec().sample_rate),
        (1, RATE as u32)
    );
    let pcm = wav
        .samples::<i16>()
        .map(|s| f32::from(s.unwrap()) / 32768.)
        .collect::<Vec<_>>();
    let notes = transcribe(&pcm, &lib, || false).unwrap();
    assert!(notes.len() >= 3 && notes.windows(2).all(|p| p[0].end_sec <= p[1].start_sec));
    if let Some(labels) = std::env::var_os("HUMHUM_VOCADITO_ANNOTATIONS") {
        let annotations = std::fs::read_to_string(labels).unwrap();
        let references: Vec<_> = annotations
            .lines()
            .map(|line| {
                let values: Vec<f64> = line.split(',').map(|v| v.parse().unwrap()).collect();
                (values[0], 69.0 + 12.0 * (values[1] / 440.0).log2())
            })
            .collect();
        let mut pairs = Vec::new();
        for (i, n) in notes.iter().enumerate() {
            for (j, (start, pitch)) in references.iter().enumerate() {
                let error = (n.start_sec - start).abs();
                if error <= 0.1 && (f64::from(n.pitch) - pitch).abs() <= 0.5 {
                    pairs.push((error, i, j));
                }
            }
        }
        pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut detected = vec![false; notes.len()];
        let mut matched = vec![false; references.len()];
        let mut errors = Vec::new();
        for (error, i, j) in pairs {
            if !detected[i] && !matched[j] {
                detected[i] = true;
                matched[j] = true;
                errors.push(error);
            }
        }
        let f1 = 2. * errors.len() as f64 / (notes.len() + references.len()) as f64;
        eprintln!(
            "{} detected, {} reference, {} matched, F1 {:.3}, median onset error {:.1} ms",
            notes.len(),
            references.len(),
            errors.len(),
            f1,
            errors.get(errors.len() / 2).copied().unwrap_or_default() * 1000.
        );
        assert!(f1 >= 0.60, "recorded-vocal note recognition regression");
    }
    if let Some(path) = std::env::var_os("HUMHUM_NOTE_REPORT") {
        std::fs::write(path, serde_json::to_vec(&notes).unwrap()).unwrap();
    }
}
