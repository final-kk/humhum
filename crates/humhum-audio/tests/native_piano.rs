use humhum_audio::{AudioGraphExecutor, OfflineBounceEngine, TransportCursor};
use humhum_compiler::compile;
use humhum_schema::{
    BeatRange, ClipContent, ClipId, NativeSynthConfig, NativeSynthPreset as Preset, NoteId,
    ProjectState, RealtimeMeterFrame, SoundSource, TempoPoint, TrackId,
    project::{MidiChannelEvent, MidiChannelMessage},
};
use humhum_state::{BlobStore, create_demo_project, load_project_dir, save_project_dir};
use std::collections::HashMap;

const BAND: [Preset; 16] = {
    use Preset::*;
    [
        AcousticPiano,
        FeltPiano,
        ElectricPiano,
        WarmPad,
        PluckBass,
        UprightBass,
        DrumKit,
        SoftJazzKit,
        AcousticGuitar,
        BluesGuitar,
        HammondOrgan,
        JazzBrass,
        SoloCello,
        SoloViolin,
        OrchestralStrings,
        ConcertFlute,
    ]
};

fn session(rate: u32, presets: &[Preset], poly: usize) -> ProjectState {
    let mut project = ProjectState::new("Native piano");
    project.master.dsp_chain.clear();
    project.global.sample_rate = rate;
    project.global.tempo_map = vec![TempoPoint {
        beat: 0.,
        bpm: 120.,
    }];
    let template = create_demo_project().tracks.remove(0);
    for (index, &preset) in presets.iter().enumerate() {
        let mut track = template.clone();
        track.id = TrackId::new();
        track.source = SoundSource::NativeSynth(NativeSynthConfig::from_preset(preset));
        track.dsp_chain.clear();
        track.sends.clear();
        track.mixer = Default::default();
        track.clips.truncate(1);
        let clip = &mut track.clips[0];
        clip.id = ClipId::new();
        clip.start_beat = 0.;
        clip.duration_beats = 12.;
        let ClipContent::Symbolic(data) = &mut clip.content else {
            panic!("keys")
        };
        let note = data.notes[0].clone();
        data.notes.clear();
        let stress = poly >= 24;
        let voices = if stress || preset.is_acoustic_piano() {
            poly
        } else if matches!(
            preset,
            Preset::WarmPad
                | Preset::ElectricPiano
                | Preset::OrchestralStrings
                | Preset::AcousticGuitar
        ) {
            3
        } else {
            1
        };
        let steps = if stress { 1 } else { 12 };
        for step in 0..steps {
            for i in 0..voices {
                let mut n = note.clone();
                n.id = NoteId::new();
                n.pitch = if stress {
                    17 + i as u8
                } else {
                    match preset {
                        Preset::UprightBass | Preset::PluckBass => 36 + (step % 5) as u8,
                        Preset::DrumKit | Preset::SoftJazzKit => [36, 42, 38, 42][step % 4],
                        _ => [48, 55, 60, 64][i % 4] + ((index + step) % 12) as u8,
                    }
                };
                n.velocity = if stress { 0.32 } else { 0.68 };
                n.start_beat = step as f64 * 0.5 + index as f64 * 0.012;
                n.duration_beats = if stress { 8. } else { 0.411 };
                if preset.uses_waveguide() && !stress {
                    let linked = step % 2 == 1;
                    n.articulation = if linked {
                        humhum_schema::Articulation::Slide
                    } else {
                        humhum_schema::Articulation::Normal
                    };
                    n.performance = Some(humhum_schema::NotePerformance {
                        string: Some((i + 1) as u8),
                        fret: Some(step as u8 + 2),
                        transition_from: if linked {
                            Some(data.notes[data.notes.len() - voices].id)
                        } else {
                            None
                        },
                    });
                    n.duration_beats = 0.54;
                }
                data.notes.push(n);
            }
        }
        if preset.is_acoustic_piano() && poly < 64 {
            data.midi_events = [(0.337, 68), (0.493, 127), (0.831, 0)]
                .map(|(beat, value)| MidiChannelEvent {
                    beat,
                    channel: 1,
                    message: MidiChannelMessage::ControlChange { cc: 64, value },
                })
                .to_vec();
        }
        project.tracks.push(track);
    }
    project
}

#[test]
fn click_and_damper_are_independent_of_callback_size() {
    let state = session(48_000, &[Preset::AcousticPiano], 1);
    let plan = compile(&state, 1, &HashMap::new()).unwrap();
    let click = |block| {
        let mut graph = AudioGraphExecutor::prepare(&plan, None, false).unwrap();
        graph.trigger_audition_note(state.tracks[0].id, 60, 0.82, 320);
        let mut cursor = TransportCursor::default();
        let mut l = vec![0.; 36000];
        let mut r = l.clone();
        for (a, b) in l.chunks_mut(block).zip(r.chunks_mut(block)) {
            graph.process_block(
                &plan,
                &Default::default(),
                &mut cursor,
                a,
                b,
                &mut RealtimeMeterFrame::default(),
            );
        }
        assert_eq!(cursor.sample_pos, 0);
        assert!(l[15400..16000].iter().any(|s| s.abs() > 0.001));
        l
    };
    let a = click(512);
    let b = click(191);
    let error = a
        .iter()
        .zip(b)
        .map(|(x, y)| (x - y).abs())
        .fold(0., f32::max);
    assert!(error < 1e-6, "click block error {error}");
}

