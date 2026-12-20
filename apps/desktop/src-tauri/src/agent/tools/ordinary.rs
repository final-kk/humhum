use super::*;
use humhum_schema::{InstrumentProfile, ProjectState, edits::EditStep};

pub(in crate::agent) async fn ordinary_edits(
    run: &ToolRun<'_>,
    calls: &[super::super::BatchCall],
    binding: &ProjectVersion,
    control: &mut mpsc::Receiver<Control>,
) -> Option<Vec<Value>> {
    let mut steps = Vec::new();
    let mut indices = Vec::new();
    let mut results = vec![Value::Null; calls.len()];
    for (i, c) in calls.iter().enumerate() {
        match humhum_mcp::edits::single_step(&c.name, c.input.clone()) {
            Ok(step)
                if c.name != "set_track_source"
                    || humhum_mcp::edits::plannable_source(&c.name, &c.input) =>
            {
                steps.push(step);
                indices.push(i);
            }
            Ok(_) => results[i] = tool_error(&c.name, "该音源需要独立准备。"),
            Err(e) => results[i] = tool_error(&c.name, &e),
        }
    }
    if let Some(&first) = indices.first() {
        let input = json!({"summary":format!("批量编辑 · {} 项",steps.len()),"steps":steps});
        let mut outcome = execute(
            run,
            PROPOSAL,
            &input,
            &calls[first].call_id,
            binding,
            control,
        )
        .await
        .unwrap_or_else(|e| Some(tool_error(PROPOSAL, &e)))?;
        let receipts = outcome.as_object_mut().and_then(|o| o.remove("steps"));
        let diffs = outcome.as_object_mut().and_then(|o| o.remove("diffs"));
        for (j, i) in indices.into_iter().enumerate() {
            let mut value = receipts
                .as_ref()
                .and_then(|v| v.get(j))
                .cloned()
                .unwrap_or_else(|| json!({}));
            if value.get("error").is_none() {
                if let (Some(dst), Some(fields)) = (value.as_object_mut(), outcome.as_object()) {
                    dst.extend(fields.clone());
                }
                value["batch_call_id"] = json!(calls[first].call_id);
            }
            results[i] = value;
        }
        if let Some(diffs) = diffs
            && let Some(success) = results
                .iter_mut()
                .find(|v| v.get("committed_version").is_some())
        {
            success["diffs"] = diffs;
        }
    }
    for (c, value) in calls.iter().zip(&results) {
        run.events.emit(json!({"kind":"tool_result","callId":c.call_id,"name":c.name,"input":c.input,"result":value}));
    }
    Some(results)
}

pub(super) async fn stage(
    client: &mut impl humhum_edit::EditServices,
    state: &ProjectState,
    profiles: &[InstrumentProfile],
    step: EditStep,
    directory: Option<&Path>,
) -> Result<(Vec<Command>, Value, ProjectState), String> {
    // Some commands mutate before all checks complete. Discard the entire candidate on failure.
    let mut candidate = state.clone();
    let mut plan = humhum_edit::plan_group(
        client,
        &mut candidate,
        profiles,
        vec![step],
        |args| async move {
            let args = serde_json::from_value(args).map_err(|e| e.to_string())?;
            let (command, provenance, _) =
                reference::prepare(directory.ok_or("缺少资料目录。")?, args).await?;
            Ok((command, json!({"reference":provenance})))
        },
    )
    .await?;
    humhum_state::validate_project(&candidate).map_err(|e| e.to_string())?;
    let receipt = plan.results.pop().ok_or("缺少编辑回执。")?;
    Ok((plan.commands, receipt, candidate))
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Local;
    impl humhum_edit::EditServices for Local {
        async fn plugins(
            &mut self,
            _: humhum_edit::PluginQuery,
        ) -> Result<Vec<humhum_schema::Vst3PluginDescriptor>, String> {
            panic!("no plugins expected")
        }
        async fn check_score(
            &mut self,
            _: &humhum_schema::vocal::SubmitVocalScore,
            _: &[Command],
        ) -> Result<Value, String> {
            panic!("no vocal expected")
        }
    }
    #[tokio::test]
    async fn failed_call_isolated_and_successes_undo_together() {
        let mut candidate = ProjectState::new("ordinary");
        let mut project = humhum_state::ProjectStore::new(candidate.clone());
        let mut commands = Vec::new();
        let mut ids = Vec::new();
        for kind in ["instrument", "missing", "audio"] {
            let step =
                humhum_edit::single_step("add_track", json!({"name":"test","kind":kind})).unwrap();
            let result = stage(
                &mut Local,
                &candidate,
                &[],
                step,
                None,
            )
            .await;
            if kind == "missing" {
                assert!(result.is_err());
                continue;
            }
            let (edits, receipt, next) = result.unwrap();
            candidate = next;
            ids.push(receipt["track_id"].clone());
            commands.extend(edits);
        }
        project.apply_command(Command::Batch { commands }).unwrap();
        assert_eq!(project.current_state().tracks.len(), 2);
        assert_eq!(
            ids,
            project
                .current_state()
                .tracks
                .iter()
                .map(|t| json!(t.id))
                .collect::<Vec<_>>()
        );
        project.undo().unwrap();
        assert!(project.current_state().tracks.is_empty());
    }
}
