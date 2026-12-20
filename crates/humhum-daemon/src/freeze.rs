use crate::service::SharedDaemonState;
use humhum_schema::freeze::FrozenOutput;
use humhum_schema::{
    AudioClip, Clip, ClipContent, ClipId, InstrumentProfile, ProjectState, SoundSource, TrackId,
};
use std::collections::HashMap;
use crate::project_media::StagedAudio;

pub(crate) fn render(
    shared: &SharedDaemonState,
    paths:&humhum_paths::ProjectPaths,
    mut state: ProjectState,
    profiles: &HashMap<String, InstrumentProfile>,
    revision: u64,
    track_id: TrackId,
    indices: &[humhum_schema::freeze::FreezePort],
) -> Result<(StagedAudio, Vec<FrozenOutput>), String> {
    let _render = shared
        .render_lock
        .lock()
        .map_err(|_| "render lock poisoned")?;
    for track in &mut state.tracks {
        track.mixer.solo = false;
    }
    let track = state
        .tracks
        .iter_mut()
        .find(|t| t.id == track_id)
        .ok_or("unknown track")?;
    track.mixer.mute = false;
    let instance_id = match &track.source {
        SoundSource::ExternalVst3(cfg) => Some(cfg.instance_id),
        _ => None,
    };
    let insert_ids: Vec<_> = track.dsp_chain.iter().filter(|slot| slot.enabled).filter_map(|slot| match &slot.kind {
        humhum_schema::DspKind::ExternalVst3(config) => Some(config.instance_id),
        _ => None,
    }).collect();
    state.frozen_outputs.retain(|p| p.track_id != track_id);
    let (bridge, context) = shared.vst3.prepare_offline_bounce(&state)?;
    if instance_id.into_iter().chain(insert_ids).any(|id| context.skipped.contains(&id)) {
        return Err("此轨道含本次跳过的插件，恢复该实例后可冻结此轨".into());
    }
    crate::project_media::resolve_for_io(&mut state,paths).map_err(|e|e.to_string())?;
    let mut plan = humhum_compiler::compile_with_vst3(&state, revision, profiles, Some(&context))
        .map_err(|e| e.to_string())?;
    plan.audio_clips.extend(shared.vocal.offline_layers(
        &shared.app_root,
        paths,
        &state,
        &shared.diffsinger_roots(),
        None,
    )?);
    humhum_paths::ensure_writable(&paths.temp()).map_err(|e|e.to_string())?;
    let directory=tempfile::tempdir_in(paths.temp()).map_err(|e|e.to_string())?;
    let mut ports = Vec::new();
    let mut files = Vec::new();
    for &port in indices {
        let index = port.bus_index;
        let clip_id = ClipId::new();
        let path = directory.path().join(format!("{clip_id}.wav"));
        let clip = Clip {
            id: clip_id,
            name: format!("Frozen output {index}"),
            muted: false,
            start_beat: 0.,
            duration_beats: plan.total_beats,
            content: ClipContent::Audio(AudioClip {
                generation: None,
                warp: None,
                file_path: format!("media/{clip_id}.wav"),
                trim_start_sec: 0.,
                gain_db: 0.,
                fade_in_ms: 0.,
                fade_out_ms: 0.,
                source_window: None,
            }),
        };
        ports.push(FrozenOutput {
            track_id,
            instance_id: port.instance_id.or(instance_id),
            bus_index: index,
            sample_rate: plan.sample_rate,
            frames: plan.total_samples,
            stale: false,
            clip,
        });
        files.push((port, path));
    }
    humhum_audio::OfflineBounceEngine::freeze_outputs(&plan, track_id, &files, bridge)
        .map_err(|e| e.to_string())?;
    let mut staged=StagedAudio::default();
    for ((_,source),port) in files.iter().zip(&ports){
        staged.stage(source,&paths.media().join(format!("{}.wav",port.clip.id))).map_err(|e|e.to_string())?;
    }
    Ok((staged, ports))
}
