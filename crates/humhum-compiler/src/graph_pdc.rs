use crate::error::CompileError;
use crate::CompiledTempoMap;
use crate::plan::{
    AutomationCurve, BufferEdge, CompiledNode, CompiledNodeKind, CompiledTrackMeta, InsertedPdcDelay, PdcNodeDelay,
    PdcReport, Vst3CompileContext,
};
use humhum_schema::{
    DspKind, DspNodeId, GainParams, OutputTarget, ProjectState, SoundSource, TrackId, TrackKind,
    Vst3PluginConfig,
};
use humhum_schema::automation::AutomationTarget;
use std::collections::{HashMap, VecDeque};
use uuid::Uuid;
use humhum_schema::PluginInstanceId;
use humhum_schema::routing::{AudioRoute, MAX_PLUGIN_BUSES, MAX_OUTPUT_PAIRS};

fn generated_node(parent: Uuid, role: &[u8]) -> DspNodeId {
    DspNodeId::from_uuid(Uuid::new_v5(&parent, role))
}

struct DraftNode {
    node_id: DspNodeId,
    track_id: Option<TrackId>,
    kind: CompiledNodeKind,
    inherent_latency: usize,
    inputs: Vec<DraftEdge>,
}

#[derive(Clone, Copy)]
struct DraftEdge {
    input_bus: u16,
    from_idx: usize,
    gain_l: f32,
    gain_r: f32,
}

pub struct BuiltGraph {
    pub buffer_count: usize,
    pub nodes: Vec<CompiledNode>,
    pub master_output_buffer_idx: usize,
    pub track_metas: Vec<CompiledTrackMeta>,
    pub plugin_output_buffers: HashMap<PluginInstanceId, Vec<(u16, usize)>>,
    pub cue_outputs: Vec<(u16, usize)>,
    pub pdc_report: PdcReport,
}

fn db_to_lin(db: f32) -> f32 {
    if db <= -90.0 {
        0.0
    } else {
        10.0_f32.powf(db / 20.0)
    }
}

fn pan_gains(pan: f32) -> (f32, f32) {
    let p = pan.clamp(-1.0, 1.0);
    let angle = (p + 1.0) * 0.25 * std::f32::consts::PI;
    (angle.cos(), angle.sin())
}

fn inherent_latency_for_kind(kind: &CompiledNodeKind) -> usize {
    match kind {
        CompiledNodeKind::Limiter { params } => params.lookahead_samples as usize,
        CompiledNodeKind::Vst3Instrument {
            latency_samples, ..
        }
        | CompiledNodeKind::Vst3Effect {
            latency_samples, ..
        } => *latency_samples,
        _ => 0,
    }
}

fn resolve_vst3_slot(
    cfg: &Vst3PluginConfig,
    vst3_ctx: Option<&Vst3CompileContext>,
) -> (Option<usize>, usize) {
    if let Some((slot_idx, live_latency)) = vst3_ctx.and_then(|ctx| ctx.slots.get(&cfg.instance_id))
    {
        (Some(*slot_idx), *live_latency as usize)
    } else {
        (None, cfg.reported_latency_samples as usize)
    }
}

fn compile_dsp_kind(
    kind: &DspKind,
    track_id: Option<TrackId>,
    vst3_ctx: Option<&Vst3CompileContext>,
) -> CompiledNodeKind {
    match kind {
        DspKind::ParametricEq(p) => CompiledNodeKind::ParametricEq { params: *p },
        DspKind::Compressor(p) => CompiledNodeKind::Compressor {
            params: *p,
            track_id,
        },
        DspKind::Limiter(p) => CompiledNodeKind::Limiter { params: *p },
        DspKind::Gain(p) => CompiledNodeKind::GainPan { params: *p, is_track_fader: false, is_audible: true },
        DspKind::Reverb(p) => CompiledNodeKind::Reverb { params: *p },
        DspKind::ExternalVst3(cfg) => {
            let (slot_idx, latency_samples) = resolve_vst3_slot(cfg, vst3_ctx);
            CompiledNodeKind::Vst3Effect {
                instance_id: cfg.instance_id,
                slot_idx,
                latency_samples,
            }
        }
    }
}

