use crate::{StateError, audio_edit::reidentify_notes};
use humhum_schema::{
    Clip, ClipId, DspKind, DspNodeId, MixerChannel, OutputTarget, PluginInstanceId, ProjectState,
    SoundSource, StateDiffEvent, Track, TrackId, TrackKind, Vst3PluginConfig,
    automation::AutomationTarget,
    duplicate::{Contents, CopyLabel, DuplicateTracks, Placement, copy_id},
    routing::AudioRoute,
};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

#[derive(Default)]
struct Group {
    tracks: HashMap<TrackId, TrackId>,
    plugins: HashMap<PluginInstanceId, PluginInstanceId>,
}

fn child(track: TrackId, id: Uuid) -> Uuid {
    Uuid::new_v5(&track.as_uuid(), id.as_bytes())
}

fn clip_id(track: TrackId, id: ClipId) -> ClipId {
    ClipId(child(track, id.as_uuid()))
}

fn identify(track: TrackId, clip: &mut Clip) {
    clip.id = clip_id(track, clip.id);
    reidentify_notes(clip);
}

impl Group {
    fn target(&self, id: TrackId) -> TrackId {
        self.tracks.get(&id).copied().unwrap_or(id)
    }

    fn plugin(&mut self, track: TrackId, config: &mut Vst3PluginConfig) {
        let old = config.instance_id;
        config.instance_id = PluginInstanceId(child(track, old.as_uuid()));
        self.plugins.insert(old, config.instance_id);
    }

    fn track(&mut self, old: &Track, name: String, include: Contents) -> Track {
        let id = self.tracks[&old.id];
        let mut t = Track {
            id,
            name,
            kind: old.kind,
            color: old.color.clone(),
            color_mode: old.color_mode,
            input: if include.input { old.input } else { None },
            profile_id: if include.source {
                old.profile_id.clone()
            } else {
                None
            },
            source: if include.source {
                old.source.clone()
            } else if old.kind == TrackKind::Audio {
                SoundSource::AudioPlayer
            } else {
                SoundSource::None
            },
            mixer: if include.mixer {
                old.mixer.clone()
            } else {
                MixerChannel::default()
            },
            sends: if include.routing {
                old.sends.clone()
            } else {
                vec![]
            },
            dsp_chain: if include.effects {
                old.dsp_chain.clone()
            } else {
                vec![]
            },
            clips: if include.clips {
                old.clips.clone()
            } else {
                vec![]
            },
        };
        t.mixer.solo = false;
        t.mixer.output_target = match old.mixer.output_target {
            OutputTarget::Bus { bus_id } if include.routing => OutputTarget::Bus {
                bus_id: self.target(bus_id),
            },
            _ => OutputTarget::Master,
        };
        for send in &mut t.sends {
            send.target_bus = self.target(send.target_bus);
        }
        if let SoundSource::ExternalVst3(config) = &mut t.source {
            self.plugin(id, config);
        }
        for slot in &mut t.dsp_chain {
            slot.id = DspNodeId(child(id, slot.id.as_uuid()));
            if let DspKind::ExternalVst3(config) = &mut slot.kind {
                self.plugin(id, config);
            }
        }
        for clip in &mut t.clips {
            identify(id, clip);
        }
        t
    }

    // A sidechain belongs to its receiving plugin. Never add a feed to an existing receiver.
    fn route(&self, mut route: AudioRoute) -> Option<AudioRoute> {
        match &mut route {
            AudioRoute::PluginOutput {
                instance_id,
                target_bus,
                ..
            } => {
                *instance_id = *self.plugins.get(instance_id)?;
                *target_bus = self.target(*target_bus);
            }
            AudioRoute::Sidechain {
                source_track,
                instance_id,
                ..
            } => {
                *instance_id = *self.plugins.get(instance_id)?;
                *source_track = self.target(*source_track);
            }
            AudioRoute::Cue { source_track, .. } => {
                *source_track = *self.tracks.get(source_track)?
            }
        }
        Some(route)
    }

