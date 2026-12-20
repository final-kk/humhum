use crate::assets::AudioAssetSnapshot;
use crate::error::AudioError;
use crate::monitor::{MonitorIngress, MonitorSession};
use crate::phrase::{self, PhraseStart};
use crate::recording::{CaptureClock, RecordPlayback};
use crate::runtime::{AudioGraphExecutor, PreparedResources, ResourceLayout, TransportCursor};
use crate::vst3_bridge::Vst3AudioBridge;
use crate::VST3_REALTIME_FRAMES;
use crate::vst3_ports::Ports;
use arc_swap::ArcSwap;
use cpal::traits::{DeviceTrait, StreamTrait};
use humhum_compiler::{CompiledPlan, SampleMidiEvent};
use humhum_schema::{RealtimeMeterFrame, TransportCommand};
use humhum_schema::agent::PhraseAudition;
use humhum_schema::device::{AudioBackend, AudioSettings};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const CMD_RING_CAP: usize = 512;
const METER_RING_CAP: usize = 64;

#[derive(Clone)]
struct RealtimePlan {
    jam: Arc<crate::jam::Journal>,
    capture_clock: Arc<CaptureClock>,
    media_binding: MediaBinding,
    generation: u64,
    graph: Arc<CompiledPlan>,
    assets: Arc<AudioAssetSnapshot>,
    vst3: Option<Arc<Vst3AudioBridge>>,
    resources: Arc<PreparedResources>,
    monitor: Option<Arc<MonitorSession>>,
}

impl RealtimePlan {
    fn prepare(generation: u64, graph: Arc<CompiledPlan>, assets: Arc<AudioAssetSnapshot>,
        vst3: Option<Arc<Vst3AudioBridge>>, previous: Option<&Self>) -> Result<Self, AudioError> {
        let layout = ResourceLayout::for_plan(&graph)?;
        let resources = if let Some(previous) = previous.filter(|p| p.graph.sample_rate == graph.sample_rate && p.resources.layout == layout) {
            Arc::clone(&previous.resources)
        } else {
            Arc::new(PreparedResources::new(layout, graph.sample_rate))
        };
        let monitor = previous.and_then(|p| p.monitor.as_ref())
            .filter(|session| session.compatible(&graph)).cloned();
        let capture_clock = previous.map_or_else(|| Arc::new(CaptureClock::default()), |plan| Arc::clone(&plan.capture_clock));
        let media_binding = previous.map(|p| p.media_binding.clone()).unwrap_or_default();
        let jam = previous.map(|p| Arc::clone(&p.jam)).unwrap_or_default();
        Ok(Self { generation, graph, assets, vst3, resources, monitor, capture_clock, media_binding, jam })
    }
}

#[derive(Clone, Default)]
struct MediaBinding {
    sequence: u64,
    adopted: Arc<AtomicU64>,
}

#[derive(Default)]
struct RetiredAudio {
    plans: VecDeque<Arc<RealtimePlan>>,
    readers: Vec<Weak<()>>,
}

impl RetiredAudio {
    fn push(&mut self, plan: Arc<RealtimePlan>) {
        self.readers.retain(|reader| reader.strong_count() != 0);
        if let Some(reader) = plan.assets.reader_lifetime()
            && !self.readers.iter().any(|known| known.ptr_eq(&reader)) {
            self.readers.push(reader);
        }
        self.plans.push_back(plan);
    }
}

pub struct MediaRebindReceipt {
    binding: MediaBinding,
    stopped: Arc<AtomicBool>,
    retired: Weak<Mutex<RetiredAudio>>,
    readers: Vec<Weak<()>>,
}

impl MediaRebindReceipt {
    fn complete(&self) -> bool {
        (self.binding.adopted.load(Ordering::Acquire) >= self.binding.sequence || self.stopped.load(Ordering::Acquire))
            && self.readers.iter().all(|reader| reader.strong_count() == 0)
    }

    /// Waits on the control side. A slow disk read may still be unwinding after timeout.
    pub fn wait(self, timeout: Duration) -> Result<(), AudioError> {
        if self.complete() { return Ok(()); }
        let started = Instant::now();
        let (done, finished) = mpsc::sync_channel(1);
        // Joining a retired streaming worker can block on OS file I/O. Keep that
        // destructor off both the render thread and the caller's bounded wait.
        std::thread::Builder::new().name("humhum-media-retire".into()).spawn(move || {
            while !self.complete() && started.elapsed() < timeout {
                if let Some(retired) = self.retired.upgrade() {
                    let ready = retired.try_lock().ok().map(|mut old| take_retired(&mut old.plans));
                    drop(ready);
                }
                if !self.complete() { std::thread::sleep(Duration::from_millis(2)); }
            }
            let _ = done.send(self.complete());
        })?;
        match finished.recv_timeout(timeout.saturating_sub(started.elapsed())) {
            Ok(true) => Ok(()),
            _ => Err(AudioError::Device("media publication is pending adoption or prior media readers are still open".into())),
        }
    }
}

#[derive(Clone, Copy)]
enum RealtimeCommand {
    Jam(crate::jam::Message),
    Automation(Option<humhum_schema::automation::LiveAutomationValue>),
    LiveParam(humhum_schema::LiveParamCommand),
    BeginRecord(u64, RecordPlayback),
    Transport(TransportCommand),
    PhraseBegin(PhraseStart),
    PhraseEvent(u128, SampleMidiEvent),
    PhraseStop(u128),
}

pub struct AudioEngineSlot(Mutex<Option<RealtimeAudioEngine>>);

impl AudioEngineSlot {
    pub fn control_jam(&self, request: humhum_schema::creation::JamRequest, global:&humhum_schema::GlobalContext)
        -> Result<humhum_schema::creation::JamReport, AudioError> {
        self.with(|engine|engine.control_jam(request,global)).ok_or_else(||AudioError::Device("音频引擎未运行".into()))?
    }
    pub fn audition_automation(&self, value:Option<humhum_schema::automation::LiveAutomationValue>) -> Result<(),AudioError> {
        self.with(|engine| engine.cmd_tx.lock().map_err(|_|AudioError::Device("command queue poisoned".into()))?
            .push(RealtimeCommand::Automation(value)).map_err(|_|AudioError::Device("automation command ring full".into())))
            .ok_or_else(||AudioError::Device("audio engine switching".into()))?
    }
    pub fn set_live_param(&self, cmd: humhum_schema::LiveParamCommand) -> Result<(), AudioError> {
        self.with(|engine| engine.cmd_tx.lock().map_err(|_| AudioError::Device("command queue poisoned".into()))?
            .push(RealtimeCommand::LiveParam(cmd)).map_err(|_| AudioError::Device("live param command ring full".into())))
            .ok_or_else(|| AudioError::Device("audio engine switching".into()))?
    }
    pub fn capture_clock(&self) -> Result<Arc<CaptureClock>, AudioError> {
        self.with(|e| Arc::clone(&e.plan_swap.load().capture_clock))
            .ok_or_else(|| AudioError::Device("Audio engine is switching".into()))
    }

    pub(crate) fn begin_record(&self, ticket: u64, playback: RecordPlayback) -> Result<(), AudioError> {
        self.with(|e| {
            let plan = e.plan_swap.load_full();
            plan.assets.prepare_seek(plan.graph.tempo_map.beat_to_sample(playback.start_beat))?;
            plan.assets.set_loop(playback.cycle.map(|r| plan.graph.tempo_map.beat_to_sample(r.start_beat)))?;
            e.cmd_tx.lock().map_err(|_| AudioError::Device("Audio transport disconnected".into()))?
                .push(RealtimeCommand::BeginRecord(ticket, playback)).map_err(|_| AudioError::Device("Transport command ring full".into()))
        }).ok_or_else(|| AudioError::Device("Audio engine is switching".into()))?
    }
    pub fn start_monitoring(&self, tracks: &[humhum_schema::TrackId]) -> Result<MonitorIngress, AudioError> {
        self.with(|engine| engine.start_monitoring(tracks))
            .ok_or_else(|| AudioError::Device("audio engine is switching".into()))?
    }

    pub fn stop_monitoring(&self) -> Result<(), AudioError> {
        self.with(RealtimeAudioEngine::stop_monitoring)
            .ok_or_else(|| AudioError::Device("audio engine is switching".into()))
    }
    pub fn new(engine: RealtimeAudioEngine) -> Self {
        Self(Mutex::new(Some(engine)))
    }

    pub fn take(&self) -> Result<RealtimeAudioEngine, AudioError> {
        self.0.lock().map_err(|_| AudioError::Device("audio engine slot poisoned".into()))?
            .take().ok_or_else(|| AudioError::Device("audio engine is already switching".into()))
    }

    pub fn install(&self, engine: RealtimeAudioEngine) -> Result<(), AudioError> {
        *self.0.lock().map_err(|_| AudioError::Device("audio engine slot poisoned".into()))? = Some(engine);
        Ok(())
    }

    fn with<T>(&self, transform: impl FnOnce(&RealtimeAudioEngine) -> T) -> Option<T> {
        self.0.lock().ok()?.as_ref().map(transform)
    }

    pub fn reclaim_garbage(&self) {
        drop(self.with(RealtimeAudioEngine::take_garbage));
    }

