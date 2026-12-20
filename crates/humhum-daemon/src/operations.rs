use crate::service::{HumhumGrpcService, project_guard};
use humhum_api::pb::{self, humhum_service_server::HumhumService};
use humhum_schema::query::EditSubmission;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tonic::{Request, Status};

fn internal(e: impl std::fmt::Display) -> Status {
    Status::internal(e.to_string())
}

pub(crate) async fn run(
    grpc: &HumhumGrpcService,
    request: Request<pb::MediaRequest>,
    key: String,
    intent: Value,
    submit: Option<Box<EditSubmission>>,
) -> Result<Value, Status> {
    if key.trim().is_empty() || key.len() > 192 {
        return Err(Status::invalid_argument(
            "operation_id must have 1–192 bytes",
        ));
    }
    let guard = project_guard(&request)?;
    let digest = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&intent).map_err(internal)?)
    );
    let (file, version) = {
        let _edit = grpc.shared.project_edits.lock().await;
        let (root, version) = {
            let core = grpc.shared.core.lock().map_err(internal)?;
            core.check_guard(guard.as_ref())?;
            (core.paths()?.agent(), core.project_version())
        };
        let folder = root.join("operations");
        let name = format!(
            "{:x}.json",
            Sha256::digest(format!("{}\0{key}", version.branch))
        );
        let file = folder.join(name);
        for p in [&root, &folder, &file] {
            if p.try_exists().map_err(internal)? {
                humhum_paths::reject_link(p).map_err(internal)?;
            }
        }
        if file.try_exists().map_err(internal)? {
            let mut record: Value =
                serde_json::from_slice(&std::fs::read(&file).map_err(internal)?)
                    .map_err(internal)?;
            if record["digest"] != digest {
                return Err(Status::already_exists(
                    "operation_id was used with different edit content",
                ));
            }
            let Some(mut receipt) = record.get_mut("receipt").map(Value::take) else {
                return Ok(
                    json!({"error_code":"outcome_unknown","error":"结果待核对。请先核查历史和目标状态，不要重复提交。","operation_id":key,"base":record["base"],"current":version}),
                );
            };
            receipt["replayed"] = Value::Bool(true);
            receipt["current_version"] = json!(version);
            return Ok(receipt);
        }
        let Some(ref sub) = submit else {
            return Ok(Value::Null);
        };
        if pb::ProjectVersion::from(sub.version.clone()) != version {
            return Err(Status::failed_precondition("planned version changed"));
        }
        std::fs::create_dir_all(&folder).map_err(internal)?;
        humhum_paths::write_json(&file, &json!({"digest":digest,"base":version}))
            .map_err(internal)?;
        (file, version)
    };
    let sub = submit.ok_or_else(|| Status::internal("missing edit"))?;
    let command_json = serde_json::to_string(&sub.command).map_err(internal)?;
    let response = grpc
        .execute_command(request.map(|r| pb::CommandRequest {
            command_json,
            expected_version: Some(version.clone()),
            approval_review: false,
            call_id: if r.call_id.is_empty() {
                uuid::Uuid::new_v4().to_string()
            } else {
                r.call_id
            },
        }))
        .await;
    let receipt = match response {
        Ok(res) => {
            let r = res.into_inner();
            // A durable success must never point to a save that was merely enqueued.
            grpc.shared.persistence.flush().await.map_err(internal)?;
            let diffs: Value = serde_json::from_str(&r.diff_json).map_err(internal)?;
            json!({"committed_version":r.project_version,"steps":sub.steps,"revision":r.revision,"diffs":diffs,"operation_id":key})
        }
        Err(e)
            if matches!(
                e.code(),
                tonic::Code::InvalidArgument
                    | tonic::Code::FailedPrecondition
                    | tonic::Code::Aborted
            ) =>
        {
            json!({"error_code":"edit_rejected","error":e.message(),"operation_id":key,"base":version})
        }
        Err(e) => {
            return Err(Status::unknown(format!(
                "结果待核对，请查历史及目标状态再继续。{e}"
            )));
        }
    };
    humhum_paths::write_json(
        &file,
        &json!({"digest":digest,"base":version,"receipt":receipt}),
    )
    .map_err(internal)?;
    Ok(receipt)
}