pub fn build_audio_dag_with_pdc(
    state: &ProjectState,
    tempo: &CompiledTempoMap,
    vst3_ctx: Option<&Vst3CompileContext>,
    pdc_enabled: bool,
) -> Result<BuiltGraph, CompileError> {
    let skipped = |id| vst3_ctx.is_some_and(|ctx| ctx.skipped.contains(&id));
    let deferred = |id| vst3_ctx.is_some_and(|ctx| ctx.deferred.contains(&id));
    let active_slot = |slot: &humhum_schema::DspSlot| slot.enabled
        && !matches!(&slot.kind, DspKind::ExternalVst3(cfg) if skipped(cfg.instance_id));
    let any_solo = state
        .tracks
        .iter()
        .any(|t| t.kind != TrackKind::Bus && t.mixer.solo);

    let mut drafts: Vec<DraftNode> = Vec::new();
    let mut track_pre_fader_node: HashMap<TrackId, usize> = HashMap::new();
    let mut track_post_fader_node: HashMap<TrackId, usize> = HashMap::new();
    let mut bus_input_node: HashMap<TrackId, usize> = HashMap::new();
    let mut track_audible: HashMap<TrackId, bool> = HashMap::new();
    let mut automation = HashMap::new();
    for lane in &state.automation {
        if let Some(track) = lane.track_id && !matches!(lane.target, AutomationTarget::Vst3Parameter { .. }) {
            automation.insert((track, lane.target), AutomationCurve::compile(&lane.points, tempo, 0));
        }
    }

    // First create MixBus anchor nodes for all Bus tracks so any track can route/send to them.
    for track in &state.tracks {
        if track.kind == TrackKind::Bus {
            let idx = drafts.len();
            drafts.push(DraftNode {
                node_id: generated_node(track.id.as_uuid(), b"bus-in"),
                track_id: Some(track.id),
                kind: CompiledNodeKind::MixBus,
                inherent_latency: 0,
                inputs: Vec::new(),
            });
            bus_input_node.insert(track.id, idx);
        }
    }

    // Build source -> DSP chain -> GainPan chain for every track.
    for track in &state.tracks {
        let is_audible = match track.kind {
            TrackKind::Bus => !track.mixer.mute,
            TrackKind::Instrument | TrackKind::Audio => {
                !track.mixer.mute && (!any_solo || track.mixer.solo)
            }
        };
        track_audible.insert(track.id, is_audible);

        let bypass = state.fully_frozen(track);
        let mut head_idx = if bypass { 0 } else { match track.kind {
            TrackKind::Bus => bus_input_node[&track.id],
            TrackKind::Instrument | TrackKind::Audio => {
                let kind = match &track.source {
                    SoundSource::Sampler(config)=>CompiledNodeKind::Sampler{track_id:track.id,config:config.clone(),muted:!is_audible},
                    SoundSource::NativeSynth(cfg) => CompiledNodeKind::Synth {
                        track_id: track.id,
                        config: cfg.clone(),
                        muted: !is_audible,
                    },
                    SoundSource::ExternalVst3(cfg) if skipped(cfg.instance_id) => CompiledNodeKind::MixBus,
                    SoundSource::ExternalVst3(cfg) => {
                        let (slot_idx, latency_samples) = resolve_vst3_slot(cfg, vst3_ctx);
                        CompiledNodeKind::Vst3Instrument {
                            track_id: track.id,
                            instance_id: cfg.instance_id,
                            slot_idx,
                            latency_samples,
                            muted: !is_audible,
                        }
                    }
                    SoundSource::AudioPlayer | SoundSource::Vocal(_) => CompiledNodeKind::AudioClipPlayer {
                        track_id: track.id,
                        muted: !is_audible,
                    },
                    SoundSource::None => CompiledNodeKind::GainPan {
                        params: GainParams {
                            gain_db: -120.0,
                            pan: 0.0,
                        },
                        is_track_fader: false,
                        is_audible: true,
                    },
                };
                let latency = inherent_latency_for_kind(&kind);
                let idx = drafts.len();
                drafts.push(DraftNode {
                    node_id: generated_node(track.id.as_uuid(), b"source"),
                    track_id: Some(track.id),
                    kind,
                    inherent_latency: latency,
                    inputs: Vec::new(),
                });
                idx
            }
        }};

        for slot in &track.dsp_chain {
            if bypass || !active_slot(slot) {
                continue;
            }
            let kind = compile_dsp_kind(&slot.kind, Some(track.id), vst3_ctx);
            let latency = inherent_latency_for_kind(&kind);
            let idx = drafts.len();
            drafts.push(DraftNode {
                node_id: slot.id,
                track_id: Some(track.id),
                kind,
                inherent_latency: latency,
                inputs: vec![DraftEdge { input_bus: 0,
                    from_idx: head_idx,
                    gain_l: 1.0,
                    gain_r: 1.0,
                }],
            });
            head_idx = idx;
        }

        if let Some(port) = state.frozen_output(track.id, 0) {
            head_idx = drafts.len();
            drafts.push(DraftNode { node_id: generated_node(port.clip.id.as_uuid(), b"frozen-output"), track_id:Some(track.id),
                kind:CompiledNodeKind::AudioClipPlayer { track_id:port.playback_id(), muted:!is_audible }, inherent_latency:0, inputs:Vec::new() });
        }
        track_pre_fader_node.insert(track.id, head_idx);

        let fader_gain_db = if is_audible {
            track.mixer.volume_db
        } else {
            -120.0
        };
        let fader_idx = drafts.len();
        let params = GainParams { gain_db: fader_gain_db, pan: track.mixer.pan };
        let volume = automation.remove(&(track.id, AutomationTarget::Volume)).unwrap_or_default();
        let pan = automation.remove(&(track.id, AutomationTarget::Pan)).unwrap_or_default();
        let low_pass = automation.remove(&(track.id, AutomationTarget::LowPass)).unwrap_or_default();
        let kind = if is_audible && [&volume, &pan, &low_pass].iter().any(|curve| !curve.points.is_empty()) {
            CompiledNodeKind::AutomatedFader { track_id: track.id, params, volume, pan, low_pass }
        } else {
            CompiledNodeKind::GainPan { params, is_track_fader: true, is_audible }
        };
        drafts.push(DraftNode {
            node_id: generated_node(track.id.as_uuid(), b"fader"),
            track_id: Some(track.id),
            kind,
            inherent_latency: 0,
            inputs: vec![DraftEdge { input_bus: 0,
                from_idx: head_idx,
                gain_l: 1.0,
                gain_r: 1.0,
            }],
        });
        track_post_fader_node.insert(track.id, fader_idx);
    }

    // Master Mix node + Master DSP chain + MasterOut
    let master_mix_idx = drafts.len();
    drafts.push(DraftNode {
        node_id: generated_node(state.id, b"master-mix"),
        track_id: None,
        kind: CompiledNodeKind::MixBus,
        inherent_latency: 0,
        inputs: Vec::new(),
    });

    // Wire track outputs & sends
    for track in &state.tracks {
        let post_idx = track_post_fader_node[&track.id];
        match track.mixer.output_target {
            OutputTarget::Master => {
                drafts[master_mix_idx].inputs.push(DraftEdge { input_bus: 0,
                    from_idx: post_idx,
                    gain_l: 1.0,
                    gain_r: 1.0,
                });
            }
            OutputTarget::Bus { bus_id } => {
                let Some(&bus_idx) = bus_input_node.get(&bus_id) else {
                    return Err(CompileError::MissingBus(bus_id));
                };
                drafts[bus_idx].inputs.push(DraftEdge { input_bus: 0,
                    from_idx: post_idx,
                    gain_l: 1.0,
                    gain_r: 1.0,
                });
            }
        }

        let audible = track_audible.get(&track.id).copied().unwrap_or(true);
        for send in &track.sends {
            let Some(&bus_idx) = bus_input_node.get(&send.target_bus) else {
                return Err(CompileError::MissingBus(send.target_bus));
            };
            let src_idx = if send.pre_fader {
                track_pre_fader_node[&track.id]
            } else {
                post_idx
            };
            let gain = if audible { db_to_lin(send.gain_db) } else { 0.0 };
            if audible && let Some(gain) = automation.remove(&(track.id, AutomationTarget::ReverbSend { bus_id: send.target_bus })) {
                let send_idx = drafts.len();
                drafts.push(DraftNode {
                    node_id: generated_node(track.id.as_uuid(), format!("send:{}", send.target_bus).as_bytes()),
                    track_id: Some(track.id),
                    kind: CompiledNodeKind::AutomatedSend { gain, bus_id:send.target_bus },
                    inherent_latency: 0,
                    inputs: vec![DraftEdge { input_bus: 0, from_idx: src_idx, gain_l: 1.0, gain_r: 1.0 }],
                });
                drafts[bus_idx].inputs.push(DraftEdge { input_bus: 0, from_idx: send_idx, gain_l: 1.0, gain_r: 1.0 });
                continue;
            }
            let (gl, gr) = pan_gains(0.0);
            drafts[bus_idx].inputs.push(DraftEdge { input_bus: 0,
                from_idx: src_idx,
                gain_l: gain * gl * std::f32::consts::SQRT_2,
                gain_r: gain * gr * std::f32::consts::SQRT_2,
            });
        }
    }

    let mut master_head = master_mix_idx;
    for slot in &state.master.dsp_chain {
        if !active_slot(slot) {
            continue;
        }
        let kind = compile_dsp_kind(&slot.kind, None, vst3_ctx);
        let latency = inherent_latency_for_kind(&kind);
        let idx = drafts.len();
        drafts.push(DraftNode {
            node_id: slot.id,
            track_id: None,
            kind,
            inherent_latency: latency,
            inputs: vec![DraftEdge { input_bus: 0,
                from_idx: master_head,
                gain_l: 1.0,
                gain_r: 1.0,
            }],
        });
        master_head = idx;
    }

    let master_out_idx = drafts.len();
    drafts.push(DraftNode {
        node_id: generated_node(state.id, b"master-out"),
        track_id: None,
        kind: CompiledNodeKind::MasterOut {
            volume_db: state.master.volume_db,
        },
        inherent_latency: 0,
        inputs: vec![DraftEdge { input_bus: 0,
            from_idx: master_head,
            gain_l: 1.0,
            gain_r: 1.0,
        }],
    });

    let plugin_nodes: HashMap<_, _> = drafts.iter().enumerate().filter_map(|(idx, node)| match node.kind {
        CompiledNodeKind::Vst3Instrument { instance_id, .. } | CompiledNodeKind::Vst3Effect { instance_id, .. } => Some((instance_id, idx)),
        _ => None,
    }).collect();
    let bypassed: std::collections::HashSet<_> = state.tracks.iter().flat_map(|track| &track.dsp_chain)
        .chain(&state.master.dsp_chain).filter(|slot| !slot.enabled)
        .filter_map(|slot| match &slot.kind { DspKind::ExternalVst3(cfg) => Some(cfg.instance_id), _ => None }).collect();
    let mut plugin_output_buffers: HashMap<_, Vec<(u16, usize)>> = HashMap::new();
    let mut frozen_aux_nodes = HashMap::<TrackId, Vec<(u16, usize)>>::new();
    let mut cue_outputs = std::collections::BTreeMap::new();
    let plugin = |id: PluginInstanceId, bus: u16, input: bool| {
        if bus == 0 || usize::from(bus) >= MAX_PLUGIN_BUSES {
            return Err(CompileError::AudioRoute(format!("auxiliary bus {bus} is out of range")));
        }
        if let Some(ctx) = vst3_ctx {
            let enabled = ctx.buses.get(&id).is_some_and(|buses| {
                let ports = if input { &buses.inputs } else { &buses.outputs };
                ports.iter().any(|port| port.index == bus && port.enabled && (1..=2).contains(&port.channels))
            });
            if !enabled { return Err(CompileError::AudioRoute(format!("{} bus {bus} is unavailable on {id}", if input { "input" } else { "output" }))); }
        }
        plugin_nodes.get(&id).copied().ok_or_else(|| CompileError::AudioRoute(format!("VST3 instance {id} is unavailable")))
    };
    let source = |track: TrackId, pre: bool, db: f32| {
        let nodes = if pre { &track_pre_fader_node } else { &track_post_fader_node };
        let idx = *nodes.get(&track).ok_or_else(|| CompileError::AudioRoute(format!("unknown source track {track}")))?;
        let gain = if track_audible[&track] { db_to_lin(db) } else { 0.0 };
        Ok(DraftEdge { from_idx: idx, input_bus: 0, gain_l: gain, gain_r: gain })
    };
    for &route in &state.audio_routes {
        if route.instance_id().is_some_and(|id| bypassed.contains(&id) || skipped(id)) { continue; }
        match route {
            AudioRoute::PluginOutput { instance_id, bus_index, target_bus } => {
                let target = *bus_input_node.get(&target_bus).ok_or(CompileError::MissingBus(target_bus))?;
                if let Some(port) = state.frozen_outputs.iter().find(|p| p.instance_id == Some(instance_id) && p.bus_index == bus_index) {
                    let idx = drafts.len();
                    drafts.push(DraftNode { node_id: generated_node(port.clip.id.as_uuid(), b"frozen-output"), track_id:Some(port.track_id),
                        kind:CompiledNodeKind::AudioClipPlayer { track_id:port.playback_id(), muted:!track_audible[&port.track_id] }, inherent_latency:0, inputs:Vec::new() });
                    drafts[target].inputs.push(DraftEdge { from_idx:idx, input_bus:0, gain_l:1.0,gain_r:1.0 });
                    frozen_aux_nodes.entry(port.track_id).or_default().push((bus_index,idx));
                    continue;
                }
                if deferred(instance_id) {
                    continue;
                }
                let src = plugin(instance_id, bus_index, false)?;
                let idx = drafts.len();
                drafts.push(DraftNode {
                    node_id: generated_node(instance_id.as_uuid(), format!("out:{bus_index}").as_bytes()),
                    track_id: drafts[src].track_id, kind: CompiledNodeKind::PluginAuxOutput, inherent_latency: 0,
                    // The plugin writes this node's output directly. The dependency orders the node and propagates PDC.
                    inputs: vec![DraftEdge { from_idx: src, input_bus: 0, gain_l: 0.0, gain_r: 0.0 }],
                });
                plugin_output_buffers.entry(instance_id).or_default().push((bus_index, idx));
                let gain = if drafts[src].track_id.is_some_and(|track| !track_audible[&track]) { 0.0 } else { 1.0 };
                drafts[target].inputs.push(DraftEdge { from_idx: idx, input_bus: 0, gain_l: gain, gain_r: gain });
            }
            AudioRoute::Sidechain { source_track, instance_id, bus_index, pre_fader, gain_db } => {
                if !plugin_nodes.contains_key(&instance_id) && state.tracks.iter().any(|track| state.fully_frozen(track) &&
                    (matches!(&track.source, SoundSource::ExternalVst3(cfg) if cfg.instance_id == instance_id)
                    || track.dsp_chain.iter().any(|slot| matches!(&slot.kind, DspKind::ExternalVst3(cfg) if cfg.instance_id == instance_id)))) { continue; }
                if deferred(instance_id) {
                    continue;
                }
                let idx = plugin(instance_id, bus_index, true)?;
                let mut edge = source(source_track, pre_fader, gain_db)?;
                edge.input_bus = bus_index;
                drafts[idx].inputs.push(edge);
            }
            AudioRoute::Cue { source_track, output_pair, pre_fader, gain_db } => {
                if !(2..=MAX_OUTPUT_PAIRS).contains(&output_pair) {
                    return Err(CompileError::AudioRoute(format!("cue output pair {output_pair} is out of range")));
                }
                let idx = *cue_outputs.entry(output_pair).or_insert_with(|| {
                    let idx = drafts.len();
                    drafts.push(DraftNode {
                        node_id: generated_node(state.id, format!("cue:{output_pair}").as_bytes()),
                        track_id: None, kind: CompiledNodeKind::MixBus, inherent_latency: 0, inputs: Vec::new(),
                    });
                    idx
                });
                drafts[idx].inputs.push(source(source_track, pre_fader, gain_db)?);
            }
        }
    }
    for ports in plugin_output_buffers.values_mut() { ports.sort_unstable_by_key(|port| port.0); }

    // Kahn topological sort over `drafts`
    let n = drafts.len();
    let mut in_degree = vec![0usize; n];
    let mut successors = vec![Vec::<usize>::new(); n];
    for (v, node) in drafts.iter().enumerate() {
        in_degree[v] = node.inputs.len();
        for edge in &node.inputs {
            successors[edge.from_idx].push(v);
        }
    }

    let mut queue = VecDeque::new();
    for (i, &deg) in in_degree.iter().enumerate() {
        if deg == 0 {
            queue.push_back(i);
        }
    }

    let mut topo_order = Vec::with_capacity(n);
    while let Some(u) = queue.pop_front() {
        topo_order.push(u);
        for &v in &successors[u] {
            in_degree[v] -= 1;
            if in_degree[v] == 0 {
                queue.push_back(v);
            }
        }
    }

    if topo_order.len() != n {
        let cycle_track = drafts
            .iter()
            .enumerate()
            .find(|(i, _)| in_degree[*i] > 0)
            .and_then(|(_, d)| d.track_id)
            .unwrap_or_else(TrackId::new);
        return Err(CompileError::RoutingCycle(cycle_track));
    }

    // Longest-path latency propagation
    let mut max_in_delay = vec![0usize; n];
    let mut cum_delay = vec![0usize; n];
    for &v in &topo_order {
        let mut best_in = 0usize;
        for edge in &drafts[v].inputs {
            best_in = best_in.max(cum_delay[edge.from_idx]);
        }
        max_in_delay[v] = best_in;
        cum_delay[v] = best_in + drafts[v].inherent_latency;
    }

    // Allocate output buffers for original nodes, then materialize nodes + inserted PdcDelay nodes
    let mut draft_out_buf = vec![0usize; n];
    for (i, slot) in draft_out_buf.iter_mut().enumerate() {
        *slot = i;
    }
    let mut next_buffer_idx = n;

    let mut compiled_nodes = Vec::with_capacity(n + 8);
    let mut node_delays = Vec::with_capacity(n + 8);
    let mut inserted_delay_nodes = Vec::new();

    for &v in &topo_order {
        let draft = &drafts[v];
        let mut resolved_inputs = Vec::with_capacity(draft.inputs.len());
        let mut parallel_delays = HashMap::<usize, usize>::new();

        for edge in &draft.inputs {
            let needed_delay = max_in_delay[v].saturating_sub(cum_delay[edge.from_idx]);
            if pdc_enabled && needed_delay > 0 {
                // A post-fader send and the main output may feed the same bus from the same node.
                let parallel = parallel_delays.entry(edge.from_idx).or_default();
                let delay_node_id = generated_node(drafts[edge.from_idx].node_id.as_uuid(),
                    format!("pdc:{}:{parallel}", draft.node_id).as_bytes());
                *parallel += 1;
                let delay_buf = next_buffer_idx;
                next_buffer_idx += 1;

                compiled_nodes.push(CompiledNode {
                    node_id: delay_node_id,
                    track_id: drafts[edge.from_idx].track_id,
                    kind: CompiledNodeKind::PdcDelay {
                        delay_samples: needed_delay,
                    },
                    inputs: vec![BufferEdge {
                        input_bus: 0,
                        source_buffer_idx: draft_out_buf[edge.from_idx],
                        gain_l: 1.0,
                        gain_r: 1.0,
                    }],
                    output_buffer_idx: delay_buf,
                    inherent_latency_samples: needed_delay,
                    cumulative_latency_samples: max_in_delay[v],
                });
                node_delays.push(PdcNodeDelay {
                    node_id: delay_node_id,
                    track_id: drafts[edge.from_idx].track_id,
                    inherent_latency: needed_delay,
                    cumulative_latency: max_in_delay[v],
                });
                inserted_delay_nodes.push(InsertedPdcDelay {
                    delay_node_id,
                    target_node_id: draft.node_id,
                    delay_samples: needed_delay,
                });

                resolved_inputs.push(BufferEdge {
                    input_bus: edge.input_bus,
                    source_buffer_idx: delay_buf,
                    gain_l: edge.gain_l,
                    gain_r: edge.gain_r,
                });
            } else {
                resolved_inputs.push(BufferEdge {
                    input_bus: edge.input_bus,
                    source_buffer_idx: draft_out_buf[edge.from_idx],
                    gain_l: edge.gain_l,
                    gain_r: edge.gain_r,
                });
            }
        }

        compiled_nodes.push(CompiledNode {
            node_id: draft.node_id,
            track_id: draft.track_id,
            kind: draft.kind.clone(),
            inputs: resolved_inputs,
            output_buffer_idx: draft_out_buf[v],
            inherent_latency_samples: draft.inherent_latency,
            cumulative_latency_samples: cum_delay[v],
        });
        node_delays.push(PdcNodeDelay {
            node_id: draft.node_id,
            track_id: draft.track_id,
            inherent_latency: draft.inherent_latency,
            cumulative_latency: cum_delay[v],
        });
    }

    let track_metas = state
        .tracks
        .iter()
        .map(|t| CompiledTrackMeta {
            track_id: t.id,
            track_name: t.name.clone(),
            output_buffer_idx: track_post_fader_node.get(&t.id).map(|&idx| draft_out_buf[idx]),
            pre_fader_buffer_idx: track_pre_fader_node.get(&t.id).map(|&idx| draft_out_buf[idx]),
            aux_outputs: {
                let mut ports = match &t.source {
                    SoundSource::ExternalVst3(cfg) => plugin_output_buffers.get(&cfg.instance_id).cloned().unwrap_or_default(),
                    _ => Vec::new(),
                };
                if let Some(frozen) = frozen_aux_nodes.get(&t.id) {
                    ports.extend(frozen.iter().map(|(index,node)| (*index,draft_out_buf[*node])));
                    ports.sort_unstable_by_key(|p|p.0);
                }
                ports
            },
            post_fader_latency_samples: track_post_fader_node.get(&t.id).map_or(0, |&idx| cum_delay[idx]),
            is_audible: track_audible.get(&t.id).copied().unwrap_or(false),
        })
        .collect();

    Ok(BuiltGraph {
        plugin_output_buffers,
        cue_outputs: cue_outputs.into_iter().collect(),
        buffer_count: next_buffer_idx,
        nodes: compiled_nodes,
        master_output_buffer_idx: draft_out_buf[master_out_idx],
        track_metas,
        pdc_report: PdcReport {
            total_latency_samples: cum_delay[master_out_idx],
            node_delays,
            inserted_delay_nodes,
        },
    })
}
