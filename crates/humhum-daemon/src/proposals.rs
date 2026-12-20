use crate::service::SharedDaemonState;
use humhum_api::{client::ProjectGuard, pb::ProjectVersion};
use humhum_schema::{Command, ProjectState, agent::{ProposalOperation, ProposalResult, SavedProposal}};
use std::{fs, path::{Path, PathBuf}};
use tonic::Status;
use uuid::Uuid;

pub(crate) fn operate(
    shared: &SharedDaemonState,
    guard: Option<&ProjectGuard>,
    operation: ProposalOperation,
) -> Result<ProposalResult, Status> {
    let (project, version, path) = {
        let core = shared.core.lock().map_err(internal)?;
        core.check_guard(guard)?;
        (core.store.current_state(), core.project_version(), core.paths()?)
    };
    if let ProposalOperation::CheckCandidateNotes { base, version: expected, selection } = operation {
        if ProjectVersion::from(expected) != version || base.branch != version.branch {
            return Err(Status::failed_precondition("试听工程或分支已变化，请刷新。"));
        }
        let store = {
            let core = shared.core.lock().map_err(internal)?;
            core.check_version(Some(&version))?;
            core.store.clone()
        };
        let source = store.candidate_source(&base.head_commit)
            .map_err(|_| Status::failed_precondition("找不到原试听的来源版本，请重新生成。"))?;
        humhum_state::precision::verify_candidate_notes(&source, &project, &selection)
            .map_err(Status::failed_precondition)?;
        return Ok(ProposalResult::CandidateNotesChecked);
    }
    if let ProposalOperation::EditScope {
        version: expected,
        mut update,
        previous,
    } = operation
    {
        if ProjectVersion::from(expected) != version {
            return Err(Status::failed_precondition(
                "工程版本已变化，请重新确认选区。",
            ));
        }
        let dir = path.agent();
        let mut scope = humhum_state::precision::load(&dir, &version.branch)
            .map_err(Status::failed_precondition)?;
        humhum_state::precision::locate_locks(&project, &mut scope);
        if let Some(ref mut next) = update {
            if previous.as_ref() != Some(&scope) {
                return Err(Status::failed_precondition("编辑保护已变化，请刷新。"));
            }
            if let Some(r) = &mut next.editable {
                humhum_state::precision::select(&project, r).map_err(Status::invalid_argument)?
            }
            for r in &mut next.locked {
                humhum_state::precision::select(&project, r).map_err(Status::invalid_argument)?
            }
            humhum_state::precision::locate_locks(&project, next);
            humhum_state::precision::save(&dir, &version.branch, next).map_err(Status::internal)?;
        }
        return Ok(ProposalResult::EditScope {
            scope: update.unwrap_or(scope),
        });
    }
    if humhum_state::manifest_id(path.root()).map_err(internal)? != project.id {
        return Err(Status::failed_precondition("saved directory does not belong to the active project"));
    }
    let root = path.resolve("proposals").map_err(internal)?;
    match operation {
        ProposalOperation::CheckCandidateNotes { .. } | ProposalOperation::AdoptNotes { .. }
        | ProposalOperation::EditScope { .. } => Err(Status::internal("invalid scope request")),
        ProposalOperation::Save { proposal, a_path, b_path } => {
            if ProjectVersion::from(proposal.base.clone()) != version {
                return Err(Status::failed_precondition("proposal base version changed"));
            }
            let command = selected_command(&proposal, &proposal.selection)?;
            let (candidate, _) = humhum_state::ProjectStore::new((*project).clone()).preview_command(command)
                .map_err(|error| Status::invalid_argument(error.to_string()))?;
            if proposal.independent_candidate_seconds.is_some() != (candidate.global.tempo_map != project.global.tempo_map) {
                return Err(Status::invalid_argument("proposal playback timing must match the selected tempo edit"));
            }
            let excerpt = |file: &str| {
                if !file.starts_with("agent/") || !file.ends_with(".wav") {
                    return Err(Status::invalid_argument("提案试听须引用当前工程的 Agent 音频"));
                }
                path.resolve(file).map_err(|e| Status::invalid_argument(e.to_string()))
            };
            save(&root, &proposal, &project, &excerpt(&a_path)?, &excerpt(&b_path)?)?;
            Ok(ProposalResult::Saved { id: proposal.id })
        }
        ProposalOperation::List => {
            let entries = match fs::read_dir(&root) {
                Ok(entries) => entries,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(ProposalResult::List { proposals: vec![] }),
                Err(error) => return Err(internal(error)),
            };
            let mut proposals = Vec::new();
            for entry in entries {
                let entry = entry.map_err(internal)?;
                if let Ok(id) = entry.file_name().to_string_lossy().parse()
                    && !directory(&root, id)?.join("applied.json").is_file()
                {
                    proposals.push(read_proposal(&root, id)?);
                }
            }
            proposals.sort_by(|a, b| a.summary.cmp(&b.summary).then(a.id.cmp(&b.id)));
            Ok(ProposalResult::List { proposals })
        }
        ProposalOperation::Audio { id, candidate } => {
            read_proposal(&root, id)?;
            let file = if candidate { "b.wav" } else { "a.wav" };
            let relative = format!("proposals/{id}/{file}");
            if !path.resolve(&relative).map_err(internal)?.is_file() {
                return Err(Status::not_found("saved proposal audio is missing"));
            }
            Ok(ProposalResult::Audio { path: relative })
        }
        ProposalOperation::Prepare { id, selection, target_branch } => {
            let proposal = read_proposal(&root, id)?;
            if directory(&root, id)?.join("applied.json").is_file() {
                return Err(Status::failed_precondition("proposal has already been applied"));
            }
            if version.branch != target_branch.as_deref().unwrap_or(&proposal.base.branch) {
                return Err(Status::failed_precondition("confirm the current branch as the target before refreshing the proposal"));
            }
            let snapshot = fs::read(directory(&root, id)?.join("base.json")).map_err(internal)?;
            let base: ProjectState = serde_json::from_slice(&snapshot).map_err(internal)?;
            let command = selected_command(&proposal, &selection)?;
            let core = shared.core.lock().map_err(internal)?;
            core.check_version(Some(&version))?;
            let (candidate, _) = core.store.preview_rebased_command(&base, command.clone())
                .map_err(|error| Status::failed_precondition(error.to_string()))?;
            if candidate == *core.store.current_state() {
                return Err(Status::failed_precondition("the selected changes are already present in the project"));
            }
            Ok(ProposalResult::Prepared { version: version.into(), command: Box::new(command), range: proposal.range })
        }
        ProposalOperation::Complete { id, version: committed } => {
            read_proposal(&root, id)?;
            if version.session_id != committed.session_id || version.branch != committed.branch
                || version.sequence < committed.sequence
            {
                return Err(Status::failed_precondition("proposal commit belongs to a different project version"));
            }
            let dir = directory(&root, id)?;
            let mut marker = tempfile::NamedTempFile::new_in(&dir).map_err(internal)?;
            serde_json::to_writer(marker.as_file_mut(), &committed).map_err(internal)?;
            marker.persist(dir.join("applied.json")).map_err(internal)?;
            Ok(ProposalResult::Completed)
        }
    }
}

