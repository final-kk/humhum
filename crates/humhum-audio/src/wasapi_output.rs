use humhum_schema::device::AudioSettings;
use std::sync::atomic::{AtomicBool, Ordering};
use wasapi::{
    AudioCaptureClient, AudioClient, AudioRenderClient, Device, DeviceEnumerator, Direction, Handle, SampleType, StreamMode,
    WaveFormat, calculate_period_100ns,
};

struct ComGuard;
impl Drop for ComGuard {
    fn drop(&mut self) {
        wasapi::deinitialize();
    }
}

fn exclusive_format(client: &AudioClient, rate: u32, candidates: &[usize]) -> Option<WaveFormat> {
    candidates.iter().find_map(|channels| [
        (32, 32, SampleType::Float),
        (32, 24, SampleType::Int),
        (32, 32, SampleType::Int),
        (24, 24, SampleType::Int),
        (16, 16, SampleType::Int),
    ].iter().find_map(|(bits, valid, kind)| {
        let format = WaveFormat::new(*bits, *valid, *kind, rate as usize, *channels, None);
        client.is_supported_exclusive_with_quirks(&format).ok()
    }))
}

fn aligned_requested_period(frames: Option<u32>, rate: u32, minimum: i64, frame_bytes: u32) -> Option<i64> {
    let frames = frames?;
    let period = calculate_period_100ns(i64::from(frames), i64::from(rate));
    (period >= minimum && (u64::from(frames) * u64::from(frame_bytes)).is_multiple_of(128))
        .then_some(period)
}

fn initialize_exclusive(
    device: &Device,
    mut client: AudioClient,
    settings: &AudioSettings,
    rate: u32,
    format: &WaveFormat,
    direction: Direction,
) -> Result<AudioClient, String> {
    let (default, minimum) = client.get_device_period().map_err(string_error)?;
    let requested = settings.buffer_size.map_or(default, |frames| calculate_period_100ns(i64::from(frames), i64::from(rate)));
    let fallback = client.calculate_aligned_period_near(requested.max(minimum), Some(128), format).map_err(string_error)?;
    if let Some(preferred) = aligned_requested_period(settings.buffer_size, rate, minimum, format.get_blockalign())
        && preferred != fallback
    {
        // The driver's minimum is rounded to 100 ns. Converting it back with ceil can
        // add one frame and push an already aligned request up to the next quantum.
        if client.initialize_client(format, direction, StreamMode::EventsExclusive { period_hns: preferred }, None).is_ok() {
            return Ok(client);
        }
        drop(client);
        client = device.get_iaudioclient().map_err(string_error)?;
    }
    client.initialize_client(format, direction, StreamMode::EventsExclusive { period_hns: fallback }, None).map_err(string_error)?;
    Ok(client)
}

pub(crate) struct ExclusiveOutput {
    client: AudioClient,
    renderer: AudioRenderClient,
    event: Handle,
    format: WaveFormat,
    name: String,
    interleaved: Vec<f32>,
    raw: Vec<u8>,
    _com: ComGuard,
}

impl ExclusiveOutput {
    pub(crate) fn open(settings: &AudioSettings, rate: u32) -> Result<Self, String> {
        wasapi::initialize_mta().ok().map_err(|error| error.to_string())?;
        let com = ComGuard;
        let enumerator = DeviceEnumerator::new().map_err(string_error)?;
        let device = if let Some(id) = settings.output_device.as_deref() {
            enumerator.get_device(id.strip_prefix("wasapi:").unwrap_or(id))
        } else {
            enumerator.get_default_device(Direction::Render)
        }.map_err(string_error)?;
        let name = device.get_friendlyname().map_err(string_error)?;
        let client = device.get_iaudioclient().map_err(string_error)?;
        let format = exclusive_format(&client, rate, &[16, 15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1])
            .ok_or_else(|| format!("Device '{name}' has no compatible exclusive output format at {rate} Hz"))?;
        let client = initialize_exclusive(&device, client, settings, rate, &format, Direction::Render)?;
        let event = client.set_get_eventhandle().map_err(string_error)?;
        let renderer = client.get_audiorenderclient().map_err(string_error)?;
        let frames = client.get_buffer_size().map_err(string_error)? as usize;
        Ok(Self {
            client, renderer, event, name, interleaved: vec![0.0; frames * usize::from(format.get_nchannels())],
            raw: vec![0; frames * format.get_blockalign() as usize], format, _com: com,
        })
    }

    pub(crate) fn channels(&self) -> usize { usize::from(self.format.get_nchannels()) }

    pub(crate) fn name(&self) -> &str { &self.name }

    #[cfg(test)]
    pub(crate) fn measurement_clock(&self) -> Result<wasapi::AudioClock, String> {
        self.client.get_audioclock().map_err(string_error)
    }

    pub(crate) fn start(&mut self, process: &mut impl FnMut(&mut [f32])) -> Result<(), String> {
        self.fill(process)?;
        self.client.start_stream().map_err(string_error)
    }

    pub(crate) fn run(&mut self, stopped: &AtomicBool, process: &mut impl FnMut(&mut [f32])) {
        while !stopped.load(Ordering::Acquire) {
            if self.event.wait_for_event(250).is_ok() && self.fill(process).is_err() {
                break;
            }
        }
        let _ = self.client.stop_stream();
    }

