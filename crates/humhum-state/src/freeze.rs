use humhum_schema::automation::AutomationTarget;
use humhum_schema::routing::AudioRoute;
use humhum_schema::{
    ClipContent, DspKind, OutputTarget, ProjectState, SoundSource, Track, TrackId, TrackKind,
};
use std::collections::HashSet;

fn owns(track: &Track, id: humhum_schema::PluginInstanceId) -> bool {
    matches!(&track.source, SoundSource::ExternalVst3(cfg) if cfg.instance_id == id)
        || track
            .dsp_chain
            .iter()
            .any(|slot| matches!(&slot.kind, DspKind::ExternalVst3(cfg) if cfg.instance_id == id))
}

fn dependencies(state: &ProjectState, id: TrackId, seen: &mut HashSet<TrackId>) {
    if !seen.insert(id) {
        return;
    }
    let Some(track) = state.tracks.iter().find(|t| t.id == id) else {
        return;
    };
    for constraint in &state.constraints {
        if let humhum_schema::CrossTrackConstraint::RegisterAvoidance {target_track_id,reference_track_id,..}=constraint
            && *target_track_id==id {
            dependencies(state,*reference_track_id,seen);
        }
    }
    if track.kind == TrackKind::Bus {
        for input in &state.tracks {
            if input.mixer.output_target == (OutputTarget::Bus { bus_id: id })
                || input.sends.iter().any(|send| send.target_bus == id)
            {
                dependencies(state, input.id, seen);
            }
        }
    }
    for route in &state.audio_routes {
        match *route {
            AudioRoute::Sidechain {
                source_track,
                instance_id,
                ..
            } if owns(track, instance_id) => dependencies(state, source_track, seen),
            AudioRoute::PluginOutput {
                target_bus,
                instance_id,
                ..
            } if target_bus == id => {
                if let Some(source) = state.tracks.iter().find(|t| owns(t, instance_id)) {
                    dependencies(state, source.id, seen);
                }
            }
            _ => {}
        }
    }
}

pub fn freeze_uses_track(state: &ProjectState, frozen: TrackId, source: TrackId) -> bool {
    let mut upstream = HashSet::new();
    dependencies(state, frozen, &mut upstream);
    upstream.contains(&source)
}

pub fn frozen_signal_changed(previous: &ProjectState, next: &ProjectState, id: TrackId) -> bool {
    if previous.global.tempo_map != next.global.tempo_map
        || previous.global.chord_track != next.global.chord_track
        || previous.global.key_signature != next.global.key_signature
        || previous.constraints != next.constraints
    {
        return true;
    }
    let mut upstream = HashSet::new();
    dependencies(previous, id, &mut upstream);
    let mut updated = HashSet::new();
    dependencies(next, id, &mut updated);
    if upstream != updated {
        return true;
    }
    for input in upstream {
        let Some(before) = previous.tracks.iter().find(|t| t.id == input) else {
            return true;
        };
        let Some(after) = next.tracks.iter().find(|t| t.id == input) else {
            return true;
        };
        if before.clips != after.clips
            || before.source != after.source
            || before.dsp_chain != after.dsp_chain
            || before.profile_id != after.profile_id
            || (id != input && (before.mixer != after.mixer || before.sends != after.sends))
        {
            return true;
        }
        let lane_applies = |lane: &&humhum_schema::automation::AutomationLane| {
            lane.track_id == Some(input)
                && (id != input || matches!(lane.target, AutomationTarget::Vst3Parameter { .. }))
        };
        if !previous
            .automation
            .iter()
            .filter(lane_applies)
            .eq(next.automation.iter().filter(lane_applies))
        {
            return true;
        }
        let route_applies = |route: &&AudioRoute| match **route {
            AudioRoute::Sidechain { instance_id, .. } => owns(after, instance_id),
            AudioRoute::PluginOutput { target_bus, .. } => target_bus == input,
            AudioRoute::Cue { .. } => false,
        };
        if !previous
            .audio_routes
            .iter()
            .filter(route_applies)
            .eq(next.audio_routes.iter().filter(route_applies))
        {
            return true;
        }
    }
    false
}

pub(crate) fn invalidate(previous: &ProjectState, next: &mut ProjectState) {
    let invalid: HashSet<_> = next
        .frozen_outputs
        .iter()
        .filter(|port| {
            !port.stale
                && previous
                    .frozen_outputs
                    .iter()
                    .any(|old| old.clip.id == port.clip.id)
                && frozen_signal_changed(previous, next, port.track_id)
        })
        .map(|port| port.track_id)
        .collect();
    for port in &mut next.frozen_outputs {
        if invalid.contains(&port.track_id) {
            port.stale = true;
        }
    }
}

pub(crate) fn validate(state: &ProjectState) -> Result<(), crate::StateError> {
    let mut keys = HashSet::new();
    let mut ids: HashSet<_> = state
        .tracks
        .iter()
        .flat_map(|t| &t.clips)
        .chain(state.take_groups.iter().flat_map(|t| &t.takes))
        .map(|c| c.id)
        .collect();
    for port in &state.frozen_outputs {
        if !state.tracks.iter().any(|t| t.id == port.track_id)
            || !keys.insert((port.track_id, port.port()))
            || !ids.insert(port.clip.id)
            || port.frames == 0
            || !(8_000..=192_000).contains(&port.sample_rate)
            || port.bus_index as usize >= humhum_schema::routing::MAX_PLUGIN_BUSES
            || (port.bus_index > 0 && port.instance_id.is_none())
            || !matches!(&port.clip.content, ClipContent::Audio(a) if !a.file_path.is_empty())
        {
            return Err(crate::StateError::Validation(
                "invalid frozen output or duplicate media ID".into(),
            ));
        }
    }
    Ok(())
}
