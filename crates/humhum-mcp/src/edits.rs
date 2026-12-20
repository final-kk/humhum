#[path = "validate_reads.rs"]
mod reads;
pub use reads::validate_reads;
use super::tools::api_message;
use humhum_api::HumhumClient;
pub use humhum_edit::{PlannedGroup, is_edit, plan_group, plannable_source, single_step};
use humhum_schema::{BeatRange, Command, composition::PublishProgram, edits::{ApplyProjectEdits, EditStep, EditTool}};
use serde_json::{Value, json};

pub async fn operation(client:&mut HumhumClient,input:&Value,submit:Option<humhum_schema::query::EditSubmission>)->Result<Option<Value>,String>{
    if input["preview"]==true||input.get("operation_id").is_none(){return Ok(None)}
    let key=input["operation_id"].as_str().ok_or("operation_id must be a string")?.to_string();
    let intent=json!({"steps":input["steps"],"groups":input["groups"],"audition_range":input["audition_range"]});
    let receipt=client.project_receipt(&humhum_schema::query::ProjectReceiptAction::Operation{key,intent,submit:submit.map(Box::new)}).await.map_err(api_message)?;
    Ok((!receipt.is_null()).then_some(receipt))
}

pub async fn execute(
    client: &mut HumhumClient,
    name: &str,
    args: Value,
) -> Result<Value, String> {
    let batch = name == "apply_project_edits";
    let preview = batch && args["preview"] == true;
    let operation_input=if batch&&args.get("operation_id").is_some()&&!preview{Some(args.clone())}else{None};
    let mut range = None;
    let steps = if batch {
        let batch: ApplyProjectEdits =
            serde_json::from_value(args).map_err(|error| error.to_string())?;
        if batch.summary.len() > 1000 {
            return Err("edit summary exceeds 1000 bytes".into());
        }
        range = batch.audition_range;
        if range.is_some() && !preview {
            return Err("MCP audition_range requires preview=true".into());
        }
        batch.steps
    } else {
        vec![single_step(name, args)?]
    };
    if steps.iter().any(|s| matches!(s.tool, EditTool::PublishProgram | EditTool::InsertFromReference)) {
        return Err("Internal edit only".into());
    }
    if let Some(input)=&operation_input && let Some(old)=operation(client,input,None).await? {return Ok(old)}
    submit(client, &steps, batch, preview, range, operation_input).await
}

pub(crate) async fn publish(
    client: &mut HumhumClient,
    program: PublishProgram,
    preview: bool,
) -> Result<Value, String> {
    let step = single_step("publish_program", serde_json::to_value(program).map_err(|e|e.to_string())?)?;
    submit(client, &[step], true, preview, None, None).await
}

async fn submit(
    client: &mut HumhumClient,
    steps: &[EditStep],
    batch: bool,
    preview: bool,
    range: Option<BeatRange>,
    operation_input: Option<Value>,
) -> Result<Value, String> {
    let (planned, version) = client.plan_edits(steps).await.map_err(api_message)?;
    validate_reads(client, &planned.commands, version.clone().into()).await?;
    let command = Command::Batch {
        commands: planned.commands,
    };
    if preview {
        let mut result = preview_edit(client, &command, version, range).await?;
        attach_normalization(&mut result, planned.results.iter());
        return Ok(result);
    }
    if let Some(input)=&operation_input {
        return operation(client,input,Some(humhum_schema::query::EditSubmission{version:version.into(),command,steps:planned.results})).await?.ok_or("missing edit receipt".into());
    }
    let reply = client
        .commit_edit_receipt(&command, version)
        .await
        .map_err(api_message)?;
    let mut result = if batch {
        json!({"steps": planned.results})
    } else {
        planned.results.into_iter().next().unwrap_or_default()
    };
    result["committed_version"] = json!(reply.project_version);
    result["revision"] = json!(reply.project_version.as_ref().map(|v| v.revision));
    result["diffs"] = json!(reply.diffs);
    Ok(result)
}

pub fn attach_normalization<'a>(result: &mut Value, steps: impl Iterator<Item = &'a Value>) {
    let repairs: Vec<_> = steps
        .enumerate()
        .filter_map(|(i, s)| {
            s.get("normalization")
                .map(|n| json!({"step":i+1,"normalization":n}))
        })
        .collect();
    if !repairs.is_empty() {
        result["normalized_steps"] = json!(repairs);
    }
}

pub async fn preview_edit(
    client: &mut HumhumClient,
    command: &Command,
    version: humhum_api::pb::ProjectVersion,
    range: Option<humhum_schema::BeatRange>,
) -> Result<Value, String> {
    let reply = client
        .preview_command(command, version.clone())
        .await
        .map_err(api_message)?;
    let mut result = json!({"preview":true,"version":reply.project_version,"diffs":reply.diffs});
    if let Some(range) = range {
        let scratch = tempfile::tempdir().map_err(|e| e.to_string())?;
        let path = scratch.path().join("excerpt.wav");
        let path = path.to_str().ok_or("Invalid scratch path")?;
        // Both passes must share the same preroll, latency compensation and HEAD.
        let baseline = client
            .render_proposal_excerpt(version.clone(), None, range, path)
            .await
            .map_err(api_message)?;
        let rendered = client
            .render_proposal_excerpt(version, Some(command), range, path)
            .await
            .map_err(api_message)?;
        result["reference_telemetry"] = json!(baseline.telemetry);
        result["telemetry"] = json!(rendered.telemetry);
        result["render_ms"] = json!(rendered.render_ms);
        result["tempo_changed"] = json!(rendered.excerpt_tempo_changed);
    }
    Ok(result)
}
