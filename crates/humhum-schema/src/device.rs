use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AudioBackend {
    #[default]
    System,
    WasapiShared,
    WasapiExclusive,
    Asio,
    CoreAudio,
    Headless,
}

/// Input numbers are one-based, as printed on an audio interface.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum AudioInput {
    #[default]
    Device,
    Mono { channel: u16 },
    Stereo { left: u16, right: u16 },
}

impl AudioInput {
    pub fn channels(self, available: u16) -> Result<(usize, Option<usize>), String> {
        let (left, right) = match self {
            Self::Device => (1, (available > 1).then_some(2)),
            Self::Mono { channel } => (channel, None),
            Self::Stereo { left, right } if left != right => (left, Some(right)),
            Self::Stereo { .. } => return Err("Stereo recording requires two distinct input channels".into()),
        };
        if !(1..=available).contains(&left) || right.is_some_and(|r| !(1..=available).contains(&r)) {
            return Err(format!("Input {self:?} is unavailable on a {available}-channel device"));
        }
        Ok((usize::from(left - 1), right.map(|r| usize::from(r - 1))))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum TrackInput {
    Audio { channels: AudioInput },
    Midi { channel: Option<u8> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetTrackInputArgs {
    pub track_id: crate::TrackId,
    pub input: Option<TrackInput>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListAudioDevicesArgs {
    #[serde(default)]
    pub backend: AudioBackend,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct AudioSettings {
    pub backend: AudioBackend,
    pub output_device: Option<String>,
    pub input_device: Option<String>,
    pub midi_device: Option<String>,
    pub sample_rate: Option<u32>,
    pub buffer_size: Option<u32>,
    pub pdc_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recording_calibrations: Vec<RecordingCalibration>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RecordingCalibration {
    pub backend: AudioBackend,
    pub input_device: Option<String>,
    pub output_device: Option<String>,
    pub sample_rate: u32,
    pub buffer_size: Option<u32>,
    /// Positive samples move captured audio and MIDI earlier on the project timeline.
    pub offset_samples: i32,
}

impl AudioSettings {
    pub fn calibration(&self, rate: u32) -> i32 {
        self.recording_calibrations.iter().find(|c| self.matches_calibration(c, rate)).map_or(0, |c| c.offset_samples)
    }

    fn matches_calibration(&self, entry: &RecordingCalibration, rate: u32) -> bool {
        self.backend == entry.backend && self.input_device == entry.input_device && self.output_device == entry.output_device
            && rate == entry.sample_rate && self.buffer_size == entry.buffer_size
    }

    pub fn set_calibration(&mut self, rate: u32, samples: i32) -> Result<(), String> {
        if !(8_000..=192_000).contains(&rate) || samples.unsigned_abs() > rate * 2 {
            return Err("Recording offset must be within two seconds at the actual output sample rate".into());
        }
        let previous = self.recording_calibrations.iter().position(|c| self.matches_calibration(c, rate));
        if let Some(index) = previous { self.recording_calibrations.remove(index); }
        if samples != 0 {
            self.recording_calibrations.push(RecordingCalibration { backend: self.backend, input_device: self.input_device.clone(),
                output_device: self.output_device.clone(), sample_rate: rate, buffer_size: self.buffer_size, offset_samples: samples });
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct AudioDeviceInfo {
    pub id: String,
    pub name: String,
    pub sample_rates: Vec<u32>,
    pub buffer_min: Option<u32>,
    pub buffer_max: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channels: Option<u16>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct MidiDeviceInfo {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DeviceCatalog {
    pub backends: Vec<AudioBackend>,
    pub outputs: Vec<AudioDeviceInfo>,
    pub inputs: Vec<AudioDeviceInfo>,
    pub midi_inputs: Vec<MidiDeviceInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RecordCommand {
    Status,
    Arm { track_id: crate::TrackId, armed: bool },
    Monitor { track_id: crate::TrackId, enabled: bool },
    SetCalibration { offset_samples: i32 },
    /// Compare one isolated impulse on a reference audio clip and its recorded loopback.
    MeasureCalibration { reference_clip_id: crate::ClipId, recorded_clip_id: crate::ClipId, range: crate::BeatRange },
    SetOptions { options: crate::takes::RecordingOptions },
    Start,
    Stop,
    Cancel,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct RecordingStatus {
    #[serde(default,skip_serializing_if="Vec::is_empty")]
    pub created_clip_ids:Vec<crate::ClipId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recorded_clips: Vec<RecordedClip>,
    pub armed_track_ids: Vec<crate::TrackId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub monitored_track_ids: Vec<crate::TrackId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub monitoring: Option<InputMonitoringStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_error: Option<String>,
    pub recording_offset_samples: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub calibration_measurement: Option<CalibrationMeasurement>,
    pub options: crate::takes::RecordingOptions,
    pub recording: bool,
    #[serde(default)]
    pub pending_take: bool,
    pub start_beat: Option<f64>,
    pub committed_revision: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub committed_version: Option<crate::ProjectVersion>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RecordedClip {
    pub track_id: crate::TrackId,
    pub clip_id: crate::ClipId,
    pub comp_clip_ids: Vec<crate::ClipId>,
    pub group_id: crate::ClipId,
    pub take_ids: Vec<crate::ClipId>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct InputMonitoringStatus {
    pub active: bool,
    pub input_peaks: Vec<InputPeak>,
    pub sample_rate: u32,
    pub queued_frames: usize,
    pub output_buffer_frames: u32,
    pub graph_latency_samples: usize,
    pub dropped_audio_frames: u64,
    pub dropped_midi_events: u64,
    pub underrun_frames: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct InputPeak {
    pub track_id: crate::TrackId,
    pub peak: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CalibrationMeasurement {
    pub sample_rate: u32,
    pub reference_peak_sample: u64,
    pub recorded_peak_sample: u64,
    pub measured_delay_samples: i32,
    pub suggested_offset_samples: i32,
}