    pub fn swap_plan(&self, plan: Arc<CompiledPlan>, assets: Arc<AudioAssetSnapshot>) -> Result<(), AudioError> {
        self.with(|engine| engine.swap_plan(plan, assets))
            .ok_or_else(|| AudioError::Device("audio engine is switching".into()))?
    }

    pub fn rebind_media(&self, expected: &Arc<CompiledPlan>, plan: Arc<CompiledPlan>, assets: Arc<AudioAssetSnapshot>) -> Result<MediaRebindReceipt, AudioError> {
        self.with(|engine| engine.rebind_media(expected, plan, assets))
            .ok_or_else(|| AudioError::Device("audio engine is switching".into()))?
    }

    /// Publish a graph with identical routing and resources whose fader or native DSP coefficients changed.
    pub fn publish_param_update(&self, expected: &Arc<CompiledPlan>, plan: Arc<CompiledPlan>) -> Result<(), AudioError> {
        self.with(|engine| {
            let mut retired = engine.retired_plans.lock()
                .map_err(|_| AudioError::Device("audio plan publication lock poisoned".into()))?;
            let current = engine.plan_swap.load_full();
            if !Arc::ptr_eq(expected, &current.graph) {
                return Err(AudioError::InvalidGraph("parameter update targets an obsolete plan"));
            }
            let generation = engine.plan_generation.fetch_add(1, Ordering::Relaxed);
            let next = RealtimePlan { generation, graph: plan, ..(*current).clone() };
            retired.push(engine.plan_swap.swap(Arc::new(next)));
            Ok(())
        }).ok_or_else(|| AudioError::Device("audio engine is switching".into()))?
    }

    pub fn swap_vst3_plan(
        &self,
        plan: Arc<CompiledPlan>,
        assets: Arc<AudioAssetSnapshot>,
        vst3: Option<Arc<Vst3AudioBridge>>,
    ) -> Result<(), AudioError> {
        self.with(|engine| engine.swap_vst3_plan(plan, assets, vst3))
            .ok_or_else(|| AudioError::Device("audio engine is switching".into()))?
    }

    pub fn send_transport(&self, command: TransportCommand) -> Result<(), AudioError> {
        self.with(|engine| engine.send_transport(command))
            .ok_or_else(|| AudioError::Device("audio engine is switching".into()))?
    }

    pub fn control_phrase(&self, command: &PhraseAudition, playhead: f64) -> Result<u32, AudioError> {
        self.with(|engine| engine.control_phrase(command, playhead))
            .ok_or_else(|| AudioError::Device("audio engine is switching".into()))?
    }

    pub fn poll_latest_telemetry(&self) -> Option<RealtimeMeterFrame> {
        self.with(RealtimeAudioEngine::poll_latest_telemetry).flatten()
    }

    pub fn output_channels(&self) -> usize { self.with(|engine| engine.output_channels).unwrap_or(0) }

    pub fn audio_device_name(&self) -> Option<String> {
        self.with(|engine| engine.audio_device_name().map(str::to_owned)).flatten()
    }

    pub fn is_headless(&self) -> bool {
        self.with(RealtimeAudioEngine::is_headless).unwrap_or(false)
    }

    pub fn sample_rate(&self) -> u32 {
        self.with(RealtimeAudioEngine::sample_rate).unwrap_or(0)
    }

    pub fn buffer_frames(&self) -> u32 {
        self.with(RealtimeAudioEngine::buffer_frames).unwrap_or(0)
    }

    #[cfg(windows)]
    pub fn asio_capture(&self) -> Option<crate::asio::CaptureEndpoint> {
        self.with(|engine| engine.asio_capture.lock().ok()?.clone()).flatten()
    }
}

/// Lock-free real-time audio driver supporting `cpal` hardware playback and headless fallback.
/// Uses `ArcSwap` + Retired Plan Reclamation so the real-time thread NEVER frees heap memory.
pub struct RealtimeAudioEngine {
    plan_swap: Arc<ArcSwap<RealtimePlan>>,
    plan_generation: AtomicU64,
    retired_plans: Arc<Mutex<RetiredAudio>>,
    cmd_tx: Mutex<rtrb::Producer<RealtimeCommand>>,
    meter_rx: Mutex<rtrb::Consumer<RealtimeMeterFrame>>,
    stop_flag: Arc<AtomicBool>,
    host_shutdown_tx: Option<mpsc::Sender<()>>,
    host_thread: Option<JoinHandle<()>>,
    audio_device_name: Option<String>,
    headless: bool,
    output_channels: usize,
    sample_rate: u32,
    buffer_frames: Arc<AtomicU32>,
    #[cfg(windows)]
    asio_capture: Arc<Mutex<Option<crate::asio::CaptureEndpoint>>>,
    #[cfg(windows)]
    asio_xruns: Arc<AtomicU32>,
}

impl RealtimeAudioEngine {
    pub fn start(
        initial_plan: Arc<CompiledPlan>,
        initial_assets: Arc<AudioAssetSnapshot>,
        force_headless: bool,
    ) -> Result<Self, AudioError> {
        Self::start_with_vst3(initial_plan, initial_assets, force_headless, None)
    }

    pub fn start_with_vst3(
        initial_plan: Arc<CompiledPlan>,
        initial_assets: Arc<AudioAssetSnapshot>,
        force_headless: bool,
        vst3_bridge: Option<Arc<Vst3AudioBridge>>,
    ) -> Result<Self, AudioError> {
        Self::start_with_settings(initial_plan, initial_assets, force_headless, vst3_bridge, &AudioSettings::default())
    }

