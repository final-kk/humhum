use super::*;
use crate::error::AudioError;
use crossbeam_utils::atomic::AtomicCell;

#[derive(Default, PartialEq)]
pub(crate) struct ResourceLayout {
    buffers: usize,
    synths: Vec<TrackId>,
    pianos: Vec<TrackId>,
    waveguides: Vec<TrackId>,
    samplers: Vec<TrackId>,
    eqs: Vec<DspNodeId>,
    comps: Vec<DspNodeId>,
    limiters: Vec<DspNodeId>,
    reverbs: Vec<DspNodeId>,
    filters: Vec<TrackId>,
    delays: Vec<(DspNodeId, usize)>,
    faders: Vec<TrackId>,
    meters: Vec<TrackId>,
}

fn check_limit(resource: &'static str, required: usize, limit: usize) -> Result<(), AudioError> {
    if required > limit {
        return Err(AudioError::Capacity { resource, required, limit });
    }
    Ok(())
}

impl ResourceLayout {
    pub(crate) fn for_plan(plan: &CompiledPlan) -> Result<Self, AudioError> {
        check_limit("graph buffers", plan.buffer_count, MAX_GRAPH_BUFFERS)?;
        let valid_index = |index: usize| index < plan.buffer_count;
        if !valid_index(plan.master_output_buffer_idx)
            || plan.track_metas.iter().filter_map(|meta| meta.output_buffer_idx).any(|index| !valid_index(index))
        {
            return Err(AudioError::InvalidGraph("output references an unknown buffer"));
        }
        if plan.cue_outputs.iter().any(|&(pair, buf)| !(2..=humhum_schema::routing::MAX_OUTPUT_PAIRS).contains(&pair) || !valid_index(buf))
            || plan.plugin_output_buffers.values().flatten().any(|&(bus, buf)| !(1..=AUX_BUSES).contains(&usize::from(bus)) || !valid_index(buf)) {
            return Err(AudioError::InvalidGraph("unknown plugin or cue output port"));
        }
        let mut layout = Self { buffers: plan.buffer_count, ..Default::default() };
        for node in &plan.nodes {
            if !valid_index(node.output_buffer_idx) || node.inputs.iter().any(|edge| !valid_index(edge.source_buffer_idx) || usize::from(edge.input_bus) > AUX_BUSES) {
                return Err(AudioError::InvalidGraph("node references an unknown buffer"));
            }
            match &node.kind {
                CompiledNodeKind::Synth { track_id, config, .. } => {
                    layout.synths.push(*track_id);
                    if config.preset.uses_waveguide() {
                        layout.waveguides.push(*track_id);
                    }
                    if config.preset.is_acoustic_piano() {
                        layout.pianos.push(*track_id);
                    }
                }
                CompiledNodeKind::Sampler {track_id,..}=>layout.samplers.push(*track_id),
                CompiledNodeKind::ParametricEq { .. } => layout.eqs.push(node.node_id),
                CompiledNodeKind::Compressor { .. } => layout.comps.push(node.node_id),
                CompiledNodeKind::Limiter { params } => {
                    check_limit("limiter lookahead samples", params.lookahead_samples as usize, LookaheadLimiter::MAX_LOOKAHEAD)?;
                    layout.limiters.push(node.node_id);
                }
                CompiledNodeKind::Reverb { .. } => layout.reverbs.push(node.node_id),
                CompiledNodeKind::AutomatedFader { track_id, low_pass, .. } if !low_pass.points.is_empty() => {
                    layout.filters.push(*track_id);
                }
                CompiledNodeKind::PdcDelay { delay_samples } => {
                    check_limit("PDC delay samples", *delay_samples, MAX_PDC_DELAY_SAMPLES)?;
                    layout.delays.push((node.node_id, *delay_samples));
                }
                CompiledNodeKind::Vst3Effect { latency_samples, .. } => {
                    check_limit("VST3 fallback delay samples", *latency_samples, MAX_PDC_DELAY_SAMPLES + VST3_REALTIME_FRAMES)?;
                    check_limit("upstream VST3 timeline samples",
                        node.cumulative_latency_samples.saturating_sub(node.inherent_latency_samples), MAX_PDC_DELAY_SAMPLES)?;
                }
                _ => {}
            }
        }
        check_limit("EQ slots", layout.eqs.len(), MAX_DSP_SLOTS)?;
        check_limit("compressor slots", layout.comps.len(), MAX_DSP_SLOTS)?;
        check_limit("limiter slots", layout.limiters.len(), MAX_DSP_SLOTS)?;
        check_limit("reverb slots", layout.reverbs.len(), 64)?;
        check_limit("PDC delay slots", layout.delays.len(), MAX_PDC_DELAY_SLOTS)?;
        layout.faders.extend(plan.track_metas.iter().map(|meta| meta.track_id));
        layout.meters.extend(plan.track_metas.iter().take(MAX_TELEMETRY_TRACKS).map(|meta| meta.track_id));
        layout.synths.sort_unstable();
        for schedule in &plan.track_schedules {
            if layout.synths.binary_search(&schedule.track_id).is_err() {
                continue;
            }
            for event in &schedule.events {
                if let RawMidiKind::ProgramChange { program } = event.kind
                    && let Some(preset) = humhum_schema::NativeSynthPreset::for_midi_program(program)
                {
                    if preset.is_acoustic_piano() {
                        layout.pianos.push(schedule.track_id);
                    } else if preset.uses_waveguide() {
                        layout.waveguides.push(schedule.track_id);
                    }
                }
            }
        }
        layout.waveguides.sort_unstable();
        layout.waveguides.dedup();
        layout.pianos.sort_unstable();
        layout.pianos.dedup();
        layout.samplers.sort_unstable();
        layout.eqs.sort_unstable();
        layout.comps.sort_unstable();
        layout.limiters.sort_unstable();
        layout.reverbs.sort_unstable();
        layout.filters.sort_unstable();
        layout.delays.sort_unstable();
        layout.faders.sort_unstable();
        layout.faders.dedup();
        layout.meters.sort_unstable();
        Ok(layout)
    }
}

