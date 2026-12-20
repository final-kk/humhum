use super::{Vst3AudioBridge, Vst3PluginConfig, Vst3WorkerManager, Vst3WorkerProcess, load_plugin};
use humhum_schema::vst3_adapter::{
    PitchResponse, ProbeInstrumentArgs, ProbeInstrumentReply, ProbeStatus,
};
use humhum_worker_ipc::ShmMidiEvent;
use sha2::{Digest, Sha256};
use std::{sync::Arc, time::Instant};

struct Sequence<'a> {
    args: &'a ProbeInstrumentArgs,
    velocities: &'a [u8],
    channel: u8,
    duration_ms: u32,
    gap_ms: u32,
}

impl<'a> Sequence<'a> {
    fn new(args: &'a ProbeInstrumentArgs) -> Result<Self, String> {
        let velocities = args.velocities.as_deref().unwrap_or(&[96]);
        let count = args.pitches.len().saturating_mul(velocities.len());
        let channel = args.channel.unwrap_or(1);
        let duration_ms = args.duration_ms.unwrap_or(350);
        let gap_ms = args.gap_ms.unwrap_or(250);
        if !(1..=512).contains(&count)
            || args.pitches.iter().any(|&x| x > 127)
            || velocities.iter().any(|x| !(1..=127).contains(x))
        {
            return Err("expected 1..512 pairs of pitches 0..127 and velocities 1..127".into());
        }
        if !(1..=16).contains(&channel)
            || args.controls.len() > 128
            || args.controls.iter().flatten().any(|&x| x > 127)
        {
            return Err("use MIDI channel 1..16 and up to 128 CC pairs in 0..127".into());
        }
        if !(30..=2000).contains(&duration_ms) || !(50..=2000).contains(&gap_ms) {
            return Err("duration_ms must be 30..2000 and gap_ms 50..2000".into());
        }
        Ok(Self {
            args,
            velocities,
            channel,
            duration_ms,
            gap_ms,
        })
    }