    pub fn start_with_settings(
        initial_plan: Arc<CompiledPlan>,
        initial_assets: Arc<AudioAssetSnapshot>,
        force_headless: bool,
        vst3_bridge: Option<Arc<Vst3AudioBridge>>,
        settings: &AudioSettings,
    ) -> Result<Self, AudioError> {
        let sample_rate = initial_plan.sample_rate.max(8_000);
        let plan_swap = Arc::new(ArcSwap::from_pointee(RealtimePlan::prepare(
            0, initial_plan, initial_assets, vst3_bridge, None,
        )?));

        let (cmd_tx, cmd_rx) = rtrb::RingBuffer::<RealtimeCommand>::new(CMD_RING_CAP);
        let (meter_tx, meter_rx) = rtrb::RingBuffer::<RealtimeMeterFrame>::new(METER_RING_CAP);

        let stop_flag = Arc::new(AtomicBool::new(false));
        let (host_shutdown_tx, host_shutdown_rx) = mpsc::channel::<()>();

        let audio_device_name;
        let output_channels;
        let headless = force_headless || settings.backend == AudioBackend::Headless;
        let allow_fallback = plan_swap.load().graph.cue_outputs.is_empty() && settings.backend == AudioBackend::System
            && settings.output_device.is_none() && settings.buffer_size.is_none() && settings.sample_rate.is_none();
        let settings = settings.clone();
        let buffer_frames = Arc::new(AtomicU32::new(0));
        #[cfg(windows)]
        let asio_capture = Arc::new(Mutex::new(None));
        #[cfg(windows)]
        let capture_ready = Arc::clone(&asio_capture);
        #[cfg(windows)]
        let asio_xruns = Arc::new(AtomicU32::new(0));
        #[cfg(windows)]
        let report_asio_xruns = Arc::clone(&asio_xruns);

        let (ready_tx, ready_rx) = mpsc::channel::<Result<Option<(String, usize)>, String>>();

        let p_clone = Arc::clone(&plan_swap);
        let s_clone = Arc::clone(&stop_flag);
        let reported_frames = Arc::clone(&buffer_frames);

        let handle = std::thread::Builder::new()
            .name("humhum-audio-host".to_string())
            .spawn(move || {
                if headless {
                    let _ = ready_tx.send(Ok(None));
                    run_headless_loop(
                        p_clone,
                        cmd_rx,
                        meter_tx,
                        s_clone,
                        sample_rate,
                    );
                    return;
                }

                #[cfg(windows)]
                if settings.backend == AudioBackend::Asio {
                    let mut stream = match crate::asio::Output::open(&settings, sample_rate) {
                        Ok(stream) => stream,
                        Err(error) => { let _ = ready_tx.send(Err(error)); return; }
                    };
                    if let Ok(mut capture) = capture_ready.lock() {
                        *capture = stream.capture();
                    }
                    let context = OutputContext {
                        plan_swap: p_clone,
                        cmd_rx, meter_tx, sample_rate, buffer_frames: reported_frames,
                    };
                    let (process, _render_thread) = match output_callback::<f32>(context, stream.channels()) {
                        Ok(output) => output,
                        Err(error) => { let _ = ready_tx.send(Err(error)); return; }
                    };
                    if ready_tx.send(Ok(Some((stream.name().into(), stream.channels())))).is_ok() {
                        stream.run(&s_clone, process, |xruns| report_asio_xruns.store(xruns, Ordering::Relaxed));
                    }
                    return;
                }

                #[cfg(windows)]
                if settings.backend == AudioBackend::WasapiExclusive {
                    let stream = crate::wasapi_output::ExclusiveOutput::open(&settings, sample_rate);
                    let mut stream = match stream {
                        Ok(stream) => stream,
                        Err(error) => { let _ = ready_tx.send(Err(error)); return; }
                    };
                    let context = OutputContext {
                        plan_swap: p_clone,
                        cmd_rx, meter_tx, sample_rate, buffer_frames: reported_frames,
                    };
                    let (mut process, _render_thread) = match output_callback::<f32>(context, stream.channels()) {
                        Ok(output) => output,
                        Err(error) => { let _ = ready_tx.send(Err(error)); return; }
                    };
                    let _scheduling = crate::scheduling::ProAudioThread::register();
                    if let Err(error) = stream.start(&mut process) {
                        let _ = ready_tx.send(Err(error));
                        return;
                    }
                    if ready_tx.send(Ok(Some((stream.name().into(), stream.channels())))).is_ok() {
                        stream.run(&s_clone, &mut process);
                    }
                    return;
                }

                match start_cpal_stream(
                    OutputContext {
                        plan_swap: p_clone,
                        cmd_rx, meter_tx, sample_rate, buffer_frames: reported_frames,
                    },
                    &settings,
                ) {
                    Ok((stream, dev_name, channels, _render_thread)) => {
                        if ready_tx.send(Ok(Some((dev_name, channels)))).is_ok() {
                            let _ = host_shutdown_rx.recv();
                        }
                        drop(stream);
                    }
                    Err(err_msg) => {
                        // Graceful degradation when machine has no physical output device
                        let _ = ready_tx.send(Err(err_msg));
                    }
                }
            })
            .map_err(|e| AudioError::Device(e.to_string()))?;

        let mut final_handle = Some(handle);
        if let Ok(status) = ready_rx.recv_timeout(Duration::from_secs(7)) {
            match status {
                Ok(dev_opt) => {
                    output_channels = dev_opt.as_ref().map_or(0, |(_, channels)| *channels);
                    audio_device_name = dev_opt.map(|(name, _)| name);
                }
                Err(error) => {
                    // Spawn headless software ticker as fallback
                    if let Some(h) = final_handle.take() {
                        let _ = h.join();
                    }
                    if !allow_fallback {
                        return Err(AudioError::Device(error));
                    }
                    // A device can fail after its render thread has already consumed the first resource bank.
                    let initial = plan_swap.load_full();
                    plan_swap.store(Arc::new(RealtimePlan::prepare(0, Arc::clone(&initial.graph),
                        Arc::clone(&initial.assets), initial.vst3.clone(), None)?));
                    let (cmd_tx2, cmd_rx2) = rtrb::RingBuffer::<RealtimeCommand>::new(CMD_RING_CAP);
                    let (meter_tx2, meter_rx2) =
                        rtrb::RingBuffer::<RealtimeMeterFrame>::new(METER_RING_CAP);
                    let p2 = Arc::clone(&plan_swap);
                    let s2 = Arc::clone(&stop_flag);
                    let fallback_thread = std::thread::Builder::new()
                        .name("humhum-audio-headless".to_string())
                        .spawn(move || {
                            run_headless_loop(p2, cmd_rx2, meter_tx2, s2, sample_rate);
                        })
                        .map_err(|e| AudioError::Device(e.to_string()))?;
                    return Ok(Self {
                        plan_swap,
                        plan_generation: AtomicU64::new(1),
                        retired_plans: Arc::default(),
                        cmd_tx: Mutex::new(cmd_tx2),
                        meter_rx: Mutex::new(meter_rx2),
                        stop_flag,
                        host_shutdown_tx: None,
                        host_thread: Some(fallback_thread),
                        audio_device_name: None,
                        headless: true, output_channels: 0,
                        sample_rate,
                        buffer_frames,
                        #[cfg(windows)]
                        asio_capture,
                        #[cfg(windows)]
                        asio_xruns,
                    });
                }
            }
        } else {
            stop_flag.store(true, Ordering::Release);
            return Err(AudioError::Device("audio device initialization timed out".into()));
        }

        Ok(Self {
            plan_swap,
            plan_generation: AtomicU64::new(1),
            retired_plans: Arc::default(),
            cmd_tx: Mutex::new(cmd_tx),
            meter_rx: Mutex::new(meter_rx),
            stop_flag,
            host_shutdown_tx: Some(host_shutdown_tx),
            host_thread: final_handle,
            audio_device_name,
            output_channels, headless,
            sample_rate,
            buffer_frames,
            #[cfg(windows)]
            asio_capture,
            #[cfg(windows)]
            asio_xruns,
        })
    }

    /// Atomically replaces the active `CompiledPlan` and keeps old `Arc`s on the control thread
    /// until the audio thread drops its guard (`strong_count == 1`), preventing audio-thread dealloc.
    pub fn swap_plan(&self, new_plan: Arc<CompiledPlan>, new_assets: Arc<AudioAssetSnapshot>) -> Result<(), AudioError> {
        let vst3 = self.plan_swap.load().vst3.clone();
        self.swap_vst3_plan(new_plan, new_assets, vst3)
    }

    fn swap_vst3_plan(
        &self,
        new_plan: Arc<CompiledPlan>,
        new_assets: Arc<AudioAssetSnapshot>,
        vst3: Option<Arc<Vst3AudioBridge>>,
    ) -> Result<(), AudioError> {
        if new_plan.sample_rate != self.sample_rate {
            return Err(AudioError::InvalidGraph("sample rate differs from the running audio engine"));
        }
        check_output_pairs(&new_plan, self.output_channels)?;
        let mut retired = self.retired_plans.lock()
            .map_err(|_| AudioError::Device("audio plan publication lock poisoned".into()))?;
        let generation = self.plan_generation.fetch_add(1, Ordering::Relaxed);
        let next = RealtimePlan::prepare(generation, new_plan, new_assets, vst3, Some(&self.plan_swap.load()))?;
        if let Some(session) = &next.monitor { session.set_latency(next.graph.pdc_report.total_latency_samples); }
        let stop_previous_monitor = next.monitor.is_none();
        let previous = self.plan_swap.swap(Arc::new(next));
        if stop_previous_monitor && let Some(session) = &previous.monitor { session.stop(); }
        retired.push(previous);
        Ok(())
    }

    fn rebind_media(&self, expected: &Arc<CompiledPlan>, plan: Arc<CompiledPlan>, assets: Arc<AudioAssetSnapshot>) -> Result<MediaRebindReceipt, AudioError> {
        let mut retired = self.retired_plans.lock().map_err(|_| AudioError::Device("audio plan publication lock poisoned".into()))?;
        let current = self.plan_swap.load_full();
        if !Arc::ptr_eq(expected, &current.graph) {
            return Err(AudioError::InvalidGraph("media rebind targets an obsolete plan"));
        }
        let mut check = (**expected).clone();
        for (original, updated) in check.audio_clips.iter_mut().zip(&plan.audio_clips) {
            original.file_path.clone_from(&updated.file_path);
        }
        if check != *plan {
            return Err(AudioError::InvalidGraph("media rebind can only change audio clip file paths"));
        }
        assets.prepare_rebind(&current.assets)?;
        let mut binding = current.media_binding.clone();
        binding.sequence = binding.sequence.checked_add(1).ok_or(AudioError::InvalidGraph("media publication sequence exhausted"))?;
        let next = RealtimePlan {
            generation: current.generation, graph: plan, assets: Arc::clone(&assets), media_binding: binding.clone(),
            capture_clock: Arc::clone(&current.capture_clock), monitor: current.monitor.clone(), jam: Arc::clone(&current.jam),
            resources: Arc::clone(&current.resources), vst3: current.vst3.clone(),
        };
        retired.push(self.plan_swap.swap(Arc::new(next)));
        let active = assets.reader_lifetime();
        let readers = retired.readers.iter().filter(|reader| !active.as_ref().is_some_and(|next| reader.ptr_eq(next))).cloned().collect();
        Ok(MediaRebindReceipt { binding, stopped: Arc::clone(&self.stop_flag), retired: Arc::downgrade(&self.retired_plans), readers })
    }

    pub fn reclaim_garbage(&self) {
        drop(self.take_garbage());
    }

    pub fn start_monitoring(&self, tracks: &[humhum_schema::TrackId]) -> Result<MonitorIngress, AudioError> {
        let mut retired = self.retired_plans.lock()
            .map_err(|_| AudioError::Device("audio plan publication lock poisoned".into()))?;
        let current = self.plan_swap.load_full();
        let (session, ingress) = MonitorSession::new(&current.graph, tracks, Arc::clone(&self.buffer_frames))?;
        let next = RealtimePlan { media_binding: current.media_binding.clone(), capture_clock: Arc::clone(&current.capture_clock), jam: Arc::clone(&current.jam), generation: current.generation, graph: Arc::clone(&current.graph),
            assets: Arc::clone(&current.assets), vst3: current.vst3.clone(), resources: Arc::clone(&current.resources),
            monitor: Some(session) };
        retired.push(self.plan_swap.swap(Arc::new(next)));
        if let Some(old) = &current.monitor { old.stop(); }
        Ok(ingress)
    }

    pub fn stop_monitoring(&self) {
        if let Some(session) = &self.plan_swap.load().monitor { session.stop(); }
    }

    fn take_garbage(&self) -> Vec<Arc<RealtimePlan>> {
        self.plan_swap.load().resources.reclaim();
        self.retired_plans.lock().map(|mut queue| take_retired(&mut queue.plans)).unwrap_or_default()
    }

