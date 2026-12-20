use super::local;
use humhum_api::{HumhumClient, pb::ProjectVersion};
use humhum_schema::{BeatRange, Command, agent::{ProposalOperation, ProposalResult, SavedProposal}, command::ProjectEditGroup, history::HistoryTarget};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, path::{Path, PathBuf}, sync::{Arc, LazyLock}};
use tauri::{AppHandle, State};
use uuid::Uuid;
use crate::{DesktopState, ensure_client};

#[derive(Clone, Copy, Serialize)]
pub(crate) struct Excerpt {
    id: Uuid,
    lufs: f32,
    seconds: f64,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    tempo_changed: bool,
}

#[derive(Serialize)]
pub(super) struct Comparison {
    #[serde(skip_serializing_if = "Option::is_none")]
    a: Option<Excerpt>,
    #[serde(skip_serializing_if = "Option::is_none")]
    b: Option<Excerpt>,
    #[serde(skip_serializing_if = "Option::is_none")]
    a_error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    b_error: Option<String>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AuditionSide { A, B }

pub(super) struct Audition {
    id: Uuid,
    pub groups: Vec<ProjectEditGroup>,
    pub range: BeatRange,
    reference: Option<Excerpt>,
    candidates: HashMap<Vec<usize>, Excerpt>,
}

impl Audition {
    pub(super) fn new(groups: Vec<ProjectEditGroup>, range: BeatRange) -> Self {
        Self { id: Uuid::new_v4(), groups, range, reference: None, candidates: HashMap::new() }
    }

    pub(super) fn command(&self, selected: &[usize]) -> Result<Command, String> {
        if selected.is_empty() || selected.windows(2).any(|pair| pair[0] >= pair[1]) {
            return Err("请选择至少一组修改。".into());
        }
        let mut commands = Vec::new();
        for index in selected {
            let group = self.groups.get(*index).ok_or("提案中的修改项不存在。")?;
            commands.extend(group.commands.iter().cloned());
        }
        Ok(Command::Batch { commands })
    }

    pub(super) fn approved_command(&self, selected: &[usize]) -> Option<Command> {
        self.reference?;
        self.candidates.get(selected)?;
        self.command(selected).ok()
    }

    pub(super) async fn render(
        &mut self,
        mut client: HumhumClient,
        storage: &Path,
        version: ProjectVersion,
        selected: Vec<usize>,
        regenerate: Option<AuditionSide>,
    ) -> Result<Comparison, String> {
        let command = self.command(&selected)?;
        let storage = storage.join("proposal-audio");
        tokio::fs::create_dir_all(&storage).await.map_err(|error| error.to_string())?;
        match regenerate {
            Some(AuditionSide::A) => self.reference = None,
            Some(AuditionSide::B) => { self.candidates.remove(&selected); }
            None => {}
        }
        let mut a_error = None;
        let mut b_error = None;
        if self.reference.is_none() {
            match render_excerpt(&mut client, &storage, version.clone(), None, self.range).await {
                Ok(reference) => self.reference = Some(reference),
                Err(error) => a_error = Some(error),
            }
        }
        if !self.candidates.contains_key(&selected) {
            match render_excerpt(&mut client, &storage, version, Some(&command), self.range).await {
                Ok(candidate) => { self.candidates.insert(selected.clone(), candidate); }
                Err(error) => b_error = Some(error),
            }
        }
        Ok(Comparison { a: self.reference, b: self.candidates.get(&selected).copied(), a_error, b_error })
    }

