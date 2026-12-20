use crate::{BeatRange, TrackId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum HistoryTarget {
    Commit { hash: String },
    Checkpoint { name: String },
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BranchCreateArgs {
    pub name: String,
    pub from: Option<BranchOrigin>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum BranchOrigin {
    Branch { name: String },
    Commit { hash: String },
    Checkpoint { name: String },
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BranchSwitchArgs {
    pub name: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BranchSourceArgs {
    /// The active branch receives the result.
    pub source_branch: String,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HistoryView {
    #[default]
    Graph,
    Branches,
}

#[derive(Debug, Default, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListProjectHistoryArgs {
    #[serde(default)]
    pub view: HistoryView,
    /// Opaque continuation returned by the previous page.
    pub cursor: Option<String>,
    /// Number of recent commits to return (default 40, maximum 100).
    pub limit: Option<usize>,
    /// Filter by a branch's visited history, including abandoned redo paths.
    pub branch: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateCheckpointArgs {
    /// Save the current project directory and wait until the checkpoint is on disk.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub persist: bool,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Omit to pin the active HEAD.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<HistoryTarget>,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CompareProjectVersionsArgs {
    pub from: HistoryTarget,
    /// Omit to compare against the active HEAD.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<HistoryTarget>,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MoveBranchHeadArgs {
    pub target: HistoryTarget,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AuditionProjectVersionArgs {
    pub target: HistoryTarget,
    /// A short range in absolute project beats.
    pub range: BeatRange,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HistoryOperation {
    List { args: ListProjectHistoryArgs },
    Compare { args: CompareProjectVersionsArgs },
    Checkpoint { args: CreateCheckpointArgs },
    InspectMove { args: MoveBranchHeadArgs },
    Move { args: MoveBranchHeadArgs },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CommitSummary {
    pub hash: String,
    pub parents: Vec<String>,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Checkpoint {
    pub name: String,
    pub commit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HistoryBranch {
    pub name: String,
    pub head: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HeadMoveKind {
    Edit,
    Undo,
    Redo,
    Merge,
    Replace,
    Jump,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HeadMove {
    pub revision: u64,
    pub branch: String,
    pub from: String,
    pub to: String,
    pub kind: HeadMoveKind,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ProjectHistory {
    pub active_branch: String,
    pub head: String,
    pub branches: Vec<HistoryBranch>,
    pub checkpoints: Vec<Checkpoint>,
    pub commits: Vec<CommitSummary>,
    pub recent_moves: Vec<HeadMove>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MoveRelation {
    Same,
    Backward,
    FastForward,
    Diverged,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HeadMovePreview {
    pub branch: String,
    pub from: String,
    pub to: String,
    pub relation: MoveRelation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HistoryTrackChange {
    pub id: TrackId,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectVersionDiff {
    pub from: String,
    pub to: String,
    pub changed_project_fields: Vec<String>,
    pub added_tracks: Vec<HistoryTrackChange>,
    pub removed_tracks: Vec<HistoryTrackChange>,
    pub modified_tracks: Vec<HistoryTrackChange>,
}
