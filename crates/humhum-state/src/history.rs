use super::{
    ApplyResult, BranchState, CommitNode, CommitSnapshot, HistoryArchive, HistoryEntry,
    ProjectStore,
};
use crate::blobs::BlobStore;
use crate::persistence::{manifest_id, save_project_dir_with_options};
use crate::{StateError, validate_project};
use humhum_schema::history::{
    Checkpoint, CommitSummary, CompareProjectVersionsArgs, CreateCheckpointArgs, HeadMove,
    HeadMoveKind, HeadMovePreview, HistoryBranch, HistoryTarget, HistoryTrackChange,
    ListProjectHistoryArgs, MoveRelation, ProjectHistory, ProjectVersionDiff,
};
use humhum_schema::{
    Clip, ClipContent, ClipId, CrossTrackConstraint, DspKind, DspSlot, GlobalContext, MasterBus,
    MixerChannel, PluginInstanceId, ProjectState, SendRoute, SoundSource, StateDiffEvent, Track,
    TrackId, TrackKind,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use uuid::Uuid;

const HISTORY_DIR: &str = "history";
const FORMAT: u32 = 2;

impl CommitNode {
    pub(super) fn new(
        id: u64,
        summary: String,
        parents: Vec<u64>,
        state: Arc<ProjectState>,
        commits: &BTreeMap<u64, Arc<Self>>,
    ) -> Self {
        Self::with_nonce(id, summary, parents, state, commits, Uuid::new_v4())
    }

    pub(super) fn with_nonce(
        id: u64,
        summary: String,
        parents: Vec<u64>,
        state: Arc<ProjectState>,
        commits: &BTreeMap<u64, Arc<Self>>,
        nonce: Uuid,
    ) -> Self {
        let hash = commit_hash(
            state.id,
            nonce,
            &summary,
            parents.iter().map(|id| commits[id].hash.as_str()),
        );
        Self {
            id,
            hash,
            nonce,
            summary,
            parents,
            snapshot: CommitSnapshot::InMemory(state),
        }
    }
}

impl ProjectStore {
    #[must_use]
    pub fn head_commit(&self) -> &str {
        &self.commits[&self.branches[&self.active_branch].head_commit_id].hash
    }

    pub(super) fn record_move(&mut self, branch: String, from: u64, to: u64, kind: HeadMoveKind) {
        if from != to {
            self.head_moves.push(HeadMove {
                revision: self.global_revision,
                branch,
                from: self.commits[&from].hash.clone(),
                to: self.commits[&to].hash.clone(),
                kind,
            });
        }
    }

    fn resolve_commit(&self, target: &HistoryTarget) -> Result<&CommitNode, StateError> {
        let hash = match target {
            HistoryTarget::Commit { hash } => hash,
            HistoryTarget::Checkpoint { name } => {
                &self
                    .checkpoints
                    .get(name)
                    .ok_or_else(|| invalid(format!("checkpoint '{name}' does not exist")))?
                    .commit
            }
        };
        self.commit_by_hash(hash)
    }

    fn commit_by_hash(&self, hash: &str) -> Result<&CommitNode, StateError> {
        self.commits
            .values()
            .find(|node| node.hash == hash)
            .map(Arc::as_ref)
            .ok_or_else(|| invalid(format!("commit '{hash}' does not exist")))
    }

    pub(super) fn commit_id(&self, hash: &str) -> Result<u64, StateError> {
        Ok(self.commit_by_hash(hash)?.id)
    }

    pub fn historical_state(
        &self,
        target: &HistoryTarget,
    ) -> Result<(String, Arc<ProjectState>), StateError> {
        let node = self.resolve_commit(target)?;
        let hash = node.hash.clone();
        let id = node.id;
        Ok((hash, self.commit_state(id)?))
    }

    /// A candidate may refer to an older head, but never a commit exclusive to another branch.
    pub fn candidate_source(&self, hash: &str) -> Result<Arc<ProjectState>, StateError> {
        if self.head_commit() == hash {
            return Ok(self.current_state());
        }
        let id = self.commit_id(hash)?;
        if !self.branch_history(self.active_branch())?.contains(&id) {
            return Err(invalid("candidate source is outside the active branch"));
        }
        self.commit_state(id)
    }

    fn branch_history(&self, name: &str) -> Result<HashSet<u64>, StateError> {
        let branch = self
            .branches
            .get(name)
            .ok_or_else(|| StateError::BranchNotFound(name.to_owned()))?;
        let by_hash: HashMap<_, _> = self
            .commits
            .values()
            .map(|node| (node.hash.as_str(), node.id))
            .collect();
        let mut roots = vec![branch.head_commit_id];
        for movement in self.head_moves.iter().filter(|movement| {
            movement.branch == name && movement.revision >= branch.created_revision
        }) {
            roots.push(by_hash[movement.from.as_str()]);
            roots.push(by_hash[movement.to.as_str()]);
        }
        let mut visited = HashSet::new();
        while let Some(id) = roots.pop() {
            if visited.insert(id) {
                roots.extend(&self.commits[&id].parents);
            }
        }
        Ok(visited)
    }

    pub fn branch_heads(&self) -> Vec<HistoryBranch> {
        self
                .branches
                .iter()
                .map(|(name, branch)| HistoryBranch {
                    name: name.clone(),
                    head: self.commits[&branch.head_commit_id].hash.clone(),
                })
                .collect()
    }

    pub fn history(&self, args: ListProjectHistoryArgs) -> Result<ProjectHistory, StateError> {
        let eligible = args
            .branch
            .as_deref()
            .map(|branch| self.branch_history(branch))
            .transpose()?;
        let limit = args.limit.unwrap_or(40).clamp(1, 100);
        let before = args
            .cursor
            .as_deref()
            .map(|hash| self.commit_id(hash))
            .transpose()?;
        if let (Some(before), Some(ids)) = (before, &eligible)
            && !ids.contains(&before)
        {
            return Err(invalid("history cursor is outside the requested branch"));
        }
        let mut matching = self.commits.values().rev().filter(|node| {
            before.is_none_or(|id| node.id < id)
                && eligible.as_ref().is_none_or(|ids| ids.contains(&node.id))
        });
        let commits: Vec<_> = matching
            .by_ref()
            .take(limit)
            .map(|node| CommitSummary {
                hash: node.hash.clone(),
                parents: node
                    .parents
                    .iter()
                    .map(|parent| self.commits[parent].hash.clone())
                    .collect(),
                summary: node.summary.clone(),
            })
            .collect();
        let next_cursor = matching
            .next()
            .and_then(|_| commits.last().map(|node| node.hash.clone()));
        let recent_moves = self
            .head_moves
            .iter()
            .rev()
            .filter(|movement| {
                args.branch.as_ref().is_none_or(|branch| {
                    &movement.branch == branch
                        && movement.revision >= self.branches[branch].created_revision
                })
            })
            .take(limit)
            .cloned()
            .collect();
        Ok(ProjectHistory {
            active_branch: self.active_branch.clone(),
            head: self.head_commit().to_owned(),
            branches: self.branch_heads(),
            checkpoints: self.checkpoints.values().cloned().collect(),
            commits,
            recent_moves,
            next_cursor,
        })
    }

    pub fn has_checkpoint(&self, name: &str) -> bool {
        self.checkpoints.contains_key(name)
    }

    pub fn create_checkpoint(
        &mut self,
        args: CreateCheckpointArgs,
    ) -> Result<Checkpoint, StateError> {
        let name = args.name.trim().to_owned();
        if name.is_empty() || name.chars().count() > 100 || name.chars().any(char::is_control) {
            return Err(invalid(
                "checkpoint name must contain 1–100 characters without control characters",
            ));
        }
        let description = args
            .description
            .map(|description| description.trim().to_owned())
            .filter(|value| !value.is_empty());
        if description
            .as_ref()
            .is_some_and(|value| value.chars().count() > 1000)
        {
            return Err(invalid("checkpoint description exceeds 1000 characters"));
        }
        let commit = match &args.target {
            Some(target) => self.resolve_commit(target)?.hash.clone(),
            None => self.head_commit().to_owned(),
        };
        let checkpoint = Checkpoint {
            name: name.clone(),
            commit,
            description,
        };
        if let Some(existing) = self.checkpoints.get(&name) {
            return if existing == &checkpoint {
                Ok(checkpoint)
            } else {
                Err(invalid(format!("checkpoint '{name}' already exists")))
            };
        }
        self.checkpoints.insert(name, checkpoint.clone());
        Ok(checkpoint)
    }

    pub fn compare_versions(
        &self,
        args: CompareProjectVersionsArgs,
    ) -> Result<ProjectVersionDiff, StateError> {
        let from = self.resolve_commit(&args.from)?;
        let from_id = from.id;
        let from_hash = from.hash.clone();
        let to = match &args.to {
            Some(target) => self.resolve_commit(target)?,
            None => &self.commits[&self.branches[&self.active_branch].head_commit_id],
        };
        let to_id = to.id;
        let to_hash = to.hash.clone();
        let a = self.commit_state(from_id)?;
        let b = self.commit_state(to_id)?;
        let fields = [
            ("name", a.name != b.name),
            ("global", a.global != b.global),
            ("master", a.master != b.master),
            ("constraints", a.constraints != b.constraints),
            ("automation", a.automation != b.automation),
            ("audio_routes", a.audio_routes != b.audio_routes),
            ("take_groups", a.take_groups != b.take_groups),
            ("frozen_outputs", a.frozen_outputs != b.frozen_outputs),
            (
                "track_order",
                !a.tracks
                    .iter()
                    .map(|track| track.id)
                    .eq(b.tracks.iter().map(|track| track.id)),
            ),
        ];
        let before: HashMap<_, _> = a.tracks.iter().map(|track| (track.id, track)).collect();
        let after: HashSet<_> = b.tracks.iter().map(|track| track.id).collect();
        let mut result = ProjectVersionDiff {
            from: from_hash,
            to: to_hash,
            changed_project_fields: fields
                .into_iter()
                .filter(|(_, changed)| *changed)
                .map(|(name, _)| name.to_owned())
                .collect(),
            added_tracks: Vec::new(),
            removed_tracks: Vec::new(),
            modified_tracks: Vec::new(),
        };
        for track in &b.tracks {
            let change = HistoryTrackChange {
                id: track.id,
                name: track.name.clone(),
            };
            match before.get(&track.id) {
                None => result.added_tracks.push(change),
                Some(previous) if *previous != track
                    || !a.automation.iter().filter(|lane| lane.track_id == Some(track.id))
                        .eq(b.automation.iter().filter(|lane| lane.track_id == Some(track.id)))
                    || !a.take_groups.iter().filter(|group| group.track_id == track.id)
                        .eq(b.take_groups.iter().filter(|group| group.track_id == track.id))
                    || !a.frozen_outputs.iter().filter(|output| output.track_id == track.id)
                        .eq(b.frozen_outputs.iter().filter(|output| output.track_id == track.id)) => result.modified_tracks.push(change),
                _ => {}
            }
        }
        result.removed_tracks = a
            .tracks
            .iter()
            .filter(|track| !after.contains(&track.id))
            .map(|track| HistoryTrackChange {
                id: track.id,
                name: track.name.clone(),
            })
            .collect();
        Ok(result)
    }

    pub fn inspect_head_move(&self, target: &HistoryTarget) -> Result<HeadMovePreview, StateError> {
        let current = self.branches[&self.active_branch].head_commit_id;
        let target = self.resolve_commit(target)?;
        if !self
            .branch_history(&self.active_branch)?
            .contains(&target.id)
        {
            return Err(invalid(
                "target is outside the active branch history; switch branches or create a branch from the commit",
            ));
        }
        let relation = if current == target.id {
            MoveRelation::Same
        } else if self.collect_ancestors(current).contains(&target.id) {
            MoveRelation::Backward
        } else if self.collect_ancestors(target.id).contains(&current) {
            MoveRelation::FastForward
        } else {
            MoveRelation::Diverged
        };
        Ok(HeadMovePreview {
            branch: self.active_branch.clone(),
            from: self.head_commit().to_owned(),
            to: target.hash.clone(),
            relation,
        })
    }

    pub fn move_head(&mut self, target: &HistoryTarget) -> Result<ApplyResult, StateError> {
        let preview = self.inspect_head_move(target)?;
        if preview.relation == MoveRelation::Same {
            return Ok(ApplyResult {
                revision: self.revision(),
                active_branch: self.active_branch.clone(),
                diffs: Vec::new(),
                state: self.current_state(),
            });
        }
        let target_id = self.resolve_commit(target)?.id;
        let state = self.commit_state(target_id)?;
        let branch = self
            .branches
            .get_mut(&preview.branch)
            .ok_or_else(|| StateError::BranchNotFound(preview.branch.clone()))?;
        let from = branch.head_commit_id;
        let summary = format!(
            "Move HEAD from {} to {}",
            &preview.from[..12],
            &preview.to[..12]
        );
        branch.undo_stack.push(HistoryEntry {
            prev_commit_id: from,
            summary: summary.clone(),
        });
        branch.redo_stack.clear();
        self.global_revision += 1;
        branch.revision = self.global_revision;
        branch.head_commit_id = target_id;
        self.active_head = Arc::clone(&state);
        self.record_move(preview.branch.clone(), from, target_id, HeadMoveKind::Jump);
        Ok(ApplyResult {
            revision: self.global_revision,
            active_branch: preview.branch,
            diffs: vec![StateDiffEvent {
                kind: "history_move".into(),
                summary,
                affected_track_id: None,
                affected_clip_id: None,
            }],
            state,
        })
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct HistoryIndex {
    format: u32,
    project_id: Uuid,
    active_branch: String,
    revision: u64,
    commits: Vec<String>,
    branches: BTreeMap<String, StoredBranch>,
    checkpoints: BTreeMap<String, Checkpoint>,
    moves: Vec<HeadMove>,
}

#[derive(Deserialize, Serialize)]
struct StoredBranch {
    head: u64,
    created_revision: u64,
    revision: u64,
    undo: Vec<StoredEntry>,
    redo: Vec<StoredEntry>,
}

#[derive(Deserialize, Serialize)]
struct StoredEntry {
    commit: u64,
    summary: String,
}

#[derive(Deserialize, Serialize)]
struct StoredCommit {
    id: u64,
    nonce: Uuid,
    parents: Vec<u64>,
    summary: String,
    snapshot: String,
}

#[derive(Deserialize, Serialize)]
struct StoredSnapshot {
    schema_version: u32,
    id: Uuid,
    name: String,
    global: GlobalContext,
    master: MasterBus,
    tracks: Vec<StoredTrack>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    audio_routes: Vec<humhum_schema::routing::AudioRoute>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    constraints: Vec<CrossTrackConstraint>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    automation: Vec<humhum_schema::automation::AutomationLane>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    take_groups: Vec<StoredTakeGroup>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    frozen_outputs: Vec<StoredFrozenOutput>,
}

#[derive(Deserialize, Serialize)]
struct StoredTrack {
    id: TrackId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    input: Option<humhum_schema::device::TrackInput>,
    name: String,
    color: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    color_mode: Option<humhum_schema::TrackColorMode>,
    kind: TrackKind,
    source: SoundSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    profile_id: Option<String>,
    mixer: MixerChannel,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    sends: Vec<SendRoute>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    dsp_chain: Vec<DspSlot>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    clip_hashes: Vec<String>,
}

#[derive(Deserialize, Serialize)]
struct StoredTakeGroup {
    id: ClipId,
    track_id: TrackId,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    take_hashes: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    comp: Vec<humhum_schema::takes::CompSegment>,
}

#[derive(Deserialize, Serialize)]
struct StoredFrozenOutput {
    track_id: TrackId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    instance_id: Option<PluginInstanceId>,
    bus_index: u16,
    sample_rate: u32,
    frames: u64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    stale: bool,
    clip_hash: String,
}

impl StoredSnapshot {
    fn referenced_blobs(&self) -> HashSet<String> {
        let mut hashes = HashSet::new();
        for slot in &self.master.dsp_chain {
            if let DspKind::ExternalVst3(cfg) = &slot.kind
                && let Some(hash) = &cfg.state_blob
            {
                hashes.insert(hash.clone());
            }
        }
        for track in &self.tracks {
            if let SoundSource::ExternalVst3(cfg) = &track.source
                && let Some(hash) = &cfg.state_blob
            {
                hashes.insert(hash.clone());
            }
            for slot in &track.dsp_chain {
                if let DspKind::ExternalVst3(cfg) = &slot.kind
                    && let Some(hash) = &cfg.state_blob
                {
                    hashes.insert(hash.clone());
                }
            }
        }
        hashes
    }

    fn sampler_audio_paths(&self) -> impl Iterator<Item = &str> {
        self.tracks.iter().flat_map(|track| {
            match &track.source {
                SoundSource::Sampler(sampler) => sampler
                    .zones
                    .iter()
                    .map(|zone| zone.file_path.as_str())
                    .collect::<Vec<_>>(),
                _ => Vec::new(),
            }
        })
    }

    fn all_clip_hashes(&self) -> impl Iterator<Item = &str> {
        self.tracks
            .iter()
            .flat_map(|track| track.clip_hashes.iter().map(String::as_str))
            .chain(
                self.take_groups
                    .iter()
                    .flat_map(|group| group.take_hashes.iter().map(String::as_str)),
            )
            .chain(
                self.frozen_outputs
                    .iter()
                    .map(|frozen| frozen.clip_hash.as_str()),
            )
    }
}

impl From<&HistoryEntry> for StoredEntry {
    fn from(entry: &HistoryEntry) -> Self {
        Self {
            commit: entry.prev_commit_id,
            summary: entry.summary.clone(),
        }
    }
}

pub(super) fn save(store: &ProjectStore, dir: &Path) -> Result<(), StateError> {
    fs::create_dir_all(dir)?;
    let root=humhum_paths::ensure_directory(dir,HISTORY_DIR)?;
    for folder in ["commits", "snapshots", "clips", "assets"] {
        humhum_paths::ensure_directory(&root,folder)?;
    }
    let mut assets = HashMap::new();
    let mut written_clips = HashSet::new();
    let mut copied_snapshots = HashSet::new();
    let mut copied_clips = HashSet::new();
    let mut copied_assets = HashSet::new();
    let mut needed_blobs = store.current_state().referenced_blobs();
    for node in store.commits.values() {
        let path = object_path(&root, "commits", &node.hash)?;
        if path.is_file() {
            continue;
        }
        let snapshot = match &node.snapshot {
            CommitSnapshot::InMemory(state) => {
                needed_blobs.extend(state.referenced_blobs());
                archive_snapshot(&root, state, &store.blobs, &mut assets, &mut written_clips)?
            }
            CommitSnapshot::Archived { snapshot_hash } => {
                let archive = store.archive.as_ref().ok_or_else(|| {
                    invalid("archived commit has no backing history directory")
                })?;
                copy_archived_snapshot(
                    &archive.root,
                    &root,
                    snapshot_hash,
                    archive.permit_missing_audio,
                    &mut copied_snapshots,
                    &mut copied_clips,
                    &mut copied_assets,
                    &mut needed_blobs,
                )?;
                snapshot_hash.clone()
            }
        };
        let stored = StoredCommit {
            id: node.id,
            nonce: node.nonce,
            parents: node.parents.clone(),
            summary: node.summary.clone(),
            snapshot,
        };
        atomic_write(&path, &encode(&stored)?)?;
    }
    store.blobs.persist_blobs(dir, &needed_blobs)?;
    let index = HistoryIndex {
        format: FORMAT,
        project_id: store.current_state().id,
        active_branch: store.active_branch.clone(),
        revision: store.global_revision,
        commits: store
            .commits
            .values()
            .map(|commit| commit.hash.clone())
            .collect(),
        branches: store
            .branches
            .iter()
            .map(|(name, branch)| {
                (
                    name.clone(),
                    StoredBranch {
                        head: branch.head_commit_id,
                        revision: branch.revision,
                        created_revision: branch.created_revision,
                        undo: branch.undo_stack.iter().map(StoredEntry::from).collect(),
                        redo: branch.redo_stack.iter().map(StoredEntry::from).collect(),
                    },
                )
            })
            .collect(),
        checkpoints: store.checkpoints.clone(),
        moves: store.head_moves.clone(),
    };
    let current = store.current_state();
    let mut missing=false;
    for (_,_,file) in current.audio_media(){
        missing |= !crate::persistence::media_source(&store.blobs,file)?.is_file();
    }
    if missing {
        let stored: StoredCommit = read_json(&object_path(&root, "commits", store.head_commit())?)?;
        save_project_dir_with_options(
            &read_snapshot(&root, &stored.snapshot, false)?,
            &BlobStore::with_root(dir.to_path_buf()),
            dir,
            false,
        )?;
    } else {
        save_project_dir_with_options(&current, &store.blobs, dir, false)?;
    }
    atomic_write(&root.join("index.json"), &encode(&index)?)?;
    store.blobs.attach_root(dir.to_path_buf());
    Ok(())
}

pub(super) fn compact(store: &mut ProjectStore, dir: &Path) -> Result<(), StateError> {
    let root = dir.join(HISTORY_DIR);
    if !root.join("index.json").is_file() {
        return Ok(());
    }
    let canonical_root = root.canonicalize().unwrap_or(root);
    let permit_missing_audio = store
        .archive
        .as_ref()
        .is_none_or(|archive| archive.permit_missing_audio);
    let mut updated = BTreeMap::new();
    for (&id, node) in &store.commits {
        let next = match &node.snapshot {
            CommitSnapshot::Archived { .. } => Arc::clone(node),
            CommitSnapshot::InMemory(_) => {
                let commit_path = object_path(&canonical_root, "commits", &node.hash)?;
                if !commit_path.is_file() {
                    Arc::clone(node)
                } else {
                    let stored: StoredCommit = read_json(&commit_path)?;
                    if object_path(&canonical_root, "snapshots", &stored.snapshot)?.is_file() {
                        Arc::new(CommitNode {
                            id: node.id,
                            hash: node.hash.clone(),
                            nonce: node.nonce,
                            summary: node.summary.clone(),
                            parents: node.parents.clone(),
                            snapshot: CommitSnapshot::Archived {
                                snapshot_hash: stored.snapshot,
                            },
                        })
                    } else {
                        Arc::clone(node)
                    }
                }
            }
        };
        updated.insert(id, next);
    }
    store.commits = updated;
    store.archive = Some(HistoryArchive {
        root: canonical_root,
        permit_missing_audio,
    });
    store.blobs.attach_root(dir.to_path_buf());
    Ok(())
}

pub(super) fn read_archived_snapshot(
    root: &Path,
    snapshot_hash: &str,
    permit_missing_audio: bool,
    expected_project_id: Uuid,
) -> Result<ProjectState, StateError> {
    let state = read_snapshot(root, snapshot_hash, permit_missing_audio)?;
    if state.id != expected_project_id {
        return Err(invalid("history snapshot belongs to a different project"));
    }
    Ok(state)
}

fn copy_asset_if_needed(
    source_root: &Path,
    dest_root: &Path,
    asset_name: &str,
    permit_missing_audio: bool,
    copied_assets: &mut HashSet<String>,
) -> Result<(), StateError> {
    let (digest, extension) = asset_name
        .split_once('.')
        .ok_or_else(|| invalid("invalid history asset reference"))?;
    if !valid_hash(digest) || !matches!(extension, "wav" | "flac") {
        return Err(invalid("invalid history asset reference"));
    }
    if copied_assets.insert(asset_name.to_owned()) {
        let dest_asset = humhum_paths::resolve_under(dest_root, &format!("assets/{asset_name}"))?;
        if !dest_asset.is_file() {
            let src_asset = humhum_paths::resolve_under(source_root, &format!("assets/{asset_name}"))?;
            match fs::read(&src_asset) {
                Ok(asset_bytes) => atomic_write(&dest_asset, &asset_bytes)?,
                Err(error)
                    if permit_missing_audio && error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn copy_archived_snapshot(
    source_root: &Path,
    dest_root: &Path,
    snapshot_hash: &str,
    permit_missing_audio: bool,
    copied_snapshots: &mut HashSet<String>,
    copied_clips: &mut HashSet<String>,
    copied_assets: &mut HashSet<String>,
    needed_blobs: &mut HashSet<String>,
) -> Result<(), StateError> {
    if !copied_snapshots.insert(snapshot_hash.to_owned()) {
        return Ok(());
    }
    let src_snap_path = object_path(source_root, "snapshots", snapshot_hash)?;
    let bytes = fs::read(&src_snap_path)?;
    if format!("{:x}", Sha256::digest(&bytes)) != snapshot_hash {
        return Err(invalid("history snapshot content does not match its hash"));
    }
    let stored_snap: StoredSnapshot = decode(&bytes)?;
    needed_blobs.extend(stored_snap.referenced_blobs());
    for file_path in stored_snap.sampler_audio_paths() {
        copy_asset_if_needed(
            source_root,
            dest_root,
            file_path,
            permit_missing_audio,
            copied_assets,
        )?;
    }
    for clip_hash in stored_snap.all_clip_hashes() {
        if !copied_clips.insert(clip_hash.to_owned()) {
            continue;
        }
        let src_clip_path = object_path(source_root, "clips", clip_hash)?;
        let clip_bytes = fs::read(&src_clip_path)?;
        if format!("{:x}", Sha256::digest(&clip_bytes)) != clip_hash {
            return Err(invalid("history clip content does not match its hash"));
        }
        let clip: Clip = decode(&clip_bytes)?;
        if let ClipContent::Audio(audio) = &clip.content {
            copy_asset_if_needed(
                source_root,
                dest_root,
                &audio.file_path,
                permit_missing_audio,
                copied_assets,
            )?;
        }
        let dest_clip_path = object_path(dest_root, "clips", clip_hash)?;
        if !dest_clip_path.is_file() {
            atomic_write(&dest_clip_path, &clip_bytes)?;
        }
    }
    let dest_snap_path = object_path(dest_root, "snapshots", snapshot_hash)?;
    if !dest_snap_path.is_file() {
        atomic_write(&dest_snap_path, &bytes)?;
    }
    Ok(())
}

pub(super) fn load(dir: &Path, permit_missing_audio: bool, mut progress: impl FnMut(usize, usize)) -> Result<ProjectStore, StateError> {
    let root=humhum_paths::resolve_under(dir,HISTORY_DIR)?;
    for folder in ["index.json","commits","clips","snapshots","assets"]{
        humhum_paths::resolve_under(&root,folder)?;
    }
    let id = manifest_id(dir)?;
    let index: HistoryIndex = read_json(&root.join("index.json"))?;
    if id != index.project_id {
        return Err(invalid("project entry does not match history"));
    }
    if index.format != FORMAT || !index.branches.contains_key(&index.active_branch) {
        return Err(invalid(
            "unsupported history format or invalid active branch",
        ));
    }
    let canonical_root = root.canonicalize().unwrap_or(root);
    let mut commits: BTreeMap<u64, Arc<CommitNode>> = BTreeMap::new();
    let mut hashes = HashSet::new();
    let total = index.commits.len();
    progress(0, total);
    for (position, hash) in index.commits.into_iter().enumerate() {
        let stored: StoredCommit = read_json(&object_path(&canonical_root, "commits", &hash)?)?;
        let parents: Vec<_> = stored
            .parents
            .iter()
            .map(|parent| lookup(&commits, *parent))
            .collect::<Result<_, _>>()?;
        if stored.id == 0
            || stored.id > index.revision
            || commits.contains_key(&stored.id)
            || !hashes.insert(hash.clone())
            || parents.iter().any(|parent| parent.id >= stored.id)
            || hash
                != commit_hash(
                    index.project_id,
                    stored.nonce,
                    &stored.summary,
                    parents.iter().map(|node| node.hash.as_str()),
                )
        {
            return Err(invalid(
                "history commit identity or parent order is invalid",
            ));
        }
        if !object_path(&canonical_root, "snapshots", &stored.snapshot)?.is_file() {
            return Err(invalid("history references missing snapshot object"));
        }
        commits.insert(
            stored.id,
            Arc::new(CommitNode {
                id: stored.id,
                hash,
                nonce: stored.nonce,
                summary: stored.summary,
                parents: stored.parents,
                snapshot: CommitSnapshot::Archived {
                    snapshot_hash: stored.snapshot,
                },
            }),
        );
        if position + 1 < total {
            progress(position + 1, total);
        }
    }
    let mut branches = BTreeMap::new();
    for (name, branch) in index.branches {
        if branch.revision > index.revision
            || branch.head > branch.revision
            || branch.created_revision > branch.revision
        {
            return Err(invalid("invalid branch revision"));
        }
        let _ = lookup(&commits, branch.head)?;
        let restore_entries = |entries: Vec<StoredEntry>| -> Result<Vec<HistoryEntry>, StateError> {
            entries
                .into_iter()
                .map(|entry| {
                    let _ = lookup(&commits, entry.commit)?;
                    Ok(HistoryEntry {
                        prev_commit_id: entry.commit,
                        summary: entry.summary,
                    })
                })
                .collect()
        };
        branches.insert(
            name,
            BranchState {
                head_commit_id: branch.head,
                revision: branch.revision,
                created_revision: branch.created_revision,
                undo_stack: restore_entries(branch.undo)?,
                redo_stack: restore_entries(branch.redo)?,
            },
        );
    }
    for (name, checkpoint) in &index.checkpoints {
        if name != &checkpoint.name || !hashes.contains(&checkpoint.commit) {
            return Err(invalid("history contains an invalid checkpoint reference"));
        }
    }
    if index.moves.iter().any(|movement| {
        !hashes.contains(&movement.from)
            || !hashes.contains(&movement.to)
            || movement.revision > index.revision
    }) {
        return Err(invalid("history contains an invalid HEAD movement"));
    }
    let active_head_id = branches[&index.active_branch].head_commit_id;
    let active_head = match &lookup(&commits, active_head_id)?.snapshot {
        CommitSnapshot::Archived { snapshot_hash } => Arc::new(read_archived_snapshot(
            &canonical_root,
            snapshot_hash,
            permit_missing_audio,
            index.project_id,
        )?),
        CommitSnapshot::InMemory(state) => Arc::clone(state),
    };
    let blobs = BlobStore::with_root(dir.to_path_buf());
    blobs.verify_all_exist(&active_head.referenced_blobs())?;
    progress(total, total);
    Ok(ProjectStore {
        active_head,
        blobs,
        archive: Some(HistoryArchive {
            root: canonical_root,
            permit_missing_audio,
        }),
        branches,
        active_branch: index.active_branch,
        global_revision: index.revision,
        commits,
        checkpoints: index.checkpoints,
        head_moves: index.moves,
    })
}

fn commit_hash<'a>(
    project: Uuid,
    nonce: Uuid,
    summary: &str,
    parents: impl Iterator<Item = &'a str>,
) -> String {
    let mut hash = Sha256::new();
    hash.update(b"humhum commit v1\0");
    hash.update(project.as_bytes());
    hash.update(nonce.as_bytes());
    for parent in parents {
        hash.update(parent.as_bytes());
    }
    hash.update(b"\0");
    hash.update(summary.as_bytes());
    format!("{:x}", hash.finalize())
}

fn archive_clip(
    root: &Path,
    clip: &Clip,
    written_clips: &mut HashSet<String>,
) -> Result<String, StateError> {
    let bytes = encode(clip)?;
    let hash = format!("{:x}", Sha256::digest(&bytes));
    if written_clips.insert(hash.clone()) {
        let path = object_path(root, "clips", &hash)?;
        if !path.is_file() {
            atomic_write(&path, &bytes)?;
        }
    }
    Ok(hash)
}

fn archive_snapshot(
    root: &Path,
    state: &ProjectState,
    blobs:&BlobStore,
    assets: &mut HashMap<String, String>,
    written_clips: &mut HashSet<String>,
) -> Result<String, StateError> {
    let mut snapshot = state.clone();
    snapshot.update_media_paths(|file_path| {
        *file_path = match assets.get(file_path) {
            Some(name) => name.clone(),
            None => {
                let name = archive_asset(root, &crate::persistence::media_source(blobs,file_path)?)?;
                assets.insert(file_path.clone(), name.clone());
                name
            }
        };
        Ok::<_, StateError>(())
    })?;

    let tracks = snapshot
        .tracks
        .into_iter()
        .map(|track| {
            let clip_hashes = track
                .clips
                .iter()
                .map(|clip| archive_clip(root, clip, written_clips))
                .collect::<Result<Vec<_>, _>>()?;
            Ok::<_, StateError>(StoredTrack {
                id: track.id,
                input: track.input,
                name: track.name,
                color: track.color,
                color_mode: track.color_mode,
                kind: track.kind,
                source: track.source,
                profile_id: track.profile_id,
                mixer: track.mixer,
                sends: track.sends,
                dsp_chain: track.dsp_chain,
                clip_hashes,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;

    let take_groups = snapshot
        .take_groups
        .into_iter()
        .map(|group| {
            let take_hashes = group
                .takes
                .iter()
                .map(|clip| archive_clip(root, clip, written_clips))
                .collect::<Result<Vec<_>, _>>()?;
            Ok::<_, StateError>(StoredTakeGroup {
                id: group.id,
                track_id: group.track_id,
                take_hashes,
                comp: group.comp,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;

    let frozen_outputs = snapshot
        .frozen_outputs
        .into_iter()
        .map(|frozen| {
            let clip_hash = archive_clip(root, &frozen.clip, written_clips)?;
            Ok::<_, StateError>(StoredFrozenOutput {
                track_id: frozen.track_id,
                instance_id: frozen.instance_id,
                bus_index: frozen.bus_index,
                sample_rate: frozen.sample_rate,
                frames: frozen.frames,
                stale: frozen.stale,
                clip_hash,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;

    let stored = StoredSnapshot {
        schema_version: snapshot.schema_version,
        id: snapshot.id,
        name: snapshot.name,
        global: snapshot.global,
        master: snapshot.master,
        tracks,
        audio_routes: snapshot.audio_routes,
        constraints: snapshot.constraints,
        automation: snapshot.automation,
        take_groups,
        frozen_outputs,
    };

    let bytes = encode(&stored)?;
    let hash = format!("{:x}", Sha256::digest(&bytes));
    let path = object_path(root, "snapshots", &hash)?;
    if !path.is_file() {
        atomic_write(&path, &bytes)?;
    }
    Ok(hash)
}

fn archive_asset(root: &Path, source: &Path) -> Result<String, StateError> {
    let extension = source
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("wav")
        .to_ascii_lowercase();
    if !matches!(extension.as_str(), "wav" | "flac") {
        return Err(invalid(format!(
            "unsupported history audio format '{extension}'"
        )));
    }
    let folder = root.join("assets");
    let temp = folder.join(format!(".{}.tmp", Uuid::new_v4()));
    let copied = (|| -> Result<String, StateError> {
        humhum_paths::copy_independent(source, &temp)?;
        let mut reader = BufReader::new(File::open(&temp)?);
        let mut hash = Sha256::new();
        std::io::copy(&mut reader, &mut hash)?;
        File::options().write(true).open(&temp)?.sync_all()?;
        drop(reader);
        let name = format!("{:x}.{extension}", hash.finalize());
        let destination = folder.join(&name);
        if !destination.is_file() {
            fs::rename(&temp, destination)?;
        }
        Ok(name)
    })();
    if temp.is_file() {
        let _ = fs::remove_file(temp);
    }
    copied
}

fn read_snapshot(root: &Path, hash: &str, permit_missing_audio: bool) -> Result<ProjectState, StateError> {
    let mut state = read_snapshot_data(root, hash)?;
    state.update_media_paths(|path| {
        *path=format!("history/assets/{path}");
        let project=humhum_paths::ProjectPaths::at(root.parent().ok_or_else(||invalid("missing history root"))?)?;
        let source=project.media_file(path)?;
        if !permit_missing_audio { fs::metadata(source)?; }
        Ok::<_, StateError>(())
    })?;
    validate_project(&state)?;
    Ok(state)
}

fn read_clip(
    root: &Path,
    hash: &str,
    cache: &mut HashMap<String, Clip>,
) -> Result<Clip, StateError> {
    if let Some(existing) = cache.get(hash) {
        return Ok(existing.clone());
    }
    let bytes = fs::read(object_path(root, "clips", hash)?)?;
    if format!("{:x}", Sha256::digest(&bytes)) != hash {
        return Err(invalid("history clip content does not match its hash"));
    }
    let clip: Clip = decode(&bytes)?;
    cache.insert(hash.to_owned(), clip.clone());
    Ok(clip)
}

fn read_snapshot_data(root: &Path, hash: &str) -> Result<ProjectState, StateError> {
    let bytes = fs::read(object_path(root, "snapshots", hash)?)?;
    if format!("{:x}", Sha256::digest(&bytes)) != hash {
        return Err(invalid("history snapshot content does not match its hash"));
    }
    let stored: StoredSnapshot = decode(&bytes)?;
    let mut clip_cache = HashMap::new();

    let tracks = stored
        .tracks
        .into_iter()
        .map(|track| {
            let clips = track
                .clip_hashes
                .iter()
                .map(|ch| read_clip(root, ch, &mut clip_cache))
                .collect::<Result<Vec<_>, _>>()?;
            Ok::<_, StateError>(Track {
                id: track.id,
                input: track.input,
                name: track.name,
                color: track.color,
                color_mode: track.color_mode,
                kind: track.kind,
                source: track.source,
                profile_id: track.profile_id,
                mixer: track.mixer,
                sends: track.sends,
                dsp_chain: track.dsp_chain,
                clips,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;

    let take_groups = stored
        .take_groups
        .into_iter()
        .map(|group| {
            let takes = group
                .take_hashes
                .iter()
                .map(|ch| read_clip(root, ch, &mut clip_cache))
                .collect::<Result<Vec<_>, _>>()?;
            Ok::<_, StateError>(humhum_schema::takes::TakeGroup {
                id: group.id,
                track_id: group.track_id,
                takes,
                comp: group.comp,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;

    let frozen_outputs = stored
        .frozen_outputs
        .into_iter()
        .map(|frozen| {
            let clip = read_clip(root, &frozen.clip_hash, &mut clip_cache)?;
            Ok::<_, StateError>(humhum_schema::freeze::FrozenOutput {
                track_id: frozen.track_id,
                instance_id: frozen.instance_id,
                bus_index: frozen.bus_index,
                sample_rate: frozen.sample_rate,
                frames: frozen.frames,
                stale: frozen.stale,
                clip,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;

    let state = ProjectState {
        schema_version: stored.schema_version,
        id: stored.id,
        name: stored.name,
        global: stored.global,
        master: stored.master,
        tracks,
        audio_routes: stored.audio_routes,
        constraints: stored.constraints,
        automation: stored.automation,
        take_groups,
        frozen_outputs,
    };
    for (_, _, file_path) in state.audio_media() {
        let (digest, extension) = file_path
            .split_once('.')
            .ok_or_else(|| invalid("invalid history asset reference"))?;
        if !valid_hash(digest) || !matches!(extension, "wav" | "flac") {
            return Err(invalid("invalid history asset reference"));
        }
    }
    Ok(state)
}

pub(super) fn missing_audio_assets(dir: &Path) -> Result<Vec<humhum_schema::media::MissingPackageAsset>, StateError> {
    use humhum_schema::media::MissingPackageAsset;
    let root = dir.join(HISTORY_DIR);
    let mut missing = BTreeMap::new();
    let index: HistoryIndex = read_json(&root.join("index.json"))?;
    if index.format != FORMAT || index.project_id != manifest_id(dir)? {
        return Err(invalid("invalid project history"));
    }
    let mut visited = HashSet::new();
    for hash in index.commits {
        let commit: StoredCommit = read_json(&object_path(&root, "commits", &hash)?)?;
        if !visited.insert(commit.snapshot.clone()) { continue; }
        let state = read_snapshot_data(&root, &commit.snapshot)?;
        for (_,name,path) in state.audio_media() {
            if !root.join("assets").join(path).is_file() {
                let relative_path = format!("history/assets/{path}");
                missing.entry(relative_path.clone()).or_insert_with(|| MissingPackageAsset {
                    relative_path, clip_name: name.to_owned(), sha256: path.split('.').next().map(String::from),
                });
            }
        }
    }
    Ok(missing.into_values().collect())
}

fn lookup(commits: &BTreeMap<u64, Arc<CommitNode>>, id: u64) -> Result<&CommitNode, StateError> {
    commits
        .get(&id)
        .map(Arc::as_ref)
        .ok_or_else(|| invalid(format!("history references missing commit {id}")))
}

fn valid_hash(hash: &str) -> bool {
    hash.len() == 64
        && hash
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn object_path(root: &Path, folder: &str, hash: &str) -> Result<PathBuf, StateError> {
    if !valid_hash(hash) {
        return Err(invalid("invalid history object hash"));
    }
    Ok(humhum_paths::resolve_under(root, &format!("{folder}/{hash}.json"))?)
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), StateError> {
    let temp = path.with_extension(format!("{}.tmp", Uuid::new_v4()));
    let result = (|| -> std::io::Result<()> {
        let mut file = File::create_new(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result.map_err(Into::into)
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T, StateError> {
    decode(&fs::read(path)?)
}

fn encode<T: Serialize>(value: &T) -> Result<Vec<u8>, StateError> {
    serde_json::to_vec(value).map_err(|error| StateError::Serialization(error.to_string()))
}

fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, StateError> {
    serde_json::from_slice(bytes).map_err(|error| StateError::Serialization(error.to_string()))
}

fn invalid(reason: impl Into<String>) -> StateError {
    StateError::Validation(reason.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use humhum_schema::{
        AudioClip, BranchCommand, Clip, ClipId, Command, SoundSource, TrackId, TrackKind,
    };

    #[test]
    fn candidate_source_rejects_commits_exclusive_to_another_branch() {
        let mut store = ProjectStore::with_demo();
        let shared = store.head_commit().to_owned();
        store.apply_branch_command(BranchCommand::Create {
            name: "other".into(),
            from: None,
            switch_to: true,
        }).unwrap();
        store.apply_command(Command::SetProjectMeta { name: "alternate".into() }).unwrap();
        let other = store.head_commit().to_owned();
        assert!(store.candidate_source(&shared).is_ok());
        store.apply_branch_command(BranchCommand::Switch { name: "main".into() }).unwrap();
        assert!(store.candidate_source(&other).is_err());
        assert_eq!(store.head_commit(), shared);
    }

    #[test]
    fn entry_and_history_must_both_be_valid_and_match() {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("无后缀工程");
        let store = ProjectStore::new(ProjectState::new("Test"));
        store.save_to_dir(&project).unwrap();
        let entry = project.join(crate::MANIFEST_FILE);
        let mut doc: serde_json::Value = read_json(&entry).unwrap();
        assert_eq!(doc["format"], "humhum");
        assert_eq!(ProjectStore::load_from_dir(&project).unwrap().head_commit(), store.head_commit());
        for (key, value) in [("id", serde_json::json!(Uuid::new_v4())), ("format", serde_json::json!("other"))] {
            let old = doc[key].take();
            doc[key] = value;
            fs::write(&entry, encode(&doc).unwrap()).unwrap();
            assert!(ProjectStore::load_from_dir(&project).is_err());
            doc[key] = old;
        }
        fs::rename(&entry,project.join("project.json")).unwrap();
        assert!(ProjectStore::load_from_dir(&project).is_err());
        fs::rename(project.join("project.json"),&entry).unwrap();
        fs::remove_file(project.join(HISTORY_DIR).join("index.json")).unwrap();
        assert!(ProjectStore::load_from_dir(&project).is_err());
    }

    #[test]
    fn archived_audio_survives_source_removal_and_save_as() {
        let work = std::env::temp_dir().join(format!("humhum-history-{}", Uuid::new_v4()));
        fs::create_dir(&work).unwrap();
        let original = work.join("source.wav");
        fs::write(&original, b"history test media").unwrap();
        let project = work.join("original");
        let saved_as = work.join("copy");
        let mut store = ProjectStore::new(ProjectState::new("Audio history"));
        let track_id = TrackId::new();
        store
            .apply_command(Command::Batch {
                commands: vec![
                    Command::AddTrack {
                        track_id,
                        name: "Recording".into(),
                        color: None,
                        kind: TrackKind::Audio,
                        source: SoundSource::None,
                        profile_id: None,
                    },
                    Command::AddClip {
                        track_id,
                        clip: Clip {
                            id: ClipId::new(),
                            name: "Take".into(),
                            start_beat: 0.0,
                            duration_beats: 1.0,
                            muted: false,
                            content: ClipContent::Audio(AudioClip {
                                generation: None,
                                warp: None,
                                file_path: original.to_string_lossy().into_owned(),
                                trim_start_sec: 0.0,
                                gain_db: 0.0,
                                fade_in_ms: 0.0,
                                fade_out_ms: 0.0,
                                source_window: None,
                            }),
                        },
                    },
                ],
            })
            .unwrap();
        let point = store
            .create_checkpoint(CreateCheckpointArgs { persist: false,
                name: "Take".into(),
                description: None,
                target: None,
            })
            .unwrap();
        store
            .apply_command(Command::DeleteTrack { track_id })
            .unwrap();
        store.save_to_dir(&project).unwrap();
        fs::remove_file(original).unwrap();

        let history = ProjectStore::load_from_dir(&project).unwrap();
        history.save_to_dir(&saved_as).unwrap();
        fs::remove_dir_all(project).unwrap();
        let mut copy = ProjectStore::load_from_dir(&saved_as).unwrap();
        let head = copy.head_commit().to_owned();
        let target = HistoryTarget::Commit {
            hash: point.commit.clone(),
        };
        assert_eq!(
            copy.inspect_head_move(&target).unwrap().relation,
            MoveRelation::Backward
        );
        copy.move_head(&target).unwrap();
        assert_eq!(
            copy.inspect_head_move(&HistoryTarget::Commit { hash: head })
                .unwrap()
                .relation,
            MoveRelation::FastForward
        );
        let ClipContent::Audio(audio) = &copy.current_state().tracks[0].clips[0].content else {
            panic!("expected audio");
        };
        assert_eq!(fs::read(saved_as.join(&audio.file_path)).unwrap(), b"history test media");
        copy.apply_branch_command(BranchCommand::Create {
            name: "restored".into(),
            from: Some(humhum_schema::history::BranchOrigin::Commit { hash: point.commit.clone() }),
            switch_to: false,
        })
        .unwrap();
        assert_eq!(copy.active_branch(), "main");
        assert_eq!(copy.head_commit(), point.commit);
        copy.apply_branch_command(BranchCommand::Switch {
            name: "restored".into(),
        })
        .unwrap();
        assert_eq!(copy.head_commit(), point.commit);
        fs::remove_dir_all(work).unwrap();
    }

    #[test]
    fn lazy_history_loads_only_head_and_evicts_snapshots_across_undo_redo_and_save() {
        let dir = tempfile::tempdir().unwrap();
        let package = dir.path().join("eviction");

        let mut store = ProjectStore::with_demo();
        let mut commit_hashes = vec![store.head_commit().to_owned()];
        for idx in 1..=6 {
            store
                .apply_command(Command::SetProjectMeta {
                    name: format!("Revision {idx}"),
                })
                .unwrap();
            commit_hashes.push(store.head_commit().to_owned());
        }
        store.save_to_dir(&package).unwrap();

        let mut reopened = ProjectStore::load_from_dir(&package).unwrap();
        assert_eq!(reopened.current_state().name, "Revision 6");
        assert_eq!(reopened.resident_historical_snapshots(), 0);
        assert_eq!(Arc::strong_count(&reopened.active_head), 1);

        // Undo must load the previous commit on demand and immediately drop the outgoing HEAD snapshot.
        let r6_weak = Arc::downgrade(&reopened.active_head);
        let undone = reopened.undo().unwrap();
        assert_eq!(undone.state.name, "Revision 5");
        drop(undone);
        assert!(
            r6_weak.upgrade().is_none(),
            "outgoing HEAD snapshot must be dropped immediately after undo"
        );
        assert_eq!(reopened.resident_historical_snapshots(), 0);
        assert_eq!(Arc::strong_count(&reopened.active_head), 1);

        // Redo must load Revision 6 on demand and immediately drop Revision 5.
        let r5_weak = Arc::downgrade(&reopened.active_head);
        let redone = reopened.redo().unwrap();
        assert_eq!(redone.state.name, "Revision 6");
        drop(redone);
        assert!(
            r5_weak.upgrade().is_none(),
            "undone snapshot must be dropped immediately after redo"
        );
        assert_eq!(reopened.resident_historical_snapshots(), 0);

        // Jumping HEAD to an older commit also drops the outgoing snapshot immediately.
        let r6_weak_again = Arc::downgrade(&reopened.active_head);
        let jumped = reopened
            .move_head(&HistoryTarget::Commit {
                hash: commit_hashes[1].clone(),
            })
            .unwrap();
        assert_eq!(jumped.state.name, "Revision 1");
        drop(jumped);
        assert!(
            r6_weak_again.upgrade().is_none(),
            "outgoing snapshot must be dropped immediately after history jump"
        );
        assert_eq!(reopened.resident_historical_snapshots(), 0);

        // New in-session edits compact back to disk-backed Archived snapshots on save + compact_saved_history.
        let r7 = reopened
            .apply_command(Command::SetProjectMeta {
                name: "Revision 7".into(),
            })
            .unwrap()
            .state;
        let r7_weak = Arc::downgrade(&r7);
        drop(r7);
        let r8 = reopened
            .apply_command(Command::SetProjectMeta {
                name: "Revision 8".into(),
            })
            .unwrap()
            .state;
        drop(r8);
        assert_eq!(reopened.resident_historical_snapshots(), 1);
        reopened.save_to_dir(&package).unwrap();
        reopened.compact_saved_history(&package).unwrap();
        assert_eq!(reopened.resident_historical_snapshots(), 0);
        assert!(
            r7_weak.upgrade().is_none(),
            "compacting after save must release non-HEAD in-session snapshots"
        );
        assert_eq!(Arc::strong_count(&reopened.active_head), 1);
    }

    #[test]
    fn history_deduplicates_unchanged_clips_across_commits_and_roundtrips_save_as() {
        let dir = tempfile::tempdir().unwrap();
        let dir1 = dir.path().join("dedup1");
        let dir2 = dir.path().join("dedup2");

        let mut store = ProjectStore::with_demo();
        let initial_clips: usize = store.current_state().tracks.iter().map(|t| t.clips.len()).sum();
        assert!(initial_clips >= 2);
        let t0_id = store.current_state().tracks[0].id;
        let t0_clip_id = store.current_state().tracks[0].clips[0].id;

        // 4 mixer/meta commits touch zero clips.
        for db in [-1.0_f32, -2.0, -3.0, -4.0] {
            let mut mixer = store.current_state().tracks[0].mixer.clone();
            mixer.volume_db = db;
            store
                .apply_command(Command::UpdateTrackMixer {
                    track_id: t0_id,
                    mixer,
                })
                .unwrap();
        }
        // 1 note edit modifies only one clip on track 0.
        let mut modified_notes = match &store.current_state().tracks[0].clips[0].content {
            ClipContent::Symbolic(sym) => sym.notes.clone(),
            ClipContent::Audio(_) => panic!("expected symbolic clip"),
        };
        modified_notes[0].pitch = modified_notes[0].pitch.saturating_add(1);
        store
            .apply_command(Command::UpsertNotes {
                track_id: t0_id,
                clip_id: t0_clip_id,
                notes: vec![modified_notes[0].clone()],
            })
            .unwrap();

        store.save_to_dir(&dir1).unwrap();

        let clip_files: Vec<_> = fs::read_dir(dir1.join("history").join("clips"))
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        // Initial clips + 1 modified clip version, NOT 6 commits * initial_clips.
        assert_eq!(clip_files.len(), initial_clips + 1);

        // Snapshots store clip_hashes rather than inline note arrays.
        for entry in fs::read_dir(dir1.join("history").join("snapshots")).unwrap() {
            let txt = fs::read_to_string(entry.unwrap().path()).unwrap();
            assert!(txt.contains("\"clip_hashes\""));
            assert!(!txt.contains("\"pitch\""));
        }

        // Lazy reopen + Save As copies archived clips cleanly.
        let reopened = ProjectStore::load_from_dir(&dir1).unwrap();
        let head_hash = reopened.head_commit().to_owned();
        reopened.save_to_dir(&dir2).unwrap();

        let reopened2 = ProjectStore::load_from_dir(&dir2).unwrap();
        assert_eq!(*reopened2.current_state(), *store.current_state());
        let first_commit_hash = store
            .history(ListProjectHistoryArgs::default())
            .unwrap()
            .commits
            .last()
            .unwrap()
            .hash
            .clone();
        let (_, first_snap) = reopened2
            .historical_state(&HistoryTarget::Commit {
                hash: first_commit_hash.clone(),
            })
            .unwrap();
        assert_ne!(first_snap.tracks[0].clips[0], store.current_state().tracks[0].clips[0]);
        assert_eq!(reopened2.head_commit(), head_hash);

        // Corrupting history clip objects is detected explicitly on SHA-256 verification.
        for entry in fs::read_dir(dir2.join("history").join("clips")).unwrap() {
            fs::write(entry.unwrap().path(), b"{\"corrupted\":true}").unwrap();
        }
        let err = match ProjectStore::load_from_dir(&dir2) {
            Ok(_) => panic!("corrupted history clip must fail verification"),
            Err(err) => err.to_string(),
        };
        assert!(err.contains("history clip content does not match its hash"), "{err}");
    }
}