    pub(super) async fn save(
        &self,
        mut client: HumhumClient,
        storage: &Path,
        version: ProjectVersion,
        summary: &str,
        selected: Vec<usize>,
    ) -> Result<Uuid, String> {
        let (Some(a), Some(b)) = (self.reference, self.candidates.get(&selected)) else {
            return Err("请先生成与当前勾选项一致的试听。".into());
        };
        let active = client.get_workspace().await.map_err(|e| e.to_string())?.active.ok_or("未打开工程")?;
        let path = |id| humhum_paths::relative_to(Path::new(&active.root),
            &storage.join("proposal-audio").join(format!("{id}.wav"))).map_err(|e|e.to_string());
        let result = client.proposal_operation(&ProposalOperation::Save {
            proposal: SavedProposal {
                id: self.id, summary: summary.into(), base: version.into(), range: self.range,
                groups: self.groups.clone(), selection: selected,
                a_lufs: a.lufs, b_lufs: b.lufs, seconds: a.seconds,
                independent_candidate_seconds: b.tempo_changed.then_some(b.seconds),
            },
            a_path: path(a.id)?, b_path: path(b.id)?,
        }).await.map_err(|error| error.to_string())?;
        match result {
            ProposalResult::Saved { id } => Ok(id),
            _ => Err("未取得保存提案的回执。".into()),
        }
    }
}

async fn render_excerpt(
    client: &mut HumhumClient,
    storage: &Path,
    version: ProjectVersion,
    command: Option<&Command>,
    range: BeatRange,
) -> Result<Excerpt, String> {
    let id = Uuid::new_v4();
    let path = storage.join(format!("{id}.wav"));
    let result = client.render_proposal_excerpt(version, command, range,
        path.to_str().ok_or("试听文件路径无效。")?).await.map_err(|error| error.to_string())?;
    Ok(Excerpt { id, lufs: result.telemetry.integrated_lufs, seconds: result.telemetry.duration_sec,
        tempo_changed: result.excerpt_tempo_changed })
}

#[tauri::command]
pub(crate) async fn read_agent_proposal_audio(
    app: AppHandle,
    session_id: Uuid,
    id: Uuid,
) -> Result<tauri::ipc::Response, String> {
    let path = proposal_audio_dir(&app, session_id).await?.join(format!("{id}.wav"));
    let bytes = tokio::fs::read(path).await.map_err(|error| format!("无法读取提案试听：{error}"))?;
    Ok(tauri::ipc::Response::new(bytes))
}

async fn proposal_audio_dir(app: &AppHandle, session_id: Uuid) -> Result<PathBuf, String> {
    Ok(local::project_storage(app,None).await?.join("tool-results").join(session_id.to_string())
        .join("listen-renders").join("proposal-audio"))
}

#[tauri::command]
pub(crate) async fn rerender_committed_proposal_audio(
    app: AppHandle, desktop: State<'_, Arc<DesktopState>>, session_id: Uuid,
    commit: String, range: BeatRange,
) -> Result<Excerpt, String> {
    let mut client = ensure_client(&desktop).await?;
    let version = client.get_agent_status().await.map_err(|error| error.to_string())?.version
        .ok_or("当前工程缺少版本。")?;
    let id = Uuid::new_v4();
    let storage = proposal_audio_dir(&app, session_id).await?;
    tokio::fs::create_dir_all(&storage).await.map_err(|error| error.to_string())?;
    let path = storage.join(format!("{id}.wav"));
    let result = client.with_project_binding(version, id.to_string())
        .render_history_excerpt(&HistoryTarget::Commit { hash: commit }, range,
            path.to_str().ok_or("试听文件路径无效。")?).await.map_err(|error| error.to_string())?;
    Ok(Excerpt { id, lufs: result.telemetry.integrated_lufs, seconds: result.telemetry.duration_sec, tempo_changed: false })
}

#[derive(Serialize)]
pub(crate) struct SavedProposalView {
    id: Uuid,
    summary: String,
    branch: String,
    range: BeatRange,
    groups: Vec<String>,
    selection: Vec<usize>,
    a_lufs: f32,
    b_lufs: f32,
    seconds: f64,
    independent_candidate_seconds: Option<f64>,
}

#[tauri::command]
pub(crate) async fn list_saved_proposals(desktop: State<'_, Arc<DesktopState>>) -> Result<Vec<SavedProposalView>, String> {
    let mut client = ensure_client(&desktop).await?;
    let result = client.proposal_operation(&ProposalOperation::List).await.map_err(|error| error.to_string())?;
    let ProposalResult::List { proposals } = result else { return Err("未取得工程提案清单。".into()); };
    Ok(proposals.into_iter().map(|proposal| SavedProposalView {
        id: proposal.id, summary: proposal.summary, branch: proposal.base.branch,
        range: proposal.range, groups: proposal.groups.into_iter().map(|group| group.summary).collect(),
        selection: proposal.selection, a_lufs: proposal.a_lufs, b_lufs: proposal.b_lufs, seconds: proposal.seconds,
        independent_candidate_seconds: proposal.independent_candidate_seconds,
    }).collect())
}

#[tauri::command]
pub(crate) async fn read_saved_proposal_audio(
    desktop: State<'_, Arc<DesktopState>>, id: Uuid, candidate: bool,
) -> Result<tauri::ipc::Response, String> {
    let mut client = ensure_client(&desktop).await?;
    let active = client.get_workspace().await.map_err(|e|e.to_string())?.active.ok_or("未打开工程")?;
    let version = client.get_agent_status().await.map_err(|e|e.to_string())?.version.ok_or("未打开工程")?;
    if version.session_id != active.instance_id { return Err("工程已切换".into()); }
    let result = client.with_project_binding(version, id.to_string()).proposal_operation(&ProposalOperation::Audio { id, candidate }).await.map_err(|error| error.to_string())?;
    let ProposalResult::Audio { path } = result else { return Err("未取得保存的提案音频。".into()); };
    let path = humhum_paths::resolve_under(Path::new(&active.root), &path).map_err(|e| e.to_string())?;
    let bytes = tokio::fs::read(path).await.map_err(|error| format!("无法读取提案试听：{error}"))?;
    Ok(tauri::ipc::Response::new(bytes))
}

struct PreparedReview {
    token: Uuid,
    version: ProjectVersion,
    selection: Vec<usize>,
    command: Command,
    a: Option<Excerpt>,
    b: Option<Excerpt>,
}

static PREPARED: LazyLock<tokio::sync::Mutex<HashMap<Uuid, PreparedReview>>> =
    LazyLock::new(|| tokio::sync::Mutex::new(HashMap::new()));

#[derive(Serialize)]
pub(crate) struct RefreshedReview {
    token: Uuid,
    version: ProjectVersion,
    diffs: Vec<humhum_schema::StateDiffEvent>,
    review: humhum_schema::ApprovalReview,
    comparison: Comparison,
}

#[tauri::command]
pub(crate) async fn refresh_saved_proposal(
    app: AppHandle, desktop: State<'_, Arc<DesktopState>>, id: Uuid, selection: Vec<usize>,
    target_branch: String, regenerate: Option<AuditionSide>,
) -> Result<RefreshedReview, String> {
    let previous = PREPARED.lock().await.remove(&id);
    let mut client = ensure_client(&desktop).await?;
    let result = client.proposal_operation(&ProposalOperation::Prepare { id, selection: selection.clone(), target_branch: Some(target_branch) })
        .await.map_err(|error| error.to_string())?;
    let ProposalResult::Prepared { version, command, range } = result else { return Err("未取得经过校验的提案。".into()); };
    let version: ProjectVersion = version.into();
    let (diffs, review) = client.preview_approval(&command, version.clone()).await.map_err(|error| error.to_string())?;
    let path = proposal_audio_dir(&app, id).await?;
    tokio::fs::create_dir_all(&path).await.map_err(|error| error.to_string())?;
    let (mut a, mut b) = match previous {
        Some(prev) if regenerate.is_some() && prev.version == version && prev.selection == selection => (prev.a, prev.b),
        _ => (None, None),
    };
    match regenerate {
        Some(AuditionSide::A) => a = None,
        Some(AuditionSide::B) => b = None,
        None => {}
    }
    let mut a_error = None;
    let mut b_error = None;
    if a.is_none() {
        match render_excerpt(&mut client, &path, version.clone(), None, range).await {
            Ok(excerpt) => a = Some(excerpt),
            Err(error) => a_error = Some(error),
        }
    }
    if b.is_none() {
        match render_excerpt(&mut client, &path, version.clone(), Some(&command), range).await {
            Ok(excerpt) => b = Some(excerpt),
            Err(error) => b_error = Some(error),
        }
    }
    let token = Uuid::new_v4();
    PREPARED.lock().await.insert(id, PreparedReview {
        token,
        version: version.clone(),
        selection,
        command: *command,
        a,
        b,
    });
    Ok(RefreshedReview { token, version, diffs, review, comparison: Comparison { a, b, a_error, b_error } })
}

#[tauri::command]
pub(crate) async fn apply_saved_proposal(
    desktop: State<'_, Arc<DesktopState>>, id: Uuid, token: Uuid,
) -> Result<Option<String>, String> {
    let mut prepared = PREPARED.lock().await;
    let review = prepared.get(&id).filter(|review| review.token == token)
        .ok_or("请重新生成与当前勾选项一致的试听。")?;
    if review.a.is_none() || review.b.is_none() {
        return Err("请先确保 A、B 两侧试听均已生成成功。".into());
    }
    let mut client = ensure_client(&desktop).await?;
    let receipt = client.execute_command_at(&review.command, Some(review.version.clone()), &token.to_string())
        .await.map_err(|error| error.to_string())?;
    prepared.remove(&id);
    let warning = if let Some(version) = receipt.project_version {
        client.proposal_operation(&ProposalOperation::Complete { id, version: version.into() }).await.err()
            .map(|error| format!("已提交工程修改，保存采纳回执失败：{error}"))
    } else {
        Some("已提交工程修改，回执缺少工程版本。".into())
    };
    Ok(warning)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approval_uses_only_the_rendered_groups_in_their_original_order() {
        let edit = |name: &str| Command::SetProjectMeta { name: name.into() };
        let mut proposal = Audition::new(
            ["first", "second", "third"].into_iter().map(|name| ProjectEditGroup {
                summary: name.into(), commands: vec![edit(name)],
            }).collect(),
            BeatRange { start_beat: 0.0, end_beat: 4.0 },
        );
        assert!(proposal.approved_command(&[0, 2]).is_none());
        assert!(proposal.command(&[2, 0]).is_err());
        assert!(proposal.command(&[0, 0]).is_err());
        assert!(proposal.command(&[3]).is_err());
        let candidate = Excerpt { id: Uuid::new_v4(), lufs: -18.0, seconds: 2.0, tempo_changed: true };
        proposal.candidates.insert(vec![0, 2], candidate);
        assert!(proposal.approved_command(&[0, 2]).is_none());
        proposal.reference = Some(Excerpt { tempo_changed: false, ..candidate });
        assert_eq!(proposal.approved_command(&[0, 2]), Some(Command::Batch { commands: vec![edit("first"), edit("third")] }));
        assert!(proposal.approved_command(&[0, 1, 2]).is_none());
    }
}