    fn fill(&mut self, process: &mut impl FnMut(&mut [f32])) -> Result<(), String> {
        process(&mut self.interleaved);
        let bytes = usize::from(self.format.get_bitspersample()) / 8;
        let valid = self.format.get_validbitspersample();
        let kind = self.format.get_subformat().map_err(string_error)?;
        for (output, value) in self.raw.chunks_exact_mut(bytes).zip(&self.interleaved) {
            let word = match kind {
                SampleType::Float => value.to_le_bytes(),
                SampleType::Int => {
                    let scale = (1_i64 << (valid - 1)) - 1;
                    let sample = (value.clamp(-1.0, 1.0) as f64 * scale as f64).round() as i64;
                    ((sample << (bytes as u16 * 8 - valid)) as i32).to_le_bytes()
                }
            };
            output.copy_from_slice(&word[..bytes]);
        }
        self.renderer.write_to_device(&self.raw, None).map_err(string_error)
    }
}

pub(crate) struct ExclusiveInput {
    capture: AudioCaptureClient,
    client: AudioClient,
    event: Handle,
    raw: Vec<u8>,
    channels: usize,
    bytes: usize,
    valid: u16,
    kind: SampleType,
    rate: u32,
    running: bool,
    received_packet: bool,
    _com: ComGuard,
}

impl ExclusiveInput {
    pub(crate) fn channels(&self) -> u16 { self.channels as u16 }

    pub(crate) fn open(settings: &AudioSettings) -> Result<Self, String> {
        wasapi::initialize_mta().ok().map_err(string_error)?;
        let com = ComGuard;
        let enumerator = DeviceEnumerator::new().map_err(string_error)?;
        let device = match settings.input_device.as_deref() {
            Some(id) => enumerator.get_device(id.strip_prefix("wasapi:").unwrap_or(id)),
            None => enumerator.get_default_device(Direction::Capture),
        }.map_err(string_error)?;
        let client = device.get_iaudioclient().map_err(string_error)?;
        let rate = if let Some(rate) = settings.sample_rate { rate }
            else { client.get_mixformat().map_err(string_error)?.get_samplespersec() };
        let format = exclusive_format(&client, rate, &[16, 15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1])
            .ok_or_else(|| format!("No compatible exclusive capture format at {rate} Hz"))?;
        let client = initialize_exclusive(&device, client, settings, rate, &format, Direction::Capture)?;
        let event = client.set_get_eventhandle().map_err(string_error)?;
        let capture = client.get_audiocaptureclient().map_err(string_error)?;
        let bytes = usize::from(format.get_bitspersample()) / 8;
        let size = client.get_buffer_size().map_err(string_error)? as usize * format.get_blockalign() as usize;
        Ok(Self { capture, client, event, raw: vec![0; size], channels: usize::from(format.get_nchannels()),
            bytes, valid: format.get_validbitspersample(), kind: format.get_subformat().map_err(string_error)?,
            rate, running: false, received_packet: false, _com: com })
    }

    pub(crate) fn rate(&self) -> u32 { self.rate }

    pub(crate) fn read(&mut self, wait_ms: u32, mut consume: impl FnMut(&[f32]) -> Result<(), String>) -> Result<usize, String> {
        if !self.running {
            self.client.start_stream().map_err(string_error)?;
            self.running = true;
        }
        if self.event.wait_for_event(wait_ms).is_err() { return Ok(0); }
        let (frames, info) = self.capture.read_from_device(&mut self.raw).map_err(string_error)?;
        if self.received_packet && info.flags.data_discontinuity {
            return Err("WASAPI exclusive input dropped samples during recording".into());
        }
        self.received_packet |= frames > 0;
        let decode = |sample: &[u8]| {
            let mut word = [0u8; 4];
            word[4 - self.bytes..].copy_from_slice(sample);
            match self.kind {
                SampleType::Float => {
                    let value = f32::from_le_bytes(word);
                    if value.is_finite() { value } else { 0.0 }
                }
                SampleType::Int => {
                    let value = i32::from_le_bytes(word) >> (32 - self.valid);
                    (f64::from(value) / (1_i64 << (self.valid - 1)) as f64) as f32
                }
            }
        };
        for frame in self.raw.chunks_exact(self.bytes * self.channels).take(frames as usize) {
            let mut samples = [0.0; 16];
            let channels = self.channels.min(samples.len());
            for (value, data) in samples[..channels].iter_mut().zip(frame.chunks_exact(self.bytes)) { *value = decode(data); }
            consume(&samples[..channels])?;
        }
        Ok(frames as usize)
    }
}

impl Drop for ExclusiveInput {
    fn drop(&mut self) {
        if self.running { let _ = self.client.stop_stream(); }
    }
}

fn string_error(error: impl std::fmt::Display) -> String { error.to_string() }

#[cfg(test)]
mod tests {
    use super::aligned_requested_period;

    #[test]
    fn preserves_the_aligned_period_when_the_driver_rounds_its_minimum() {
        assert_eq!(aligned_requested_period(Some(128), 48_000, 26_667, 8), Some(26_667));
        assert_eq!(aligned_requested_period(Some(127), 48_000, 26_667, 8), None);
        assert_eq!(aligned_requested_period(Some(132), 48_000, 26_667, 8), None);
        assert_eq!(aligned_requested_period(Some(128), 48_000, 26_668, 8), None);
    }
}