    pub fn send_transport(&self, cmd: TransportCommand) -> Result<(), AudioError> {
        let plan=self.plan_swap.load_full();
        match cmd {
            TransportCommand::Seek {beat} => plan.assets.prepare_seek(plan.graph.tempo_map.beat_to_sample(beat))?,
            TransportCommand::Stop => plan.assets.prepare_seek(0)?,
            TransportCommand::SetLoop {enabled,range} => {
                let target=range.map(|r|plan.graph.tempo_map.beat_to_sample(r.start_beat))
                    .or_else(||plan.graph.loop_range_samples.map(|(start,_)|start));
                plan.assets.set_loop(if enabled {target} else {None})?;
            }
            TransportCommand::Play => plan.assets.prime(plan.assets.stream_position())?,
            _=>{}
        }
        let mut tx = self
            .cmd_tx
            .lock()
            .map_err(|_| AudioError::Device("command queue poisoned".into()))?;
        tx.push(RealtimeCommand::Transport(cmd))
            .map_err(|_| AudioError::Device("transport command ring full".into()))
    }

    fn control_jam(&self, request:humhum_schema::creation::JamRequest, global:&humhum_schema::GlobalContext)
        -> Result<humhum_schema::creation::JamReport,AudioError> {
        use crate::jam::{Message,Pattern};
        use humhum_schema::creation::JamAction;
        let plan=self.plan_swap.load_full();
        let log=&plan.jam;
        let id=request.id;
        let fail=|message:&str|AudioError::Device(message.to_owned());
        let active=log.active.load(Ordering::Acquire);
        let same=id!=0 && log.id.load(Ordering::Acquire)==id;
        let msg=match request.action {
            JamAction::Start{start_beat} if !active && id!=0 && !same && start_beat.is_finite() && (0.0..=1_000_000.).contains(&start_beat)=>
                Message::Begin{id,beat:start_beat,pattern:Pattern::prepare(global,start_beat,0,60),generation:plan.generation},
            JamAction::Read if same => return Ok(log.report(self.sample_rate,true)),
            JamAction::Prepare if same && active => {
                let bar=log.bar.load(Ordering::Acquire)+1;
                let beat=f64::from_bits(log.next_beat.load(Ordering::Acquire));
                Message::Prepare{id,bar,pattern:Pattern::prepare(global,beat,log.attacks.load(Ordering::Relaxed),log.last_key.load(Ordering::Relaxed))}
            }
            JamAction::Key{pitch,velocity} if same && active && pitch<=127 && velocity<=127 =>Message::Key{id,pitch,velocity},
            JamAction::Stop if same && active=>Message::Stop{id},
            JamAction::Stop|JamAction::Prepare if same && !active=>return Ok(log.report(self.sample_rate,true)),
            _=>return Err(fail("Jam 会话或输入无效，或已有会话在运行")),
        };
        self.cmd_tx.lock().map_err(|_|fail("Jam 队列不可用"))?.push(RealtimeCommand::Jam(msg)).map_err(|_|fail("Jam 输入队列已满"))?;
        if matches!(msg,Message::Begin{..}|Message::Stop{..}) {
            let wait=Instant::now();
            while if matches!(msg,Message::Stop{..}){log.active.load(Ordering::Acquire)}else{log.id.load(Ordering::Acquire)!=id} {
                if wait.elapsed()>Duration::from_secs(1){return Err(fail("音频引擎未确认 Jam 切换"));}
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        Ok(log.report(self.sample_rate,matches!(msg,Message::Stop{..})))
    }

    fn control_phrase(&self, command: &PhraseAudition, playhead: f64) -> Result<u32, AudioError> {
        let mut tx = self.cmd_tx.lock().map_err(|_| AudioError::Device("command queue poisoned".into()))?;
        let queue_full = || AudioError::Device("transport command ring full".into());
        match command {
            PhraseAudition::Stop { id } => {
                tx.push(RealtimeCommand::PhraseStop(id.as_u128())).map_err(|_| queue_full())?;
                Ok(0)
            }
            PhraseAudition::Start { id, track_id, start_beat, duration_beats, notes } => {
                let current = self.plan_swap.load();
                let (events, total_frames) = phrase::prepare(&current.graph, *track_id, start_beat.unwrap_or(playhead), *duration_beats, notes)?;
                let id = id.as_u128();
                let start = PhraseStart { id, generation: current.generation, track_id: *track_id, total_frames };
                let mut commands = Vec::with_capacity(1 + events.len());
                commands.push(RealtimeCommand::PhraseBegin(start));
                commands.extend(events.into_iter().map(|event| RealtimeCommand::PhraseEvent(id, event)));
                tx.push_entire_slice(&commands).map_err(|_| queue_full())?;
                Ok((total_frames * 1000).div_ceil(u64::from(self.sample_rate)) as u32)
            }
        }
    }

    #[must_use]
    pub fn poll_latest_telemetry(&self) -> Option<RealtimeMeterFrame> {
        let mut rx = self.meter_rx.lock().ok()?;
        let mut latest = None;
        while let Ok(frame) = rx.pop() {
            latest = Some(frame);
        }
        #[cfg(windows)]
        if let Some(frame) = &mut latest {
            frame.xrun_count += u64::from(self.asio_xruns.load(Ordering::Relaxed));
        }
        latest
    }

    #[must_use]
    pub fn audio_device_name(&self) -> Option<&str> {
        self.audio_device_name.as_deref()
    }

    #[must_use]
    pub fn is_headless(&self) -> bool {
        self.headless
    }

    #[must_use]
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn buffer_frames(&self) -> u32 {
        self.buffer_frames.load(Ordering::Relaxed)
    }
}

impl Drop for RealtimeAudioEngine {
    fn drop(&mut self) {
        self.stop_monitoring();
        self.stop_flag.store(true, Ordering::Release);
        if let Some(tx) = self.host_shutdown_tx.take() {
            let _ = tx.send(());
        }
        if let Some(h) = self.host_thread.take() {
            let _ = h.join();
        }
    }
}

fn take_retired<T>(queue: &mut VecDeque<Arc<T>>) -> Vec<Arc<T>> {
    let ready = queue.iter().take_while(|item| Arc::strong_count(item) == 1).count();
    queue.drain(..ready).collect()
}

fn drain_commands(
    commands: &mut rtrb::Consumer<RealtimeCommand>,
    cursor: &mut TransportCursor,
    executor: &mut AudioGraphExecutor,
    plan: &RealtimePlan,
) -> bool {
    let mut rebuffer = false;
    if executor.jam.running() && executor.jam.generation!=plan.generation {executor.jam.stop(&plan.jam);}
    if executor.phrase.current().is_some_and(|start| start.generation != plan.generation) {
        executor.release_all_notes();
        rebuffer = true;
    }
    while let Ok(command) = commands.pop() {
        match command {
            RealtimeCommand::Jam(msg)=>executor.jam.command(msg,&plan.graph,&plan.jam,plan.generation,cursor.is_playing),
            RealtimeCommand::BeginRecord(ticket, playback) if plan.capture_clock.begin(ticket) => {
                executor.jam.stop(&plan.jam);
                executor.release_all_notes();
                cursor.sample_pos = plan.graph.tempo_map.beat_to_sample(playback.start_beat);
                cursor.loop_enabled = playback.cycle.is_some();
                cursor.loop_range_override = playback.cycle;
                cursor.is_playing = true;
                executor.start_count_in(playback);
                rebuffer = true;
            }
            RealtimeCommand::Transport(command) => {
                if matches!(command,TransportCommand::Play|TransportCommand::Stop|TransportCommand::Panic) {executor.jam.stop(&plan.jam);}
                rebuffer |= !matches!(command, TransportCommand::SetMonitor { .. } | TransportCommand::SetLoop { .. } | TransportCommand::SetMetronome { .. });
                apply_transport_cmd(command, cursor, executor, &plan.graph);
            }
            RealtimeCommand::Automation(value) => executor.live_automation = value,
            RealtimeCommand::LiveParam(cmd) => executor.apply_live_param(cmd),
            RealtimeCommand::PhraseBegin(start) if !cursor.is_playing && start.generation == plan.generation => {
                executor.start_phrase(start);
                rebuffer = true;
            }
            RealtimeCommand::PhraseEvent(id, event) if executor.phrase.current().is_some_and(|start| start.id == id) => {
                executor.phrase.push(event);
            }
            RealtimeCommand::PhraseStop(id) if executor.phrase.current().is_some_and(|start| start.id == id) => {
                executor.release_all_notes();
                rebuffer = true;
            }
            _ => {}
        }
    }
    rebuffer
}

fn apply_transport_cmd(
    cmd: TransportCommand,
    cursor: &mut TransportCursor,
    executor: &mut AudioGraphExecutor,
    plan: &CompiledPlan,
) {
    if matches!(cmd, TransportCommand::Stop | TransportCommand::Pause | TransportCommand::Seek { .. }) {
        executor.cancel_count_in();
    }
    match cmd {
        TransportCommand::Play => {
            if executor.phrase.current().is_some() { executor.release_all_notes(); }
            if let Some((ls, le)) = crate::runtime::effective_loop_bounds(cursor, plan) {
                if cursor.sample_pos < ls || cursor.sample_pos >= le {
                    cursor.sample_pos = ls;
                    executor.release_all_notes();
                }
            } else if !cursor.is_recording && cursor.sample_pos >= plan.playback_end_samples {
                cursor.sample_pos = 0;
                executor.release_all_notes();
            }
            cursor.is_playing = true;
        }
        TransportCommand::Pause => {
            cursor.is_playing = false;
            executor.release_all_notes();
        }
        TransportCommand::Stop => {
            cursor.is_playing = false;
            cursor.sample_pos = 0;
            executor.reset_all_voices_and_state();
        }
        TransportCommand::Seek { beat } => {
            cursor.sample_pos = plan.tempo_map.beat_to_sample(beat.max(0.0));
            executor.release_all_notes();
        }
        TransportCommand::SetLoop { enabled, range } => {
            cursor.loop_enabled = enabled;
            cursor.loop_range_override = range;
        }
        TransportCommand::SetMonitor {track_id,mute,solo,..} => executor.monitor_track(track_id,mute,solo,cursor.is_playing),
        TransportCommand::SetMetronome { enabled } => executor.set_metronome(enabled),
        TransportCommand::TestTone { duration_ms } => executor.test_tone(duration_ms),
        TransportCommand::Panic => executor.reset_all_voices_and_state(),
        TransportCommand::AuditionNote {
            track_id,
            pitch,
            velocity,
            duration_ms,
        } => {
            if executor.phrase.current().is_some() { executor.release_all_notes(); }
            executor.trigger_audition_note(track_id, pitch, velocity, duration_ms);
        }
    }
}

fn bind_audio_plan(
    executor: &mut AudioGraphExecutor,
    active: &mut Option<Arc<RealtimePlan>>,
    next: &Arc<RealtimePlan>,
) {
    if active.as_ref().is_some_and(|current| Arc::ptr_eq(current, next)) {
        return;
    }
    // The previous plan pins the old routing until the executor releases it.
    let previous = active.as_ref().and_then(|plan| plan.monitor.as_ref());
    if !matches!((previous, &next.monitor), (Some(old), Some(new)) if Arc::ptr_eq(old, new)) {
        if let Some(old) = active.as_ref()
            && let Some(session) = &old.monitor
        {
            executor.cleanup_monitor(&old.graph, true);
            if let Some(receiver) = executor.monitor.take() { session.retire(receiver); }
        }
        executor.monitor = next.monitor.as_ref().and_then(|session| session.take());
    }
    next.resources.install(executor);
    executor.set_vst3_bridge(next.vst3.clone());
    *active = Some(Arc::clone(next));
    next.media_binding.adopted.store(next.media_binding.sequence, Ordering::Release);
}

fn run_headless_loop(
    plan_swap: Arc<ArcSwap<RealtimePlan>>,
    cmd_rx: rtrb::Consumer<RealtimeCommand>,
    meter_tx: rtrb::Producer<RealtimeMeterFrame>,
    stop_flag: Arc<AtomicBool>,
    sample_rate: u32,
) {
    run_render_loop(OutputContext { plan_swap, cmd_rx, meter_tx, sample_rate, buffer_frames: Arc::new(AtomicU32::new(0)) }, &stop_flag, None);
}

struct OutputContext {
    plan_swap: Arc<ArcSwap<RealtimePlan>>,
    cmd_rx: rtrb::Consumer<RealtimeCommand>,
    meter_tx: rtrb::Producer<RealtimeMeterFrame>,
    sample_rate: u32,
    buffer_frames: Arc<AtomicU32>,
}

fn check_output_pairs(plan: &CompiledPlan, channels: usize) -> Result<(), AudioError> {
    if channels > 0 && let Some(&(pair, _)) = plan.cue_outputs.iter().find(|&&(pair, _)| usize::from(pair) * 2 > channels) {
        return Err(AudioError::Device(format!("cue pair {pair} requires {} output channels; active device has {channels}", pair * 2)));
    }
    Ok(())
}

fn start_cpal_stream(context: OutputContext, settings: &AudioSettings) -> Result<(cpal::Stream, String, usize, OutputRenderThread), String> {
    let host = crate::device::select_host(settings.backend)?;
    let device = crate::device::output_device(&host, settings.output_device.as_deref())?;
    let device_name = device.description().map(|description| description.name().into()).unwrap_or_else(|_| "Default Output".into());
    let desired_sr = context.sample_rate;
    let default = device.default_output_config().map_err(|error| error.to_string())?;
    // Open all available output pairs once so route changes need no device restart.
    let supported = device.supported_output_configs().map_err(|error| error.to_string())?
        .filter(|config| (config.min_sample_rate()..=config.max_sample_rate()).contains(&desired_sr))
        .filter(|config| matches!(config.sample_format(), cpal::SampleFormat::F32 | cpal::SampleFormat::F64 | cpal::SampleFormat::I16
            | cpal::SampleFormat::I32 | cpal::SampleFormat::I24 | cpal::SampleFormat::U16))
        .max_by_key(|config| (config.channels().min(16), config.sample_format() == default.sample_format(), std::cmp::Reverse(config.channels())))
        .map(|config| config.with_sample_rate(desired_sr))
        .ok_or_else(|| format!("Device does not support {desired_sr} Hz in a supported PCM format"))?;
    let channels = usize::from(supported.channels());
    let sample_format = supported.sample_format();
    let mut config: cpal::StreamConfig = supported.into();
    if let Some(frames) = settings.buffer_size {
        config.buffer_size = cpal::BufferSize::Fixed(frames);
    }
    let (stream, render_thread) = match sample_format {
        cpal::SampleFormat::F32 => build_typed_stream::<f32>(&device, config, context),
        cpal::SampleFormat::F64 => build_typed_stream::<f64>(&device, config, context),
        cpal::SampleFormat::I16 => build_typed_stream::<i16>(&device, config, context),
        cpal::SampleFormat::I32 => build_typed_stream::<i32>(&device, config, context),
        cpal::SampleFormat::I24 => build_typed_stream::<cpal::I24>(&device, config, context),
        cpal::SampleFormat::U16 => build_typed_stream::<u16>(&device, config, context),
        other => return Err(format!("Unsupported output sample format: {other:?}")),
    }?;
    stream.play().map_err(|error| error.to_string())?;
    Ok((stream, device_name, channels, render_thread))
}

fn build_typed_stream<T>(device: &cpal::Device, config: cpal::StreamConfig, context: OutputContext) -> Result<(cpal::Stream, OutputRenderThread), String>
where T: cpal::SizedSample + cpal::FromSample<f32> + 'static,
{
    let (mut render, render_thread) = output_callback::<T>(context, config.channels.max(1) as usize)?;
    let stream = device.build_output_stream(config, move |data: &mut [T], _| render(data), |_| {}, None)
        .map_err(|error| error.to_string())?;
    Ok((stream, render_thread))
}

const OUTPUT_RING_BLOCKS: usize = 256;

struct DeviceBlock {
    cue: Ports<VST3_REALTIME_FRAMES>,
    epoch: u64,
    left: [f32; VST3_REALTIME_FRAMES],
    right: [f32; VST3_REALTIME_FRAMES],
}

impl DeviceBlock {
    fn write_frame<T: cpal::FromSample<f32>>(&self, frame: &mut [T], offset: usize) {
        let left = self.left[offset];
        let right = self.right[offset];
        if let [mono] = frame {
            *mono = T::from_sample_((left + right) * 0.5);
            return;
        }
        for (channel, value) in frame.iter_mut().enumerate() {
            let sample = match channel {
                0 => left,
                1 => right,
                _ => {
                    let bus = channel / 2 - 1;
                    self.cue.audio.get(bus).filter(|_| self.cue.mask & (2 << bus) != 0)
                        .map_or(0.0, |port| if channel % 2 == 0 { port.left[offset] } else { port.right[offset] })
                }
            };
            *value = T::from_sample_(sample);
        }
    }
}

struct OutputRelay {
    blocks: rtrb::Producer<DeviceBlock>,
    epoch: Arc<AtomicU64>,
    xruns: Arc<AtomicU64>,
}

struct OutputRenderThread {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for OutputRenderThread {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() { let _ = thread.join(); }
    }
}

fn output_callback<T>(context: OutputContext, ch: usize) -> Result<(impl FnMut(&mut [T]) + Send, OutputRenderThread), String>
where T: cpal::SizedSample + cpal::FromSample<f32>,
{
    check_output_pairs(&context.plan_swap.load().graph, ch).map_err(|error| error.to_string())?;
    let (blocks, mut input) = rtrb::RingBuffer::<DeviceBlock>::new(OUTPUT_RING_BLOCKS);
    let epoch = Arc::new(AtomicU64::new(0));
    let xruns = Arc::new(AtomicU64::new(0));
    let relay = OutputRelay { blocks, epoch: Arc::clone(&epoch), xruns: Arc::clone(&xruns) };
    let buffer_frames = Arc::clone(&context.buffer_frames);
    let stop = Arc::new(AtomicBool::new(false));
    let stop_render = Arc::clone(&stop);
    let thread = std::thread::Builder::new().name("humhum-render".into())
        .spawn(move || run_render_loop(context, &stop_render, Some(relay))).map_err(|error| error.to_string())?;
    let mut active_epoch = 0;
    let mut buffered: Option<DeviceBlock> = None;
    let mut block_offset = 0usize;
    let mut primed = false;
    let callback = move |data: &mut [T]| {
        let total_frames = data.len() / ch;
        buffer_frames.store(total_frames as u32, Ordering::Relaxed);
        let current_epoch = epoch.load(Ordering::Acquire);
        if current_epoch != active_epoch {
            active_epoch = current_epoch;
            buffered = None;
            primed = false;
        }
        if buffered.is_none() {
            while let Ok(block) = input.pop() {
                if block.epoch == active_epoch {
                    buffered = Some(block);
                    block_offset = 0;
                    break;
                }
            }
        }
        if !primed {
            let buffered_frames = input.slots() * VST3_REALTIME_FRAMES
                + buffered.as_ref().map_or(0, |_| VST3_REALTIME_FRAMES - block_offset);
            primed = buffered_frames >= total_frames;
        }
        let mut missed = false;
        for frame in data.chunks_exact_mut(ch) {
            if primed {
                if buffered.is_none() && let Ok(block) = input.pop() && block.epoch == active_epoch {
                    buffered = Some(block);
                    block_offset = 0;
                }
                if let Some(block) = &buffered {
                    block.write_frame(frame, block_offset);
                    block_offset += 1;
                    if block_offset == VST3_REALTIME_FRAMES { buffered = None; }
                    continue;
                }
                missed = true;
            }
            frame.fill(T::from_sample(0.0));
        }
        if missed {
            xruns.fetch_add(1, Ordering::Relaxed);
            primed = false;
        }
    };
    Ok((callback, OutputRenderThread { stop, thread: Some(thread) }))
}

fn render_wakeup(clock: &mut Instant, started: Instant, period: Duration, has_device: bool) -> Instant {
    *clock += period;
    // During catch-up the VST sandbox still needs time to publish each block's reply.
    let wake = (*clock).max(started + period / 2);
    // The device consumes its own clock. The software transport must retain its absolute
    // phase so an OS scheduling delay cannot permanently slow the project down.
    if has_device { *clock = wake; }
    wake
}

fn run_render_loop(context: OutputContext, stop: &AtomicBool, mut relay: Option<OutputRelay>) {
    let OutputContext { plan_swap, mut cmd_rx, mut meter_tx, sample_rate, buffer_frames } = context;
    let mut executor = AudioGraphExecutor::before_first_plan(sample_rate);
    // ArcSwap may allocate its per-thread debt slot on the first read.
    drop(plan_swap.load());
    let _scheduling = relay.as_ref().map(|_| crate::scheduling::ProAudioThread::register());
    let mut active_plan = None;
    let mut cursor = TransportCursor::default();
    let mut meter = RealtimeMeterFrame::default();
    let mut samples_until_meter = 0usize;
    let meter_interval = (sample_rate / 60).max(256) as usize;
    let period = Duration::from_secs_f64(VST3_REALTIME_FRAMES as f64 / f64::from(sample_rate));
    let mut next_tick = Instant::now();
    let mut epoch = 0u64;
    while !stop.load(Ordering::Acquire) {
        let started = Instant::now();
        let plan_guard = plan_swap.load();
        bind_audio_plan(&mut executor, &mut active_plan, &plan_guard);
        if drain_commands(&mut cmd_rx, &mut cursor, &mut executor, &plan_guard) && let Some(relay) = &relay {
            epoch = epoch.wrapping_add(1);
            relay.epoch.store(epoch, Ordering::Release);
        }
        let prebuffer = (buffer_frames.load(Ordering::Relaxed) as usize).div_ceil(VST3_REALTIME_FRAMES).saturating_add(2).min(OUTPUT_RING_BLOCKS);
        if relay.as_ref().is_none_or(|output| output.blocks.slots() > OUTPUT_RING_BLOCKS - prebuffer) {
            cursor.is_recording = plan_guard.capture_clock.is_recording();
            let mut block = DeviceBlock { cue: Ports::default(), epoch, left: [0.0; VST3_REALTIME_FRAMES], right: [0.0; VST3_REALTIME_FRAMES] };
            executor.process_block(&plan_guard.graph, &plan_guard.assets, &mut cursor, &mut block.left, &mut block.right, &mut meter);
            executor.jam.render(&plan_guard.graph,&plan_guard.jam,&mut block.left,&mut block.right);
            if let Some(output) = &mut relay {
                block.cue.mask = executor.cue.mask;
                for (idx, dst) in block.cue.audio.iter_mut().enumerate() {
                    if block.cue.mask & (2 << idx) != 0 {
                        let src = &executor.cue.audio[idx];
                        dst.left.copy_from_slice(&src.left[..VST3_REALTIME_FRAMES]);
                        dst.right.copy_from_slice(&src.right[..VST3_REALTIME_FRAMES]);
                    }
                }
                let _ = output.blocks.push(block);
                meter.xrun_count = output.xruns.load(Ordering::Relaxed);
            }
            meter.cpu_load = (started.elapsed().as_secs_f32() / period.as_secs_f32()).clamp(0.0, 2.0);
            samples_until_meter += VST3_REALTIME_FRAMES;
            if samples_until_meter >= meter_interval {
                samples_until_meter -= meter_interval;
                let _ = meter_tx.push(meter);
            }
        }
        drop(plan_guard);
        let wake = render_wakeup(&mut next_tick, started, period, relay.is_some());
        std::thread::sleep(wake.saturating_duration_since(Instant::now()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MAX_BLOCK_SIZE;
    use humhum_compiler::RawMidiKind;

    #[test]
    fn headless_transport_recovers_its_wall_clock_phase_after_a_stall() {
        let origin = Instant::now();
        let period = Duration::from_millis(2);
        let mut clock = origin;
        let mut actual = origin + 7 * period;
        for _ in 0..20 {
            let next = render_wakeup(&mut clock, actual, period, false);
            assert!(next >= actual + period / 2);
            actual = next;
        }
        assert_eq!(actual, origin + 20 * period);
        let device_late = actual + period * 7;
        assert_eq!(render_wakeup(&mut clock, device_late, period, true), device_late + period / 2);
        assert_eq!(clock, device_late + period / 2);
    }

    #[test]
    fn physical_output_maps_master_and_cues_only_to_the_selected_channels() {
        let mut block = DeviceBlock { epoch: 0, left: [0.25; 128], right: [-0.5; 128], cue: Ports::default() };
        block.cue.mask = 4;
        block.cue.audio[1].left[17] = -0.75;
        block.cue.audio[1].right[17] = 0.125;
        let mut output = [1.; 8];
        crate::rt_test_alloc::without_heap(|| block.write_frame(&mut output, 17));
        assert_eq!(output, [0.25,-0.5,0.,0.,-0.75,0.125,0.,0.]);
        let mut mono = [1.];
        block.write_frame(&mut mono, 17);
        assert_eq!(mono, [-0.125]);
    }

    #[test]
    fn routed_bus_probe_bounces_sidechain_main_aux_and_pre_fader_cue() {
        use humhum_schema::{AudioClip, Clip, ClipContent, ClipId, DspKind, DspNodeId, DspSlot, PluginInstanceId, SoundSource, TrackId, TrackKind, Vst3PluginConfig};
        use humhum_schema::routing::AudioRoute;
        let root = tempfile::tempdir().unwrap();
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../workers/vst3-juce-worker/build/HumHumBusProbe_artefacts/Release/VST3/HumHum Bus Probe.vst3");
        let worker = Arc::new(humhum_worker_ipc::Vst3WorkerProcess::spawn(48_000).unwrap());
        let loaded = worker.load_plugin_with_class_id(0, fixture.to_string_lossy().into_owned(), None, None, true).unwrap();
        let mut state = humhum_schema::ProjectState::new("Port probe");
        state.master.dsp_chain.clear();
        state.master.volume_db = 0.0;
        let make_track = |name: &str, sample: [f32; 2]| {
            let path = root.path().join(format!("{name}.wav"));
            let mut writer = hound::WavWriter::create(&path, hound::WavSpec {channels:2,sample_rate:48_000,bits_per_sample:32,sample_format:hound::SampleFormat::Float}).unwrap();
            for _ in 0..512 { for value in sample { writer.write_sample(value).unwrap(); } }
            writer.finalize().unwrap();
            let mut track = humhum_state::create_demo_project().tracks.remove(0);
            track.id = TrackId::new(); track.kind = TrackKind::Audio; track.source = SoundSource::AudioPlayer;
            track.mixer = Default::default(); track.mixer.volume_db = 0.0; track.dsp_chain.clear(); track.sends.clear();
            track.clips = vec![Clip {id:ClipId::new(), name:name.into(),start_beat:0.,duration_beats:1.,muted:false,
                content: ClipContent::Audio(AudioClip {generation: None, warp:None,file_path:path.to_string_lossy().into_owned(),trim_start_sec:0.,gain_db:0.,
                    fade_in_ms:0.,fade_out_ms:0.,source_window:None})}]; track
        };
        let mut main = make_track("main", [0.25,-0.5]);
        let mut key = make_track("key", [-0.0625,0.125]);
        let (main_id, key_id) = (main.id, key.id);
        let id = PluginInstanceId::new();
        main.dsp_chain.push(DspSlot { id: DspNodeId::new(), enabled: true, kind: DspKind::ExternalVst3(Vst3PluginConfig {
            instance_id:id,plugin_id:"probe".into(),class_id:Some(loaded.class_id),installation_id:"fixture".into(),plugin_path:String::new(),
            plugin_name:"Probe".into(),vendor:"humhum".into(),is_instrument:false,reported_latency_samples:0,state_blob:None,instrument_selection:None}) });
        key.mixer.volume_db = -120.;
        let mut bus = key.clone(); bus.id = TrackId::new(); bus.kind = TrackKind::Bus; bus.source = SoundSource::None;
        bus.clips.clear(); bus.mixer.volume_db = -6.0206;
        let bus_id = bus.id;
        state.tracks = vec![main,key,bus];
        state.audio_routes = vec![AudioRoute::Sidechain {source_track:key_id,instance_id:id,bus_index:1,pre_fader:true,gain_db:0.},
            AudioRoute::PluginOutput {instance_id:id,bus_index:1,target_bus:bus_id},
            AudioRoute::Cue {source_track:key_id, output_pair:2,pre_fader:true,gain_db:0.}];
        let mut ctx = humhum_compiler::Vst3CompileContext::default(); ctx.slots.insert(id,(0,0)); ctx.buses.insert(id,loaded.buses);
        let plan = humhum_compiler::compile_with_vst3(&state,1,&Default::default(),Some(&ctx)).unwrap();
        assert!(check_output_pairs(&plan,2).is_err());
        assert!(check_output_pairs(&plan,4).is_ok());
        let assets = crate::AudioAssetCache::default().prepare_snapshot(&plan.audio_clips,48_000).unwrap();
        let mut engine = AudioGraphExecutor::prepare(&plan,Some(Arc::new(Vst3AudioBridge::with_worker(worker))),true).unwrap();
        let mut cursor = TransportCursor { is_playing:true, loop_enabled:true,
            loop_range_override:Some(humhum_schema::BeatRange {start_beat:0.,end_beat:plan.tempo_map.sample_to_beat(61)}), ..Default::default() };
        let (mut l,mut r)=([0.;128],[0.;128]);
        engine.process_block(&plan,&assets,&mut cursor,&mut l,&mut r,&mut RealtimeMeterFrame::default());
        for (samples, value) in [(&l[..], 0.0625), (&r[..], -0.125),
            (&engine.cue.audio[0].left[..128], -0.0625), (&engine.cue.audio[0].right[..128], 0.125)] {
            assert!(samples.iter().all(|sample| (sample-value).abs() < 1e-5), "expected {value}, got {samples:?}");
        }
        let idx = plan.track_metas.iter().find(|meta| meta.track_id==main_id).unwrap().output_buffer_idx.unwrap();
        assert!((engine.track_buffer_slice(idx,1).unwrap().0[0]+0.0625).abs()<1e-6);
        cursor.is_playing = false;
        engine.process_block(&plan,&assets,&mut cursor,&mut l,&mut r,&mut RealtimeMeterFrame::default());
        assert_eq!(engine.cue.audio[0].left[..128],[0.;128]);
    }

    #[test]
    fn paused_monitoring_uses_track_fx_bus_master_and_never_enters_the_offline_graph() {
        use humhum_schema::{DspKind, DspNodeId, DspSlot, GainParams, OutputTarget, SoundSource, TrackId, TrackKind};
        let mut state = humhum_state::create_demo_project();
        state.tracks.truncate(1);
        state.master.volume_db = 0.0;
        state.master.dsp_chain.clear();
        let audio = &mut state.tracks[0];
        audio.kind = TrackKind::Audio;
        audio.source = SoundSource::AudioPlayer;
        audio.clips.clear();
        audio.sends.clear();
        audio.mixer = Default::default();
        audio.mixer.volume_db = 0.0;
        let half = || DspSlot { id: DspNodeId::new(), enabled: true,
            kind: DspKind::Gain(GainParams { gain_db: -6.0206, pan: 0.0 }) };
        audio.dsp_chain = vec![half()];
        let id = audio.id;
        let mut bus = audio.clone();
        bus.id = TrackId::new();
        bus.kind = TrackKind::Bus;
        bus.source = SoundSource::None;
        bus.dsp_chain = vec![half()];
        audio.mixer.output_target = OutputTarget::Bus { bus_id: bus.id };
        state.tracks.push(bus);
        let graph = Arc::new(humhum_compiler::compile(&state, 1, &Default::default()).unwrap());
        let assets = Arc::new(AudioAssetSnapshot::default());
        let (session, mut ingress) = MonitorSession::new(&graph, &[id], Arc::new(AtomicU32::new(128))).unwrap();
        let mut plan = RealtimePlan::prepare(1, Arc::clone(&graph), Arc::clone(&assets), None, None).unwrap();
        plan.monitor = Some(session);
        let mut live = AudioGraphExecutor::before_first_plan(graph.sample_rate);
        let mut active = None;
        bind_audio_plan(&mut live, &mut active, &Arc::new(plan));
        for _ in 0..64 { assert!(ingress.push_audio(id, [0.5, -0.25])); }
        let mut cursor = TransportCursor { sample_pos: 12345, ..Default::default() };
        let (mut left, mut right) = ([0.0; 128], [0.0; 128]);
        let mut meter = RealtimeMeterFrame::default();
        crate::rt_test_alloc::without_heap(|| live.process_block(&graph, &assets, &mut cursor, &mut left, &mut right, &mut meter));
        assert!((left[0] - 0.125).abs() < 0.0001);
        assert!((right[63] + 0.0625).abs() < 0.0001);
        assert_eq!(left[64..], [0.0; 64]);
        assert_eq!(cursor.sample_pos, 12345);
        assert_eq!(ingress.stats().underrun_frames, 64);
        assert_eq!(ingress.stats().queued_frames, 0);
        assert_eq!(ingress.stats().output_buffer_frames, 128);
        let mut offline = AudioGraphExecutor::prepare(&graph, None, true).unwrap();
        cursor.is_playing = true;
        offline.process_block(&graph, &assets, &mut cursor, &mut left, &mut right, &mut meter);
        assert_eq!(left, [0.0; 128]);
    }

    #[test]
    fn paused_live_midi_sounds_and_dropped_ingress_releases_sustained_notes() {
        let mut state = humhum_state::create_demo_project();
        state.tracks.truncate(1);
        state.tracks[0].clips.clear();
        state.tracks[0].sends.clear();
        state.tracks[0].dsp_chain.clear();
        state.tracks[0].mixer.output_target = humhum_schema::OutputTarget::Master;
        state.master.dsp_chain.clear();
        let id = state.tracks[0].id;
        let graph = humhum_compiler::compile(&state, 1, &Default::default()).unwrap();
        let (session, mut ingress) = MonitorSession::new(&graph, &[id], Arc::new(AtomicU32::new(128))).unwrap();
        let mut live = AudioGraphExecutor::prepare(&graph, None, false).unwrap();
        live.monitor = session.take();
        let mut cursor = TransportCursor::default();
        let assets = AudioAssetSnapshot::default();
        let mut meter = RealtimeMeterFrame::default();
        assert!(ingress.push_midi(id, [0xb3, 64, 127]));
        assert!(ingress.push_midi(id, [0x93, 60, 110]));
        let (mut left, mut right) = ([0.0; 128], [0.0; 128]);
        crate::rt_test_alloc::without_heap(|| live.process_block(&graph, &assets, &mut cursor, &mut left, &mut right, &mut meter));
        assert!(left.iter().any(|v| v.abs() > 0.0001));
        assert!(ingress.push_midi(id, [0x83, 60, 0]));
        crate::rt_test_alloc::without_heap(|| live.process_block(&graph, &assets, &mut cursor, &mut left, &mut right, &mut meter));
        assert_eq!(cursor.sample_pos, 0);
        let handle = ingress.handle();
        drop(ingress);
        cursor.is_playing = true;
        crate::rt_test_alloc::without_heap(|| live.process_block(&graph, &assets, &mut cursor, &mut left, &mut right, &mut meter));
        assert_eq!(left, [0.0; 128]);
        assert!(!handle.stats().active);
    }

    #[test]
    fn headless_live_midi_reaches_an_isolated_dexed_instrument() {
        use humhum_schema::{PluginInstanceId, SoundSource, Vst3PluginConfig};
        use humhum_worker_ipc::Vst3WorkerProcess;
        let rate = 48_000;
        let mut project = humhum_state::create_demo_project();
        project.tracks.truncate(1);
        let keys = &mut project.tracks[0];
        keys.sends.clear();
        keys.dsp_chain.clear();
        keys.clips.clear();
        keys.mixer.output_target = humhum_schema::OutputTarget::Master;
        project.master.dsp_chain.clear();
        let track = keys.id;
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/test-assets/vst3/Dexed.vst3");
        let worker = Arc::new(Vst3WorkerProcess::spawn(rate).unwrap());
        let plugin = worker.scan_plugins(vec![fixture.to_string_lossy().into_owned()]).unwrap().remove(0);
        let info = worker.load_plugin_with_class_id(0, plugin.path.clone(), None, plugin.class_id.clone(), false).unwrap();
        let instance = PluginInstanceId::new();
        keys.source = SoundSource::ExternalVst3(Vst3PluginConfig { instance_id: instance, plugin_id: plugin.plugin_id,
            installation_id:"fixture".into(),plugin_path:String::new(), class_id: plugin.class_id, plugin_name: plugin.name, vendor: plugin.vendor,
            is_instrument: true, reported_latency_samples: info.latency_samples, state_blob: None, instrument_selection: None });
        let dispatcher = crate::RealtimeVst3Dispatcher::start().unwrap();
        let bridge = Arc::new(Vst3AudioBridge::with_isolated_slots(vec![dispatcher.attach(worker).unwrap()]));
        let mut vst3 = humhum_compiler::Vst3CompileContext::default();
        vst3.slots.insert(instance, (0, info.latency_samples + VST3_REALTIME_FRAMES as u32));
        let plan = humhum_compiler::compile_with_vst3(&project, 1, &Default::default(), Some(&vst3)).unwrap();
        let engine = RealtimeAudioEngine::start_with_vst3(Arc::new(plan), Arc::new(Default::default()), true, Some(bridge)).unwrap();
        let mut ingress = engine.start_monitoring(&[track]).unwrap();
        assert!(ingress.push_midi(track, [0x90, 60, 110]));
        let deadline = Instant::now() + Duration::from_secs(4);
        loop {
            if engine.poll_latest_telemetry().is_some_and(|f| !f.transport.is_playing && f.master_peak_l > 1e-5) { break; }
            assert!(Instant::now() < deadline, "Dexed did not produce monitored audio");
            std::thread::sleep(Duration::from_millis(5));
        }
        engine.stop_monitoring();
        assert!(!ingress.push_midi(track, [0x90, 72, 110]));
    }

    #[test]
    fn growing_a_graph_preserves_the_playing_voice_and_rejects_excess_capacity_before_publication() {
        let mut state = humhum_state::create_demo_project();
        state.tracks.truncate(1);
        state.tracks[0].sends.clear();
        state.tracks[0].mixer.output_target = humhum_schema::OutputTarget::Master;
        state.master.dsp_chain.clear();
        let compile = |state: &_| Arc::new(humhum_compiler::compile(state, 1, &Default::default()).unwrap());
        let graph = compile(&state);
        let assets = Arc::new(AudioAssetSnapshot::default());
        let initial = Arc::new(RealtimePlan::prepare(1, Arc::clone(&graph), Arc::clone(&assets), None, None).unwrap());
        let mut extra = state.tracks[0].clone();
        extra.id = humhum_schema::TrackId::new();
        extra.dsp_chain.clear();
        extra.clips.clear();
        state.tracks.push(extra);
        let grown = Arc::new(RealtimePlan::prepare(2, compile(&state), Arc::clone(&assets), None, Some(&initial)).unwrap());
        let mut continuous = AudioGraphExecutor::prepare(&graph, None, false).unwrap();
        let mut growing = AudioGraphExecutor::before_first_plan(graph.sample_rate);
        let mut active = None;
        bind_audio_plan(&mut growing, &mut active, &initial);
        let mut cursor = TransportCursor { is_playing: true, ..Default::default() };
        let mut reference = cursor;
        let mut meter = RealtimeMeterFrame::default();
        let mut process = |executor: &mut AudioGraphExecutor, plan: &CompiledPlan, cursor: &mut TransportCursor| {
            let mut left = [0.0; MAX_BLOCK_SIZE];
            let mut right = [0.0; MAX_BLOCK_SIZE];
            executor.process_block(plan, &assets, cursor, &mut left, &mut right, &mut meter);
            left
        };
        assert_eq!(process(&mut growing, &graph, &mut cursor), process(&mut continuous, &graph, &mut reference));
        crate::rt_test_alloc::without_heap(|| bind_audio_plan(&mut growing, &mut active, &grown));
        let after = process(&mut growing, &grown.graph, &mut cursor);
        assert!(after.iter().any(|sample| sample.abs() > 0.00001));
        assert_eq!(after, process(&mut continuous, &graph, &mut reference));

        let engine = RealtimeAudioEngine::start(Arc::clone(&graph), Arc::clone(&assets), true).unwrap();
        let mut excess = (*graph).clone();
        excess.buffer_count = crate::runtime::MAX_GRAPH_BUFFERS + 1;
        let excess = Arc::new(excess);
        assert!(matches!(engine.swap_plan(Arc::clone(&excess), Arc::clone(&assets)), Err(AudioError::Capacity { resource: "graph buffers", .. })));
        assert!(Arc::ptr_eq(&engine.plan_swap.load().graph, &graph));
        assert!(matches!(crate::OfflineBounceEngine::render_and_analyze(&excess, None, None), Err(AudioError::Capacity { .. })));
    }

    #[test]
    fn phrase_isolated_from_playhead_and_bound_to_plan_and_request() {
        let project = humhum_state::create_demo_project();
        let track_id = project.tracks[0].id;
        let graph = Arc::new(humhum_compiler::compile(&project, 1, &std::collections::HashMap::new()).unwrap());
        let assets = Arc::new(AudioAssetSnapshot::default());
        let plan = RealtimePlan::prepare(1, Arc::clone(&graph), Arc::clone(&assets), None, None).unwrap();
        let next_plan = RealtimePlan::prepare(2, graph, assets, None, Some(&plan)).unwrap();
        let (mut producer, mut consumer) = rtrb::RingBuffer::new(8);
        let start = PhraseStart { id: 9, generation: 1, track_id, total_frames: 48_000 };
        let events = [RealtimeCommand::PhraseBegin(start), RealtimeCommand::PhraseEvent(9, SampleMidiEvent {
            channel: 1,
            sample_offset: 80, kind: RawMidiKind::NoteOn { pitch: 60, velocity: 0.75 },
        })];
        producer.push_entire_slice(&events).unwrap();
        let mut exec = AudioGraphExecutor::prepare(&plan.graph, None, false).unwrap();
        let mut cursor = TransportCursor { sample_pos: 12_345, ..Default::default() };
        drain_commands(&mut consumer, &mut cursor, &mut exec, &plan);
        let marker = exec.phrase.current().map(|preview| preview.id);
        assert_eq!(marker, Some(9));
        let mut left = [0.0; MAX_BLOCK_SIZE];
        let mut right = [0.0; MAX_BLOCK_SIZE];
        let assets = AudioAssetSnapshot::default();
        let mut meters = RealtimeMeterFrame::default();
        exec.process_block(&plan.graph, &assets, &mut cursor, &mut left, &mut right, &mut meters);
        assert!(left[..80].iter().all(|sample| *sample == 0.0));
        assert!(left[80..].iter().any(|sample| sample.abs() > 1e-4));
        assert_eq!(cursor.sample_pos, 12_345);
        assert!(producer.push(RealtimeCommand::PhraseStop(8)).is_ok());
        drain_commands(&mut consumer, &mut cursor, &mut exec, &plan);
        assert!(exec.has_active_audition());
        assert!(producer.push(RealtimeCommand::PhraseStop(9)).is_ok());
        drain_commands(&mut consumer, &mut cursor, &mut exec, &plan);
        assert!(!exec.has_active_audition());
        producer.push_entire_slice(&events).unwrap();
        drain_commands(&mut consumer, &mut cursor, &mut exec, &plan);
        assert!(exec.has_active_audition());
        drain_commands(&mut consumer, &mut cursor, &mut exec, &next_plan);
        assert!(!exec.has_active_audition());
        producer.push_entire_slice(&events).unwrap();
        drain_commands(&mut consumer, &mut cursor, &mut exec, &next_plan);
        assert!(!exec.has_active_audition());
    }

    #[test]
    fn logic_style_play_jumps_to_cycle_start_when_outside_loop_and_restarts_from_end() {
        let mut state = humhum_state::create_demo_project();
        state.global.loop_region = Some(humhum_schema::BeatRange { start_beat: 4.0, end_beat: 8.0 });
        state.global.project_end_beat = Some(16.0);
        let plan = humhum_compiler::compile(&state, 1, &std::collections::HashMap::new()).unwrap();
        let mut exec = AudioGraphExecutor::prepare(&plan, None, false).unwrap();
        let (ls, le) = plan.loop_range_samples.unwrap();

        // 1. Loop enabled, cursor before ls -> Play jumps to ls.
        let mut cursor = TransportCursor {
            sample_pos: ls / 2,
            loop_enabled: true,
            ..Default::default()
        };
        apply_transport_cmd(TransportCommand::Play, &mut cursor, &mut exec, &plan);
        assert!(cursor.is_playing);
        assert_eq!(cursor.sample_pos, ls);

        // 2. Loop enabled, cursor at/past le -> Play jumps to ls.
        cursor.is_playing = false;
        cursor.sample_pos = le + 512;
        apply_transport_cmd(TransportCommand::Play, &mut cursor, &mut exec, &plan);
        assert!(cursor.is_playing);
        assert_eq!(cursor.sample_pos, ls);

        // 3. Loop enabled, cursor inside [ls, le) -> Play resumes in place.
        cursor.is_playing = false;
        cursor.sample_pos = ls + 512;
        apply_transport_cmd(TransportCommand::Play, &mut cursor, &mut exec, &plan);
        assert!(cursor.is_playing);
        assert_eq!(cursor.sample_pos, ls + 512);

        // 4. Loop disabled, cursor at/past playback_end_samples -> Play restarts at 0.
        cursor.is_playing = false;
        cursor.loop_enabled = false;
        cursor.sample_pos = plan.playback_end_samples;
        apply_transport_cmd(TransportCommand::Play, &mut cursor, &mut exec, &plan);
        assert!(cursor.is_playing);
        assert_eq!(cursor.sample_pos, 0);
    }
}

#[cfg(all(test, windows))]
#[path = "realtime/windows_measurement.rs"]
mod windows_measurement;

#[cfg(test)]
#[path = "../tests/fixtures/long_media.rs"]
mod media_fixture;

#[cfg(test)]
#[path = "realtime/media_rebind_tests.rs"]
mod media_rebind_tests;