pub(super) struct Pool<K, V>(Vec<(K, Box<V>)>);

impl<K: Copy + Ord, V> Pool<K, V> {
    fn new(keys: &[K], mut make: impl FnMut(K) -> V) -> Self {
        Self(keys.iter().map(|&key| (key, Box::new(make(key)))).collect())
    }

    pub(super) fn get(&mut self, key: K) -> Option<&mut V> {
        let index = self.0.binary_search_by_key(&key, |&(id, _)| id).ok()?;
        Some(self.0[index].1.as_mut())
    }

    pub(super) fn values_mut(&mut self) -> impl Iterator<Item = &mut V> {
        self.0.iter_mut().map(|(_, value)| value.as_mut())
    }

    pub(super) fn reset_all(&mut self, reset: impl FnMut(&mut V)) {
        self.values_mut().for_each(reset);
    }

    fn inherit(&mut self, previous: &mut Self) {
        self.inherit_if(previous, |_, _| true);
    }

    fn inherit_if(&mut self, previous: &mut Self, compatible: impl Fn(&V, &V) -> bool) {
        let mut previous_slots = previous.0.iter_mut().peekable();
        for (key, replacement) in &mut self.0 {
            while previous_slots.next_if(|(old, _)| *old < *key).is_some() {}
            if let Some((_, retained)) = previous_slots.next_if(|(old, _)| old == key)
                && compatible(replacement, retained)
            {
                std::mem::swap(replacement, retained);
            }
        }
    }
}

pub(super) struct TrackFaderSmoother {
    gain_l: humhum_dsp::SmoothedParam,
    gain_r: humhum_dsp::SmoothedParam,
    initialized: bool,
}

impl TrackFaderSmoother {
    fn new(sample_rate: f32) -> Self {
        Self {
            gain_l: humhum_dsp::SmoothedParam::new(0.0, sample_rate, 7.0),
            gain_r: humhum_dsp::SmoothedParam::new(0.0, sample_rate, 7.0),
            initialized: false,
        }
    }

    #[inline]
    pub(super) fn set_target(&mut self, gl: f32, gr: f32) {
        if !self.initialized {
            self.gain_l.reset(gl);
            self.gain_r.reset(gr);
            self.initialized = true;
        } else {
            self.gain_l.set_target(gl);
            self.gain_r.set_target(gr);
        }
    }

