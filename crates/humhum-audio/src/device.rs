use cpal::traits::{DeviceTrait, HostTrait};
use humhum_schema::device::{AudioBackend, AudioDeviceInfo, DeviceCatalog, MidiDeviceInfo};

pub(crate) fn select_host(backend: AudioBackend) -> Result<cpal::Host, String> {
    let wanted = match backend {
        AudioBackend::System => return Ok(cpal::default_host()),
        AudioBackend::WasapiShared | AudioBackend::WasapiExclusive => "wasapi",
        AudioBackend::Asio => "asio",
        AudioBackend::CoreAudio => "coreaudio",
        AudioBackend::Headless => return Ok(cpal::default_host()),
    };
    let id = cpal::available_hosts().into_iter().find(|id| id.to_string().eq_ignore_ascii_case(wanted))
        .ok_or_else(|| format!("Audio backend '{wanted}' is unavailable"))?;
    cpal::host_from_id(id).map_err(|error| error.to_string())
}

pub(crate) fn output_device(host: &cpal::Host, wanted: Option<&str>) -> Result<cpal::Device, String> {
    if let Some(id) = wanted {
        host.output_devices().map_err(|error| error.to_string())?
            .find(|device| device.id().is_ok_and(|device_id| device_id.to_string() == id))
            .ok_or_else(|| "Selected audio output is unavailable".into())
    } else {
        host.default_output_device().ok_or_else(|| "No default audio output".into())
    }
}

pub(crate) fn input_device(host: &cpal::Host, wanted: Option<&str>) -> Result<cpal::Device, String> {
    if let Some(id) = wanted {
        host.input_devices().map_err(|error| error.to_string())?
            .find(|device| device.id().is_ok_and(|device_id| device_id.to_string() == id))
            .ok_or_else(|| "Selected audio input is unavailable".into())
    } else {
        host.default_input_device().ok_or_else(|| "No default audio input".into())
    }
}

pub fn catalog(backend: AudioBackend) -> Result<DeviceCatalog, String> {
    let mut backends = vec![AudioBackend::System, AudioBackend::Headless];
    for candidate in [AudioBackend::WasapiShared, AudioBackend::WasapiExclusive, AudioBackend::CoreAudio] {
        if select_host(candidate).is_ok() { backends.push(candidate); }
    }
    #[cfg(windows)]
    {
        let asio = crate::asio::devices();
        if asio.is_ok() { backends.push(AudioBackend::Asio); }
        if backend == AudioBackend::Asio {
            let outputs = asio?;
            return Ok(DeviceCatalog { backends, inputs: outputs.clone(), outputs, midi_inputs: midi_inputs() });
        }
    }
    let host = select_host(backend)?;
    let outputs = if backend == AudioBackend::Headless { vec![] } else {
        host.output_devices().map_err(|error| error.to_string())?
            .filter_map(|device| describe(&device, false)).collect()
    };
    let inputs = host.input_devices().map_err(|error| error.to_string())?
        .filter_map(|device| describe(&device, true)).collect();
    Ok(DeviceCatalog { backends, outputs, inputs, midi_inputs: midi_inputs() })
}

fn midi_inputs() -> Vec<MidiDeviceInfo> {
    midir::MidiInput::new("humhum MIDI device enumeration").ok().map(|midi| {
        midi.ports().iter().filter_map(|port| midi.port_name(port).ok().map(|name| MidiDeviceInfo { id: port.id(), name })).collect()
    }).unwrap_or_default()
}

fn describe(device: &cpal::Device, input: bool) -> Option<AudioDeviceInfo> {
    let configurations: Vec<_> = if input { device.supported_input_configs().ok()?.collect() }
        else { device.supported_output_configs().ok()?.collect() };
    let sample_rates = [44_100, 48_000, 88_200, 96_000].into_iter().filter(|rate| {
        configurations.iter().any(|config| (config.min_sample_rate()..=config.max_sample_rate()).contains(rate))
    }).collect();
    let buffers = configurations.iter().filter_map(|config| match config.buffer_size() {
        cpal::SupportedBufferSize::Range { min, max } => Some((*min, *max)),
        cpal::SupportedBufferSize::Unknown => None,
    });
    let (minimum, maximum) = buffers.fold((None, None), |(min, max), (low, high)| {
        (Some(min.map_or(low, |min: u32| min.min(low))), Some(max.map_or(high, |max: u32| max.max(high))))
    });
    Some(AudioDeviceInfo {
        id: device.id().ok()?.to_string(),
        name: device.description().ok()?.name().into(),
        sample_rates,
        buffer_min: minimum,
        buffer_max: maximum,
        channels: configurations.iter().map(|config| config.channels()).max(),
    })
}
