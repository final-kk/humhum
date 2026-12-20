use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use humhum_schema::Vst3AdapterDiagnostic;
use humhum_schema::vst3_adapter::{
    ListVst3AdapterCapabilitiesArgs, Vst3AdapterCapability, Vst3AdapterCapabilityList,
};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use tonic::Status;

pub(super) fn page(
    args: ListVst3AdapterCapabilitiesArgs,
    mut declared: BTreeMap<String, Vec<Vst3AdapterCapability>>,
    mut diagnostics: Vec<Vst3AdapterDiagnostic>,
) -> Result<Vst3AdapterCapabilityList, Status> {
    let limit = usize::from(args.limit.unwrap_or(20));
    if !(1..=100).contains(&limit) {
        return Err(Status::invalid_argument("limit must be between 1 and 100"));
    }
    let kind = args.target.kind();
    let related = args
        .related_to
        .as_ref()
        .map(|id| {
            let mut matches = declared.get(id).into_iter().flatten();
            match (matches.next(), matches.next()) {
                (Some(source), None) => Ok(source
                    .related
                    .iter()
                    .filter(|link| link.targets.contains(&kind))
                    .map(|link| link.capability_id.clone())
                    .collect::<BTreeSet<_>>()),
                (None, _) => Err(Status::not_found(
                    "related_to is not a registered capability",
                )),
                _ => Err(Status::failed_precondition(
                    "related_to matches multiple adapters",
                )),
            }
        })
        .transpose()?;

    let mut available = Vec::new();
    let mut unavailable = BTreeMap::<String, usize>::new();
    for matches in declared.values_mut() {
        matches.retain(|capability| capability.targets.contains(&kind));
        if matches.len() > 1 {
            *unavailable
                .entry("Multiple adapters claim the same capability for this target.".into())
                .or_default() += 1;
        } else if let Some(capability) = matches.pop() {
            if capability.available {
                available.push(capability);
            } else if let Some(reason) = capability.unavailable_reason {
                *unavailable.entry(reason).or_default() += 1;
            }
        }
    }
    if available.is_empty() && !unavailable.is_empty() {
        let message = unavailable
            .into_iter()
            .map(|(reason, count)| {
                format!("{count} capabilities unavailable for this target. {reason}")
            })
            .collect::<Vec<_>>()
            .join(" ");
        diagnostics.push(Vst3AdapterDiagnostic {
            path: String::new(),
            adapter_id: None,
            message,
        });
    }
    let query = args
        .query
        .as_deref()
        .unwrap_or_default()
        .trim()
        .to_lowercase();
    let mut matches: Vec<_> = available
        .into_iter()
        .filter_map(|capability| {
            if args
                .category
                .as_ref()
                .is_some_and(|category| capability.category != *category)
                || related
                    .as_ref()
                    .is_some_and(|related| !related.contains(&capability.id))
            {
                return None;
            }
            search_score(&capability, &query).map(|score| (score, capability))
        })
        .collect();
    matches.sort_by(|(left, a), (right, b)| right.cmp(left).then_with(|| a.id.cmp(&b.id)));

    let mut digest = Sha256::new();
    digest.update(
        serde_json::to_vec(&(&args.target, &args.category, &query, &args.related_to))
            .map_err(|error| Status::internal(error.to_string()))?,
    );
    for (_, item) in &matches {
        digest.update(item.id.as_bytes());
        digest.update([0]);
    }
    let fingerprint = URL_SAFE_NO_PAD.encode(digest.finalize());
    let offset = match args.cursor.as_deref() {
        None => 0,
        Some(cursor) => cursor
            .split_once('.')
            .filter(|(prefix, _)| *prefix == fingerprint)
            .and_then(|(_, offset)| offset.parse::<usize>().ok())
            .filter(|offset| *offset > 0 && *offset < matches.len())
            .ok_or_else(|| {
                Status::invalid_argument(
                    "cursor is stale or belongs to a different capability query",
                )
            })?,
    };
    let end = (offset + limit).min(matches.len());
    let next_cursor = (end < matches.len()).then(|| format!("{fingerprint}.{end}"));
    let capabilities = matches
        .into_iter()
        .skip(offset)
        .take(limit)
        .map(|(_, mut capability)| {
            capability.search_terms.clear();
            capability.related.clear();
            capability
        })
        .collect();
    Ok(Vst3AdapterCapabilityList {
        capabilities,
        diagnostics,
        next_cursor,
    })
}