    #[inline]
    pub(super) fn reset_to(&mut self, gl: f32, gr: f32) {
        self.gain_l.reset(gl);
        self.gain_r.reset(gr);
        self.initialized = true;
    }

    #[inline]
    pub(super) fn next_gains(&mut self) -> (f32, f32) {
        (self.gain_l.advance(), self.gain_r.advance())
    }
}

pub(super) struct GraphResources {
    pub(super) buffers: Vec<StereoBlock>,
    pub(super) synths: Pool<TrackId, PolySynth>,
    pub(super) samplers: Pool<TrackId,crate::assets::sampler::Voices>,
    pub(super) eqs: Pool<DspNodeId, ParametricEq>,
    pub(super) comps: Pool<DspNodeId, Compressor>,
    pub(super) limiters: Pool<DspNodeId, LookaheadLimiter>,
    pub(super) reverbs: Pool<DspNodeId, StereoReverb>,
    pub(super) automation_filters: Pool<TrackId, [f32; 2]>,
    pub(super) delays: Pool<(DspNodeId, usize), PdcDelayLine>,
    pub(super) fader_smoothers: Pool<TrackId, TrackFaderSmoother>,
    pub(super) track_lufs: Pool<TrackId, LoudnessMeter>,
}

impl GraphResources {
    pub(super) fn new(layout: &ResourceLayout, sample_rate: u32) -> Self {
        let rate = sample_rate.max(8_000) as f32;
        Self {
            buffers: vec![StereoBlock::default(); layout.buffers],
            synths: Pool::new(&layout.synths, |id| {
                PolySynth::prepare(
                    rate,
                    layout.pianos.binary_search(&id).is_ok(),
                    layout.waveguides.binary_search(&id).is_ok(),
                )
            }),
            samplers:Pool::new(&layout.samplers, |_| Default::default()),
            eqs: Pool::new(&layout.eqs, |_| ParametricEq::new(rate)),
            comps: Pool::new(&layout.comps, |_| Compressor::new(rate)),
            limiters: Pool::new(&layout.limiters, |_| LookaheadLimiter::new(rate)),
            reverbs: Pool::new(&layout.reverbs, |_| StereoReverb::new(rate)),
            automation_filters: Pool::new(&layout.filters, |_| [0.0; 2]),
            delays: Pool::new(&layout.delays, |(_, samples)| PdcDelayLine::new(samples)),
            fader_smoothers: Pool::new(&layout.faders, |_| TrackFaderSmoother::new(rate)),
            track_lufs: Pool::new(&layout.meters, |_| LoudnessMeter::new(rate)),
        }
    }

    fn inherit(&mut self, previous: &mut Self) {
        self.synths.inherit_if(&mut previous.synths, |a, b| a.same_capacity(b));
        self.samplers.inherit(&mut previous.samplers);
        self.eqs.inherit(&mut previous.eqs);
        self.comps.inherit(&mut previous.comps);
        self.limiters.inherit(&mut previous.limiters);
        self.reverbs.inherit(&mut previous.reverbs);
        self.automation_filters.inherit(&mut previous.automation_filters);
        self.delays.inherit(&mut previous.delays);
        self.fader_smoothers.inherit(&mut previous.fader_smoothers);
        self.track_lufs.inherit(&mut previous.track_lufs);
    }
}

pub(crate) struct PreparedResources {
    pub(crate) layout: ResourceLayout,
    next: AtomicCell<Option<Box<GraphResources>>>,
    retired: AtomicCell<Option<Box<GraphResources>>>,
}

const _: () = assert!(AtomicCell::<Option<Box<GraphResources>>>::is_lock_free());

impl PreparedResources {
    pub(crate) fn new(layout: ResourceLayout, sample_rate: u32) -> Self {
        let resources = GraphResources::new(&layout, sample_rate);
        Self { layout, next: AtomicCell::new(Some(Box::new(resources))), retired: AtomicCell::new(None) }
    }

    pub(crate) fn install(&self, executor: &mut AudioGraphExecutor) {
        if let Some(mut next) = self.next.take() {
            next.inherit(&mut executor.resources);
            std::mem::swap(&mut executor.resources, &mut next);
            // A single consumer can take this bank once. The control thread owns its retirement.
            self.retired.store(Some(next));
        }
    }

    pub(crate) fn reclaim(&self) {
        drop(self.retired.take());
    }
}
