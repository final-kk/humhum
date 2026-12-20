use super::*;
use humhum_compiler::Vst3CompileContext;
use humhum_schema::{PluginInstanceId, SoundSource, Vst3PluginConfig};
use humhum_worker_ipc::Vst3WorkerProcess;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn QueryPerformanceCounter(value: *mut i64) -> i32;
    fn QueryPerformanceFrequency(value: *mut i64) -> i32;
}

fn performance_counter_100ns(frequency: i64) -> f64 {
    let mut value = 0;
    assert_ne!(unsafe { QueryPerformanceCounter(&mut value) }, 0);
    value as f64 * 10_000_000.0 / frequency as f64
}

#[test]
#[ignore = "plays five Jam notes and measures the Windows shared output using WASAPI digital loopback"]
fn jam_key_to_wasapi_loopback() {
    use humhum_schema::{ProjectState, TempoPoint, creation::{JamAction,JamRequest}};
    use wasapi::{DeviceEnumerator, Direction, SampleType, StreamMode, WaveFormat};
    const RATE:u32=48_000;
    wasapi::initialize_mta().ok().unwrap();
    let device=DeviceEnumerator::new().unwrap().get_default_device(Direction::Render).unwrap();
    let mut client=device.get_iaudioclient().unwrap();
    let fmt=WaveFormat::new(32,32,SampleType::Float,RATE as usize,2,None);
    client.initialize_client(&fmt,Direction::Capture,StreamMode::PollingShared{autoconvert:true,buffer_duration_hns:2_000_000},None).unwrap();
    let capture=client.get_audiocaptureclient().unwrap();
    let mut project=ProjectState::new("Jam loopback");
    project.global.sample_rate=RATE;
    project.global.tempo_map=vec![TempoPoint{beat:0.,bpm:60.}];
    let plan=Arc::new(humhum_compiler::compile(&project,0,&Default::default()).unwrap());
    let assets=Arc::new(crate::AudioAssetCache::default().prepare_plan(&plan,true).unwrap());
    let settings=AudioSettings{backend:AudioBackend::WasapiShared,output_device:Some(format!("wasapi:{}",device.get_id().unwrap())),
        sample_rate:Some(RATE),buffer_size:Some(128),..Default::default()};
    let engine=RealtimeAudioEngine::start_with_settings(plan,assets,false,None,&settings).unwrap();
    assert!(!engine.is_headless());
    let command=|action|engine.control_jam(JamRequest{id:517,action},&project.global).unwrap();
    let mut frequency=0;
    assert_ne!(unsafe{QueryPerformanceFrequency(&mut frequency)},0);
    client.start_stream().unwrap();
    command(JamAction::Start{start_beat:0.});
    let began=Instant::now();
    let mut sent=Vec::new();
    let mut released=0;
    let mut buffer=vec![0;RATE as usize*8];
    let mut captured=Vec::new();
    while began.elapsed()<Duration::from_millis(5400) {
        let time=began.elapsed().as_millis();
        if sent.len()<5 && time>=300+1000*sent.len() as u128 {
            let key=81+sent.len() as u8;
            sent.push((key,performance_counter_100ns(frequency)));
            command(JamAction::Key{pitch:key,velocity:75});
        }
        if released<sent.len() && time>=520+1000*released as u128 {
            command(JamAction::Key{pitch:sent[released].0,velocity:0});released+=1;
        }
        while capture.get_next_packet_size().unwrap().is_some_and(|n|n>0) {
            let (frames,info)=capture.read_from_device(&mut buffer).unwrap();
            for (i,b) in buffer[..frames as usize*8].as_chunks::<8>().0.iter().enumerate(){
                captured.push((info.timestamp as f64+i as f64*10_000_000./f64::from(RATE),
                    f64::from(f32::from_le_bytes(b[..4].try_into().unwrap()))));
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let take=command(JamAction::Stop);
    client.stop_stream().unwrap();
    assert_eq!(take.events.iter().filter(|e|e.lane==0 && e.velocity>0).count(),5);
    let mut delays=Vec::new();
    for (key,at) in sent {
        let hz=440.*2f64.powf((f64::from(key)-69.)/12.);
        let from=captured.partition_point(|(t,_)|*t<at-400_000.);
        let to=captured.partition_point(|(t,_)|*t<at+2_000_000.);
        let energy:Vec<_>=captured[from..to].windows(384).step_by(48).map(|w|{
            let (mut x,mut y)=(0.,0.);
            for (i,(_,sample)) in w.iter().enumerate(){
                let phase=std::f64::consts::TAU*hz*i as f64/f64::from(RATE);
                let hann=0.5-0.5*(std::f64::consts::TAU*i as f64/383.).cos();
                x+=sample*hann*phase.cos();y+=sample*hann*phase.sin();
            }
            ((w[192].0-at)/10000.,x.hypot(y))
        }).collect();
        let peak=energy.iter().filter(|(ms,_)|*ms>0.).map(|(_,v)|*v).fold(0.,f64::max);
        let floor=energy.iter().filter(|(ms,_)|*ms< -5.).map(|(_,v)|*v).fold(0.,f64::max);
        assert!(peak>0.01 && peak>4.*floor,"missing loopback tone {key}: peak {peak}, floor {floor}");
        let delay=energy.iter().find(|(_,v)|*v>(0.13*peak).max(1.5*floor)).unwrap().0;
        delays.push(delay);
    }
    eprintln!("Jam native key ingress to {} loopback, 48 kHz, {} frames: {delays:?} ms",device.get_friendlyname().unwrap(),engine.buffer_frames());
    assert!(delays.iter().all(|v|(0.0..150.).contains(v)));
}

#[test]
#[ignore = "runs the real output ring and stereo device callback against a 60-second memory-device clock"]
fn measures_24_streaming_tracks_through_the_timed_output_callback() {
    const RATE: u32 = 48_000;
    const SECONDS: u64 = 60;
    const FRAMES: usize = 128;
    let temporary = tempfile::tempdir().unwrap();
    let existing = std::env::var_os("HUMHUM_REALTIME_FIXTURE_DIR").map(std::path::PathBuf::from);
    let files = (0..24)
        .map(|i| {
            let directory = existing.as_deref().unwrap_or(temporary.path());
            let file = directory.join(format!("track-{i}.wav"));
            if existing.is_none() {
                media_fixture::pcm_fixture(&file, RATE * 65, i);
            }
            file
        })
        .collect::<Vec<_>>();
    let project = media_fixture::project(&files, 65);
    let graph = Arc::new(humhum_compiler::compile(&project, 1, &Default::default()).unwrap());
    let assets = Arc::new(
        crate::AudioAssetCache::default()
            .prepare_snapshot(&graph.audio_clips, RATE)
            .unwrap(),
    );
    let plan_swap = Arc::new(ArcSwap::from_pointee(
        RealtimePlan::prepare(1, graph, Arc::clone(&assets), None, None).unwrap(),
    ));
    let (mut commands, cmd_rx) = rtrb::RingBuffer::new(CMD_RING_CAP);
    let (meter_tx, mut meters) = rtrb::RingBuffer::new(METER_RING_CAP);
    let (mut process, _render) = output_callback::<f32>(
        OutputContext {
            plan_swap,
            cmd_rx,
            meter_tx,
            sample_rate: RATE,
            buffer_frames: Arc::new(AtomicU32::new(FRAMES as u32)),
        },
        2,
    )
    .unwrap();
    commands
        .push(RealtimeCommand::Transport(TransportCommand::Play))
        .unwrap();
    let _scheduling = crate::scheduling::ProAudioThread::register();
    let mut samples = [0.0_f32; FRAMES * 2];
    let mut latencies = Vec::with_capacity(24_000);
    let mut skipped_periods = 0_u64;
    let mut silent = 0_u64;
    let mut xruns = 0;
    let mut base_xruns = None;
    let mut peak = 0.0_f32;
    let start = Instant::now();
    let period = Duration::from_secs_f64(FRAMES as f64 / f64::from(RATE));
    let mut deadline = start;
    let warmup = Duration::from_secs(1);
    while deadline < start + warmup + Duration::from_secs(SECONDS) {
        deadline += period;
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining > Duration::from_micros(800) {
            std::thread::sleep(remaining - Duration::from_micros(800));
        }
        while Instant::now() < deadline {
            std::hint::spin_loop();
        }
        let callback_start = Instant::now();
        let late = callback_start.saturating_duration_since(deadline);
        let missed = (late.as_nanos() / period.as_nanos()) as u32;
        deadline += missed * period;
        process(&mut samples);
        let callback_us = callback_start.elapsed().as_micros();
        while let Ok(meter) = meters.pop() {
            xruns = meter.xrun_count;
        }
        if deadline >= start + warmup {
            base_xruns.get_or_insert(xruns);
            skipped_periods += u64::from(missed);
            latencies.push(callback_us);
            let block_peak = samples
                .iter()
                .fold(0.0_f32, |sum, &value| sum.max(value.abs()));
            peak = peak.max(block_peak);
            if block_peak < 1e-7 {
                silent += 1;
            }
        }
    }
    latencies.sort_unstable();
    let stats = assets.streaming_stats().unwrap();
    let measured_xruns = xruns - base_xruns.unwrap();
    eprintln!(
        "production memory-device callback: tracks=24 rate={RATE} frames_per_period={FRAMES} wall_sec={:.3} warmup_sec=1 delivered_callbacks={} clock_skipped_periods={} output_xruns={} fully_silent_callbacks={} missing_source_frames={} p50_callback_us={} p95_callback_us={} max_callback_us={} peak={peak}",
        start.elapsed().as_secs_f64() - 1.0,
        latencies.len(),
        skipped_periods,
        measured_xruns,
        silent,
        stats.missing_frames,
        latencies[latencies.len() / 2],
        latencies[(latencies.len() * 95).div_ceil(100) - 1],
        latencies[latencies.len() - 1]
    );
    assert!(stats.error.is_none() && stats.missing_frames == 0 && peak > 0.001);
    assert_eq!(measured_xruns, 0, "output ring ran dry after warmup");
    assert_eq!(silent, 0, "device received a silent block after warmup");
}

#[test]
#[ignore = "opens a physical 48 kHz/128-frame WASAPI exclusive output"]
fn measures_device_callback_and_note_to_endpoint_p95() {
    let sample_rate = 48_000;
    let settings = AudioSettings {
        backend: AudioBackend::WasapiExclusive,
        output_device: std::env::var("HUMHUM_TEST_WASAPI_OUTPUT").ok(),
        sample_rate: Some(sample_rate),
        buffer_size: Some(128),
        ..Default::default()
    };
    let mut output = crate::wasapi_output::ExclusiveOutput::open(&settings, sample_rate).unwrap();
    let channels = output.channels();
    let clock = output.measurement_clock().unwrap();
    let endpoint_frequency = clock.get_frequency().unwrap() as f64;
    let mut performance_frequency = 0;
    assert_ne!(
        unsafe { QueryPerformanceFrequency(&mut performance_frequency) },
        0
    );
    assert!(performance_frequency > 0);
    let _priority = crate::scheduling::ProAudioThread::register();

    let mut project = humhum_state::create_demo_project();
    let track_id = project.tracks[0].id;
    project.master.volume_db = -28.0;
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/test-assets/vst3/Dexed.vst3");
    let worker = Arc::new(Vst3WorkerProcess::spawn(sample_rate).unwrap());
    let plugin = worker
        .scan_plugins(vec![fixture.to_string_lossy().into_owned()])
        .unwrap()
        .remove(0);
    let loaded = worker
        .load_plugin_with_class_id(
            0,
            plugin.path.clone(),
            Some(plugin.plugin_id.clone()),
            plugin.class_id.clone(),
            false,
        )
        .unwrap();
    let id = PluginInstanceId::new();
    project.tracks[0].source = SoundSource::ExternalVst3(Vst3PluginConfig {
        instance_id: id,
        plugin_id: plugin.plugin_id,
        installation_id:"fixture".into(),plugin_path:String::new(),
        class_id: plugin.class_id,
        plugin_name: plugin.name,
        vendor: plugin.vendor,
        is_instrument: true,
        reported_latency_samples: loaded.latency_samples,
        state_blob: None,
        instrument_selection: None,
    });
    let dispatcher = crate::RealtimeVst3Dispatcher::start().unwrap();
    let slot = dispatcher.attach(worker).unwrap();
    let bridge = Arc::new(Vst3AudioBridge::with_isolated_slots(vec![Arc::clone(
        &slot,
    )]));
    let mut vst3 = Vst3CompileContext::default();
    vst3.slots.insert(
        id,
        (0, loaded.latency_samples + VST3_REALTIME_FRAMES as u32),
    );
    let graph = Arc::new(
        humhum_compiler::compile_with_vst3(&project, 1, &Default::default(), Some(&vst3)).unwrap(),
    );
    let plan_swap = Arc::new(ArcSwap::from_pointee(
        RealtimePlan::prepare(
            1,
            graph,
            Arc::new(AudioAssetSnapshot::default()),
            Some(bridge),
            None,
        )
        .unwrap(),
    ));
    let (mut commands, cmd_rx) = rtrb::RingBuffer::new(CMD_RING_CAP);
    let (meter_tx, _meter_rx) = rtrb::RingBuffer::new(METER_RING_CAP);
    let frames = Arc::new(AtomicU32::new(0));
    let (mut process, _render_thread) = output_callback::<f32>(
        OutputContext {
            plan_swap,
            cmd_rx,
            meter_tx,
            sample_rate,
            buffer_frames: Arc::clone(&frames),
        },
        channels,
    )
    .unwrap();

    let stop = AtomicBool::new(false);
    let start = Instant::now();
    let mut next_note = Duration::from_millis(500);
    let mut pending = None;
    let mut last_was_quiet = true;
    let mut rendered_frames = 0u64;
    let mut latency_ms = Vec::with_capacity(44);
    let mut callback_us = Vec::with_capacity(10_000);
    let mut missing_notes = 0;
    let mut clock_error = None;
    let mut callback = |samples: &mut [f32]| {
        let elapsed = start.elapsed();
        if elapsed >= next_note {
            next_note += Duration::from_millis(420);
            if pending.is_some() {
                missing_notes += 1;
                pending = None;
            }
            if last_was_quiet {
                pending = Some(performance_counter_100ns(performance_frequency));
                let _ = commands.push(RealtimeCommand::Transport(TransportCommand::AuditionNote {
                    track_id,
                    pitch: 69,
                    velocity: 0.75,
                    duration_ms: 60,
                }));
            }
        }
        let started = Instant::now();
        process(samples);
        callback_us.push(started.elapsed().as_secs_f64() * 1_000_000.0);

        let first_audio = samples
            .chunks_exact(channels)
            .position(|stereo| stereo.iter().any(|sample| sample.abs() >= 0.00015));
        last_was_quiet = first_audio.is_none();
        if let Some(sample) = first_audio
            && let Some(trigger_100ns) = pending.take()
        {
            match clock.get_position() {
                Ok((endpoint_pos, endpoint_qpc)) => {
                    let onset_secs =
                        (rendered_frames + sample as u64) as f64 / f64::from(sample_rate);
                    let endpoint_secs = endpoint_pos as f64 / endpoint_frequency;
                    let onset_100ns =
                        endpoint_qpc as f64 + (onset_secs - endpoint_secs) * 10_000_000.0;
                    latency_ms.push((onset_100ns - trigger_100ns) * 0.0001);
                }
                Err(error) => clock_error = Some(error),
            }
        }
        rendered_frames += (samples.len() / channels) as u64;
        if latency_ms.len() >= 40 || elapsed >= Duration::from_secs(21) || clock_error.is_some() {
            stop.store(true, Ordering::Release);
        }
    };

    std::thread::scope(|scope| {
        let (finished, timer) = mpsc::channel::<()>();
        let stop = &stop;
        scope.spawn(move || {
            if timer.recv_timeout(Duration::from_secs(25)).is_err() {
                stop.store(true, Ordering::Release);
            }
        });
        output.start(&mut callback).unwrap();
        output.run(stop, &mut callback);
        let _ = finished.send(());
    });
    assert_eq!(frames.load(Ordering::Relaxed), 128);
    assert!(clock_error.is_none(), "{clock_error:?}");
    assert!(
        latency_ms.len() >= 35,
        "only {} measured notes",
        latency_ms.len()
    );
    assert!(
        latency_ms
            .iter()
            .all(|delay| delay.is_finite() && *delay > 0.0),
        "{latency_ms:?}"
    );
    latency_ms.sort_by(f64::total_cmp);
    callback_us.sort_by(f64::total_cmp);
    let p95 = |values: &[f64]| values[(values.len() * 95).div_ceil(100) - 1];
    println!(
        "{} at {sample_rate} Hz/128 frames. {} callbacks, {} detected notes, {missing_notes} missed onsets, {} late VST3 blocks. Callback p95 {:.2} us. Note-command to digital endpoint p95 {:.2} ms.",
        output.name(),
        callback_us.len(),
        latency_ms.len(),
        slot.stats().late_blocks,
        p95(&callback_us),
        p95(&latency_ms)
    );
}