fn search_score(item: &Vst3AdapterCapability, query: &str) -> Option<u8> {
    if query.is_empty() {
        return Some(0);
    }
    let title = item.title.to_lowercase();
    let summary = item.summary.to_lowercase();
    let id = item.id.to_lowercase();
    if title.contains(query) {
        return Some(3);
    }
    if item.search_terms.iter().any(|term| {
        let term = term.to_lowercase();
        term.contains(query) || (term.chars().count() >= 2 && query.contains(&term))
    }) {
        return Some(2);
    }
    let words = id.replace(['_', '.', '/', '-'], " ");
    query
        .split_whitespace()
        .all(|word| {
            title.contains(word)
                || summary.contains(word)
                || id.contains(word)
                || words.contains(word)
        })
        .then_some(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use humhum_schema::vst3_adapter::{Vst3AdapterCapabilityRelation, Vst3AdapterTargetKind};
    use serde_json::json;

    fn args() -> ListVst3AdapterCapabilitiesArgs {
        serde_json::from_value(json!({
            "target":{"type":"instance","instance_id":"7fb0dc93-46c1-4ba0-8bb3-e0b25d52c1df"}
        }))
        .unwrap()
    }

    fn capability(id: &str) -> Vst3AdapterCapability {
        serde_json::from_value(json!({
            "id":id, "title":"Adjust level", "summary":"Adjust the instrument audio level.",
            "category":"mixer", "effect":"project_state", "available":true, "targets":["instance"]
        }))
        .unwrap()
    }

    #[test]
    fn defaults_to_twenty_available_entries_and_binds_cursor_to_query() {
        let all: BTreeMap<_, _> = (0..26)
            .map(|index| {
                let id = format!("vendor/mixer.level_{index:02}@1");
                let mut item = capability(&id);
                item.available = index != 5;
                (id, vec![item])
            })
            .collect();
        let first = page(args(), all.clone(), vec![]).unwrap();
        assert_eq!(first.capabilities.len(), 20);
        assert!(first.capabilities.iter().all(|item| item.available));
        let mut next = args();
        next.cursor = first.next_cursor;
        let second = page(next.clone(), all.clone(), vec![]).unwrap();
        assert_eq!(second.capabilities.len(), 5);
        assert!(second.next_cursor.is_none());
        next.query = Some("level".into());
        assert!(page(next, all, vec![]).is_err());
    }

    #[test]
    fn searches_human_intents_and_resolves_cross_target_related_queries() {
        let mut effect = capability("vendor/effects.load@1");
        effect.category = "effects".into();
        effect.search_terms = vec!["房间感".into()];
        let mut catalog = capability("instrument.list@1");
        catalog.targets = vec![Vst3AdapterTargetKind::Installation];
        catalog.related.push(Vst3AdapterCapabilityRelation {
            capability_id: effect.id.clone(),
            targets: vec![Vst3AdapterTargetKind::Instance],
            reason: "追加效果".into(),
        });
        let all = BTreeMap::from([
            (effect.id.clone(), vec![effect]),
            (catalog.id.clone(), vec![catalog]),
        ]);
        let mut search = args();
        search.query = Some("给小提琴加一点房间感".into());
        search.related_to = Some("instrument.list@1".into());
        search.category = Some("effects".into());
        let result = page(search, all, vec![]).unwrap();
        assert_eq!(result.capabilities.len(), 1);
        assert_eq!(result.capabilities[0].id, "vendor/effects.load@1");
        assert!(result.capabilities[0].search_terms.is_empty());
    }

    #[test]
    fn reports_target_diagnostics_instead_of_listing_unavailable_capabilities() {
        let mut disabled = capability("vendor/mixer.level@1");
        disabled.available = false;
        disabled.unavailable_reason = Some("Enable Developer Features.".into());
        let all = BTreeMap::from([(disabled.id.clone(), vec![disabled])]);
        let result = page(args(), all, vec![]).unwrap();
        assert!(result.capabilities.is_empty());
        assert_eq!(result.diagnostics.len(), 1);
        assert!(result.diagnostics[0].message.contains("Developer Features"));
    }
}