    // Keep one continuous transport. Measure residual energy just before the
    // next attack, so a long cymbal cannot be counted as a second mapped key.
    fn measure(
        &self,
        rate: u32,
        mut process: impl FnMut(usize, &[ShmMidiEvent], &mut [f32], &mut [f32]) -> Result<(), String>,
    ) -> Result<Vec<PitchResponse>, String> {
        if rate < 1000 {
            return Err("invalid sample rate".into());
        }
        let frames = |ms: u32| (u64::from(rate) * u64::from(ms) / 1000) as usize;
        let event = |status, data1, data2| ShmMidiEvent {
            sample_offset: 0,
            status: status | (self.channel - 1),
            data1,
            data2,
            _pad: 0,
        };
        let controls: Vec<_> = self
            .args
            .controls
            .iter()
            .map(|&[k, v]| event(0xb0, k, v))
            .collect();
        let mut left = [0f32; 512];
        let mut right = [0f32; 512];
        let mut offset = 0;
        let mut window =
            |len: usize, events: &[ShmMidiEvent], threshold: f32| -> Result<_, String> {
                let mut peak = 0f32;
                let mut tail = 0f32;
                let mut onset = None;
                for pos in (0..len).step_by(512) {
                    let n = (len - pos).min(512);
                    process(
                        offset,
                        if pos == 0 { events } else { &[] },
                        &mut left[..n],
                        &mut right[..n],
                    )?;
                    offset += n;
                    for i in 0..n {
                        if !left[i].is_finite() || !right[i].is_finite() {
                            return Err("non-finite instrument output".into());
                        }
                        let amp = left[i].abs().max(right[i].abs());
                        peak = peak.max(amp);
                        if pos + i >= len.saturating_sub(frames(40)) {
                            tail = tail.max(amp);
                        }
                        if amp > threshold && onset.is_none() {
                            onset = Some((pos + i) as f32 * 1000. / rate as f32);
                        }
                    }
                }
                Ok((peak, tail, onset))
            };
        let db = |p: f32| 20. * p.max(1e-5).log10();
        let mut baseline = window(frames(250), &controls, 0.)?.1;
        let mut out = Vec::new();
        for &pitch in &self.args.pitches {
            for &velocity in self.velocities {
                for attempts in 1..=2 {
                    // Require a distinct attack at least 12 dB above the preceding tail.
                    let threshold = (baseline * 4.).max(0.0001);
                    let (peak, _, onset_ms) = window(
                        frames(self.duration_ms),
                        &[event(0x90, pitch, velocity)],
                        threshold,
                    )?;
                    let (_, tail, _) =
                        window(frames(self.gap_ms), &[event(0x80, pitch, 0)], threshold)?;
                    if attempts == 1 && onset_ms.is_none() && baseline > 0.0001 {
                        baseline = tail;
                        for _ in 0..4 {
                            if baseline <= 0.0001 {
                                break;
                            }
                            baseline = window(frames(self.gap_ms.clamp(200, 500)), &[], 0.)?.1;
                        }
                        continue;
                    }
                    let status = if onset_ms.is_some() {
                        ProbeStatus::Signal
                    } else if baseline > 0.0001 {
                        ProbeStatus::Inconclusive
                    } else {
                        ProbeStatus::Quiet
                    };
                    out.push(PitchResponse {
                        pitch,
                        velocity,
                        peak_dbfs: db(peak),
                        baseline_dbfs: db(baseline),
                        rise_db: db(peak) - db(baseline),
                        attempts,
                        isolated_retry: false,
                        onset_ms,
                        tail_dbfs: db(tail),
                        status,
                    });
                    baseline = tail;
                    break;
                }
            }
        }
        Ok(out)
    }
}
pub(super) fn check_load(
    bridge: Vst3AudioBridge,
    rate: u32,
) -> Result<humhum_schema::vst3_adapter::InstrumentProbe, String> {
    use humhum_schema::vst3_adapter::InstrumentProbe;
    let pitches = [36, 60, 76];
    let velocity = 96;
    let mut offset = 0;
    let mut play = |ms: u32, status: u8, threshold: f32| -> Result<(f32, Option<f32>), String> {
        let events = pitches.map(|data1| ShmMidiEvent {
            sample_offset: 0,
            status,
            data1,
            data2: if status == 0x90 { velocity } else { 0 },
            _pad: 0,
        });
        let mut peak = 0f32;
        let mut onset = None;
        let len = (rate as u64 * ms as u64 / 1000) as usize;
        let mut l = [0.; 512];
        let mut r = [0.; 512];
        for pos in (0..len).step_by(512) {
            let n = (len - pos).min(512);
            bridge
                .process_slot(
                    0,
                    n,
                    if pos == 0 && status != 0 {
                        &events
                    } else {
                        &[]
                    },
                    &[],
                    &[],
                    &mut l[..n],
                    &mut r[..n],
                    true,
                    true,
                    false,
                    120.,
                    offset as i64,
                    2. * offset as f64 / rate as f64,
                )
                .map_err(|e| format!("probe audio: {e:?}"))?;
            for i in 0..n {
                if !l[i].is_finite() || !r[i].is_finite() {
                    return Err("non-finite instrument output".into());
                }
                peak = peak.max(l[i].abs()).max(r[i].abs());
                if peak > threshold && onset.is_none() {
                    onset = Some((pos + i) as f32 * 1000. / rate as f32);
                }
            }
            offset += n;
        }
        Ok((peak, onset))
    };
    let mut baseline = play(250, 0, 0.)?.0;
    for attempts in 1..=2 {
        let window_ms = 500 * attempts as u32;
        let (peak, onset) = play(window_ms, 0x90, (baseline * 4.).max(0.0001))?;
        if let Some(onset_ms) = onset {
            return Ok(InstrumentProbe::Measured {
                pitches,
                velocity,
                attempts,
                peak_dbfs: 20. * peak.log10(),
                onset_ms,
            });
        }
        if attempts == 1 {
            play(150, 0x80, 0.)?;
            // Sample libraries can continue streaming after READY. Offline blocks alone advance no wall time.
            std::thread::sleep(std::time::Duration::from_millis(250));
            baseline = play(200, 0, 0.)?.0;
        }
    }
    Ok(if baseline > 0.0001 {
        InstrumentProbe::Inconclusive {
            pitches,
            velocity,
            attempts: 2,
            baseline_dbfs: 20. * baseline.log10(),
        }
    } else {
        InstrumentProbe::NoSignal {
            pitches,
            velocity,
            attempts: 2,
            window_ms: 1000,
        }
    })
}
impl Vst3WorkerManager {
    fn probe_bridge(
        &self,
        config: &Vst3PluginConfig,
        rate: u32,
        duration: u32,
    ) -> Result<Vst3AudioBridge, String> {
        let process =
            Arc::new(Vst3WorkerProcess::spawn_single_slot(rate).map_err(|e| e.to_string())?);
        let (class, latency, _) = load_plugin(
            &process,
            0,
            config,
            &self.blob_store(),
            self.blob_staging_dir.path(),
            true,
        )?;
        self.wait_for_initialization(&process, 0, &class)?;
        if u64::from(latency) * 1000 >= u64::from(rate) * u64::from(duration) {
            return Err("duration_ms must exceed instrument latency".into());
        }
        Ok(Vst3AudioBridge::with_worker(process))
    }
    pub(crate) fn probe_keys(
        &self,
        source: humhum_schema::SoundSource,
        version: humhum_schema::ProjectVersion,
        rate: u32,
        args: &ProbeInstrumentArgs,
    ) -> Result<ProbeInstrumentReply, String> {
        use humhum_schema::SoundSource;
        let sequence = Sequence::new(args)?;
        let started = Instant::now();
        let (source, instrument_id, plugin_version) = match source {
            SoundSource::ExternalVst3(cfg) => {
                let cfg = self.resolve_plugin_config(cfg);
                let version = self
                    .catalog
                    .lock()
                    .map_err(|_| "plugin catalog poisoned")?
                    .iter()
                    .find(|x| x.path == cfg.plugin_path && x.class_id == cfg.class_id)
                    .map(|x| (&x.version, &x.installation_id))
                    .map(|(v, id)| (v.clone(), id.clone()));
                let instrument = cfg
                    .instrument_selection
                    .as_ref()
                    .map(|s| s.instrument_id.clone());
                (SoundSource::ExternalVst3(cfg), instrument, version)
            }
            SoundSource::NativeSynth(_) => (source, None, None),
            _ => {
                return Err("Only native synth or VST3 instruments support isolated probes".into());
            }
        };
        let fingerprint =
            |value: serde_json::Value| format!("{:x}", Sha256::digest(value.to_string()));
        let mut sound = serde_json::to_value(&source).map_err(|e| e.to_string())?;
        if let Some(obj) = sound.as_object_mut() {
            obj.remove("instance_id");
        }
        let sound_key = fingerprint(serde_json::json!([sound, plugin_version, rate]));
        let key = fingerprint(serde_json::json!([
            sound_key,
            args.pitches,
            sequence.velocities,
            sequence.channel,
            args.controls,
            sequence.duration_ms,
            sequence.gap_ms
        ]));
        if let Some((_, hit)) = self
            .probe_cache
            .lock()
            .map_err(|_| "probe cache poisoned")?
            .iter()
            .find(|(k, _)| *k == key)
        {
            return Ok(ProbeInstrumentReply {
                version,
                track_id: args.track_id,
                cached: true,
                load_ms: 0,
                scan_ms: 0,
                ..hit.clone()
            });
        }
        let scan_bridge = |sequence: &Sequence<'_>, bridge: Vst3AudioBridge| {
            sequence.measure(rate, |offset, events, left, right| {
                bridge
                    .process_slot(
                        0,
                        left.len(),
                        events,
                        &[],
                        &[],
                        left,
                        right,
                        true,
                        true,
                        false,
                        120.,
                        offset as i64,
                        2. * offset as f64 / rate as f64,
                    )
                    .map_err(|e| format!("probe audio: {e:?}"))
            })
        };
        let load_ms;
        let scan;
        let responses = match source {
            SoundSource::ExternalVst3(cfg) => {
                let bridge = self.probe_bridge(&cfg, rate, sequence.duration_ms)?;
                load_ms = started.elapsed().as_millis() as u64;
                scan = Instant::now();
                let mut rows = scan_bridge(&sequence, bridge)?;
                // Bound expensive cold starts even for an always-on synthesizer.
                for row in rows
                    .iter_mut()
                    .filter(|r| r.status == ProbeStatus::Inconclusive)
                    .take(2)
                {
                    let single = ProbeInstrumentArgs {
                        pitches: vec![row.pitch],
                        velocities: Some(vec![row.velocity]),
                        ..args.clone()
                    };
                    let isolated = self.probe_bridge(&cfg, rate, sequence.duration_ms)?;
                    let mut fresh = scan_bridge(&Sequence::new(&single)?, isolated)?.remove(0);
                    fresh.attempts += row.attempts;
                    fresh.isolated_retry = true;
                    *row = fresh;
                }
                rows
            }
            SoundSource::NativeSynth(config) => {
                let mut synth = humhum_dsp::PolySynth::new(rate as f32);
                synth.update_config(&config);
                load_ms = started.elapsed().as_millis() as u64;
                scan = Instant::now();
                sequence.measure(rate, |_, events, l, r| {
                    l.fill(0.);
                    r.fill(0.);
                    for ev in events {
                        match ev.status & 0xf0 {
                            0x90 => synth.note_on_channel(
                                sequence.channel,
                                ev.data1,
                                ev.data2 as f32 / 127.,
                            ),
                            0x80 => synth.note_off_channel(sequence.channel, ev.data1),
                            0xb0 => synth.control_change_on(sequence.channel, ev.data1, ev.data2),
                            _ => {}
                        }
                    }
                    synth.render(l, r);
                    Ok(())
                })?
            }
            _ => return Err("Unsupported probe source".into()),
        };
        let result = ProbeInstrumentReply {
            version,
            track_id: args.track_id,
            channel: sequence.channel,
            duration_ms: sequence.duration_ms,
            gap_ms: sequence.gap_ms,
            load_ms,
            scan_ms: scan.elapsed().as_millis() as u64,
            controls: args.controls.clone(),
            cached: false,
            sound_key,
            instrument_id,
            responses,
        };
        if result
            .responses
            .iter()
            .all(|r| r.status == ProbeStatus::Signal)
        {
            let mut cache = self
                .probe_cache
                .lock()
                .map_err(|_| "probe cache poisoned")?;
            if cache.len() >= 64 {
                cache.pop_front();
            }
            cache.push_back((key, result.clone()));
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn strong_attack_over_a_constant_noise_floor_is_distinct_from_noise_alone() {
        let args = ProbeInstrumentArgs {
            track_id: humhum_schema::TrackId::new(),
            channel: None,
            controls: vec![],
            pitches: vec![60, 61],
            velocities: None,
            duration_ms: None,
            gap_ms: None,
        };
        let rows = Sequence::new(&args)
            .unwrap()
            .measure(48000, |_, events, l, r| {
                l.fill(0.001);
                r.fill(0.001);
                if events.iter().any(|ev| ev.status == 0x90 && ev.data1 == 60) {
                    l[32] = 0.05;
                }
                Ok(())
            })
            .unwrap();
        assert_eq!(rows[0].status, ProbeStatus::Signal);
        assert!(rows[0].rise_db > 33.);
        assert_eq!(rows[1].status, ProbeStatus::Inconclusive);
    }
    #[test]
    fn native_probe_is_isolated_and_keyed_by_sound_and_conditions() {
        use humhum_schema::{ProjectVersion, SoundSource, TrackId};
        let tmp = tempfile::tempdir().unwrap();
        let manager = Vst3WorkerManager::new(48000, tmp.path()).unwrap();
        let version = ProjectVersion {
            session_id: "test".into(),
            branch: "main".into(),
            revision: 1,
            sequence: 1,
            head_commit: "test".into(),
        };
        let mut args = ProbeInstrumentArgs {
            track_id: TrackId::new(),
            channel: None,
            controls: vec![],
            pitches: vec![60],
            velocities: None,
            duration_ms: None,
            gap_ms: None,
        };
        let probe = |args: &ProbeInstrumentArgs, cfg| {
            manager
                .probe_keys(SoundSource::NativeSynth(cfg), version.clone(), 48000, args)
                .unwrap()
        };
        let mut cfg = humhum_schema::project::NativeSynthConfig::default();
        let a = probe(&args, cfg.clone());
        assert_eq!(a.responses[0].status, ProbeStatus::Signal);
        assert!(probe(&args, cfg.clone()).cached);
        args.velocities = Some(vec![64]);
        assert!(!probe(&args, cfg.clone()).cached);
        cfg.attack_ms += 1.;
        assert_ne!(probe(&args, cfg).sound_key, a.sound_key);
    }
    #[test]
    fn continuous_probe_orders_pairs_and_reports_tail_instead_of_false_positive() {
        let mut args = ProbeInstrumentArgs {
            track_id: humhum_schema::TrackId::new(),
            channel: Some(3),
            controls: vec![[1, 32]],
            pitches: vec![36, 37],
            velocities: Some(vec![40, 96]),
            duration_ms: Some(100),
            gap_ms: Some(80),
        };
        let mut events = Vec::new();
        let mut frames = 0;
        let rows = Sequence::new(&args)
            .unwrap()
            .measure(10000, |pos, input, l, r| {
                assert_eq!(frames, pos);
                frames += l.len();
                l.fill(0.);
                r.fill(0.);
                for m in input {
                    events.push((pos, m.status, m.data1, m.data2));
                }
                if pos == 2500 {
                    l[20] = 0.25;
                }
                for (i, x) in r.iter_mut().enumerate() {
                    if (3500..4600).contains(&(pos + i)) {
                        *x = 0.1;
                    }
                }
                Ok(())
            })
            .unwrap();
        assert_eq!(events.len(), 11);
        assert_eq!(events[0], (0, 0xb2, 1, 32));
        assert_eq!(events[1], (2500, 0x92, 36, 40));
        assert_eq!(events[2], (3500, 0x82, 36, 0));
        assert_eq!(rows[0].onset_ms, Some(2.));
        assert_eq!(rows[0].status, ProbeStatus::Signal);
        assert_eq!(rows[1].attempts, 2);
        assert_eq!(rows[1].status, ProbeStatus::Quiet);
        assert_eq!(rows[2].status, ProbeStatus::Quiet);
        assert_eq!(rows[3].velocity, 96);
        args.velocities = Some(vec![0]);
        assert!(Sequence::new(&args).is_err());
    }
}
