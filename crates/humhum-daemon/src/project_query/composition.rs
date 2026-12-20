use super::{Page, Snapshot};
use humhum_music::{diff, structure};
use humhum_schema::{composition::Link, query::InspectComposition};
use serde_json::{Value, json};
use tonic::Status;

impl Snapshot {
    pub(super) fn composition(
        &self,
        args: InspectComposition,
        page: &mut Page,
    ) -> Result<Value, Status> {
        let state = &self.state;
        let config = state.global.composition.as_deref();
        if let Some(id) = args.clip_id {
            structure::clip(state, id).map_err(Status::not_found)?;
        } else if args.source || args.performance {
            return Err(Status::invalid_argument(
                "Select a clip_id for source or performance",
            ));
        }
        let mut occurrences = vec![];
        let mut events = vec![];
        let mut refs = vec![];
        let performance = args.performance.then(|| diff::performance(state));
        for t in &state.tracks {
            for c in &t.clips {
                let phrase = config.and_then(|x| x.phrases.get(&c.id));
                if let (Some(wanted), Some(p)) = (args.clip_id, phrase) {
                    let follows = p.links.iter().any(
                        |l| matches!(l,Link::Phrase{source_clip_id,..} if *source_clip_id==wanted),
                    );
                    if (follows
                        || p.program
                            .as_ref()
                            .is_some_and(|x| x.inputs.contains(&wanted)))
                        && page.take()
                    {
                        refs.push(c.id);
                    }
                }
                if args.clip_id.is_some_and(|id| id != c.id) {
                    continue;
                }
                if page.take() {
                    let mut row = json!({"track_id":t.id,"clip_id":c.id,"name":c.name,
                        "origin":phrase.map_or(c.id,|p|p.origin),"start_beat":c.start_beat,"duration_beats":c.duration_beats});
                    if let Some(p) = phrase {
                        row["links"] = json!(p.links);
                        row["baseline_notes"] = json!(p.base.len());
                        row["layers"]=json!(p.layers.iter().map(|l|json!({"name":l.name,"relative":l.relative,"enabled":l.enabled,
                            "before_count":l.before.len(),"after_count":l.after.len()})).collect::<Vec<_>>());
                        if let Some(g) = &p.program {
                            row["program"] = json!({"revision":g.revision,"seed":g.seed,"inputs":g.inputs,"parameters":g.parameters,"input_hash":g.input_hash});
                            if args.source {
                                row["program"]["source"] = json!(g.source);
                            }
                        }
                    }
                    occurrences.push(row);
                }
                if let Some(played) = &performance
                    && let Ok(notes) = structure::notes(c)
                {
                    for n in notes.iter().filter(|_| page.take()) {
                        let at = c.start_beat + n.start_beat;
                        let chord = structure::chord_at(state, at).map(|ch| ch.id);
                        let sections = structure::sections_at(state, at)
                            .map(|s| s.id)
                            .collect::<Vec<_>>();
                        let resolved = played.get(&(t.id, n.id));
                        events.push(json!({"note_id":n.id,"global_start_beat":at,"written_pitch":n.pitch,
                            "resolved_pitch":resolved.map(|x|x.pitch),"resolved_duration_beats":resolved.map(|x|x.duration_beats),
                            "chord_id":chord,"section_ids":sections}));
                    }
                }
            }
        }
        Ok(
            json!({"model":config.map(|x|x.model),"intent":config.map(|x|x.intent),"occurrences":occurrences,
            "available_operations":config.map(|x| x.model.operations()).unwrap_or_default(),
            "generator_available":config.is_some_and(|x| x.model == humhum_schema::composition::CompositionModel::Procedural),
            "referenced_by":refs,"events":events}),
        )
    }
}
