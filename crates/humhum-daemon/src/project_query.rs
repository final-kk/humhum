use crate::service::DaemonCore;
use humhum_schema::{
    BeatRange, Clip, ClipContent, ExpressionLane, ProjectState, ProjectVersion, Track, TrackId,
    query::{GetClipArgs, ProjectQuery, QueryNotesArgs},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use tonic::Status;
mod monitor_path;
mod composition;

pub(crate) struct Snapshot {
    state: Arc<ProjectState>,
    plan: Arc<humhum_compiler::CompiledPlan>,
    pub(crate) monitor_plugins: std::collections::HashMap<humhum_schema::PluginInstanceId, humhum_schema::query::MonitorPluginStats>,
    version: ProjectVersion,
    branches: Vec<String>,
    can_undo: bool,
    can_redo: bool,
    output_channels: usize,
    streaming: Option<humhum_audio::assets::StreamStats>,
}

struct Page {
    offset: usize,
    limit: usize,
    seen: usize,
}

impl Page {
    fn take(&mut self) -> bool {
        let index = self.seen;
        self.seen += 1;
        index >= self.offset && index - self.offset < self.limit
    }
}

impl Snapshot {
    pub(crate) fn from_core(core: &DaemonCore, output_channels: usize, query: &ProjectQuery) -> Self {
        Self {
            output_channels,
            state: core.store.current_state(),
            plan: Arc::clone(&core.current_plan),
            monitor_plugins: Default::default(),
            version: core.project_version().into(),
            branches: core.store.branch_names(),
            can_undo: core.store.can_undo(),
            can_redo: core.store.can_redo(),
            streaming: if matches!(query, ProjectQuery::GetProjectOverview(_)) {
                core.asset_cache.streaming_stats()
            } else { None },
        }
    }

    pub(crate) fn query(&self, mut query: ProjectQuery) -> Result<String, Status> {
        let args = query.page_mut();
        let cursor = args.cursor.take();
        let limit = args.limit.unwrap_or(256);
        if !(1..=1024).contains(&limit) {
            return Err(Status::invalid_argument("limit must be 1..=1024"));
        }
        let query_key = serde_json::to_vec(&(&self.version, &query))
            .map_err(|e| Status::internal(e.to_string()))?;
        let digest = format!("{:x}", Sha256::digest(query_key));
        let offset = match &cursor {
            Some(cursor) => {
                let (key, index) = cursor
                    .split_once(':')
                    .ok_or_else(|| Status::invalid_argument("invalid query cursor"))?;
                if key != digest {
                    return Err(Status::failed_precondition(
                        "query or project version changed; restart pagination",
                    ));
                }
                index
                    .parse()
                    .map_err(|_| Status::invalid_argument("invalid query offset"))?
            }
            None => 0,
        };
        let mut page = Page {
            offset,
            limit,
            seen: 0,
        };
        let mut out = match query {
            ProjectQuery::GetAudioRouting(_) => {
                let mut buses: Vec<_> = self.plan.vst3_buses.iter().collect();
                buses.sort_unstable_by_key(|(id, _)| **id);
                let plugins: Vec<_> = buses.into_iter().filter(|_| page.take())
                    .map(|(id, buses)| json!({"instance_id":id,"inputs":buses.inputs,"outputs":buses.outputs})).collect();
                let routes: Vec<_> = self
                    .state
                    .audio_routes
                    .iter()
                    .filter(|_| page.take())
                    .collect();
                json!({"plugins":plugins,"routes":routes,"max_output_pair":if self.output_channels == 0 {usize::from(humhum_schema::routing::MAX_OUTPUT_PAIRS)} else {(self.output_channels/2).min(usize::from(humhum_schema::routing::MAX_OUTPUT_PAIRS))},
                    "device_output_channels":self.output_channels,"virtual_output":self.output_channels == 0})
            }
            ProjectQuery::GetProjectOverview(_) => self.overview(&mut page),
            ProjectQuery::InspectComposition(args) => self.composition(args, &mut page)?,
            ProjectQuery::GetTrack(a) => {
                let mut track = self.track(a.track_id, &mut page)?;
                if a.include_monitor_path {
                    track["monitor_path"] = json!(monitor_path::describe(&self.state, &self.plan, &self.monitor_plugins, a.track_id));
                }
                track
            }
            ProjectQuery::GetClip(a) => self.clip(a, &mut page)?,
            ProjectQuery::QueryNotes(a) => self.notes(a, &mut page)?,
        };
        if offset > page.seen {
            return Err(Status::invalid_argument("query cursor past end of results"));
        }
        out["version"] = json!(self.version);
        if let Some(cursor) = cursor {
            out["page_cursor"] = json!(cursor);
        }
        let next = offset.saturating_add(limit);
        if next < page.seen {
            out["next_cursor"] = json!(format!("{digest}:{next}"));
        }
        serde_json::to_string(&out).map_err(|err| Status::internal(err.to_string()))
    }

    fn overview(&self, page: &mut Page) -> Value {
        use humhum_schema::SoundSource;
        let source = |t: &Track| match &t.source {
            SoundSource::ExternalVst3(cfg) => json!({"type":"external_vst3","plugin":cfg.plugin_name,
                "name":cfg.instrument_selection.as_ref().map(|s| &s.name),"instance_id":cfg.instance_id}),
            SoundSource::NativeSynth(synth) => json!({"type":"native_synth","preset":synth.preset}),
            SoundSource::Sampler(_) => json!({"type":"sampler"}),
            SoundSource::Vocal(_) => json!({"type":"vocal"}),
            SoundSource::AudioPlayer => json!({"type":"audio_player"}),
            SoundSource::None => json!({"type":"none"}),
        };
        let st = &self.state;
        let tracks: Vec<_> = st.tracks.iter().filter(|_| page.take()).map(|t| json!({
            "id":t.id, "name":t.name, "color":t.color, "kind":t.kind, "profile_id":t.profile_id,
            "volume_db":t.mixer.volume_db, "pan":t.mixer.pan, "mute":t.mixer.mute, "solo":t.mixer.solo,
            "source":source(t), "dsp_count":t.dsp_chain.len(), "clip_count":t.clips.len(), "clips_truncated":t.clips.len() > 64,
            "clips":t.clips.iter().take(64).map(clip_index_json).collect::<Vec<_>>()
        })).collect();
        // Stored baselines, code and layer patches are only available from an explicit query.
        let mut global = st.global.clone();
        let config = global.composition.take();
        let mut out = json!({"schema_version":st.schema_version, "revision":self.version.revision,
            "head_commit":self.version.head_commit, "active_branch":self.version.branch, "branches":self.branches,
            "can_undo":self.can_undo, "can_redo":self.can_redo, "pdc_samples":self.plan.pdc_report.total_latency_samples,
            "project_id":st.id, "project_name":st.name, "global":global, "master":st.master,
            "master_automation":st.automation.iter().filter(|l| l.track_id.is_none()).collect::<Vec<_>>(),
            "constraints":st.constraints, "track_count":st.tracks.len(), "tracks":tracks});
        if let Some(config) = config {
            out["composition"]=json!({"model":config.model,"intent":config.intent,"occurrences":config.phrases.len()});
        }
        if let Some(s) = &self.streaming {
            out["media_streaming"] = json!({"buffered_bytes":s.buffered_bytes,
            "peak_buffered_bytes":s.peak_buffered_bytes,"pages_read":s.pages_read,
            "missing_frames":s.missing_frames,"missing_render_blocks":s.missing_render_blocks,
            "max_refill_us":s.max_refill_us,"max_worker_idle_us":s.max_worker_idle_us,"error":s.error});
        }
        out
    }

    fn find_track(&self, id: TrackId) -> Result<&Track, Status> {
        self.state
            .tracks
            .iter()
            .find(|t| t.id == id)
            .ok_or_else(|| Status::not_found(format!("track not found: {id}")))
    }

    fn track(&self, id: TrackId, page: &mut Page) -> Result<Value, Status> {
        let t = self.find_track(id)?;
        let mut result = json!({"id":t.id, "name":t.name, "color":t.color, "kind":t.kind, "source":t.source,
            "input":t.input, "profile_id":t.profile_id, "mixer":t.mixer, "sends":t.sends, "dsp_chain":t.dsp_chain,
            "automation":self.state.automation.iter().filter(|lane| lane.track_id == Some(id)).collect::<Vec<_>>(),
            "clip_count":t.clips.len(), "clips":t.clips.iter().filter(|_| page.take()).map(clip_index_json).collect::<Vec<_>>()});
        let groups: Vec<_> = self
            .state
            .take_groups
            .iter()
            .filter(|group| group.track_id == id)
            .filter_map(|group| {
                let takes: Vec<_> = group
                    .takes
                    .iter()
                    .filter(|_| page.take())
                    .map(clip_index_json)
                    .collect();
                let comp: Vec<_> = group.comp.iter().filter(|_| page.take()).collect();
                (!takes.is_empty() || !comp.is_empty()).then(|| {
                    json!({"group_id": group.id, "take_count": group.takes.len(),
                "takes": takes, "comp": comp})
                })
            })
            .collect();
        if !groups.is_empty() {
            result["take_groups"] = json!(groups);
        }
        Ok(result)
    }

    fn clip(&self, a: GetClipArgs, page: &mut Page) -> Result<Value, Status> {
        let t = self.find_track(a.track_id)?;
        let clip = t
            .clips
            .iter()
            .chain(
                self.state
                    .take_groups
                    .iter()
                    .filter(|g| g.track_id == t.id)
                    .flat_map(|g| &g.takes),
            )
            .find(|clip| clip.id == a.clip_id)
            .ok_or_else(|| Status::not_found("clip not found on track"))?;
        let range = a.beat_range.map(checked_range).transpose()?;
        let mut out = json!({"track_id":t.id, "track_name":t.name, "id":clip.id, "name":clip.name,
            "start_beat":clip.start_beat, "duration_beats":clip.duration_beats, "beat_range":range, "muted":clip.muted});
        match &clip.content {
            ClipContent::Audio(audio) => out["content"] = json!({"type":"audio", "audio":audio}),
            ClipContent::Symbolic(sym) => {
                out["type"] = json!(if sym.vocal.is_some() { "vocal" } else { "midi" });
                let at = |beat: f64| {
                    range.is_none_or(|r| {
                        r.start_beat <= clip.start_beat + beat
                            && clip.start_beat + beat < r.end_beat
                    })
                };
                let notes: Vec<_> = sym
                    .notes
                    .iter()
                    .filter(|n| {
                        range.is_none_or(|r| {
                            let start = clip.start_beat + n.start_beat;
                            start < r.end_beat && start + n.duration_beats > r.start_beat
                        }) && page.take()
                    })
                    .collect();
                out["total_note_count"] = json!(sym.notes.len());
                out["returned_note_count"] = json!(notes.len());
                out["notes"] = json!(notes);
                out["midi_events"] = json!(
                    sym.midi_events
                        .iter()
                        .filter(|ev| at(ev.beat) && page.take())
                        .collect::<Vec<_>>()
                );
                let lanes: Vec<_> = sym
                    .expression_lanes
                    .iter()
                    .filter_map(|lane| {
                        let points: Vec<_> = lane
                            .points
                            .iter()
                            .filter(|pt| at(pt.beat) && page.take())
                            .copied()
                            .collect();
                        (!points.is_empty()
                            || (lane.points.is_empty() && range.is_none() && page.offset == 0))
                            .then_some(ExpressionLane {
                                kind: lane.kind,
                                points,
                            })
                    })
                    .collect();
                out["expression_lanes"] = json!(lanes);
                if let Some(score) = &sym.vocal {
                    let selected: std::collections::HashSet<_> = sym.notes.iter()
                        .filter(|n| range.is_none_or(|r| {
                            let start = clip.start_beat + n.start_beat;
                            start < r.end_beat && start + n.duration_beats > r.start_beat
                        }))
                        .map(|n| n.id)
                        .collect();
                    out["syllables"] = json!(score.syllables.iter()
                        .filter(|s| s.note_ids.iter().any(|id| selected.contains(id)) && page.take())
                        .collect::<Vec<_>>());
                }
            }
        }
        Ok(out)
    }

    fn notes(&self, a: QueryNotesArgs, page: &mut Page) -> Result<Value, Status> {
        let range = match (a.beat_range, a.section_id) {
            (Some(range), _) => range,
            (None, Some(id)) => {
                let s = self
                    .state
                    .global
                    .sections
                    .iter()
                    .find(|s| s.id == id)
                    .ok_or_else(|| Status::not_found("section not found"))?;
                BeatRange {
                    start_beat: s.start_beat,
                    end_beat: s.start_beat + s.duration_beats,
                }
            }
            _ => {
                return Err(Status::invalid_argument(
                    "query_notes requires either beat_range or section_id to bound the query",
                ));
            }
        };
        let range = checked_range(range)?;
        let filter = a
            .track_ids
            .map(|ids| ids.into_iter().collect::<std::collections::HashSet<_>>());
        let mut tracks = Vec::new();
        for t in self
            .state
            .tracks
            .iter()
            .filter(|t| filter.as_ref().is_none_or(|ids| ids.contains(&t.id)))
        {
            let mut clips = Vec::new();
            for clip in &t.clips {
                if clip.start_beat >= range.end_beat
                    || clip.start_beat + clip.duration_beats <= range.start_beat
                {
                    continue;
                }
                let ClipContent::Symbolic(sym) = &clip.content else {
                    continue;
                };
                let mut notes = Vec::new();
                for n in &sym.notes {
                    let start = clip.start_beat + n.start_beat;
                    if start < range.end_beat
                        && start + n.duration_beats > range.start_beat
                        && page.take()
                    {
                        let mut row = json!(n);
                        row["global_start_beat"] = json!(start);
                        notes.push(row);
                    }
                }
                if !notes.is_empty() {
                    clips.push(json!({"clip_id":clip.id,"clip_name":clip.name,
                    "clip_start_beat":clip.start_beat,"clip_duration_beats":clip.duration_beats,"notes":notes}));
                }
            }
            if !clips.is_empty() {
                tracks.push(json!({"track_id":t.id,"track_name":t.name,"clips":clips}));
            }
        }
        Ok(json!({"beat_range":range, "total_notes":page.seen, "tracks":tracks}))
    }
}

fn checked_range(range: BeatRange) -> Result<BeatRange, Status> {
    if !range.start_beat.is_finite()
        || !range.end_beat.is_finite()
        || range.end_beat <= range.start_beat
    {
        Err(Status::invalid_argument(
            "beat_range must have finite, increasing beats",
        ))
    } else {
        Ok(range)
    }
}

fn clip_index_json(c: &Clip) -> Value {
    match &c.content {
        ClipContent::Symbolic(sym) => json!({
            "id": c.id,
            "name": c.name,
            "start_beat": c.start_beat,
            "duration_beats": c.duration_beats,
            "muted": c.muted,
            "content_type": "symbolic",
            "note_count": sym.notes.len(),
            "expression_lane_count": sym.expression_lanes.len(),
        }),
        ClipContent::Audio(audio) => json!({
            "id": c.id,
            "name": c.name,
            "start_beat": c.start_beat,
            "duration_beats": c.duration_beats,
            "muted": c.muted,
            "content_type": "audio",
            "file_path": audio.file_path,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use humhum_schema::query::QueryPage;

    #[test]
    fn paged_range_query_on_131072_notes_bounds_bytes_and_rejects_stale_cursors() {
        let mut state = humhum_state::create_demo_project();
        let mut track = state.tracks.remove(0);
        let mut clip = track.clips.remove(0);
        clip.start_beat = 0.;
        clip.duration_beats = 2048.;
        let ClipContent::Symbolic(ref mut sym) = clip.content else {
            panic!("symbolic fixture")
        };
        let template = sym.notes[0].clone();
        sym.notes = (0..2048)
            .map(|i| humhum_schema::SemanticNote {
                id: humhum_schema::NoteId::new(),
                start_beat: f64::from(i),
                duration_beats: 0.5,
                ..template.clone()
            })
            .collect();
        track.clips = vec![clip];
        state.tracks = (0..64)
            .map(|_| {
                let mut t = track.clone();
                t.id = TrackId::new();
                t.clips[0].id = humhum_schema::ClipId::new();
                t
            })
            .collect();
        let target = state.tracks[42].id;
        let full_bytes = serde_json::to_vec(&state).unwrap().len();
        let mut snapshot = Snapshot { output_channels: 0,
            plan: Arc::new(humhum_compiler::compile(&ProjectState::new("Query fixture"), 0, &Default::default()).unwrap()),
            monitor_plugins: Default::default(),
            state: Arc::new(state),
            version: ProjectVersion {
                session_id: "s".into(),
                branch: "main".into(),
                revision: 1,
                sequence: 1,
                head_commit: "a".into(),
            },
            branches: vec!["main".into()],
            can_undo: false,
            can_redo: false,
            streaming: None,
        };
        let query = |cursor| {
            ProjectQuery::QueryNotes(QueryNotesArgs {
                track_ids: Some(vec![target]),
                beat_range: Some(BeatRange {
                    start_beat: 100.,
                    end_beat: 149.,
                }),
                section_id: None,
                page: QueryPage {
                    limit: Some(32),
                    cursor,
                },
            })
        };
        let mut times = Vec::new();
        let mut response = String::new();
        for _ in 0..31 {
            let start = std::time::Instant::now();
            response = snapshot.query(query(None)).unwrap();
            times.push(start.elapsed().as_micros());
        }
        times.sort_unstable();
        eprintln!(
            "131072 notes, 64 tracks, 32-note page: {} of {full_bytes} bytes; p50={}us p95={}us",
            response.len(),
            times[15],
            times[29]
        );
        assert!(response.len() < full_bytes / 1000);
        let first: Value = serde_json::from_str(&response).unwrap();
        let cursor = first["next_cursor"].as_str().unwrap().to_owned();
        assert_eq!(first["total_notes"], 49);
        assert_eq!(
            first["tracks"][0]["clips"][0]["notes"]
                .as_array()
                .unwrap()
                .len(),
            32
        );
        let second: Value =
            serde_json::from_str(&snapshot.query(query(Some(cursor.clone()))).unwrap()).unwrap();
        assert_eq!(
            second["tracks"][0]["clips"][0]["notes"][0]["global_start_beat"],
            132.0
        );
        assert!(second.get("next_cursor").is_none());
        snapshot.version.revision += 1;
        assert!(snapshot.query(query(Some(cursor))).is_err());
    }
}
