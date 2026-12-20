use crate::ids::TrackId;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const SPECTRUM_BAND_COUNT: usize = 64;
pub const MAX_TELEMETRY_TRACKS: usize = 96;
pub const STEREO_SCOPE_POINTS: usize = 64;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct WindowMetrics {
    /// Offsets within the captured file, after any alignment or PDC delay.
    pub start_seconds: f64,
    pub end_seconds: f64,
    pub range: crate::BeatRange,
    pub seconds: f64,
    pub peak_dbfs: f32,
    pub true_peak_dbtp: f32,
    pub integrated_lufs: f32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct RenderAnalysis {
    pub coverage: RenderCoverage,
    pub queue_ms: u64,
    pub plugins_ms: u64,
    pub compile_ms: u64,
    pub vocals_ms: u64,
    pub engine_ms: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub windows: Vec<WindowMetrics>,
}

/// Timeline bounds exclude leading compensation. Output length counts the
/// samples actually delivered, including any latency drain retained in the file.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct RenderCoverage {
    pub start_sample: u64,
    pub end_sample: u64,
    pub project_end_sample: u64,
    pub latency_samples: u64,
    pub output_samples: u64,
    pub aligned: bool,
    pub content_complete: bool,
    pub tail_complete: bool,
}

impl RenderCoverage {
    pub fn measured(
        start: u64,
        end: u64,
        project_end: u64,
        latency: u64,
        output: u64,
        aligned: bool,
    ) -> Self {
        let drained = if aligned {
            output
        } else {
            output.saturating_sub(latency)
        };
        Self {
            start_sample: start,
            end_sample: end,
            project_end_sample: project_end,
            latency_samples: latency,
            output_samples: output,
            aligned,
            content_complete: start == 0 && end >= project_end && drained >= project_end,
            tail_complete: end >= project_end && start.saturating_add(drained) >= project_end,
        }
    }
}

#[cfg(test)]
#[test]
fn coverage_uses_timeline_and_actual_latency_drain() {
    let n = 8_320_000;
    let aligned = RenderCoverage::measured(0, n, n, 288, n, true);
    let full = RenderCoverage::measured(0, n, n, 288, n + 288, false);
    assert!(aligned.content_complete && full.content_complete && aligned.tail_complete && full.tail_complete);
    assert!(!RenderCoverage::measured(0, n - 1, n, 288, n - 1, true).content_complete);
    assert!(!RenderCoverage::measured(0, n, n, 288, n, false).tail_complete);
    let last = RenderCoverage::measured(960, n, n, 288, n - 960, true);
    assert!(last.tail_complete && !last.content_complete);
}
/// Full offline bounce & audio analysis report ("ears" fed back to the AI and UI).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AudioTelemetry {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped_plugins: Vec<String>,
    pub duration_sec: f64,
    pub sample_rate: u32,
    pub peak_dbfs: f32,
    pub true_peak_dbtp: f32,
    pub integrated_lufs: f32,
    pub short_term_lufs_max: f32,
    pub dynamic_range_lu: f32,
    pub stereo_correlation: Option<f32>,
    pub spectrum_bands: Vec<SpectrumBand>,
    pub track_metrics: Vec<TrackTelemetry>,
    pub masking_hotspots: Vec<MaskingHotspot>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waveform_peaks: Vec<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpectrumBand {
    pub center_hz: f32,
    pub magnitude_db: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TrackTelemetry {
    pub track_id: TrackId,
    pub track_name: String,
    pub peak_dbfs: f32,
    pub rms_dbfs: f32,
    pub integrated_lufs: f32,
    pub dominant_freq_hz: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MaskingHotspot {
    pub track_a_id: TrackId,
    pub track_a_name: String,
    pub track_b_id: TrackId,
    pub track_b_name: String,
    pub freq_low_hz: f32,
    pub freq_high_hz: f32,
    pub severity: f32,
    pub suggestion: String,
}

/// Real-time 60Hz metering & transport snapshot streamed from audio thread via SPSC ring buffer.
/// Uses fixed arrays so pushing it on the real-time thread requires ZERO heap allocations.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TrackMeterSnapshot {
    pub track_id: TrackId,
    pub peak_l: f32,
    pub peak_r: f32,
    pub rms_l: f32,
    pub rms_r: f32,
    pub lufs_m: f32,
    pub gain_reduction_db: f32,
}

impl Default for TrackMeterSnapshot {
    fn default() -> Self {
        Self {
            track_id: TrackId::from_uuid(uuid::Uuid::nil()),
            peak_l: 0.0,
            peak_r: 0.0,
            rms_l: 0.0,
            rms_r: 0.0,
            lufs_m: -70.0,
            gain_reduction_db: 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TransportSnapshot {
    pub is_playing: bool,
    pub playhead_beat: f64,
    pub playhead_sec: f64,
    pub loop_enabled: bool,
    #[serde(default)]
    pub metronome_enabled: bool,
}

impl Default for TransportSnapshot {
    fn default() -> Self {
        Self {
            is_playing: false,
            playhead_beat: 0.0,
            playhead_sec: 0.0,
            loop_enabled: false,
            metronome_enabled: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RealtimeMeterFrame {
    pub transport: TransportSnapshot,
    pub master_peak_l: f32,
    pub master_peak_r: f32,
    pub master_rms_l: f32,
    pub master_rms_r: f32,
    pub master_lufs_m: f32,
    pub stereo_correlation: f32,
    pub cpu_load: f32,
    pub xrun_count: u64,
    pub fft_bands_db: [f32; SPECTRUM_BAND_COUNT],
    pub stereo_scope: [[f32; 2]; STEREO_SCOPE_POINTS],
    pub track_count: usize,
    pub tracks: [TrackMeterSnapshot; MAX_TELEMETRY_TRACKS],
}

impl Default for RealtimeMeterFrame {
    fn default() -> Self {
        Self {
            transport: TransportSnapshot::default(),
            master_peak_l: 0.0,
            master_peak_r: 0.0,
            master_rms_l: 0.0,
            master_rms_r: 0.0,
            master_lufs_m: -70.0,
            stereo_correlation: 1.0,
            cpu_load: 0.0,
            xrun_count: 0,
            fft_bands_db: [-90.0; SPECTRUM_BAND_COUNT],
            stereo_scope: [[0.0; 2]; STEREO_SCOPE_POINTS],
            track_count: 0,
            tracks: [TrackMeterSnapshot::default(); MAX_TELEMETRY_TRACKS],
        }
    }
}