#[test]
fn studio_and_felt_roundtrip_and_match_realtime_stems() {
    verify_stems(session(
        48000,
        &[Preset::AcousticPiano, Preset::FeltPiano],
        2,
    ));
}

#[test]
fn ensemble_roundtrip_and_match_realtime_stems() {
    verify_stems(session(48000, &BAND, 2));
}

fn verify_stems(state: ProjectState) {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("roundtrip");
    save_project_dir(&state, &BlobStore::new(), &project).unwrap();
    let (loaded, _) = load_project_dir(&project).unwrap();
    assert_eq!(loaded.tracks, state.tracks);
    let plan = compile(&loaded, 1, &HashMap::new()).unwrap();
    let mut graph = AudioGraphExecutor::prepare(&plan, None, false).unwrap();
    let stems = dir.path().join("stems");
    let ids: Vec<_> = state.tracks.iter().map(|t| t.id).collect();
    OfflineBounceEngine::render_with_stems(
        &plan,
        Some(BeatRange {
            start_beat: 0.,
            end_beat: 1.5,
        }),
        &dir.path().join("out.wav"),
        &stems,
        &ids,
        None,
    )
    .unwrap();
    let mut cursor = TransportCursor {
        is_playing: true,
        ..Default::default()
    };
    let waves: Vec<_> = ids
        .iter()
        .map(|id| {
            let idx = plan
                .track_metas
                .iter()
                .find(|m| m.track_id == *id)
                .unwrap()
                .output_buffer_idx
                .unwrap();
            let wave =
                humhum_audio::assets::load_audio_stereo(&stems.join(format!("{id}.wav")), None)
                    .unwrap();
            assert!(wave.left.iter().any(|v| v.abs() > 0.01));
            (idx, wave)
        })
        .collect();
    for start in (0..32000).step_by(193) {
        graph.process_block(
            &plan,
            &Default::default(),
            &mut cursor,
            &mut [0.; 193],
            &mut [0.; 193],
            &mut RealtimeMeterFrame::default(),
        );
        for (idx, wave) in &waves {
            let (l, r) = graph.track_buffer_slice(*idx, 193).unwrap();
            assert_eq!(l, &wave.left[start..start + 193]);
            assert_eq!(r, &wave.right[start..start + 193]);
        }
    }
}

#[cfg(windows)]
fn process_stats() -> (f64, usize) {
    use windows_sys::Win32::{
        Foundation::FILETIME,
        System::{
            ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
            Threading::{GetCurrentProcess, GetProcessTimes},
        },
    };
    let mut counters: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
    let len = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    counters.cb = len;
    let [mut start, mut end, mut kernel, mut user] = [FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    }; 4];
    unsafe {
        let handle = GetCurrentProcess();
        assert_ne!(GetProcessMemoryInfo(handle, &mut counters, len), 0);
        assert_ne!(
            GetProcessTimes(handle, &mut start, &mut end, &mut kernel, &mut user),
            0
        );
    }
    let ticks = |t: FILETIME| ((t.dwHighDateTime as u64) << 32) + u64::from(t.dwLowDateTime);
    (
        (ticks(user) + ticks(kernel)) as f64 * 1e-7,
        counters.PeakWorkingSetSize,
    )
}

#[cfg(windows)]
#[test]
#[ignore = "run isolated with --release --ignored --nocapture"]
fn render_budget() {
    use Preset::*;
    let band = BAND;
    for rate in [44100, 48000, 96000] {
        for (instruments, poly) in [
            (&band[..], 4),
            (&[UprightBass][..], 24),
            (&[AcousticGuitar][..], 32),
            (&[AcousticPiano][..], 64),
            (&[AcousticPiano][..], 96),
        ] {
            let state = session(rate, instruments, poly);
            let plan = compile(&state, 1, &HashMap::new()).unwrap();
            let mut graph = AudioGraphExecutor::prepare(&plan, None, false).unwrap();
            let mut cursor = TransportCursor {
                is_playing: true,
                ..Default::default()
            };
            let assets = Default::default();
            let mut meter = RealtimeMeterFrame::default();
            let mut times = Vec::with_capacity(1200);
            let mut l = [0.; 256];
            let mut r = l;
            let deadline = 256. / f64::from(rate);
            let (cpu, _) = process_stats();
            for _ in 0..(3 * rate / 256) {
                let start = std::time::Instant::now();
                graph.process_block(&plan, &assets, &mut cursor, &mut l, &mut r, &mut meter);
                times.push(start.elapsed().as_secs_f64());
                assert!(l.iter().chain(&r).all(|x| x.is_finite()));
            }
            let (end, peak) = process_stats();
            times.sort_by(f64::total_cmp);
            let n = times.len();
            println!(
                "rate={rate} tracks={} poly={poly} cpu={:.1}% peakMB={:.1} p99us={:.0} maxus={:.0} late={}/{n}",
                instruments.len(),
                100. * (end - cpu) / (n as f64 * deadline),
                peak as f64 / 1048576.,
                times[n * 99 / 100] * 1e6,
                times[n - 1] * 1e6,
                times.iter().filter(|&&t| t >= deadline).count()
            );
        }
    }
}