    fn relations(&self, state: &mut ProjectState, include: Contents) {
        if include.routing {
            let routes: Vec<_> = state
                .audio_routes
                .iter()
                .filter_map(|r| self.route(*r))
                .collect();
            state.audio_routes.extend(routes);
        }
        if include.automation {
            let lanes: Vec<_> = state
                .automation
                .iter()
                .filter_map(|original| {
                    let id = *self.tracks.get(&original.track_id?)?;
                    let mut target = original.target;
                    match &mut target {
                        AutomationTarget::Vst3Parameter { instance_id, .. } => {
                            *instance_id = *self.plugins.get(instance_id)?
                        }
                        AutomationTarget::ReverbSend { bus_id } if include.routing => {
                            *bus_id = self.target(*bus_id)
                        }
                        AutomationTarget::ReverbSend { .. } => return None,
                        _ => {}
                    }
                    Some(humhum_schema::automation::AutomationLane {
                        track_id: Some(id),
                        target,
                        points: original.points.clone(),
                    })
                })
                .collect();
            state.automation.extend(lanes);
        }
        if include.takes {
            let groups: Vec<_> = state
                .take_groups
                .iter()
                .filter_map(|original| {
                    let id = *self.tracks.get(&original.track_id)?;
                    let mut group = original.clone();
                    group.track_id = id;
                    group.id = clip_id(id, group.id);
                    for take in &mut group.takes {
                        identify(id, take);
                    }
                    if !include.clips {
                        group.comp.clear();
                    }
                    for segment in &mut group.comp {
                        segment.clip_id = clip_id(id, segment.clip_id);
                        segment.selection.take_id = clip_id(id, segment.selection.take_id);
                        for child in &mut segment.children {
                            *child = clip_id(id, *child);
                        }
                    }
                    Some(group)
                })
                .collect();
            state.take_groups.extend(groups);
        }
    }
}

fn unique_name(names: &mut HashSet<String>, original: &str, label: CopyLabel) -> String {
    let suffix = match label {
        CopyLabel::Copy => "Copy",
        CopyLabel::Chinese => "副本",
    };
    let base = format!("{original} {suffix}");
    let mut name = base.clone();
    let mut n = 1;
    while !names.insert(name.clone()) {
        n += 1;
        name = format!("{base} {n}");
    }
    name
}

pub(crate) fn apply(
    state: &mut ProjectState,
    operation: TrackId,
    edit: DuplicateTracks,
    diffs: &mut Vec<StateDiffEvent>,
) -> Result<(), StateError> {
    let selected: HashSet<_> = edit.track_ids.iter().copied().collect();
    if selected.is_empty()
        || selected.len() != edit.track_ids.len()
        || !(1..=32).contains(&edit.copies)
    {
        return Err(StateError::Validation(
            "Select distinct tracks and 1..32 copies".into(),
        ));
    }
    let mut names = state.tracks.iter().map(|t| t.name.clone()).collect();
    let indices: Vec<_> = state
        .tracks
        .iter()
        .enumerate()
        .filter_map(|(i, t)| selected.contains(&t.id).then_some(i))
        .collect();
    if indices.len() != selected.len() {
        return Err(StateError::Validation("Unknown source track".into()));
    }
    let mut insertions = (0..state.tracks.len())
        .map(|_| Vec::new())
        .collect::<Vec<_>>();
    for index in 0..edit.copies {
        let mut group = Group::default();
        for &id in &selected {
            group.tracks.insert(id, copy_id(operation, index, id));
        }
        for &i in &indices {
            let src = &state.tracks[i];
            let track = group.track(
                src,
                unique_name(&mut names, &src.name, edit.label),
                edit.contents,
            );
            let after = match edit.placement {
                Placement::Each => i,
                Placement::Group => indices[indices.len() - 1],
                Placement::End => state.tracks.len() - 1,
            };
            insertions[after].push(track);
        }
        group.relations(state, edit.contents);
    }
    let originals = std::mem::take(&mut state.tracks);
    state
        .tracks
        .reserve(originals.len() + selected.len() * usize::from(edit.copies));
    for (src, copies) in originals.into_iter().zip(insertions) {
        state.tracks.push(src);
        for track in copies {
            diffs.push(StateDiffEvent {
                kind: "add_track".into(),
                summary: format!("Duplicated track '{}'", track.name),
                affected_track_id: Some(track.id),
                affected_clip_id: None,
            });
            state.tracks.push(track);
        }
    }
    Ok(())
}
