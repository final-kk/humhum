use humhum_compiler::{CompiledNodeKind as Node, CompiledPlan};
use humhum_schema::{
    DspKind, PluginInstanceId, ProjectState, SoundSource, TrackId,
    query::{MonitorConnection, MonitorPath, MonitorStage, MonitorStageKind as Stage},
};
use std::collections::HashMap;

pub(super) fn describe(
    state: &ProjectState,
    plan: &CompiledPlan,
    plugins: &HashMap<PluginInstanceId, humhum_schema::query::MonitorPluginStats>,
    track: TrackId,
) -> MonitorPath {
    let mut stages = Vec::new();
    let mut reached = HashMap::new();
    let mut input_available = false;
    for node in &plan.nodes {
        let source = match &node.kind {
            Node::AudioClipPlayer { track_id, .. } | Node::Synth { track_id, .. } | Node::Sampler{track_id,..} => {
                *track_id == track
            }
            Node::Vst3Instrument {
                track_id, slot_idx, ..
            } => *track_id == track && slot_idx.is_some(),
            _ => false,
        };
        let inputs: Vec<_> = node
            .inputs
            .iter()
            .filter_map(|edge| {
                Some(MonitorConnection {
                    from: *reached.get(&edge.source_buffer_idx)?,
                    input_bus: edge.input_bus,
                    gain_l: edge.gain_l,
                    gain_r: edge.gain_r,
                })
            })
            .collect();
        if !source && inputs.is_empty() {
            continue;
        }
        input_available |= source;
        let kind = match &node.kind {
            Node::Vst3Instrument { .. } => Stage::Vst3Instrument,
            Node::Vst3Effect { .. } => Stage::Vst3Effect,
            Node::Synth { .. } | Node::Sampler{..} => Stage::Instrument,
            Node::AudioClipPlayer { .. } => Stage::AudioInput,
            Node::ParametricEq { .. } => Stage::Equalizer,
            Node::Compressor { .. } => Stage::Compressor,
            Node::Limiter { .. } => Stage::Limiter,
            Node::GainPan { .. } => Stage::Gain,
            Node::AutomatedFader { .. } => Stage::Fader,
            Node::AutomatedSend { .. } => Stage::Send,
            Node::Reverb { .. } => Stage::Reverb,
            Node::PdcDelay { .. } => Stage::DelayCompensation,
            Node::PluginAuxOutput => Stage::PluginAuxOutput,
            Node::MixBus => Stage::Bus,
            Node::MasterOut { .. } => Stage::Master,
        };
        let plugin = match &node.kind {
            Node::Vst3Instrument { instance_id, .. } | Node::Vst3Effect { instance_id, .. } => {
                Some(*instance_id)
            }
            _ => None,
        };
        let owner = node
            .track_id
            .and_then(|id| state.tracks.iter().find(|t| t.id == id));
        let name = if let Some(id) = plugin {
            plugin_name(state, owner, id)
        } else {
            owner.map(|t| t.name.clone())
        };
        let cue_output_pair = plan
            .cue_outputs
            .iter()
            .find(|(_, buffer)| *buffer == node.output_buffer_idx)
            .map(|(pair, _)| *pair);
        stages.push(MonitorStage {
            node_id: node.node_id,
            kind,
            owner: node.track_id,
            name,
            plugin,
            plugin_stats: plugin.and_then(|id| plugins.get(&id).copied()),
            latency_samples: node.inherent_latency_samples,
            cumulative_latency_samples: node.cumulative_latency_samples,
            cue_output_pair,
            inputs,
        });
        reached.insert(node.output_buffer_idx, node.node_id);
    }
    MonitorPath {
        input_available,
        track_audible: plan
            .track_metas
            .iter()
            .any(|m| m.track_id == track && m.is_audible),
        sample_rate: plan.sample_rate,
        graph_latency_samples: plan.pdc_report.total_latency_samples,
        stages,
    }
}

fn plugin_name(
    state: &ProjectState,
    owner: Option<&humhum_schema::Track>,
    id: PluginInstanceId,
) -> Option<String> {
    if let Some(track) = owner
        && let SoundSource::ExternalVst3(cfg) = &track.source
        && cfg.instance_id == id
    {
        return Some(cfg.plugin_name.clone());
    }
    owner
        .map_or(&state.master.dsp_chain, |t| &t.dsp_chain)
        .iter()
        .find_map(|s| match &s.kind {
            DspKind::ExternalVst3(cfg) if cfg.instance_id == id => Some(cfg.plugin_name.clone()),
            _ => None,
        })
}
