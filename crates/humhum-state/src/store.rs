use crate::blobs::BlobStore;
use crate::error::StateError;
use crate::validation::{validate_project, validate_scoped};
use humhum_schema::{
    BranchCommand, Clip, ClipContent, ClipId, Command, DspKind, DspNodeId, DspSlot, ExpressionKind,
    MixerChannel, ProjectState, SoundSource, StateDiffEvent, SymbolicClip, Track, TrackId,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::Hash;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use humhum_schema::history::{Checkpoint, HeadMove, HeadMoveKind};

#[path = "history.rs"]
mod history;

#[derive(Debug, Clone)]
struct HistoryArchive {
    root: PathBuf,
    permit_missing_audio: bool,
}

#[derive(Debug, Clone)]
enum CommitSnapshot {
    InMemory(Arc<ProjectState>),
    Archived { snapshot_hash: String },
}

#[derive(Debug, Clone)]
struct CommitNode {
    id: u64,
    hash: String,
    nonce: uuid::Uuid,
    summary: String,
    parents: Vec<u64>,
    snapshot: CommitSnapshot,
}

#[derive(Debug, Clone)]
struct HistoryEntry {
    prev_commit_id: u64,
    summary: String,
}

#[derive(Debug, Clone)]
struct BranchState {
    head_commit_id: u64,
    created_revision: u64,
    revision: u64,
    undo_stack: Vec<HistoryEntry>,
    redo_stack: Vec<HistoryEntry>,
}

#[derive(Debug, Clone)]
pub struct ApplyResult {
    pub revision: u64,
    pub active_branch: String,
    pub diffs: Vec<StateDiffEvent>,
    pub state: Arc<ProjectState>,
}

#[derive(Debug, Clone)]
pub struct BranchSummary {
    pub name: String,
    pub revision: u64,
    pub track_count: usize,
    pub is_active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchDiff {
    pub branch_a: String,
    pub branch_b: String,
    pub same_project: bool,
    pub track_count_a: usize,
    pub track_count_b: usize,
    pub added_tracks: Vec<String>,
    pub removed_tracks: Vec<String>,
    pub modified_tracks: Vec<String>,
}

/// Immutable CQRS project state store with Undo/Redo and parallel-universe branches.
#[derive(Debug, Clone)]
pub struct ProjectStore {
    active_head: Arc<ProjectState>,
    blobs: BlobStore,
    archive: Option<HistoryArchive>,
    branches: BTreeMap<String, BranchState>,
    active_branch: String,
    global_revision: u64,
    commits: BTreeMap<u64, Arc<CommitNode>>,
    checkpoints: BTreeMap<String, Checkpoint>,
    head_moves: Vec<HeadMove>,
}

impl ProjectStore {
    #[must_use]
    pub fn new(initial: ProjectState) -> Self {
        Self::with_initial_nonce_and_blobs(initial, uuid::Uuid::new_v4(), BlobStore::new())
    }

    #[must_use]
    pub fn with_blobs(initial: ProjectState, blobs: BlobStore) -> Self {
        Self::with_initial_nonce_and_blobs(initial, uuid::Uuid::new_v4(), blobs)
    }

    fn with_initial_nonce_and_blobs(
        initial: ProjectState,
        nonce: uuid::Uuid,
        blobs: BlobStore,
    ) -> Self {
        let initial_arc = Arc::new(initial);
        let mut commits = BTreeMap::new();
        let initial = Arc::new(CommitNode::with_nonce(
            1,
            "Initial project".into(),
            Vec::new(),
            Arc::clone(&initial_arc),
            &commits,
            nonce,
        ));
        commits.insert(1, initial);
        let mut branches = BTreeMap::new();
        branches.insert(
            "main".to_string(),
            BranchState {
                head_commit_id: 1,
                created_revision: 1,
                revision: 1,
                undo_stack: Vec::new(),
                redo_stack: Vec::new(),
            },
        );
        Self {
            active_head: initial_arc,
            blobs,
            archive: None,
            branches,
            active_branch: "main".to_string(),
            global_revision: 1,
            commits,
            checkpoints: BTreeMap::new(),
            head_moves: Vec::new(),
        }
    }

    #[must_use]
    pub fn blobs(&self) -> &BlobStore {
        &self.blobs
    }

    #[must_use]
    pub fn with_demo() -> Self {
        Self::new(crate::demo::create_demo_project())
    }

    #[must_use]
    pub fn active_branch(&self) -> &str {
        &self.active_branch
    }

    #[must_use]
    pub fn current_state(&self) -> Arc<ProjectState> {
        Arc::clone(&self.active_head)
    }

    /// Number of non-HEAD historical commit snapshots currently resident in memory.
    /// Persisted commits remain on disk (`CommitSnapshot::Archived`) and are dropped immediately
    /// after `undo` / `redo` / `move_head` / `Switch` moves `HEAD` away from them.
    #[must_use]
    pub fn resident_historical_snapshots(&self) -> usize {
        self.commits
            .values()
            .filter(|node| match &node.snapshot {
                CommitSnapshot::InMemory(state) => !Arc::ptr_eq(state, &self.active_head),
                CommitSnapshot::Archived { .. } => false,
            })
            .count()
    }

    pub(super) fn commit_state(&self, commit_id: u64) -> Result<Arc<ProjectState>, StateError> {
        if self
            .branches
            .get(&self.active_branch)
            .is_some_and(|branch| branch.head_commit_id == commit_id)
        {
            return Ok(Arc::clone(&self.active_head));
        }
        let node = self.commits.get(&commit_id).ok_or_else(|| {
            StateError::Validation(format!("history references missing commit {commit_id}"))
        })?;
        match &node.snapshot {
            CommitSnapshot::InMemory(state) => Ok(Arc::clone(state)),
            CommitSnapshot::Archived { snapshot_hash } => {
                let archive = self.archive.as_ref().ok_or_else(|| {
                    StateError::Validation(
                        "archived commit has no backing history directory".into(),
                    )
                })?;
                let state = history::read_archived_snapshot(
                    &archive.root,
                    snapshot_hash,
                    archive.permit_missing_audio,
                    self.active_head.id,
                )?;
                self.blobs.verify_all_exist(&state.referenced_blobs())?;
                Ok(Arc::new(state))
            }
        }
    }

    #[must_use]
    pub fn revision(&self) -> u64 {
        self.branches[&self.active_branch].revision
    }

    #[must_use]
    pub fn can_undo(&self) -> bool {
        !self.branches[&self.active_branch].undo_stack.is_empty()
    }

    #[must_use]
    pub fn can_redo(&self) -> bool {
        !self.branches[&self.active_branch].redo_stack.is_empty()
    }

    #[must_use]
    pub fn list_branches(&self) -> Vec<BranchSummary> {
        self.branches
            .iter()
            .map(|(name, branch)| {
                let is_active = name == &self.active_branch;
                let track_count = if is_active {
                    self.active_head.tracks.len()
                } else {
                    self.commit_state(branch.head_commit_id)
                        .map_or(0, |state| state.tracks.len())
                };
                BranchSummary {
                    name: name.clone(),
                    revision: branch.revision,
                    track_count,
                    is_active,
                }
            })
            .collect()
    }

    #[must_use]
    pub fn branch_names(&self) -> Vec<String> {
        self.branches.keys().cloned().collect()
    }

    /// Validates and atomically applies a typed CQRS `Command` on the active branch.
    pub fn apply_command(&mut self, cmd: Command) -> Result<ApplyResult, StateError> {
        self.apply_edit(cmd, false)
    }

    /// Only the daemon's media decoders/recorder can opt into native timebases.
    /// The source flag is intentionally absent from the wire Command.
    pub fn apply_media_capture(&mut self, cmd: Command) -> Result<ApplyResult, StateError> {
        self.apply_edit(cmd, true)
    }

    fn apply_edit(&mut self, cmd: Command, capture: bool) -> Result<ApplyResult, StateError> {
        let prev = self.current_state();
        let prev_commit_id = self
            .branches
            .get(&self.active_branch)
            .ok_or_else(|| StateError::BranchNotFound(self.active_branch.clone()))?
            .head_commit_id;
        let (working, diffs) = Self::evaluate_edit(&prev, cmd, capture)?;
        if working == *prev {
            return Ok(ApplyResult {
                revision: self.revision(),
                active_branch: self.active_branch.clone(),
                diffs: Vec::new(),
                state: prev,
            });
        }

        self.global_revision += 1;
        let rev = self.global_revision;
        let summary = if diffs.len() == 1 {
            diffs[0].summary.clone()
        } else {
            format!("Batch ({} operations)", diffs.len())
        };

        let next = Arc::new(working);
        let commit = Arc::new(CommitNode::new(rev, summary.clone(), vec![prev_commit_id], Arc::clone(&next), &self.commits));
        self.commits.insert(rev, commit);
        let branch = self
            .branches
            .get_mut(&self.active_branch)
            .ok_or_else(|| StateError::BranchNotFound(self.active_branch.clone()))?;
        branch.undo_stack.push(HistoryEntry {
            prev_commit_id,
            summary,
        });
        branch.redo_stack.clear();
        branch.head_commit_id = rev;
        branch.revision = rev;
        self.active_head = Arc::clone(&next);
        self.record_move(self.active_branch.clone(), prev_commit_id, rev, HeadMoveKind::Edit);

        Ok(ApplyResult {
            revision: rev,
            active_branch: self.active_branch.clone(),
            diffs,
            state: next,
        })
    }

    /// Evaluates a command against this snapshot without adding a commit or undo entry.
    pub fn preview_command(
        &self,
        command: Command,
    ) -> Result<(ProjectState, Vec<StateDiffEvent>), StateError> {
        Self::evaluate_command(&self.current_state(), command)
    }

    /// Checks whether the same commands still express the original edit against the current state.
    pub fn preview_rebased_command(
        &self,
        base: &ProjectState,
        command: Command,
    ) -> Result<(ProjectState, Vec<StateDiffEvent>), StateError> {
        let current = self.current_state();
        if base.id != current.id {
            return Err(StateError::Validation("proposal belongs to a different project".into()));
        }
        if base == current.as_ref() {
            return Self::evaluate_command(&current, command);
        }
        let (original_candidate, _) = Self::evaluate_command(base, command.clone())?;
        let merged = three_way_merge(base, &original_candidate, &current, "proposal", self.active_branch())?;
        let (candidate, diffs) = Self::evaluate_command(&current, command)?;
        // The merge normalizes note and marker ordering, including on untouched tracks.
        let replayed = three_way_merge(&current, &candidate, &current, "proposal", self.active_branch())?;
        if replayed != merged {
            return Err(StateError::Validation("reapplying the proposal would affect changes made since its preview".into()));
        }
        Ok((candidate, diffs))
    }

    /// Evaluate against an immutable source without touching the active branch or its history.
    pub fn evaluate_command(
        current: &ProjectState,
        command: Command,
    ) -> Result<(ProjectState, Vec<StateDiffEvent>), StateError> {
        Self::evaluate_edit(current, command, false)
    }

    fn evaluate_edit(
        current: &ProjectState,
        mut command: Command,
        capture: bool,
    ) -> Result<(ProjectState, Vec<StateDiffEvent>), StateError> {
        let mut changes = crate::numeric::Changes::default();
        if !capture {
            changes
                .command(current, &mut command)
                .map_err(StateError::Validation)?;
        }
        if is_noop_command(current, &command) {
            return Ok((current.clone(), Vec::new()));
        }
        let mut working = current.clone();
        let mut diffs = Vec::new();
        let cmd_for_validation = match &command {
            Command::UpdateTrackMixer { .. }
            | Command::UpdateMasterBus { .. }
            | Command::UpdateDspSlot { .. }
            | Command::MoveResizeClip { .. }
            | Command::UpsertNotes { .. }
            | Command::PatchNotes { .. }
            | Command::DeleteNotes { .. } => Some(command.clone()),
            _ => None,
        };
        if capture {
            apply_capture(&mut working, command, &mut diffs)?;
        } else {
            apply_prepared(&mut working, command, &mut diffs)?;
        }
        if let Some((requested, applied)) = changes.0.tempo
            && let Some(d) = diffs.first_mut()
        {
            d.summary
                .push_str(&format!(" [BPM {requested} → {applied}]"));
        }
        if diffs.is_empty() && working==*current {return Ok((working,diffs));}
        propagate(current,&mut working,&mut diffs)?;
        crate::freeze::invalidate(current, &mut working);
        if let Some(cmd) = cmd_for_validation && working.global.composition.is_none() {
            validate_scoped(current, &working, &cmd)?;
        } else {
            validate_project(&working)?;
        }
        if working == *current {
            diffs.clear();
        }
        Ok((working, diffs))
    }

    pub fn undo(&mut self) -> Result<ApplyResult, StateError> {
        if !self.can_undo() {
            return Err(StateError::NothingToUndo);
        }
        let branch_name = self.active_branch.clone();
        let target_commit_id = self
            .branches
            .get(&branch_name)
            .ok_or_else(|| StateError::BranchNotFound(branch_name.clone()))?
            .undo_stack
            .last()
            .ok_or(StateError::NothingToUndo)?
            .prev_commit_id;
        let state = self.commit_state(target_commit_id)?;
        self.global_revision += 1;
        let rev = self.global_revision;
        let branch = self
            .branches
            .get_mut(&branch_name)
            .ok_or_else(|| StateError::BranchNotFound(branch_name.clone()))?;
        let entry = branch.undo_stack.pop().ok_or(StateError::NothingToUndo)?;
        let current_commit_id = branch.head_commit_id;
        branch.redo_stack.push(HistoryEntry {
            prev_commit_id: current_commit_id,
            summary: entry.summary.clone(),
        });
        branch.head_commit_id = entry.prev_commit_id;
        branch.revision = rev;
        let to = branch.head_commit_id;
        self.active_head = Arc::clone(&state);
        self.record_move(branch_name.clone(), current_commit_id, to, HeadMoveKind::Undo);

        Ok(ApplyResult {
            revision: rev,
            active_branch: branch_name,
            diffs: vec![StateDiffEvent {
                kind: "undo".to_string(),
                summary: format!("Undo: {}", entry.summary),
                affected_track_id: None,
                affected_clip_id: None,
            }],
            state,
        })
    }

    pub fn redo(&mut self) -> Result<ApplyResult, StateError> {
        if !self.can_redo() {
            return Err(StateError::NothingToRedo);
        }
        let branch_name = self.active_branch.clone();
        let target_commit_id = self
            .branches
            .get(&branch_name)
            .ok_or_else(|| StateError::BranchNotFound(branch_name.clone()))?
            .redo_stack
            .last()
            .ok_or(StateError::NothingToRedo)?
            .prev_commit_id;
        let state = self.commit_state(target_commit_id)?;
        self.global_revision += 1;
        let rev = self.global_revision;
        let branch = self
            .branches
            .get_mut(&branch_name)
            .ok_or_else(|| StateError::BranchNotFound(branch_name.clone()))?;
        let entry = branch.redo_stack.pop().ok_or(StateError::NothingToRedo)?;
        let current_commit_id = branch.head_commit_id;
        branch.undo_stack.push(HistoryEntry {
            prev_commit_id: current_commit_id,
            summary: entry.summary.clone(),
        });
        branch.head_commit_id = entry.prev_commit_id;
        branch.revision = rev;
        let to = branch.head_commit_id;
        self.active_head = Arc::clone(&state);
        self.record_move(branch_name.clone(), current_commit_id, to, HeadMoveKind::Redo);

        Ok(ApplyResult {
            revision: rev,
            active_branch: branch_name,
            diffs: vec![StateDiffEvent {
                kind: "redo".to_string(),
                summary: format!("Redo: {}", entry.summary),
                affected_track_id: None,
                affected_clip_id: None,
            }],
            state,
        })
    }

    pub fn apply_branch_command(
        &mut self,
        cmd: BranchCommand,
    ) -> Result<ApplyResult, StateError> {
        match cmd {
            BranchCommand::Create {
                name,
                from,
                switch_to,
            } => {
                let clean = name.trim().to_string();
                if clean.is_empty() {
                    return Err(StateError::Validation("branch name cannot be empty".into()));
                }
                if self.branches.contains_key(&clean) {
                    return Err(StateError::BranchAlreadyExists(clean));
                }
                use humhum_schema::history::BranchOrigin;
                let (base_id, base_label) = match from {
                    Some(BranchOrigin::Commit { hash }) => (self.commit_id(&hash)?, hash),
                    Some(BranchOrigin::Checkpoint { name }) => {
                        let point = self.checkpoints.get(&name).ok_or_else(|| StateError::Validation(format!("unknown checkpoint: {name}")))?;
                        (self.commit_id(&point.commit)?, name)
                    }
                    origin => {
                        let base = match origin { Some(BranchOrigin::Branch { name }) => name, _ => self.active_branch.clone() };
                        let branch = self.branches.get(&base).ok_or_else(|| StateError::BranchNotFound(base.clone()))?;
                        (branch.head_commit_id, base)
                    }
                };
                let switched_head = if switch_to {
                    Some(self.commit_state(base_id)?)
                } else {
                    None
                };
                self.global_revision += 1;
                self.branches.insert(
                    clean.clone(),
                    BranchState {
                        head_commit_id: base_id,
                        created_revision: self.global_revision,
                        revision: self.global_revision,
                        undo_stack: Vec::new(),
                        redo_stack: Vec::new(),
                    },
                );
                if let Some(next_head) = switched_head {
                    self.active_branch = clean.clone();
                    self.active_head = next_head;
                }
                Ok(ApplyResult {
                    revision: self.revision(),
                    active_branch: self.active_branch.clone(),
                    diffs: vec![StateDiffEvent {
                        kind: "branch_create".to_string(),
                        summary: format!("Created branch '{clean}' from '{base_label}'"),
                        affected_track_id: None,
                        affected_clip_id: None,
                    }],
                    state: self.current_state(),
                })
            }
            BranchCommand::Switch { name } => {
                let target_head_id = self
                    .branches
                    .get(&name)
                    .ok_or_else(|| StateError::BranchNotFound(name.clone()))?
                    .head_commit_id;
                let next_head = self.commit_state(target_head_id)?;
                self.active_branch = name.clone();
                self.active_head = next_head;
                Ok(ApplyResult {
                    revision: self.revision(),
                    active_branch: self.active_branch.clone(),
                    diffs: vec![StateDiffEvent {
                        kind: "branch_switch".to_string(),
                        summary: format!("Switched to branch '{name}'"),
                        affected_track_id: None,
                        affected_clip_id: None,
                    }],
                    state: self.current_state(),
                })
            }
            BranchCommand::Merge { source_branch } => {
                let target_branch = self.active_branch.clone();
                if source_branch == target_branch {
                    return Err(StateError::Validation(
                        "source_branch and target_branch must be different".into(),
                    ));
                }
                let src_commit_id = self
                    .branches
                    .get(&source_branch)
                    .ok_or_else(|| StateError::BranchNotFound(source_branch.clone()))?
                    .head_commit_id;
                let target_commit_id = self
                    .branches
                    .get(&target_branch)
                    .ok_or_else(|| StateError::BranchNotFound(target_branch.clone()))?
                    .head_commit_id;
                let target_state = Arc::clone(&self.active_head);
                if self.collect_ancestors(target_commit_id).contains(&src_commit_id) {
                    return Ok(ApplyResult {
                        revision: self.revision(), active_branch: target_branch,
                        diffs: Vec::new(), state: target_state,
                    });
                }
                let src_state = self.commit_state(src_commit_id)?;
                let base_state =
                    self.find_lca_state(src_commit_id, target_commit_id)?
                        .ok_or_else(|| {
                            StateError::Validation(format!(
                                "no common ancestor commit found between '{source_branch}' and '{target_branch}'"
                            ))
                        })?;

                let mut merged = three_way_merge(
                    &base_state,
                    &src_state,
                    &target_state,
                    &source_branch,
                    &target_branch,
                )?;
                crate::freeze::invalidate(&target_state, &mut merged);
                validate_project(&merged)?;

                self.global_revision += 1;
                let rev = self.global_revision;
                let merged_arc = Arc::new(merged);
                let commit = Arc::new(CommitNode::new(
                    rev, format!("Merge branch '{source_branch}'"), vec![target_commit_id, src_commit_id],
                    Arc::clone(&merged_arc), &self.commits,
                ));
                self.commits.insert(rev, commit);

                let target = self
                    .branches
                    .get_mut(&target_branch)
                    .ok_or_else(|| StateError::BranchNotFound(target_branch.clone()))?;
                target.undo_stack.push(HistoryEntry {
                    prev_commit_id: target_commit_id,
                    summary: format!("Merge branch '{source_branch}'"),
                });
                target.redo_stack.clear();
                target.head_commit_id = rev;
                target.revision = rev;
                self.active_head = merged_arc;
                self.record_move(target_branch.clone(), target_commit_id, rev, HeadMoveKind::Merge);

                Ok(ApplyResult {
                    revision: rev,
                    active_branch: target_branch.clone(),
                    diffs: vec![StateDiffEvent {
                        kind: "branch_merge".to_string(),
                        summary: format!("Merged '{source_branch}' into '{target_branch}'"),
                        affected_track_id: None,
                        affected_clip_id: None,
                    }],
                    state: self.current_state(),
                })
            }
            BranchCommand::Replace { source_branch } => {
                let target_branch = self.active_branch.clone();
                if source_branch == target_branch {
                    return Err(StateError::Validation(
                        "source_branch and target_branch must be different".into(),
                    ));
                }
                let src_commit_id = self
                    .branches
                    .get(&source_branch)
                    .ok_or_else(|| StateError::BranchNotFound(source_branch.clone()))?
                    .head_commit_id;
                let src_state = self.commit_state(src_commit_id)?;
                if self.branches[&target_branch].head_commit_id == src_commit_id {
                    return Ok(ApplyResult {
                        revision: self.revision(), active_branch: target_branch,
                        diffs: Vec::new(), state: src_state,
                    });
                }
                self.global_revision += 1;
                let rev = self.global_revision;
                let target = self
                    .branches
                    .get_mut(&target_branch)
                    .ok_or_else(|| StateError::BranchNotFound(target_branch.clone()))?;
                let prev_commit_id = target.head_commit_id;
                target.undo_stack.push(HistoryEntry {
                    prev_commit_id,
                    summary: format!("Replace branch '{target_branch}' with '{source_branch}'"),
                });
                target.redo_stack.clear();
                target.head_commit_id = src_commit_id;
                target.revision = rev;
                self.active_head = src_state;
                self.record_move(target_branch.clone(), prev_commit_id, src_commit_id, HeadMoveKind::Replace);

                Ok(ApplyResult {
                    revision: rev,
                    active_branch: target_branch.clone(),
                    diffs: vec![StateDiffEvent {
                        kind: "branch_replace".to_string(),
                        summary: format!("Replaced '{target_branch}' with '{source_branch}'"),
                        affected_track_id: None,
                        affected_clip_id: None,
                    }],
                    state: self.current_state(),
                })
            }
            BranchCommand::Delete { name } => {
                if name == "main" || name == self.active_branch {
                    return Err(StateError::CannotDeleteBranch(name));
                }
                if self.branches.remove(&name).is_none() {
                    return Err(StateError::BranchNotFound(name));
                }
                Ok(ApplyResult {
                    revision: self.revision(),
                    active_branch: self.active_branch.clone(),
                    diffs: vec![StateDiffEvent {
                        kind: "branch_delete".to_string(),
                        summary: format!("Deleted branch '{name}'"),
                        affected_track_id: None,
                        affected_clip_id: None,
                    }],
                    state: self.current_state(),
                })
            }
        }
    }

    pub fn diff_branches(&self, branch_a: &str, branch_b: &str) -> Result<BranchDiff, StateError> {
        let a_id = self
            .branches
            .get(branch_a)
            .ok_or_else(|| StateError::BranchNotFound(branch_a.to_string()))?
            .head_commit_id;
        let b_id = self
            .branches
            .get(branch_b)
            .ok_or_else(|| StateError::BranchNotFound(branch_b.to_string()))?
            .head_commit_id;
        let a = self.commit_state(a_id)?;
        let b = self.commit_state(b_id)?;

        let map_a: BTreeMap<TrackId, &_> = a.tracks.iter().map(|t| (t.id, t)).collect();
        let map_b: BTreeMap<TrackId, &_> = b.tracks.iter().map(|t| (t.id, t)).collect();

        let mut added_tracks = Vec::new();
        let mut removed_tracks = Vec::new();
        let mut modified_tracks = Vec::new();

        for (id, tb) in &map_b {
            match map_a.get(id) {
                None => added_tracks.push(tb.name.clone()),
                Some(ta) if *ta != *tb => modified_tracks.push(tb.name.clone()),
                _ => {}
            }
        }
        for (id, ta) in &map_a {
            if !map_b.contains_key(id) {
                removed_tracks.push(ta.name.clone());
            }
        }

        Ok(BranchDiff {
            branch_a: branch_a.to_string(),
            branch_b: branch_b.to_string(),
            same_project: a == b,
            track_count_a: a.tracks.len(),
            track_count_b: b.tracks.len(),
            added_tracks,
            removed_tracks,
            modified_tracks,
        })
    }

    pub fn save_to_dir(&self, dir: &Path) -> Result<(), StateError> {
        history::save(self, dir)
    }

    /// Evicts in-memory snapshots for commits that have already been persisted to `dir/history/`,
    /// keeping only the active HEAD snapshot resident in RAM.
    pub fn compact_saved_history(&mut self, dir: &Path) -> Result<(), StateError> {
        history::compact(self, dir)
    }

    pub fn load_from_dir(dir: &Path) -> Result<Self, StateError> {
        history::load(dir, false, |_, _| {})
    }

    pub fn load_for_playback(dir: &Path, progress: impl FnMut(usize, usize)) -> Result<Self, StateError> {
        history::load(dir, true, progress)
    }

    pub fn missing_audio_assets(dir: &Path) -> Result<Vec<humhum_schema::media::MissingPackageAsset>, StateError> {
        history::missing_audio_assets(dir)
    }

    fn collect_ancestors(&self, start: u64) -> HashSet<u64> {
        let mut ancestors = HashSet::new();
        let mut stack = vec![start];
        while let Some(id) = stack.pop() {
            if !ancestors.insert(id) {
                continue;
            }
            if let Some(node) = self.commits.get(&id) {
                for &parent in &node.parents {
                    if !ancestors.contains(&parent) {
                        stack.push(parent);
                    }
                }
            }
        }
        ancestors
    }

    fn find_lca_state(&self, commit_a: u64, commit_b: u64) -> Result<Option<Arc<ProjectState>>, StateError> {
        let ancestors_a = self.collect_ancestors(commit_a);
        let mut visited_b = HashSet::new();
        let mut stack = vec![commit_b];
        let mut best_id: Option<u64> = None;

        while let Some(id) = stack.pop() {
            if !visited_b.insert(id) {
                continue;
            }
            if let Some(node) = self.commits.get(&id) {
                if ancestors_a.contains(&id) {
                    best_id = Some(best_id.map_or(node.id, |b| b.max(node.id)));
                }
                for &parent in &node.parents {
                    if !visited_b.contains(&parent) {
                        stack.push(parent);
                    }
                }
            }
        }

        best_id.map(|id| self.commit_state(id)).transpose()
    }
}

struct MergeCtx<'a> {
    source_branch: &'a str,
    target_branch: &'a str,
    conflicts: Vec<String>,
}

impl<'a> MergeCtx<'a> {
    fn new(source_branch: &'a str, target_branch: &'a str) -> Self {
        Self {
            source_branch,
            target_branch,
            conflicts: Vec::new(),
        }
    }

    fn merge_value<T: Clone + PartialEq>(
        &mut self,
        path: &str,
        base: &T,
        source: &T,
        target: &T,
    ) -> T {
        if source == target || source == base {
            target.clone()
        } else if target == base {
            source.clone()
        } else {
            self.conflicts.push(format!(
                "{path} modified in both '{}' and '{}'",
                self.source_branch, self.target_branch
            ));
            target.clone()
        }
    }
}

fn three_way_merge(
    base: &ProjectState,
    source: &ProjectState,
    target: &ProjectState,
    source_branch: &str,
    target_branch: &str,
) -> Result<ProjectState, StateError> {
    let mut ctx = MergeCtx::new(source_branch, target_branch);

    let name = ctx.merge_value("project.name", &base.name, &source.name, &target.name);

    let mut global = target.global.clone();
    global.sample_rate = ctx.merge_value(
        "global.sample_rate",
        &base.global.sample_rate,
        &source.global.sample_rate,
        &target.global.sample_rate,
    );
    global.tempo_map = ctx.merge_value(
        "global.tempo_map",
        &base.global.tempo_map,
        &source.global.tempo_map,
        &target.global.tempo_map,
    );
    global.time_signatures = ctx.merge_value(
        "global.time_signatures",
        &base.global.time_signatures,
        &source.global.time_signatures,
        &target.global.time_signatures,
    );
    global.key_signature = ctx.merge_value(
        "global.key_signature",
        &base.global.key_signature,
        &source.global.key_signature,
        &target.global.key_signature,
    );
    global.loop_region = ctx.merge_value(
        "global.loop_region",
        &base.global.loop_region,
        &source.global.loop_region,
        &target.global.loop_region,
    );
    global.project_end_beat = ctx.merge_value(
        "global.project_end_beat",
        &base.global.project_end_beat,
        &source.global.project_end_beat,
        &target.global.project_end_beat,
    );
    global.composition = ctx.merge_value(
        "global.composition",
        &base.global.composition,
        &source.global.composition,
        &target.global.composition,
    );
    global.sections = merge_keyed_vec(
        "global.sections",
        &base.global.sections,
        &source.global.sections,
        &target.global.sections,
        |s| s.id,
        |path, b, s, t, ctx| ctx.merge_value(path, b, s, t),
        &mut ctx,
    );
    global
        .sections
        .sort_by(|a, b| a.start_beat.total_cmp(&b.start_beat));

    global.chord_track = merge_keyed_vec(
        "global.chord_track",
        &base.global.chord_track,
        &source.global.chord_track,
        &target.global.chord_track,
        |c| c.id,
        |path, b, s, t, ctx| ctx.merge_value(path, b, s, t),
        &mut ctx,
    );
    global
        .chord_track
        .sort_by(|a, b| a.start_beat.total_cmp(&b.start_beat));

    let mut master = target.master.clone();
    master.volume_db = ctx.merge_value(
        "master.volume_db",
        &base.master.volume_db,
        &source.master.volume_db,
        &target.master.volume_db,
    );
    master.dsp_chain = merge_dsp_chain(
        "master.dsp_chain",
        &base.master.dsp_chain,
        &source.master.dsp_chain,
        &target.master.dsp_chain,
        &mut ctx,
    );

    let constraints = merge_keyed_vec(
        "constraints",
        &base.constraints,
        &source.constraints,
        &target.constraints,
        |c| c.id(),
        |path, b, s, t, ctx| ctx.merge_value(path, b, s, t),
        &mut ctx,
    );

    let tracks = merge_keyed_vec(
        "tracks",
        &base.tracks,
        &source.tracks,
        &target.tracks,
        |t| t.id,
        merge_track,
        &mut ctx,
    );
    let take_groups = merge_keyed_vec("take_groups", &base.take_groups, &source.take_groups, &target.take_groups,
        |group| group.id, |path, base, source, target, context| context.merge_value(path, base, source, target), &mut ctx);
    let frozen_outputs = merge_keyed_vec("frozen_outputs", &base.frozen_outputs, &source.frozen_outputs, &target.frozen_outputs,
        |port| format!("{}/{:?}",port.track_id,port.port()), |path,b,s,t,ctx| ctx.merge_value(path,b,s,t), &mut ctx);
    let automation = merge_keyed_vec(
        "automation", &base.automation, &source.automation, &target.automation,
        |lane| AutomationKey(lane.track_id, lane.target),
        |path, base, source, target, context| context.merge_value(path, base, source, target),
        &mut ctx,
    );

    let audio_routes = merge_keyed_vec("audio_routes", &base.audio_routes, &source.audio_routes, &target.audio_routes,
        |route| route.key(), |path, base, source, target, ctx| ctx.merge_value(path, base, source, target), &mut ctx);
    if !ctx.conflicts.is_empty() {
        return Err(StateError::MergeConflict {
            source_branch: source_branch.to_string(),
            target_branch: target_branch.to_string(),
            details: ctx.conflicts.join("; "),
        });
    }

    Ok(ProjectState {
        take_groups,
        frozen_outputs,
        audio_routes,
        schema_version: target.schema_version,
        id: target.id,
        name,
        global,
        master,
        tracks,
        constraints,
        automation,
    })
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct AutomationKey(Option<TrackId>, humhum_schema::automation::AutomationTarget);

impl std::fmt::Display for AutomationKey {
    fn fmt(&self, output: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(output, "{}:{:?}", self.0.map_or_else(|| "master".into(), |track| track.to_string()), self.1)
    }
}

fn merge_keyed_vec<K, T, FId, FMerge>(
    path: &str,
    base: &[T],
    source: &[T],
    target: &[T],
    id_fn: FId,
    mut merge_fn: FMerge,
    ctx: &mut MergeCtx<'_>,
) -> Vec<T>
where
    K: Clone + Eq + Hash + std::fmt::Display,
    T: Clone + PartialEq,
    FId: Fn(&T) -> K,
    FMerge: FnMut(&str, &T, &T, &T, &mut MergeCtx<'_>) -> T,
{
    let base_map: HashMap<K, &T> = base.iter().map(|item| (id_fn(item), item)).collect();
    let src_map: HashMap<K, &T> = source.iter().map(|item| (id_fn(item), item)).collect();
    let tgt_map: HashMap<K, &T> = target.iter().map(|item| (id_fn(item), item)).collect();

    let mut ordered_keys: Vec<K> = Vec::with_capacity(target.len() + source.len());
    let mut seen: HashSet<K> = HashSet::new();
    for item in target {
        let k = id_fn(item);
        if seen.insert(k.clone()) {
            ordered_keys.push(k);
        }
    }
    for item in source {
        let k = id_fn(item);
        if seen.insert(k.clone()) {
            ordered_keys.push(k);
        }
    }

    let mut out = Vec::with_capacity(ordered_keys.len());
    for key in ordered_keys {
        let item_path = format!("{path}[{key}]");
        match (base_map.get(&key), src_map.get(&key), tgt_map.get(&key)) {
            (Some(b), Some(s), Some(t)) => {
                out.push(merge_fn(&item_path, b, s, t, ctx));
            }
            (Some(b), Some(s), None) => {
                if *s != *b {
                    ctx.conflicts.push(format!(
                        "{item_path} modified in '{}' but deleted in '{}'",
                        ctx.source_branch, ctx.target_branch
                    ));
                }
            }
            (Some(b), None, Some(t)) => {
                if *t != *b {
                    ctx.conflicts.push(format!(
                        "{item_path} deleted in '{}' but modified in '{}'",
                        ctx.source_branch, ctx.target_branch
                    ));
                }
            }
            (None, Some(s), Some(t)) => {
                if *s == *t {
                    out.push((*t).clone());
                } else {
                    ctx.conflicts.push(format!(
                        "{item_path} added differently in both '{}' and '{}'",
                        ctx.source_branch, ctx.target_branch
                    ));
                }
            }
            (None, Some(s), None) => out.push((*s).clone()),
            (None, None, Some(t)) => out.push((*t).clone()),
            (Some(_), None, None) | (None, None, None) => {}
        }
    }
    out
}

fn merge_dsp_chain(
    path: &str,
    base: &[DspSlot],
    source: &[DspSlot],
    target: &[DspSlot],
    ctx: &mut MergeCtx<'_>,
) -> Vec<DspSlot> {
    let merged_items = merge_keyed_vec(
        path,
        base,
        source,
        target,
        |s| s.id,
        |p, b, s, t, ctx| ctx.merge_value(p, b, s, t),
        ctx,
    );
    let mut merged_by_id: HashMap<DspNodeId, DspSlot> =
        merged_items.into_iter().map(|s| (s.id, s)).collect();

    let survived: HashSet<DspNodeId> = base
        .iter()
        .map(|s| s.id)
        .filter(|id| {
            source.iter().any(|s| s.id == *id) && target.iter().any(|t| t.id == *id)
        })
        .collect();

    let base_order: Vec<DspNodeId> = base
        .iter()
        .map(|s| s.id)
        .filter(|id| survived.contains(id))
        .collect();
    let src_order: Vec<DspNodeId> = source
        .iter()
        .map(|s| s.id)
        .filter(|id| survived.contains(id))
        .collect();
    let tgt_order: Vec<DspNodeId> = target
        .iter()
        .map(|s| s.id)
        .filter(|id| survived.contains(id))
        .collect();

    let src_reordered = src_order != base_order;
    let tgt_reordered = tgt_order != base_order;

    if src_reordered && tgt_reordered && src_order != tgt_order {
        ctx.conflicts.push(format!(
            "{path} reordered differently in '{}' and '{}'",
            ctx.source_branch, ctx.target_branch
        ));
    }

    let mut out = Vec::with_capacity(merged_by_id.len());
    if src_reordered && !tgt_reordered {
        for slot in source {
            if let Some(m) = merged_by_id.remove(&slot.id) {
                out.push(m);
            }
        }
        for slot in target {
            if let Some(m) = merged_by_id.remove(&slot.id) {
                out.push(m);
            }
        }
    } else {
        for slot in target {
            if let Some(m) = merged_by_id.remove(&slot.id) {
                out.push(m);
            }
        }
        for slot in source {
            if let Some(m) = merged_by_id.remove(&slot.id) {
                out.push(m);
            }
        }
    }
    out
}

fn merge_track(
    path: &str,
    base: &Track,
    source: &Track,
    target: &Track,
    ctx: &mut MergeCtx<'_>,
) -> Track {
    let name = ctx.merge_value(&format!("{path}.name"), &base.name, &source.name, &target.name);
    let (color, color_mode) = ctx.merge_value(
        &format!("{path}.color"),
        &(base.color.clone(), base.color_mode),
        &(source.color.clone(), source.color_mode),
        &(target.color.clone(), target.color_mode),
    );
    let kind = ctx.merge_value(&format!("{path}.kind"), &base.kind, &source.kind, &target.kind);
    let sound_source = ctx.merge_value(
        &format!("{path}.source"),
        &base.source,
        &source.source,
        &target.source,
    );
    let profile_id = ctx.merge_value(
        &format!("{path}.profile_id"),
        &base.profile_id,
        &source.profile_id,
        &target.profile_id,
    );
    let mixer = MixerChannel {
        volume_db: ctx.merge_value(
            &format!("{path}.mixer.volume_db"),
            &base.mixer.volume_db,
            &source.mixer.volume_db,
            &target.mixer.volume_db,
        ),
        pan: ctx.merge_value(
            &format!("{path}.mixer.pan"),
            &base.mixer.pan,
            &source.mixer.pan,
            &target.mixer.pan,
        ),
        mute: ctx.merge_value(
            &format!("{path}.mixer.mute"),
            &base.mixer.mute,
            &source.mixer.mute,
            &target.mixer.mute,
        ),
        solo: ctx.merge_value(
            &format!("{path}.mixer.solo"),
            &base.mixer.solo,
            &source.mixer.solo,
            &target.mixer.solo,
        ),
        output_target: ctx.merge_value(
            &format!("{path}.mixer.output_target"),
            &base.mixer.output_target,
            &source.mixer.output_target,
            &target.mixer.output_target,
        ),
    };
    let sends = ctx.merge_value(
        &format!("{path}.sends"),
        &base.sends,
        &source.sends,
        &target.sends,
    );
    let dsp_chain = merge_dsp_chain(
        &format!("{path}.dsp_chain"),
        &base.dsp_chain,
        &source.dsp_chain,
        &target.dsp_chain,
        ctx,
    );
    let clips = merge_keyed_vec(
        &format!("{path}.clips"),
        &base.clips,
        &source.clips,
        &target.clips,
        |c| c.id,
        merge_clip,
        ctx,
    );

    Track {
        id: target.id,
        input: ctx.merge_value(&format!("{path}.input"), &base.input, &source.input, &target.input),
        name,
        color,
        color_mode,
        kind,
        source: sound_source,
        profile_id,
        mixer,
        sends,
        dsp_chain,
        clips,
    }
}

fn merge_clip(
    path: &str,
    base: &Clip,
    source: &Clip,
    target: &Clip,
    ctx: &mut MergeCtx<'_>,
) -> Clip {
    let name = ctx.merge_value(&format!("{path}.name"), &base.name, &source.name, &target.name);
    let start_beat = ctx.merge_value(
        &format!("{path}.start_beat"),
        &base.start_beat,
        &source.start_beat,
        &target.start_beat,
    );
    let duration_beats = ctx.merge_value(
        &format!("{path}.duration_beats"),
        &base.duration_beats,
        &source.duration_beats,
        &target.duration_beats,
    );
    let muted = ctx.merge_value(&format!("{path}.muted"), &base.muted, &source.muted, &target.muted);
    let content = match (&base.content, &source.content, &target.content) {
        (
            ClipContent::Symbolic(b_sym),
            ClipContent::Symbolic(s_sym),
            ClipContent::Symbolic(t_sym),
        ) => {
            let mut notes = merge_keyed_vec(
                &format!("{path}.notes"),
                &b_sym.notes,
                &s_sym.notes,
                &t_sym.notes,
                |n| n.id,
                |p, b, s, t, ctx| ctx.merge_value(p, b, s, t),
                ctx,
            );
            notes.sort_by(|a, b| {
                a.start_beat
                    .total_cmp(&b.start_beat)
                    .then_with(|| a.pitch.cmp(&b.pitch))
            });
            let expression_lanes = merge_keyed_vec(
                &format!("{path}.expression_lanes"),
                &b_sym.expression_lanes,
                &s_sym.expression_lanes,
                &t_sym.expression_lanes,
                |l| ExprKindKey(l.kind),
                |p, b, s, t, ctx| ctx.merge_value(p, b, s, t),
                ctx,
            );
            ClipContent::Symbolic(SymbolicClip {
                drummer: ctx.merge_value(&format!("{path}.drummer"), &b_sym.drummer, &s_sym.drummer, &t_sym.drummer),
                midi_events: ctx.merge_value(&format!("{path}.midi_events"), &b_sym.midi_events, &s_sym.midi_events, &t_sym.midi_events),
                notes,
                expression_lanes,
                vocal: ctx.merge_value(
                    &format!("{path}.vocal"), &b_sym.vocal, &s_sym.vocal, &t_sym.vocal,
                ),
            })
        }
        _ => ctx.merge_value(
            &format!("{path}.content"),
            &base.content,
            &source.content,
            &target.content,
        ),
    };

    Clip {
        id: target.id,
        name,
        start_beat,
        duration_beats,
        muted,
        content,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct ExprKindKey(ExpressionKind);

impl std::fmt::Display for ExprKindKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.0)
    }
}

fn patch_note_field<T: std::fmt::Display + PartialEq>(
    name: &str,
    current: &mut T,
    replacement: Option<T>,
    changes: &mut Vec<String>,
) {
    if let Some(value) = replacement
        && *current != value
    {
        changes.push(format!("{name}: {current} → {value}"));
        *current = value;
    }
}

/// Returns true when a high-frequency command provably changes nothing on `current`.
fn is_noop_command(current: &ProjectState, cmd: &Command) -> bool {
    match cmd {
        Command::SetTempo{tempo_map}=>current.global.tempo_map==*tempo_map,
        Command::SetTimeSignature{time_signatures}=>current.global.time_signatures==*time_signatures,
        Command::SetLoopRegion{loop_region}=>current.global.loop_region==*loop_region,
        Command::SetProjectEnd{project_end_beat}=>current.global.project_end_beat==*project_end_beat,
        Command::UpdateTrackMixer { track_id, mixer } => {
            current.tracks.iter().any(|t| t.id == *track_id && t.mixer == *mixer)
        }
        Command::UpdateMasterBus { volume_db, dsp_chain: None } => {
            volume_db.is_none_or(|v| v == current.master.volume_db)
        }
        Command::MoveResizeClip { track_id, clip_id, start_beat, duration_beats } => {
            current.tracks.iter().any(|t| {
                t.id == *track_id
                    && t.clips.iter().any(|c| {
                        c.id == *clip_id
                            && c.start_beat == *start_beat
                            && c.duration_beats == *duration_beats
                    })
            })
        }
        _ => false,
    }
}

/// Apply a step to a private planning copy; validation of cross-step invariants
/// runs on the entire transaction at the authoritative CQRS boundary.
pub fn stage_edit(
    state: &mut ProjectState,
    command: &mut Command,
) -> Result<humhum_schema::numeric::Normalization, StateError> {
    fn stage(
        state: &mut ProjectState,
        cmd: &mut Command,
        changes: &mut crate::numeric::Changes,
    ) -> Result<(), StateError> {
        if let Command::Batch { commands } = cmd {
            for child in commands {
                stage(state, child, changes)?;
            }
        } else {
            changes
                .command(state, cmd)
                .map_err(StateError::Validation)?;
            if !is_noop_command(state, cmd) {
                apply_prepared(state, cmd.clone(), &mut Vec::new())?;
            }
        }
        Ok(())
    }
    let mut changes = crate::numeric::Changes::default();
    stage(state, command, &mut changes)?;
    Ok(changes.0)
}

fn propagate(
    current: &ProjectState, working:&mut ProjectState, diffs:&mut Vec<StateDiffEvent>
) -> Result<(), StateError> {
    use humhum_music::structure::{clip, notes};
    for id in humhum_composition::order(working).map_err(StateError::Validation)? {
        let mut commands =
            humhum_composition::follow(working, id).map_err(StateError::Validation)?;
        for command in &mut commands {
            crate::numeric::Changes::default()
                .command(working, command)
                .map_err(StateError::Validation)?;
        }
        if commands.is_empty() {continue;}
        // A direct change to a followed value must never disappear on recomputation.
        if let (Ok((_,a)),Ok((_,b)))=(clip(current,id),clip(working,id)) {
            for command in &commands {
                if let Command::MoveResizeClip{start_beat,..}=command
                    && a.start_beat!=b.start_beat && *start_beat!=b.start_beat {
                    return Err(StateError::Validation(format!("Clip {id} follows a section. Rebind its offset or detach before moving.")));
                }
                if let Command::ReplaceNotes{notes:next,..}=command {
                    let old:HashMap<_,_>=notes(a).map_err(StateError::Validation)?.iter().map(|n|(n.id,n)).collect();
                    let incoming:HashMap<_,_>=next.iter().map(|n|(n.id,n)).collect();
                    for n in notes(b).map_err(StateError::Validation)? {
                        if let Some(original)=old.get(&n.id) && let Some(new)=incoming.get(&n.id)
                            && ((original.pitch!=n.pitch && n.pitch!=new.pitch)
                            || (original.velocity!=n.velocity && n.velocity!=new.velocity)
                            || (original.duration_beats!=n.duration_beats && n.duration_beats!=new.duration_beats)
                            || (original.start_beat!=n.start_beat && n.start_beat!=new.start_beat)) {
                            return Err(StateError::Validation(format!("Direct edit conflicts with a followed field on {}. Detach that link before overriding.",n.id)));
                        }
                    }
                }
            }
        }
        for command in commands {
            apply_prepared(working, command, diffs)?;
        }
    }
    Ok(())
}

fn apply_composition(
    state: &mut ProjectState, plan: humhum_composition::Plan, track: TrackId, clip: ClipId,
    diffs: &mut Vec<StateDiffEvent>,
) -> Result<(),StateError> {
    for cmd in plan.commands {apply_command_mut(state,cmd,diffs)?;}
    state.global.composition=Some(Box::new(plan.composition));
    diffs.push(StateDiffEvent { kind:"edit_composition".into(), summary:plan.summary, affected_track_id:Some(track), affected_clip_id:Some(clip) });
    Ok(())
}

fn apply_capture(
    state: &mut ProjectState,
    cmd: Command,
    diffs: &mut Vec<StateDiffEvent>,
) -> Result<(), StateError> {
    match cmd {
        Command::Batch { commands } => {
            for cmd in commands {
                apply_capture(state, cmd, diffs)?;
            }
        }
        Command::AddClip { .. }
        | Command::SetTimeSignature { .. }
        | Command::ImportMidiTempo { .. }
        | Command::SetAutomationLane { .. }
        | Command::AddRecordedTakes { .. }
        | Command::EditTimelineRange { .. }
        | Command::SetProjectEnd { .. } => apply_prepared(state, cmd, diffs)?,
        _ => apply_command_mut(state, cmd, diffs)?,
    }
    Ok(())
}

fn apply_command_mut(
    state: &mut ProjectState,
    mut cmd: Command,
    diffs: &mut Vec<StateDiffEvent>,
) -> Result<(), StateError> {
    let mut changes = crate::numeric::Changes::default();
    changes
        .command(state, &mut cmd)
        .map_err(StateError::Validation)?;
    if is_noop_command(state, &cmd) {
        return Ok(());
    }
    apply_prepared(state, cmd, diffs)
}

fn apply_prepared(
    state: &mut ProjectState,
    cmd: Command,
    diffs: &mut Vec<StateDiffEvent>,
) -> Result<(), StateError> {
    let may_detach_routed_instance = !state.audio_routes.is_empty() && matches!(&cmd,
        Command::SetTrackSource { .. } | Command::UpdateDspSlot { .. } | Command::RemoveDspSlot { .. } | Command::UpdateMasterBus { .. });
    let replace_notes = matches!(cmd, Command::ReplaceNotes { .. });
    match cmd {
        Command::StartComposition { model, intent } => {
            let composition=humhum_composition::start(state,model,intent).map_err(StateError::Validation)?;
            state.global.composition=Some(Box::new(composition));
            diffs.push(StateDiffEvent { kind:"start_composition".into(),summary:format!("{model:?} · {intent:?}"),affected_track_id:None,affected_clip_id:None });
        }
        Command::EditComposition(edit) => {
            let (track,clip)=(edit.track_id,edit.clip_id);
            let plan=humhum_composition::edit(state,*edit).map_err(StateError::Validation)?;
            apply_composition(state,plan,track,clip,diffs)?;
        }
        Command::RealizeProgram(output) => {
            let (track,clip)=(output.track_id,output.clip_id);
            let plan=humhum_composition::program(state,*output).map_err(StateError::Validation)?;
            apply_composition(state,plan,track,clip,diffs)?;
        }
        Command::AddRecordedTakes { group } => {
            let track = group.track_id;
            crate::takes::add(state, group)?;
            diffs.push(StateDiffEvent { kind: "record_takes".into(), summary: "Recorded take lanes".into(), affected_track_id: Some(track), affected_clip_id: None });
        }
        Command::EditTakeComp { operation_id, edit } => {
            let track = crate::takes::edit(state, operation_id, edit)?;
            diffs.push(StateDiffEvent { kind: "edit_take_comp".into(), summary: "Edited take selection".into(), affected_track_id: Some(track), affected_clip_id: None });
        }
        Command::EditAudioEvent(edit) => {
            let (track_id, clip_id) = (edit.track_id, edit.clip_id);
            crate::audio_edit::change_event(state, edit)?;
            diffs.push(StateDiffEvent { kind: "edit_audio_event".into(), summary: "Edited audio event".into(),
                affected_track_id: Some(track_id), affected_clip_id: Some(clip_id) });
        }
        Command::CrossfadeEvents(args) => {
            let track = args.track_id;
            crate::audio_edit::crossfade(state, args)?;
            diffs.push(StateDiffEvent { kind: "crossfade_events".into(), summary: "Crossfaded overlapping audio events".into(),
                affected_track_id: Some(track), affected_clip_id: None });
        }
        Command::InsertBars(edit) => {
            let summary = crate::timeline::insert_bars(state, edit)?;
            diffs.push(StateDiffEvent { kind: "insert_bars".into(), summary,
                affected_track_id: None, affected_clip_id: None });
        }
        Command::EditTimelineRange { operation_id, edit } => {
            crate::audio_edit::edit_range(state, operation_id, edit)?;
            diffs.push(StateDiffEvent { kind: "edit_timeline_range".into(), summary: "Edited timeline range".into(),
                affected_track_id: None, affected_clip_id: None });
        }
        Command::RelinkAudioMedia(args) => {
            crate::audio_edit::relink(state, args)?;
            diffs.push(StateDiffEvent { kind: "relink_audio_media".into(), summary: "Relinked audio source".into(),
                affected_track_id: None, affected_clip_id: None });
        }
        Command::SubmitVocalScore(input) => {
            use humhum_schema::vocal::VocalDestination;
            let destination = input.destination.clone();
            let (track_id, clip_id) = destination.ids();
            let symbolic = crate::vocal::build_score(input, clip_id)?;
            let new_clip = match destination {
                VocalDestination::NewTrack {
                    track_name, voice, clip_name, start_beat, duration_beats, ..
                } => {
                    apply_command_mut(state, Command::AddTrack {
                        track_id, name: track_name, color: None, kind: humhum_schema::TrackKind::Instrument,
                        source: SoundSource::Vocal(voice), profile_id: None,
                    }, diffs)?;
                    Some((clip_name, start_beat, duration_beats))
                }
                VocalDestination::NewClip { clip_name, start_beat, duration_beats, .. } => {
                    Some((clip_name, start_beat, duration_beats))
                }
                VocalDestination::ReplaceClip { .. } => None,
            };
            let track = find_track_mut(state, track_id)?;
            if !matches!(track.source, SoundSource::Vocal(_)) {
                return Err(StateError::Validation("vocal score requires a singer track".into()));
            }
            let content = ClipContent::Symbolic(symbolic);
            if let Some((name, start_beat, duration_beats)) = new_clip {
                apply_command_mut(state, Command::AddClip { track_id, clip: Clip {
                    id: clip_id, name, start_beat, duration_beats, muted: false, content,
                } }, diffs)?;
            } else {
                let clip = find_clip_mut(track, track_id, clip_id)?;
                clip.content = content;
            }
            diffs.push(StateDiffEvent {
                kind: "submit_vocal_score".into(), summary: "Submitted vocal score".into(),
                affected_track_id: Some(track_id), affected_clip_id: Some(clip_id),
            });
        }
        Command::ApplyVocalEdits(input) => {
            let track = find_track_mut(state, input.track_id)?;
            if !matches!(track.source, SoundSource::Vocal(_)) {
                return Err(StateError::Validation("vocal edits require a singer track".into()));
            }
            let clip = find_clip_mut(track, input.track_id, input.clip_id)?;
            let ClipContent::Symbolic(symbolic) = &mut clip.content else {
                return Err(StateError::Validation("vocal edits require a symbolic clip".into()));
            };
            crate::vocal::apply_edits(symbolic.vocal.get_or_insert_default(), input.edits);
            diffs.push(StateDiffEvent {
                kind: "apply_vocal_edits".into(), summary: "Edited vocal performance".into(),
                affected_track_id: Some(input.track_id), affected_clip_id: Some(input.clip_id),
            });
        }
        Command::SetProjectMeta { name } => {
            state.name = name.clone();
            diffs.push(StateDiffEvent {
                kind: "set_project_meta".into(),
                summary: format!("Renamed project to '{name}'"),
                affected_track_id: None,
                affected_clip_id: None,
            });
        }
        Command::ImportMidiTempo { events } => {
            let first = events.first().ok_or_else(|| StateError::Validation("empty MIDI conductor map".into()))?;
            let mut tempo_map = Vec::with_capacity(events.len() + 1);
            if first.beat > 0. {
                tempo_map.push(humhum_schema::TempoPoint { beat: 0., bpm: 120. });
            }
            tempo_map.extend(events.iter().map(|event| humhum_schema::TempoPoint {
                beat: event.beat, bpm: 60_000_000. / f64::from(event.micros_per_quarter),
            }));
            diffs.push(StateDiffEvent {
                kind: "import_midi_tempo".into(),
                summary: format!("Imported {} MIDI tempo events (first: {} µs/quarter at beat {})",
                    events.len(), first.micros_per_quarter, first.beat),
                affected_track_id: None, affected_clip_id: None,
            });
            state.global.tempo_map = tempo_map;
            state.global.imported_midi_tempo = events;
        }
        Command::SetTempo { tempo_map } => {
            let previous = state.global.tempo_map.first().map_or(120., |point| point.bpm);
            let first_bpm = tempo_map.first().map_or(120.0, |t| t.bpm);
            state.global.tempo_map = tempo_map;
            diffs.push(StateDiffEvent {
                kind: "set_tempo".into(),
                summary: format!("Updated tempo map (first point {previous} → {first_bpm} BPM)"),
                affected_track_id: None,
                affected_clip_id: None,
            });
        }
        Command::SetTimeSignature { time_signatures } => {
            state.global.time_signatures = time_signatures;
            diffs.push(StateDiffEvent {
                kind: "set_time_signature".into(),
                summary: "Updated time signature".into(),
                affected_track_id: None,
                affected_clip_id: None,
            });
        }
        Command::SetKeySignature { key_signature } => {
            state.global.key_signature = key_signature;
            diffs.push(StateDiffEvent {
                kind: "set_key_signature".into(),
                summary: "Updated key signature".into(),
                affected_track_id: None,
                affected_clip_id: None,
            });
        }
        Command::SetLoopRegion { loop_region } => {
            state.global.loop_region = loop_region;
            diffs.push(StateDiffEvent {
                kind: "set_loop_region".into(),
                summary: "Updated loop region".into(),
                affected_track_id: None,
                affected_clip_id: None,
            });
        }
        Command::SetProjectEnd { project_end_beat } => {
            state.global.project_end_beat = project_end_beat;
            diffs.push(StateDiffEvent {
                kind: "set_project_end".into(),
                summary: match project_end_beat {
                    Some(end) => format!("Updated project end to beat {end}"),
                    None => "Reset project end to auto".into(),
                },
                affected_track_id: None,
                affected_clip_id: None,
            });
        }
        Command::UpsertSection { section } => {
            let name = section.name.clone();
            if let Some(existing) = state
                .global
                .sections
                .iter_mut()
                .find(|s| s.id == section.id)
            {
                *existing = section;
            } else {
                state.global.sections.push(section);
                state
                    .global
                    .sections
                    .sort_by(|a, b| a.start_beat.total_cmp(&b.start_beat));
            }
            diffs.push(StateDiffEvent {
                kind: "upsert_section".into(),
                summary: format!("Updated section '{name}'"),
                affected_track_id: None,
                affected_clip_id: None,
            });
        }
        Command::DeleteSection { section_id } => {
            let before = state.global.sections.len();
            state.global.sections.retain(|s| s.id != section_id);
            if state.global.sections.len() == before {
                return Err(StateError::SectionNotFound(section_id));
            }
            diffs.push(StateDiffEvent {
                kind: "delete_section".into(),
                summary: format!("Deleted section {section_id}"),
                affected_track_id: None,
                affected_clip_id: None,
            });
        }
        Command::UpsertChord { chord } => {
            let label = chord.label.clone();
            if let Some(existing) = state
                .global
                .chord_track
                .iter_mut()
                .find(|c| c.id == chord.id)
            {
                *existing = chord;
            } else {
                state.global.chord_track.push(chord);
                state
                    .global
                    .chord_track
                    .sort_by(|a, b| a.start_beat.total_cmp(&b.start_beat));
            }
            diffs.push(StateDiffEvent {
                kind: "upsert_chord".into(),
                summary: format!("Updated chord '{label}'"),
                affected_track_id: None,
                affected_clip_id: None,
            });
        }
        Command::DeleteChord { chord_id } => {
            let before = state.global.chord_track.len();
            state.global.chord_track.retain(|c| c.id != chord_id);
            if state.global.chord_track.len() == before {
                return Err(StateError::ChordNotFound(chord_id));
            }
            diffs.push(StateDiffEvent {
                kind: "delete_chord".into(),
                summary: format!("Deleted chord {chord_id}"),
                affected_track_id: None,
                affected_clip_id: None,
            });
        }
        Command::AddTrack {
            track_id,
            name,
            color,
            kind,
            source,
            profile_id,
        } => {
            if state.tracks.iter().any(|t| t.id == track_id) {
                return Err(StateError::Validation(format!(
                    "track {track_id} already exists"
                )));
            }
            let manual = color.map(crate::track_colors::manual).transpose()?;
            let mut track = humhum_schema::Track {
                id: track_id,
                input: None,
                name: name.clone(),
                color: String::new(),
                color_mode: Some(if manual.is_some() {
                    humhum_schema::TrackColorMode::Manual
                } else {
                    humhum_schema::TrackColorMode::Instrument
                }),
                kind,
                source,
                profile_id,
                mixer: Default::default(),
                sends: Vec::new(),
                dsp_chain: Vec::new(),
                clips: Vec::new(),
            };
            track.color = manual.unwrap_or_else(|| crate::track_colors::auto(&state.tracks, &track));
            state.tracks.push(track);
            diffs.push(StateDiffEvent {
                kind: "add_track".into(),
                summary: format!("Added track '{name}'"),
                affected_track_id: Some(track_id),
                affected_clip_id: None,
            });
        }
        Command::UpdateTrackMeta {
            track_id,
            name,
            color,
        } => {
            let track = find_track_mut(state, track_id)?;
            if let Some(n) = name {
                track.name = n;
            }
            if let Some(c) = color {
                track.color = crate::track_colors::manual(c)?;
                track.color_mode = Some(humhum_schema::TrackColorMode::Manual);
            }
            diffs.push(StateDiffEvent {
                kind: "update_track_meta".into(),
                summary: format!("Updated track '{}'", track.name),
                affected_track_id: Some(track_id),
                affected_clip_id: None,
            });
            crate::track_colors::refresh(&mut state.tracks, track_id);
        }
        Command::DuplicateTracks { operation_id, edit } => crate::duplicate::apply(state, operation_id, edit, diffs)?,
        Command::AssignTrackColors { track_ids, by_order, preserve_manual } => {
            crate::track_colors::assign(&mut state.tracks, &track_ids, by_order, preserve_manual, diffs)?;
        }
        Command::UpdateTrackMixer { track_id, mixer } => {
            let track = find_track_mut(state, track_id)?;
            track.mixer = mixer;
            diffs.push(StateDiffEvent {
                kind: "update_track_mixer".into(),
                summary: format!("Updated mixer on '{}'", track.name),
                affected_track_id: Some(track_id),
                affected_clip_id: None,
            });
        }
        Command::UpdateMasterBus {
            volume_db,
            dsp_chain,
        } => {
            if let Some(v) = volume_db {
                state.master.volume_db = v;
            }
            if let Some(chain) = dsp_chain {
                state.master.dsp_chain = chain;
            }
            diffs.push(StateDiffEvent {
                kind: "update_master_bus".into(),
                summary: "Updated master bus".into(),
                affected_track_id: None,
                affected_clip_id: None,
            });
        }
        Command::SetTrackSource { track_id, source } => {
            let track = find_track_mut(state, track_id)?;
            track.source = source;
            diffs.push(StateDiffEvent {
                kind: "set_track_source".into(),
                summary: format!("Changed sound source on '{}'", track.name),
                affected_track_id: Some(track_id),
                affected_clip_id: None,
            });
            crate::track_colors::refresh(&mut state.tracks, track_id);
        }
        Command::EditAudioRoute(args) => {
            let key = args.route.key();
            state.audio_routes.retain(|r| r.key() != key);
            if args.enabled { state.audio_routes.push(args.route); }
            diffs.push(StateDiffEvent { kind: "edit_audio_route".into(), summary: format!("Updated route {key}"),
                affected_track_id: None, affected_clip_id: None });
        }
        Command::SetTrackInput(args) => {
            let track = find_track_mut(state, args.track_id)?;
            track.input = args.input;
            diffs.push(StateDiffEvent {
                kind: "set_track_input".into(),
                summary: format!("Changed input on '{}'", track.name),
                affected_track_id: Some(track.id),
                affected_clip_id: None,
            });
        }
        Command::SetTrackProfile {
            track_id,
            profile_id,
        } => {
            let track = find_track_mut(state, track_id)?;
            track.profile_id = profile_id;
            diffs.push(StateDiffEvent {
                kind: "set_track_profile".into(),
                summary: format!("Updated profile on '{}'", track.name),
                affected_track_id: Some(track_id),
                affected_clip_id: None,
            });
        }
        Command::SetTrackSends { track_id, sends } => {
            let bus_targets: HashSet<_> = sends.iter().map(|send| send.target_bus).collect();
            state.automation.retain(|lane| lane.track_id != Some(track_id) ||
                !matches!(lane.target, humhum_schema::automation::AutomationTarget::ReverbSend { bus_id } if !bus_targets.contains(&bus_id)));
            let track = find_track_mut(state, track_id)?;
            track.sends = sends;
            diffs.push(StateDiffEvent {
                kind: "set_track_sends".into(),
                summary: format!("Updated sends on '{}'", track.name),
                affected_track_id: Some(track_id),
                affected_clip_id: None,
            });
        }
        Command::DeleteTrack { track_id } => {
            let in_use = state.tracks.iter().any(|t| {
                t.id != track_id
                    && (matches!(t.mixer.output_target, humhum_schema::OutputTarget::Bus { bus_id } if bus_id == track_id)
                        || t.sends.iter().any(|s| s.target_bus == track_id))
            });
            if in_use {
                return Err(StateError::TrackInUse(track_id));
            }
            let removed = state.tracks.iter().find(|track| track.id == track_id).ok_or(StateError::TrackNotFound(track_id))?;
            let mut instances = HashSet::new();
            if let humhum_schema::SoundSource::ExternalVst3(cfg) = &removed.source { instances.insert(cfg.instance_id); }
            for slot in &removed.dsp_chain {
                if let humhum_schema::DspKind::ExternalVst3(cfg) = &slot.kind { instances.insert(cfg.instance_id); }
            }
            use humhum_schema::routing::AudioRoute;
            state.audio_routes.retain(|route| match route {
                AudioRoute::PluginOutput { instance_id, target_bus, .. } => *target_bus != track_id && !instances.contains(instance_id),
                AudioRoute::Sidechain { instance_id, source_track, .. } => *source_track != track_id && !instances.contains(instance_id),
                AudioRoute::Cue { source_track, .. } => *source_track != track_id,
            });
            let before = state.tracks.len();
            let mut removed_name = String::new();
            state.tracks.retain(|t| {
                if t.id == track_id {
                    removed_name = t.name.clone();
                    false
                } else {
                    true
                }
            });
            if state.tracks.len() == before {
                return Err(StateError::TrackNotFound(track_id));
            }
            state.constraints.retain(|c| match c {
                humhum_schema::CrossTrackConstraint::BassFollowChordRoot { track_id: id, .. } => {
                    *id != track_id
                }
                humhum_schema::CrossTrackConstraint::RegisterAvoidance {
                    target_track_id,
                    reference_track_id,
                    ..
                } => *target_track_id != track_id && *reference_track_id != track_id,
            });
            state.take_groups.retain(|group| group.track_id != track_id);
            state.frozen_outputs.retain(|port| port.track_id != track_id);
            state.automation.retain(|lane| lane.track_id != Some(track_id));
            diffs.push(StateDiffEvent {
                kind: "delete_track".into(),
                summary: format!("Deleted track '{removed_name}'"),
                affected_track_id: Some(track_id),
                affected_clip_id: None,
            });
        }
        Command::InsertDspSlot {
            track_id,
            index,
            slot,
        } => {
            let track = find_track_mut(state, track_id)?;
            let idx = index.unwrap_or(track.dsp_chain.len()).min(track.dsp_chain.len());
            track.dsp_chain.insert(idx, slot);
            diffs.push(StateDiffEvent {
                kind: "insert_dsp_slot".into(),
                summary: format!("Inserted DSP slot on '{}'", track.name),
                affected_track_id: Some(track_id),
                affected_clip_id: None,
            });
        }
        Command::UpdateDspSlot { track_id, slot } => {
            let track = find_track_mut(state, track_id)?;
            let target = track
                .dsp_chain
                .iter_mut()
                .find(|s| s.id == slot.id)
                .ok_or(StateError::DspNodeNotFound {
                    track_id,
                    node_id: slot.id,
                })?;
            *target = slot;
            diffs.push(StateDiffEvent {
                kind: "update_dsp_slot".into(),
                summary: format!("Updated DSP parameters on '{}'", track.name),
                affected_track_id: Some(track_id),
                affected_clip_id: None,
            });
        }
        Command::RemoveDspSlot { track_id, node_id } => {
            let track = find_track_mut(state, track_id)?;
            let before = track.dsp_chain.len();
            track.dsp_chain.retain(|s| s.id != node_id);
            if track.dsp_chain.len() == before {
                return Err(StateError::DspNodeNotFound { track_id, node_id });
            }
            diffs.push(StateDiffEvent {
                kind: "remove_dsp_slot".into(),
                summary: format!("Removed DSP slot on '{}'", track.name),
                affected_track_id: Some(track_id),
                affected_clip_id: None,
            });
        }
        Command::ReorderDspChain {
            track_id,
            ordered_node_ids,
        } => {
            let track = find_track_mut(state, track_id)?;
            let expected: HashSet<_> = track.dsp_chain.iter().map(|s| s.id).collect();
            let provided: HashSet<_> = ordered_node_ids.iter().copied().collect();
            if expected != provided || ordered_node_ids.len() != track.dsp_chain.len() {
                return Err(StateError::Validation(
                    "ordered_node_ids must match existing DSP chain".into(),
                ));
            }
            let mut reordered = Vec::with_capacity(track.dsp_chain.len());
            for id in ordered_node_ids {
                if let Some(pos) = track.dsp_chain.iter().position(|s| s.id == id) {
                    reordered.push(track.dsp_chain.remove(pos));
                }
            }
            track.dsp_chain = reordered;
            diffs.push(StateDiffEvent {
                kind: "reorder_dsp_chain".into(),
                summary: format!("Reordered DSP chain on '{}'", track.name),
                affected_track_id: Some(track_id),
                affected_clip_id: None,
            });
        }
        Command::AddClip { track_id, clip } => {
            let track = find_track_mut(state, track_id)?;
            let clip_id = clip.id;
            let clip_name = clip.name.clone();
            track.clips.push(clip);
            diffs.push(StateDiffEvent {
                kind: "add_clip".into(),
                summary: format!("Added clip '{clip_name}' to '{}'", track.name),
                affected_track_id: Some(track_id),
                affected_clip_id: Some(clip_id),
            });
        }
        Command::MoveResizeClip {
            track_id,
            clip_id,
            start_beat,
            duration_beats,
        } => {
            let track = find_track_mut(state, track_id)?;
            let track_name = track.name.clone();
            let clip = find_clip_mut(track, track_id, clip_id)?;
            let moved=clip.start_beat!=start_beat;
            clip.start_beat = start_beat;
            clip.duration_beats = duration_beats;
            diffs.push(StateDiffEvent {
                kind: "move_resize_clip".into(),
                summary: format!("Moved/resized clip '{}' on '{track_name}'", clip.name),
                affected_track_id: Some(track_id),
                affected_clip_id: Some(clip_id),
            });
            if moved {crate::takes::detach(&mut state.take_groups,track_id,clip_id);}
        }
        Command::TransferClip { track_id, clip_id, target_track_id, start_beat } => {
            let source = find_track_mut(state, track_id)?;
            let from = source.clips.iter().position(|clip| clip.id == clip_id)
                .ok_or(StateError::ClipNotFound { track_id, clip_id })?;
            let mut clip = source.clips.remove(from);
            let target = find_track_mut(state, target_track_id)?;
            let expected_kind = match clip.content {
                ClipContent::Symbolic(_) => humhum_schema::TrackKind::Instrument,
                ClipContent::Audio(_) => humhum_schema::TrackKind::Audio,
            };
            if target.kind != expected_kind {
                return Err(StateError::Validation("clip kind is incompatible with destination track".into()));
            }
            clip.start_beat = start_beat;
            let summary = format!("Moved clip '{}' to '{}'", clip.name, target.name);
            target.clips.push(clip);
            crate::takes::detach(&mut state.take_groups,track_id,clip_id);
            diffs.push(StateDiffEvent {
                kind: "transfer_clip".into(), summary,
                affected_track_id: Some(target_track_id), affected_clip_id: Some(clip_id),
            });
        }
        Command::RenameClip { track_id, clip_id, name } => {
            let name = name.trim();
            if name.is_empty() {
                return Err(StateError::Validation("clip name cannot be empty".into()));
            }
            let track = find_track_mut(state, track_id)?;
            let clip = find_clip_mut(track, track_id, clip_id)?;
            let summary = format!("Renamed clip '{}' to '{name}'", clip.name);
            clip.name = name.into();
            diffs.push(StateDiffEvent {
                kind: "rename_clip".into(), summary,
                affected_track_id: Some(track_id), affected_clip_id: Some(clip_id),
            });
        }
        Command::SetClipMuted { track_id, clip_id, muted } => {
            let track = find_track_mut(state, track_id)?;
            let clip = find_clip_mut(track, track_id, clip_id)?;
            clip.muted = muted;
            diffs.push(StateDiffEvent {
                kind: "set_clip_muted".into(),
                summary: format!("{} clip '{}'", if muted { "Muted" } else { "Unmuted" }, clip.name),
                affected_track_id: Some(track_id), affected_clip_id: Some(clip_id),
            });
        }
        Command::SplitClip { track_id, clip_id, split_beat, right_clip_id } => {
            let tempo = state.global.tempo_map.clone();
            let track = find_track_mut(state, track_id)?;
            let index = track.clips.iter().position(|clip| clip.id == clip_id)
                .ok_or(StateError::ClipNotFound { track_id, clip_id })?;
            let original = &mut track.clips[index];
            let right = crate::clip_edit::split_clip(original, split_beat, right_clip_id, &tempo)?;
            let summary = format!("Split clip '{}' at beat {split_beat}", original.name);
            track.clips.insert(index + 1, right);
            crate::takes::register_child(&mut state.take_groups,track_id,clip_id,right_clip_id);
            diffs.push(StateDiffEvent {
                kind: "split_clip".into(), summary,
                affected_track_id: Some(track_id), affected_clip_id: Some(clip_id),
            });
        }
        Command::DeleteClip { track_id, clip_id } => {
            let track = find_track_mut(state, track_id)?;
            let before = track.clips.len();
            track.clips.retain(|c| c.id != clip_id);
            if track.clips.len() == before {
                return Err(StateError::ClipNotFound { track_id, clip_id });
            }
            diffs.push(StateDiffEvent {
                kind: "delete_clip".into(),
                summary: format!("Deleted clip on '{}'", track.name),
                affected_track_id: Some(track_id),
                affected_clip_id: Some(clip_id),
            });
            crate::takes::detach(&mut state.take_groups,track_id,clip_id);
        }
        Command::InsertNotes { track_id, clip_id, notes } | Command::ReplaceNotes { track_id, clip_id, notes } => {
            let track = find_track_mut(state, track_id)?;
            let clip = find_clip_mut(track, track_id, clip_id)?;
            let ClipContent::Symbolic(symbolic) = &mut clip.content else {
                return Err(StateError::Validation("MIDI notes require a symbolic clip".into()));
            };
            if replace_notes {
                if let Some(score) = &symbolic.vocal {
                    let retained: HashSet<_> = notes.iter().map(|n| n.id).collect();
                    let lost = score.syllables.iter().filter(|s| {
                        s.note_ids.iter().any(|id| !retained.contains(id))
                    }).count();
                    let lost_vibrato = score.vibrato.keys().filter(|id| !retained.contains(id)).count();
                    if lost > 0 || lost_vibrato > 0 {
                        return Err(StateError::Validation(format!(
                            "replace_notes on clip {clip_id} would break {lost} syllable bindings and {lost_vibrato} vibratos. Preserve IDs, delete explicitly or submit a complete vocal score."
                        )));
                    }
                }
                symbolic.notes.clear();
            }
            let mut used: HashSet<_> = symbolic.notes.iter().map(|note| note.id).collect();
            for note in &notes {
                if !used.insert(note.id) {
                    return Err(StateError::Validation(format!("note ID {} already exists", note.id)));
                }
            }
            let count = notes.len();
            symbolic.notes.extend(notes);
            symbolic.notes.sort_by(|a, b| a.start_beat.total_cmp(&b.start_beat).then_with(|| a.pitch.cmp(&b.pitch)));
            let action = if replace_notes { "replace_notes" } else { "write_notes" };
            diffs.push(StateDiffEvent { kind: action.into(), summary: format!("{action}: {count} notes"),
                affected_track_id: Some(track_id), affected_clip_id: Some(clip_id) });
        }
        Command::UpsertNotes {
            track_id,
            clip_id,
            notes,
        } => {
            let track = find_track_mut(state, track_id)?;
            let track_name = track.name.clone();
            let clip = find_clip_mut(track, track_id, clip_id)?;
            let count = notes.len();
            match &mut clip.content {
                ClipContent::Symbolic(sym) => {
                    for note in notes {
                        if let Some(existing) = sym.notes.iter_mut().find(|n| n.id == note.id) {
                            *existing = note;
                        } else {
                            sym.notes.push(note);
                        }
                    }
                    sym.notes.sort_by(|a, b| {
                        a.start_beat
                            .total_cmp(&b.start_beat)
                            .then_with(|| a.pitch.cmp(&b.pitch))
                    });
                }
                ClipContent::Audio(_) => {
                    return Err(StateError::Validation(
                        "cannot upsert MIDI notes into an Audio clip".into(),
                    ));
                }
            }
            diffs.push(StateDiffEvent {
                kind: "upsert_notes".into(),
                summary: format!("Upserted {count} notes in '{}' on '{track_name}'", clip.name),
                affected_track_id: Some(track_id),
                affected_clip_id: Some(clip_id),
            });
        }
        Command::SetAudioWarp {track_id,clip_id,warp,duration_beats} => {
            let clip=find_clip_mut(find_track_mut(state,track_id)?,track_id,clip_id)?;
            let ClipContent::Audio(audio)=&mut clip.content else {return Err(StateError::Validation("warp requires an audio clip".into()));};
            audio.warp=warp;
            if let Some(duration)=duration_beats {clip.duration_beats=duration;}
            diffs.push(StateDiffEvent {kind:"set_audio_warp".into(),summary:format!("Updated audio warp on '{}'",clip.name),affected_track_id:Some(track_id),affected_clip_id:Some(clip_id)});
        }
        Command::SetDrumRecipe { track_id, clip_id, recipe } => {
            let clip = find_clip_mut(find_track_mut(state, track_id)?, track_id, clip_id)?;
            let ClipContent::Symbolic(content) = &mut clip.content else {
                return Err(StateError::Validation("drummer requires a symbolic clip".into()));
            };
            content.drummer = Some(recipe);
            diffs.push(StateDiffEvent { kind:"set_drum_recipe".into(), summary:format!("Updated drummer on '{}'",clip.name),
                affected_track_id:Some(track_id), affected_clip_id:Some(clip_id) });
        }
        Command::PatchNotes { track_id, clip_id, patches } => {
            let track = find_track_mut(state, track_id)?;
            let clip = find_clip_mut(track, track_id, clip_id)?;
            let ClipContent::Symbolic(symbolic) = &mut clip.content else {
                return Err(StateError::Validation("cannot patch notes in an audio clip".into()));
            };
            if patches.is_empty() {
                return Err(StateError::Validation("at least one note patch is required".into()));
            }
            let mut seen = HashSet::new();
            let initial = diffs.len();
            let mut by_id: HashMap<_, _> = symbolic.notes.iter_mut().map(|n| (n.id, n)).collect();
            for patch in patches {
                if !seen.insert(patch.note_id) {
                    return Err(StateError::Validation(format!("duplicate note patch for {}", patch.note_id)));
                }
                let note = by_id.remove(&patch.note_id)
                    .ok_or_else(|| StateError::Validation(format!("note {} not found in clip {clip_id}", patch.note_id)))?;
                let mut changes = Vec::new();
                patch_note_field("channel", &mut note.channel, patch.channel, &mut changes);
                patch_note_field("pitch", &mut note.pitch, patch.pitch, &mut changes);
                patch_note_field("start_beat", &mut note.start_beat, patch.start_beat, &mut changes);
                patch_note_field("duration_beats", &mut note.duration_beats, patch.duration_beats, &mut changes);
                patch_note_field("velocity", &mut note.velocity, patch.velocity, &mut changes);
                if changes.is_empty() {
                    if patch.pitch.is_some() || patch.channel.is_some() || patch.start_beat.is_some() || patch.duration_beats.is_some() || patch.velocity.is_some(){continue;}
                    return Err(StateError::Validation(format!("no fields supplied for note {}", patch.note_id)));
                }
                diffs.push(StateDiffEvent {
                    kind: "patch_notes".into(),
                    summary: format!("Note {}: {}", note.id, changes.join(", ")),
                    affected_track_id: Some(track_id),
                    affected_clip_id: Some(clip_id),
                });
            }
            if diffs.len() != initial {
                symbolic.notes.sort_by(|a, b| {
                    a.start_beat
                        .total_cmp(&b.start_beat)
                        .then_with(|| a.pitch.cmp(&b.pitch))
                });
            }
        }
        Command::DeleteNotes {
            track_id,
            clip_id,
            note_ids,
        } => {
            let track = find_track_mut(state, track_id)?;
            let track_name = track.name.clone();
            let clip = find_clip_mut(track, track_id, clip_id)?;
            let delete_set: HashSet<_> = note_ids.into_iter().collect();
            let removed = match &mut clip.content {
                ClipContent::Symbolic(sym) => {
                    let before = sym.notes.len();
                    sym.notes.retain(|n| !delete_set.contains(&n.id));
                    if let Some(score) = &mut sym.vocal {
                        crate::vocal::retain_notes(score, &sym.notes.iter().map(|n| n.id).collect());
                    }
                    before - sym.notes.len()
                }
                ClipContent::Audio(_) => {
                    return Err(StateError::Validation(
                        "cannot delete MIDI notes from an Audio clip".into(),
                    ));
                }
            };
            diffs.push(StateDiffEvent {
                kind: "delete_notes".into(),
                summary: format!("Deleted {removed} notes in '{}' on '{track_name}'", clip.name),
                affected_track_id: Some(track_id),
                affected_clip_id: Some(clip_id),
            });
        }
        Command::EditMidiEvents(edit) => {
            use humhum_schema::edits::MidiEventEdit;
            let track = find_track_mut(state, edit.track_id)?;
            let clip = find_clip_mut(track, edit.track_id, edit.clip_id)?;
            let ClipContent::Symbolic(sym) = &mut clip.content else {
                return Err(StateError::Validation("MIDI events require a symbolic clip".into()));
            };
            match edit.edit {
                MidiEventEdit::ReplaceCc { channel, cc, range, points } => {
                    use humhum_schema::project::{MidiChannelEvent, MidiChannelMessage};
                    let inside = |beat: f64| range.is_none_or(|r| (r.start_beat..r.end_beat).contains(&beat));
                    if !(1..=16).contains(&channel) || cc > 127
                        || range.is_some_and(|r| !r.start_beat.is_finite() || !r.end_beat.is_finite()
                            || r.start_beat < 0. || r.start_beat >= r.end_beat)
                        || points.iter().any(|&(beat, value)| !beat.is_finite() || beat < 0. || !inside(beat) || value > 127)
                    {
                        return Err(StateError::Validation("invalid CC channel, controller, range or [beat,value] point".into()));
                    }
                    sym.midi_events.retain(|event| event.channel != channel || !inside(event.beat)
                        || !matches!(event.message, MidiChannelMessage::ControlChange { cc: key, .. } if key == cc));
                    sym.midi_events.extend(points.into_iter().map(|(beat, value)| MidiChannelEvent {
                        channel, beat, message: MidiChannelMessage::ControlChange { cc, value },
                    }));
                }
                MidiEventEdit::ReplaceAll { events } => sym.midi_events = events,
                MidiEventEdit::ReplaceRange { range, events } => {
                    let inside = |beat| range.start_beat <= beat && beat < range.end_beat;
                    if !range.start_beat.is_finite() || !range.end_beat.is_finite() || range.start_beat < 0.
                        || range.start_beat >= range.end_beat || events.iter().any(|event| !inside(event.beat)) {
                        return Err(StateError::Validation("MIDI events must fall within the clip-relative half-open range".into()));
                    }
                    sym.midi_events.retain(|event| !inside(event.beat));
                    sym.midi_events.extend(events);
                }
            }
            sym.midi_events.sort_by(|a,b| a.beat.total_cmp(&b.beat));
            diffs.push(StateDiffEvent {
                kind: "edit_midi_events".into(), summary: format!("Edited channel events in {}", clip.name),
                affected_track_id: Some(edit.track_id), affected_clip_id: Some(edit.clip_id),
            });
        }
        Command::SetExpressionLane {
            track_id,
            clip_id,
            lane,
        } => {
            let track = find_track_mut(state, track_id)?;
            let track_name = track.name.clone();
            let clip = find_clip_mut(track, track_id, clip_id)?;
            let kind = lane.kind;
            match &mut clip.content {
                ClipContent::Symbolic(sym) => {
                    let mut normalized = lane;
                    normalized
                        .points
                        .sort_by(|a, b| a.beat.total_cmp(&b.beat));
                    if let Some(existing) =
                        sym.expression_lanes.iter_mut().find(|l| l.kind == kind)
                    {
                        *existing = normalized;
                    } else {
                        sym.expression_lanes.push(normalized);
                    }
                }
                ClipContent::Audio(_) => {
                    return Err(StateError::Validation(
                        "cannot set expression lane on an Audio clip".into(),
                    ));
                }
            }
            diffs.push(StateDiffEvent {
                kind: "set_expression_lane".into(),
                summary: format!("Updated expression lane on '{track_name}'"),
                affected_track_id: Some(track_id),
                affected_clip_id: Some(clip_id),
            });
        }
        Command::UpsertConstraint { constraint } => {
            let id = constraint.id();
            if let Some(existing) = state.constraints.iter_mut().find(|c| c.id() == id) {
                *existing = constraint;
            } else {
                state.constraints.push(constraint);
            }
            diffs.push(StateDiffEvent {
                kind: "upsert_constraint".into(),
                summary: format!("Updated cross-track constraint {id}"),
                affected_track_id: None,
                affected_clip_id: None,
            });
        }
        Command::SetFrozenOutputs { track_id, outputs } => {
            find_track_mut(state, track_id)?;
            if outputs.iter().any(|p| p.track_id != track_id) { return Err(StateError::Validation("freeze output belongs to another track".into())); }
            state.frozen_outputs.retain(|p| p.track_id != track_id);
            state.frozen_outputs.extend(outputs);
            diffs.push(StateDiffEvent { kind:"set_frozen_outputs".into(), summary:"Updated frozen track outputs".into(),
                affected_track_id:Some(track_id), affected_clip_id:None });
        }
        Command::SetAutomationLane { mut lane } => {
            if let Some(track_id) = lane.track_id { find_track_mut(state, track_id)?; }
            lane.points.sort_by(|a, b| a.beat.total_cmp(&b.beat));
            let track_id = lane.track_id;
            let target = lane.target;
            state.automation.retain(|current| current.track_id != track_id || current.target != target);
            if !lane.points.is_empty() {
                state.automation.push(lane);
            }
            diffs.push(StateDiffEvent {
                kind: "set_automation_lane".into(),
                summary: format!("Updated {target:?} automation"),
                affected_track_id: track_id, affected_clip_id: None,
            });
        }
        Command::DeleteConstraint { constraint_id } => {
            let before = state.constraints.len();
            state.constraints.retain(|c| c.id() != constraint_id);
            if state.constraints.len() == before {
                return Err(StateError::ConstraintNotFound(constraint_id));
            }
            diffs.push(StateDiffEvent {
                kind: "delete_constraint".into(),
                summary: format!("Deleted constraint {constraint_id}"),
                affected_track_id: None,
                affected_clip_id: None,
            });
        }
        Command::UpdateVst3StateBlob {
            instance_id,
            state_blob,
            reported_latency_samples,
        } => {
            if !humhum_schema::is_valid_blob_hash(&state_blob) {
                return Err(StateError::Validation(format!(
                    "invalid state_blob SHA-256 reference '{state_blob}'"
                )));
            }
            let mut found_track_id: Option<TrackId> = None;
            let mut plugin_name = String::new();
            let mut found = false;

            for slot in &mut state.master.dsp_chain {
                if let DspKind::ExternalVst3(cfg) = &mut slot.kind
                    && cfg.instance_id == instance_id
                {
                    cfg.state_blob = Some(state_blob.clone());
                    cfg.reported_latency_samples = reported_latency_samples;
                    plugin_name = cfg.plugin_name.clone();
                    found = true;
                    break;
                }
            }

            if !found {
                for track in &mut state.tracks {
                    if let SoundSource::ExternalVst3(cfg) = &mut track.source
                        && cfg.instance_id == instance_id
                    {
                        cfg.state_blob = Some(state_blob.clone());
                        cfg.reported_latency_samples = reported_latency_samples;
                        plugin_name = cfg.plugin_name.clone();
                        found_track_id = Some(track.id);
                        found = true;
                        break;
                    }
                    for slot in &mut track.dsp_chain {
                        if let DspKind::ExternalVst3(cfg) = &mut slot.kind
                            && cfg.instance_id == instance_id
                        {
                            cfg.state_blob = Some(state_blob.clone());
                            cfg.reported_latency_samples = reported_latency_samples;
                            plugin_name = cfg.plugin_name.clone();
                            found_track_id = Some(track.id);
                            found = true;
                            break;
                        }
                    }
                    if found {
                        break;
                    }
                }
            }

            if !found {
                return Err(StateError::PluginInstanceNotFound(instance_id));
            }

            diffs.push(StateDiffEvent {
                kind: "update_vst3_state_blob".into(),
                summary: format!("Updated VST3 state blob for '{plugin_name}'"),
                affected_track_id: found_track_id,
                affected_clip_id: None,
            });
        }
        Command::Batch { commands } => {
            for sub in commands {
                apply_command_mut(state, sub, diffs)?;
            }
        }
    }
    if may_detach_routed_instance {
        let mut installed = HashSet::new();
        for track in &state.tracks {
            if let humhum_schema::SoundSource::ExternalVst3(cfg) = &track.source { installed.insert(cfg.instance_id); }
        }
        for slot in state.tracks.iter().flat_map(|track| &track.dsp_chain).chain(&state.master.dsp_chain) {
            if let humhum_schema::DspKind::ExternalVst3(cfg) = &slot.kind { installed.insert(cfg.instance_id); }
        }
        state.audio_routes.retain(|r| r.instance_id().is_none_or(|id| installed.contains(&id)));
    }
    Ok(())
}

fn find_track_mut(
    state: &mut ProjectState,
    track_id: TrackId,
) -> Result<&mut humhum_schema::Track, StateError> {
    state
        .tracks
        .iter_mut()
        .find(|t| t.id == track_id)
        .ok_or(StateError::TrackNotFound(track_id))
}

fn find_clip_mut(
    track: &mut humhum_schema::Track,
    track_id: TrackId,
    clip_id: humhum_schema::ClipId,
) -> Result<&mut humhum_schema::Clip, StateError> {
    track
        .clips
        .iter_mut()
        .find(|c| c.id == clip_id)
        .ok_or(StateError::ClipNotFound { track_id, clip_id })
}
