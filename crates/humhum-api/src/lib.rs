pub mod agent_store;
pub mod client;
pub mod note_reads;
pub mod discovery;

pub mod pb {
    tonic::include_proto!("humhum.v1");
}

pub use client::{
    ApiError, DESKTOP_CLIENT_METADATA, DecodedCommandReply, DecodedPatchReply, DecodedRenderReply,
    DecodedStateResponse, HumhumClient, decode_branch_patch_reply, decode_patch_reply,
    decode_track_issues,
};
pub use discovery::{
    DEFAULT_DAEMON_ADDR, DaemonDiscoveryInfo, read_discovery,
    remove_discovery, verify_daemon, to_http_endpoint, write_discovery,
};

impl From<pb::ProjectVersion> for humhum_schema::ProjectVersion {
    fn from(version: pb::ProjectVersion) -> Self {
        Self {
            session_id: version.session_id,
            branch: version.branch,
            revision: version.revision,
            sequence: version.sequence,
            head_commit: version.head_commit,
        }
    }
}

impl From<humhum_schema::ProjectVersion> for pb::ProjectVersion {
    fn from(version: humhum_schema::ProjectVersion) -> Self {
        Self {
            session_id: version.session_id,
            branch: version.branch,
            revision: version.revision,
            sequence: version.sequence,
            head_commit: version.head_commit,
        }
    }
}
