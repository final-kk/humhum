use humhum_audio::OfflineBounceEngine;
use humhum_compiler::compile;
use humhum_daemon::service::load_profiles;
use humhum_state::{
    ProjectStore, create_blues_jazz_suite_project, load_project_dir, validate_project,
};
use std::path::Path;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let project = create_blues_jazz_suite_project();
    validate_project(&project)?;

    let project_dir = Path::new("examples/midnight_basin_blues_jazz");
    ProjectStore::new(project.clone()).save_to_dir(project_dir)?;
    let (reloaded, _) = load_project_dir(project_dir)?;
    assert_eq!(project, reloaded, "reloaded project must match saved state");

    let profiles = load_profiles(Some(Path::new("resources/profiles")))?;
    let plan = compile(&reloaded, 1, &profiles)?;

    let wav_path = Path::new("examples/exports/midnight_basin_blues_jazz.wav");
    let bounce = OfflineBounceEngine::render_and_analyze(&plan, None, Some(wav_path))?;
    let t = &bounce.telemetry;

    println!("=== Midnight Basin (Blues Jazz 32-Track Suite) Export Summary ===");
    println!("Project Dir: {}", project_dir.display());
    println!(
        "WAV:  {} ({} frames, rendered in {} ms)",
        wav_path.display(),
        bounce.total_frames,
        bounce.render_ms
    );
    println!(
        "Duration: {:.2}s | SampleRate: {} Hz | PDC: {} smp | Buffers: {} | Nodes: {}",
        t.duration_sec,
        t.sample_rate,
        plan.pdc_report.total_latency_samples,
        plan.buffer_count,
        plan.nodes.len()
    );
    println!(
        "Integrated: {:.2} LUFS | ShortTerm Max: {:.2} LUFS | Peak: {:.2} dBFS | TruePeak: {:.2} dBTP | DR: {:.2} LU | Corr: {}",
        t.integrated_lufs,
        t.short_term_lufs_max,
        t.peak_dbfs,
        t.true_peak_dbtp,
        t.dynamic_range_lu,
        t.stereo_correlation.map_or_else(|| "n/a".to_owned(), |v| format!("{v:.3}"))
    );

    Ok(())
}