fn selected_command(proposal: &SavedProposal, selection: &[usize]) -> Result<Command, Status> {
    if selection.is_empty() || selection.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err(Status::invalid_argument("select distinct proposal groups in order"));
    }
    let mut commands = Vec::new();
    for index in selection {
        let group = proposal.groups.get(*index).ok_or_else(|| Status::invalid_argument("unknown proposal group"))?;
        commands.extend(group.commands.iter().cloned());
    }
    Ok(Command::Batch { commands })
}

fn directory(root: &Path, id: Uuid) -> Result<PathBuf, Status> {
    let dir = humhum_paths::resolve_under(root, &id.to_string()).map_err(internal)?;
    if dir.exists() {
        for file in ["applied.json", "base.json", "proposal.json"] {
            humhum_paths::resolve_under(&dir, file).map_err(internal)?;
        }
    }
    Ok(dir)
}

fn read_proposal(root: &Path, id: Uuid) -> Result<SavedProposal, Status> {
    let bytes = fs::read(directory(root, id)?.join("proposal.json")).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound { Status::not_found("saved proposal is missing") }
        else { internal(error) }
    })?;
    let proposal: SavedProposal = serde_json::from_slice(&bytes).map_err(internal)?;
    if proposal.id != id {
        return Err(Status::failed_precondition("saved proposal ID does not match its directory"));
    }
    Ok(proposal)
}

fn save(root: &Path, proposal: &SavedProposal, base: &ProjectState, a: &Path, b: &Path) -> Result<(), Status> {
    let a_format = wav_format(a)?;
    let b_format = wav_format(b)?;
    let duration_matches = |seconds: f64, frames: u32| seconds.is_finite() && seconds > 0.0 && frames > 0 &&
        (seconds * f64::from(a_format.0.sample_rate) - f64::from(frames)).abs() <= 1.0;
    if a_format.0 != b_format.0 || a_format.0.channels != 2
        || !proposal.a_lufs.is_finite() || !proposal.b_lufs.is_finite()
        || !duration_matches(proposal.seconds, a_format.1)
        || !proposal.independent_candidate_seconds.map_or(a_format.1 == b_format.1, |seconds| duration_matches(seconds, b_format.1))
    {
        return Err(Status::invalid_argument("proposal audio must contain two stereo excerpts matching their reported durations"));
    }
    fs::create_dir_all(root).map_err(internal)?;
    let target = directory(root, proposal.id)?;
    if target.exists() {
        return Err(Status::already_exists("proposal already saved"));
    }
    let staged = tempfile::tempdir_in(root).map_err(internal)?;
    fs::copy(a, staged.path().join("a.wav")).map_err(internal)?;
    fs::copy(b, staged.path().join("b.wav")).map_err(internal)?;
    for (name, json) in [("proposal.json", serde_json::to_vec(proposal)), ("base.json", serde_json::to_vec(base))] {
        fs::write(staged.path().join(name), json.map_err(internal)?).map_err(internal)?;
    }
    humhum_paths::publish_directory(staged.path(), &target).map_err(internal)?;
    Ok(())
}

fn wav_format(path: &Path) -> Result<(hound::WavSpec, u32), Status> {
    let wav = hound::WavReader::open(path).map_err(|error| Status::invalid_argument(error.to_string()))?;
    Ok((wav.spec(), wav.duration()))
}

fn internal(error: impl std::fmt::Display) -> Status {
    Status::internal(error.to_string())
}
