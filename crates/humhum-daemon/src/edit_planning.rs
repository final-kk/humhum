use crate::service::HumhumGrpcService;
use humhum_api::pb::{self, humhum_service_server::HumhumService};
use humhum_edit::{EditServices, PluginQuery};
use humhum_schema::{
    Command, Vst3PluginDescriptor,
    vocal::{SubmitVocalScore, VocalAction},
};
use serde_json::Value;
use tonic::Request;

pub(crate) struct Services<'a> {
    pub grpc: &'a HumhumGrpcService,
    pub version: &'a pb::ProjectVersion,
}

impl EditServices for Services<'_> {
    async fn plugins(&mut self, query: PluginQuery) -> Result<Vec<Vst3PluginDescriptor>, String> {
        let response = match query {
            PluginQuery::List => {
                self.grpc
                    .list_vst3_plugins(Request::new(pb::Empty {}))
                    .await
            }
            PluginQuery::Scan => {
                self.grpc
                    .scan_vst3_plugins(Request::new(pb::ScanVst3Request::default()))
                    .await
            }
        }
        .map_err(|err| err.to_string())?
        .into_inner();
        serde_json::from_str(&response.plugins_json).map_err(|err| err.to_string())
    }
    async fn check_score(
        &mut self,
        score: &SubmitVocalScore,
        preceding: &[Command],
    ) -> Result<Value, String> {
        let action = VocalAction::CheckScore {
            score: score.clone(),
            preceding: preceding.to_vec(),
        };
        let reply = self
            .grpc
            .vocal_operation(Request::new(pb::MediaRequest {
                request_json: serde_json::to_string(&action).map_err(|err| err.to_string())?,
                expected_version: Some(self.version.clone()),
                ..Default::default()
            }))
            .await
            .map_err(|err| err.to_string())?
            .into_inner();
        serde_json::from_str(&reply.result_json).map_err(|err| err.to_string())
    }
}

pub(crate) async fn project_receipt(
    grpc: &HumhumGrpcService,
    request: Request<pb::MediaRequest>,
) -> Result<tonic::Response<pb::JsonReply>, tonic::Status> {
    use humhum_schema::query::ProjectReceiptAction as Action;
    use serde_json::json;
    use tonic::Status;
    let action: Action = serde_json::from_str(&request.get_ref().request_json)
        .map_err(|err| Status::invalid_argument(err.to_string()))?;
    let invalid = |err: serde_json::Error| Status::internal(err.to_string());
    fn command(reply: pb::CommandReply) -> Result<Value, Status> {
        let diffs: Value = serde_json::from_str(&reply.diff_json)
            .map_err(|err| Status::internal(err.to_string()))?;
        Ok(
            json!({"committed_version":reply.project_version,"revision":reply.revision,"diffs":diffs,"pdc_samples":reply.pdc_samples,"warnings":reply.warnings}),
        )
    }
    fn project(reply: pb::ProjectStateResponse) -> Result<Value, Status> {
        #[derive(serde::Deserialize)]
        struct Header {
            id: uuid::Uuid,
            name: String,
            tracks: Vec<serde::de::IgnoredAny>,
        }
        let summary: Header = serde_json::from_str(&reply.state_json)
            .map_err(|err| Status::internal(err.to_string()))?;
        Ok(
            json!({"project_id":summary.id,"name":summary.name,"track_count":summary.tracks.len(),"version":reply.project_version}),
        )
    }
    let result = match action {
        Action::Handoff{dry}=>crate::service::handoff::run(grpc,request,dry).await?,
        Action::Operation{key,intent,submit}=>crate::operations::run(grpc,request,key,intent,submit).await?,
        Action::New(mut a) => {
            if let Some(dir)=&mut a.directory{
                *dir=grpc.collection_location(dir)?.display().to_string();
            }
            let req = request.map(|_| pb::ProjectNameRequest { name: a.name, directory:a.directory });
            let mut receipt = project(grpc.create_project(req, a.model).await?.into_inner())?;
            receipt["model"] = json!(a.model);
            receipt
        }
        Action::Open(mut a) => {
            a.file_path=grpc.collection_location(&a.file_path)?.display().to_string();
            project(
                grpc.load_project(request.map(|_| pb::FilePathRequest {
                    file_path: a.file_path,
                }))
                .await?
                .into_inner(),
            )?
        }
        Action::Import(a) => {
            let data = serde_json::to_string(&a).map_err(invalid)?;
            command(
                grpc.import_media(request.map(|v| pb::MediaRequest {
                    request_json: data,
                    ..v
                }))
                .await?
                .into_inner(),
            )?
        }
        Action::Undo => command(grpc.undo(request.map(|_| pb::Empty {})).await?.into_inner())?,
        Action::Redo => command(grpc.redo(request.map(|_| pb::Empty {})).await?.into_inner())?,
        Action::Branch(op) => {
            let branch_command_json = serde_json::to_string(&op).map_err(invalid)?;
            let reply = grpc
                .manage_branch(request.map(|_| pb::BranchRequest {
                    branch_command_json,
                }))
                .await?
                .into_inner();
            json!({"active_branch":reply.active_branch,"branches":reply.branches,"committed_version":reply.project_version,"revision":reply.revision})
        }
        Action::CapturePlugin(id) => {
            let mut out = command(
                grpc.sync_vst3_state(request.map(|_| pb::Vst3InstanceRequest {
                    instance_id: id.to_string(),
                    param_id: None,
                }))
                .await?
                .into_inner(),
            )?;
            out["instance_id"] = json!(id);
            out
        }
    };
    Ok(tonic::Response::new(pb::JsonReply {
        result_json: serde_json::to_string(&result).map_err(invalid)?,
    }))
}
