use super::{AppHandle, Arc, DesktopState, State, ensure_client, local};
use humhum_api::HumhumClient;
use humhum_schema::{
    BeatRange, Command, NoteId, ProjectVersion,
    agent::{ProposalOperation, ProposalResult},
    command::NotePatch,
    precision::*,
};
use humhum_state::precision::{self as bounds, select};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};
use uuid::Uuid;

pub(super) mod feedback;

#[derive(Serialize, Deserialize)]
struct Entry {
    name: String,
    trial: Option<AuditionVariant>,
    audition_only: bool,
    reused: bool,
    metrics: Option<Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pitch_order: Vec<NoteId>,
    patches: Vec<NotePatch>,
    audio_id: Option<Uuid>,
    lufs: Option<f32>,
    seconds: Option<f64>,
    error: Option<String>,
}
#[derive(Serialize, Deserialize)]
struct Set {
    id: Uuid,
    #[serde(skip_serializing_if = "Option::is_none")]
    rebuilt_from: Option<Uuid>,
    parent: Option<CandidateRef>,
    parent_name: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    parent_mix: Vec<TrialTrack>,
    meter: Option<Vec<humhum_schema::TimeSignaturePoint>>,
    clip_start_beat: Option<f64>,
    track_name: Option<String>,
    bar_start: Option<u32>,
    bar_end: Option<u32>,
    #[serde(default)]
    shared_mix: bool,
    created: u64,
    base: ProjectVersion,
    selection: NoteRegion,
    range: BeatRange,
    solo: bool,
    tempo: Value,
    sources: Value,
    entries: Vec<Entry>,
    votes: Vec<Vote>,
    adoptions: Vec<Value>,
}
#[derive(Serialize, Deserialize)]
struct Vote {
    choice: String,
    order: Vec<usize>,
    matched: bool,
    anonymous: bool,
    reason: String,
    heard: Vec<usize>,
    #[serde(default)]
    at: u64,
}

pub(super) fn folder(root: &Path) -> Result<PathBuf, String> {
    let dir = root.join("variations");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    humhum_paths::reject_link(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}
fn load(dir: &Path, id: Uuid) -> Result<Set, String> {
    let path = dir.join(format!("{id}.json"));
    humhum_paths::reject_link(&path).map_err(|e| e.to_string())?;
    let data: Set = serde_json::from_slice(&std::fs::read(path).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    if data.id != id {
        return Err("候选标识不一致。".into());
    }
    Ok(data)
}

pub(super) fn has_candidate(root: &Path, branch: &str, id: Uuid) -> Result<bool, String> {
    let dir = humhum_paths::resolve_under(root, "variations").map_err(|e| e.to_string())?;
    let path = dir.join(format!("{id}.json"));
    if !path.try_exists().map_err(|e| e.to_string())? {
        return Ok(false);
    }
    Ok(load(&dir, id)?.base.branch == branch)
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
static EPOCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub(super) fn epoch() -> u64 {
    EPOCH.load(std::sync::atomic::Ordering::Acquire)
}
pub(super) fn handoff(root: &Path, branch: &str) -> Result<Value, String> {
    let mut summaries = vec![];
    for s in sets(root, branch)?.iter().take(5) {
        let votes:Vec<_>=s.votes.iter().rev().take(2).map(|v|json!({"choice":v.choice,"reason":v.reason.chars().take(240).collect::<String>(),"matched":v.matched})).collect();
        summaries.push(json!({"id":s.id,"range":s.selection.range,"clip_id":s.selection.clip_id,"track_id":s.selection.track_id,
          "base":s.base,"parent":s.parent,"parent_name":s.parent_name,
          "choices":s.entries.iter().enumerate().map(|(i,e)|json!([i,e.name,e.audio_id])).collect::<Vec<_>>(),
          "preferences_only_for_this_selection":votes,"adoption":s.adoptions.last()}))
    }
    Ok(Value::Array(summaries))
}
fn save(dir: &Path, set: &Set) -> Result<(), String> {
    humhum_paths::write_json(&dir.join(format!("{}.json", set.id)), set)
        .map_err(|e| e.to_string())?;
    EPOCH.fetch_add(1, std::sync::atomic::Ordering::Release);
    Ok(())
}
pub(super) fn audio(root: &Path, id: Uuid) -> Result<Option<PathBuf>, String> {
    let path = folder(root)?.join(format!("{id}.wav"));
    if !path.try_exists().map_err(|e| e.to_string())? {
        return Ok(None);
    }
    humhum_paths::reject_link(&path).map_err(|e| e.to_string())?;
    Ok(Some(path))
}
fn patch_command(selection: &NoteRegion, patches: Vec<NotePatch>) -> Command {
    Command::PatchNotes {
        track_id: selection.track_id,
        clip_id: selection.clip_id,
        patches,
    }
}
fn selected_scope(args: &NoteCandidates) -> NoteRegion {
    NoteRegion {
        track_id: args.track_id,
        clip_id: args.clip_id,
        range: args.range,
        note_ids: args.note_ids.clone(),
        fields: vec![NoteField::Pitch, NoteField::Timing],
    }
}
pub(super) async fn create(
    client: &mut HumhumClient,
    root: &Path,
    base: ProjectVersion,
    args: NoteCandidates,
) -> Result<Value, String> {
    render_group(client, root, base, args, None).await
}

fn bar_at(meter: &[humhum_schema::TimeSignaturePoint], beat: f64) -> u32 {
    let mut bar = 1u32;
    let (mut start, mut width) = (0., 4.);
    for point in meter.iter().take_while(|p| p.beat <= beat) {
        bar = bar.saturating_add(((point.beat - start) / width - 1e-9).ceil() as u32);
        start = point.beat;
        width = 4. * f64::from(point.numerator) / f64::from(point.denominator);
    }
    bar.saturating_add(((beat - start) / width).floor() as u32)
}

// For a melody comparison, give the reference the same monitoring mix. Pure
// sound comparisons intentionally keep an unmodified reference.
fn shared_mix(variants: &[AuditionVariant]) -> bool {
    let Some(first) = variants.first().filter(|v| !v.mix.is_empty()) else {
        return false;
    };
    variants.iter().all(|v| {
        (v.pitches.is_some() || v.transform.is_some()) && v.mix == first.mix
    })
}

impl Set {
    fn reference_mix(&self) -> &[TrialTrack] {
        if self.parent.is_some() {
            return &self.parent_mix;
        }
        if !self.shared_mix {
            return &[];
        }
        self.entries.iter().find_map(|e| e.trial.as_ref())
            .map_or(&[], |v| v.mix.as_slice())
    }
}

struct Reference {
    name: String,
    mix: Vec<TrialTrack>,
    patches: Vec<NotePatch>,
}

async fn parent_reference(
    client: &mut HumhumClient,
    root: &Path,
    base: &ProjectVersion,
    args: &mut NoteCandidates,
    parent: CandidateRef,
    rebuilding: bool,
) -> Result<Reference, String> {
    let group = load(&folder(root)?, parent.candidate_id)
        .map_err(|_| "找不到指定的上轮试听，请重新选择。")?;
    if group.base.branch != base.branch {
        return Err("请切回上轮试听所在的分支。".into());
    }
    if !rebuilding && group.base.session_id != base.session_id {
        return Err("工程已重新打开。请先在当前工程重新试听上一版，再继续修改。".into());
    }
    let previous = &group.selection;
    if previous.track_id != args.track_id || previous.clip_id != args.clip_id
        || previous.range != args.range || previous.note_ids.is_empty()
        || (!args.note_ids.is_empty() && (args.note_ids.len() != previous.note_ids.len()
            || args.note_ids.iter().collect::<HashSet<_>>() != previous.note_ids.iter().collect()))
    {
        return Err("继续改需要沿用上轮的轨道、片段、范围和音符顺序。".into());
    }
    let entry = group.entries.get(parent.index).ok_or("上轮没有这个版本。")?;
    if entry.error.is_some() || entry.audio_id.is_none() {
        return Err("所选版本未成功生成，请选择可试听的版本。".into());
    }
    if group.base != *base {
        let checked = client.proposal_operation(&ProposalOperation::CheckCandidateNotes {
            base: group.base.clone(),
            version: base.clone(),
            selection: previous.clone(),
        }).await.map_err(|e| match e {
            humhum_api::ApiError::Status(status) => status.message().to_owned(),
            other => other.to_string(),
        })?;
        if !matches!(checked, ProposalResult::CandidateNotesChecked) {
            return Err("上轮试听的音符未通过核对。".into());
        }
    }
    let mix = entry.trial.as_ref().map_or_else(|| group.reference_mix(), |trial| trial.mix.as_slice());
    args.note_ids.clone_from(&previous.note_ids);
    args.audition_range.get_or_insert(group.range);
    args.solo |= group.solo;
    for variant in &mut args.variants {
        if variant.mix.is_empty() && (variant.pitches.is_some() || variant.transform.is_some()) {
            variant.mix = mix.to_vec();
        }
    }
    Ok(Reference {
        name: entry.name.clone(),
        mix: mix.to_vec(),
        patches: entry.patches.clone(),
    })
}

async fn render_group(
    client: &mut HumhumClient,
    root: &Path,
    base: ProjectVersion,
    mut args: NoteCandidates,
    rebuilt_from: Option<Uuid>,
) -> Result<Value, String> {
    if !(1..=8).contains(&args.variants.len()) {
        return Err("一次请提供 1 至 8 版。".into());
    }
    let snap = client
        .get_project_state()
        .await
        .map_err(|e| e.to_string())?;
    if snap.project_version != Some(base.clone().into()) {
        return Err("工程已变化，请重读目标。".into());
    }
    let scope = bounds::load(root, &base.branch)?;
    let reference = if let Some(parent) = args.parent {
        parent_reference(client, root, &base, &mut args, parent, rebuilt_from.is_some()).await?
    } else {
        Reference { name: "原版".into(), mix: vec![], patches: vec![] }
    };
    let mut selection = selected_scope(&args);
    select(&snap.state, &mut selection)?;
    if (rebuilt_from.is_some() || args.parent.is_some()) && selection.note_ids != args.note_ids {
        return Err("原音符顺序已变化，无法按原顺序重新试听。请重新选择乐句。".into());
    }
    let parent_state = if reference.patches.is_empty() {
        None
    } else {
        let command = patch_command(&selection, reference.patches.clone());
        let (state, _) = humhum_state::ProjectStore::evaluate_command(&snap.state, command)
            .map_err(|e| e.to_string())?;
        bounds::verify(&scope, &snap.state, &state)?;
        let limit = EditScope { editable: Some(selection.clone()), locked: vec![] };
        bounds::verify(&limit, &snap.state, &state)?;
        Some(state)
    };
    let working = parent_state.as_ref().unwrap_or(&snap.state);
    let mut reference_order = selection.clone();
    if parent_state.is_some() {
        select(working, &mut reference_order)?;
    }
    let track = snap
        .state
        .tracks
        .iter()
        .find(|t| t.id == args.track_id)
        .ok_or("轨道已移除")?;
    let range = args.audition_range.unwrap_or(BeatRange {
        start_beat: (args.range.start_beat - 4.).max(0.),
        end_beat: args.range.end_beat + 4.,
    });
    if range.start_beat < 0.
        || range.start_beat > args.range.start_beat
        || range.end_beat < args.range.end_beat
        || range.end_beat - range.start_beat > 256.
    {
        return Err("试听需要覆盖完整改写区间，最多 256 拍。".into());
    }
    let dir = folder(root)?;
    let meter = &snap.state.global.time_signatures;
    let mut set = Set {
        id: Uuid::new_v4(),
        rebuilt_from,
        parent: args.parent,
        parent_name: args.parent.map(|_| reference.name.clone()),
        parent_mix: reference.mix.clone(),
        meter: Some(meter.clone()),
        clip_start_beat: Some(bounds::clip(&snap.state, &selection)?.0.start_beat),
        track_name: Some(track.name.clone()),
        bar_start: Some(bar_at(meter, selection.range.start_beat)),
        bar_end: Some(bar_at(meter, selection.range.end_beat.next_down())),
        shared_mix: shared_mix(&args.variants)
            && (args.parent.is_none() || args.variants[0].mix == reference.mix),
        created: now_ms(),
        base,
        selection,
        range,
        solo: args.solo,
        tempo: json!(snap.state.global.tempo_map),
        sources: json!(
            snap.state
                .tracks
                .iter()
                .map(|t| json!({"id":t.id,"name":t.name,"mixer":t.mixer,
        "source":t.source,"fx":t.dsp_chain,"sends":t.sends}))
                .collect::<Vec<_>>()
        ),
        entries: vec![],
        votes: vec![],
        adoptions: vec![],
    };
    let prior = sets(root, &set.base.branch)?;
    let reference_mix = if set.parent.is_some() {
        set.parent_mix.as_slice()
    } else {
        args.variants.first().filter(|_| set.shared_mix).map_or(&[][..], |v| v.mix.as_slice())
    };
    for variant in std::iter::once(None).chain(args.variants.iter().map(Some)) {
        let mut entry = Entry {
            name: variant.map_or(&reference.name, |v| &v.name).clone(),
            trial: variant.cloned(),
            audition_only: variant.is_some_and(|v| v.pitches.is_none() && v.transform.is_none()),
            reused: false,
            metrics: None,
            pitch_order: vec![],
            patches: vec![],
            audio_id: None,
            lufs: None,
            seconds: None,
            error: None,
        };
        let attempt: Result<(), String> = async {
            let mut commands = Vec::new();
            if let Some(v) = variant
                && (v.mix.is_empty() || v.pitches.is_some() || v.transform.is_some())
            {
                let changes = bounds::variant(working, &set.selection, v)?;
                let command = patch_command(&set.selection, changes.clone());
                let (preview, _) = humhum_state::ProjectStore::evaluate_command(working, command)
                    .map_err(|e| e.to_string())?;
                bounds::verify(&scope, &snap.state, &preview)?;
                let mut order = set.selection.clone();
                select(&preview, &mut order)?;
                entry.pitch_order = order.note_ids;
                entry.patches = if set.parent.is_some() {
                    bounds::candidate_patches(&snap.state, &preview, &set.selection)?
                } else {
                    changes
                };
            } else {
                entry.patches.clone_from(&reference.patches);
                entry.pitch_order.clone_from(&reference_order.note_ids);
            }
            if !entry.patches.is_empty() {
                commands.push(patch_command(&set.selection, entry.patches.clone()));
            }
            let mix = variant.map_or(reference_mix, |v| v.mix.as_slice());
            if !mix.is_empty() {
                let mut tracks = HashSet::new();
                for item in mix {
                    if !tracks.insert(item.track_id) {
                        return Err("请合并同轨的试听参数。".into());
                    }
                    let t = snap
                        .state
                        .tracks
                        .iter()
                        .find(|t| t.id == item.track_id)
                        .ok_or("找不到实验轨道")?;
                    if let Some(voice) = &item.voice {
                        if !matches!(t.source, humhum_schema::SoundSource::Vocal(_)) {
                            return Err("请在歌声轨上试听歌手。".into());
                        }
                        commands.push(Command::SetTrackSource {
                            track_id: t.id,
                            source: humhum_schema::SoundSource::Vocal(voice.clone()),
                        });
                    }
                    if item.gain_delta_db.is_some() || item.muted.is_some() {
                        let mut mixer = t.mixer.clone();
                        mixer.volume_db += item.gain_delta_db.unwrap_or(0.);
                        mixer.mute = item.muted.unwrap_or(mixer.mute);
                        if args.solo {
                            mixer.solo = t.id == track.id
                        }
                        commands.push(Command::UpdateTrackMixer {
                            track_id: t.id,
                            mixer,
                        });
                    }
                }
            }
            if args.solo {
                for t in &snap.state.tracks {
                    if t.id != track.id && !t.mixer.solo {
                        continue;
                    }
                    if commands
                        .iter()
                        .any(|c| matches!(c,Command::UpdateTrackMixer{track_id,..} if *track_id==t.id))
                    {
                        continue;
                    }
                    let mut mixer = t.mixer.clone();
                    mixer.solo = t.id == track.id;
                    if mixer.solo {
                        mixer.mute = false
                    }
                    commands.push(Command::UpdateTrackMixer {
                        track_id: t.id,
                        mixer,
                    });
                }
            }
            for group in prior.iter().filter(|g| {
                g.base == set.base
                    && g.parent == set.parent
                    && g.range == range
                    && g.selection == set.selection
                    && g.solo == args.solo
                    && (variant.is_some() || g.reference_mix() == reference_mix)
            }) {
                if let Some(old) = group
                    .entries
                    .iter()
                    .find(|e| e.audio_id.is_some() && e.trial == entry.trial && e.patches == entry.patches)
                    && let Some(id) = old.audio_id
                    && audio(root, id)?.is_some()
                {
                    entry.audio_id = Some(id);
                    entry.metrics = old.metrics.clone();
                    entry.reused = true;
                    entry.lufs = old.lufs;
                    entry.seconds = old.seconds;
                    return Ok(());
                }
            }
            let id = Uuid::new_v4();
            let path = dir.join(format!("{id}.wav"));
            let cmd = (!commands.is_empty()).then_some(Command::Batch { commands });
            let render = client
                .render_candidate_excerpt(
                    set.base.clone().into(),
                    cmd.as_ref(),
                    range,
                    path.to_str().ok_or("无效路径")?,
                )
                .await
                .map_err(|e| e.to_string())?;
            if !render.telemetry.integrated_lufs.is_finite() || render.telemetry.integrated_lufs <= -69.9 {
                return Err("试听区间没有可测信号。请检查音源、静音状态及时间范围。".into());
            }
            if render.excerpt_tempo_changed || !render.telemetry.skipped_plugins.is_empty() {
                return Err("音源不完整或速度变化，不能比较。".into());
            }
            entry.metrics = Some(
                json!({"true_peak_dbtp":render.telemetry.true_peak_dbtp,"dynamic_range_lu":render.telemetry.dynamic_range_lu,"render_ms":render.render_ms}),
            );
            entry.lufs = Some(render.telemetry.integrated_lufs);
            entry.seconds = Some(render.telemetry.duration_sec);
            entry.audio_id = Some(id);
            Ok(())
        }
        .await;
        entry.error = attempt.err();
        set.entries.push(entry);
    }
    save(&dir, &set)?;
    let failed = set.entries.iter().filter(|e| e.error.is_some()).count();
    Ok(
        json!({"candidate_id":set.id,"base":set.base,"range":range,"entries":set.entries,"failed":failed,"complete":failed==0,
              "shared_mix":set.shared_mix,"parent":set.parent,"parent_name":set.parent_name,
              "hint":"A listening card appears in chat automatically. Compare the same seconds on each audio_id. Only note changes can be applied. Mix overrides are for listening only."}),
    )
}

pub(super) async fn scope(
    client: &mut HumhumClient,
    version: ProjectVersion,
    update: Option<EditScope>,
    previous: Option<EditScope>,
) -> Result<EditScope, String> {
    let result = client
        .proposal_operation(&ProposalOperation::EditScope {
            version,
            update,
            previous,
        })
        .await
        .map_err(|e| e.to_string())?;
    let ProposalResult::EditScope { scope } = result else {
        return Err("没有返回保护范围。".into());
    };
    Ok(scope)
}

#[tauri::command]
pub(crate) async fn agent_edit_scope(
    desktop: State<'_, Arc<DesktopState>>,
    version: ProjectVersion,
    update: Option<EditScope>,
    previous: Option<EditScope>,
) -> Result<EditScope, String> {
    let mut client = ensure_client(&desktop).await?;
    scope(&mut client, version, update, previous).await
}
#[tauri::command]
pub(crate) async fn agent_create_candidates(
    desktop: State<'_, Arc<DesktopState>>,
    app: AppHandle,
    version: ProjectVersion,
    args: NoteCandidates,
) -> Result<Value, String> {
    let root = local::project_storage(&app, Some(&version.session_id)).await?;
    let mut client = ensure_client(&desktop).await?;
    create(&mut client, &root, version, args).await
}
#[tauri::command]
pub(crate) async fn agent_rebuild_candidates(
    desktop: State<'_, Arc<DesktopState>>,
    app: AppHandle,
    version: ProjectVersion,
    id: Uuid,
) -> Result<Value, String> {
    let root = local::project_storage(&app, Some(&version.session_id)).await?;
    let mut client = ensure_client(&desktop).await?;
    rebuild(&mut client, &root, version, id).await
}

pub(super) async fn rebuild(
    client: &mut HumhumClient,
    root: &Path,
    version: ProjectVersion,
    id: Uuid,
) -> Result<Value, String> {
    let group = load(&folder(root)?, id)?;
    if group.base.branch != version.branch {
        return Err("请切回试听所在分支。".into());
    }
    let args = NoteCandidates {
        parent: group.parent,
        track_id: group.selection.track_id,
        clip_id: group.selection.clip_id,
        note_ids: group.selection.note_ids,
        range: group.selection.range,
        solo: group.solo,
        audition_range: Some(group.range),
        variants: group.entries.into_iter().filter_map(|e| e.trial).collect(),
    };
    if args.note_ids.is_empty() {
        return Err("没有可重新试听的音符。".into());
    }
    render_group(client, root, version, args, Some(group.rebuilt_from.unwrap_or(id))).await
}

#[tauri::command]
pub(crate) async fn agent_candidates(
    app: AppHandle,
    version: ProjectVersion,
    ids: Option<HashSet<Uuid>>,
) -> Result<Value, String> {
    let root = local::project_storage(&app, Some(&version.session_id)).await?;
    let groups = sets(&root, &version.branch)?;
    Ok(Value::Array(groups.into_iter().filter(|g| {
        ids.as_ref().is_none_or(|ids| ids.contains(&g.id)
            || g.rebuilt_from.is_some_and(|id| ids.contains(&id)))
    }).map(|g| {
        json!({
            "id":g.id, "base":g.base, "created":g.created, "selection":g.selection,
            "rebuilt_from":g.rebuilt_from, "parent":g.parent, "parent_name":g.parent_name,
            "track_name":g.track_name, "bar_start":g.bar_start,
            "bar_end":g.bar_end, "range":g.range, "solo":g.solo, "shared_mix":g.shared_mix,
            "entries":g.entries, "adoptions":g.adoptions,
        })
    }).collect()))
}
fn sets(root: &Path, branch: &str) -> Result<Vec<Set>, String> {
    let dir = folder(root)?;
    let mut sets = Vec::new();
    for f in std::fs::read_dir(&dir).map_err(|e| e.to_string())? {
        let path = f.map_err(|e| e.to_string())?.path();
        if path.extension().and_then(|s| s.to_str()) == Some("json")
            && let Some(id) = path
                .file_stem()
                .and_then(|s| s.to_str())
                .and_then(|s| Uuid::parse_str(s).ok())
        {
            let item = load(&dir, id)?;
            if item.base.branch == branch {
                sets.push(item);
            }
        }
    }
    sets.sort_by_key(|s| std::cmp::Reverse(s.created));
    Ok(sets)
}
#[tauri::command]
pub(crate) async fn agent_candidate_audio(
    app: AppHandle,
    instance_id: String,
    id: Uuid,
) -> Result<tauri::ipc::Response, String> {
    let root = local::project_storage(&app, Some(&instance_id)).await?;
    let path = audio(&root, id)?.ok_or("候选试听文件缺失。请重新生成。")?;
    Ok(tauri::ipc::Response::new(
        tokio::fs::read(path).await.map_err(|e| e.to_string())?,
    ))
}
static ACTION: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub(super) fn read_candidates(
    root: &Path,
    branch: &str,
    args: ReadNoteCandidates,
) -> Result<Value, String> {
    let key = args.candidate_id.trim();
    let id = match key.len() {
        8 if key.bytes().all(|b| b.is_ascii_hexdigit()) => None,
        32 | 36 => Some(Uuid::parse_str(key).map_err(|_| "无效的试听组 UUID。")?),
        _ => return Err("请提供试听组的完整 UUID 或前 8 位十六进制字符。".into()),
    };
    let dir = humhum_paths::resolve_under(root, "variations").map_err(|e| e.to_string())?;
    let missing = "当前工程分支找不到这组试听。";
    let mut found = None;
    let mut consider = |id| -> Result<(), String> {
        let group = load(&dir, id).map_err(|_| "无法读取这组试听，请检查记录是否完整。")?;
        if group.base.branch != branch {
            return Ok(());
        }
        if found.is_some() {
            return Err("当前分支有多组试听的前 8 位相同，请提供完整 UUID。".into());
        }
        found = Some(group);
        Ok(())
    };
    if let Some(id) = id {
        if !dir.join(format!("{id}.json")).try_exists().map_err(|e| e.to_string())? {
            return Err(missing.into());
        }
        consider(id)?;
    } else {
        let files = std::fs::read_dir(&dir).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => missing.to_owned(),
            _ => e.to_string(),
        })?;
        let prefix = key.to_ascii_lowercase();
        for file in files {
            let name = file.map_err(|e| e.to_string())?.file_name();
            if let Some(stem) = name.to_str().and_then(|name| name.strip_suffix(".json"))
                && stem.starts_with(&prefix)
                && let Ok(id) = Uuid::parse_str(stem)
            {
                consider(id)?;
            }
        }
    }
    let group = found.ok_or(missing)?;
    let entries: Vec<_> = group.entries.iter().map(|entry| {
        let mix = entry.trial.as_ref().map_or_else(|| group.reference_mix(), |trial| trial.mix.as_slice());
        json!({"name":entry.name,"patches":entry.patches,"pitch_order":entry.pitch_order,
            "mix":mix,"rendered":entry.audio_id.is_some()})
    }).collect();
    Ok(json!({
        "candidate_id": group.id, "base": group.base, "selection": group.selection,
        "parent": group.parent, "parent_name": group.parent_name,
        "audition_range": group.range, "solo": group.solo, "entries": entries,
        "hint": "Historical audition only. For another round use the parent entry's pitch_order if present. Read current notes with get_clip or query_notes before editing. Mix changes were temporary."
    }))
}

// An audition can contain a temporary mix and real note changes. The mix is
// never part of the command, even for saved groups marked audition_only.
fn adoption_patches(entry: &Entry, parent_reference: bool) -> Result<&[NotePatch], String> {
    match &entry.trial {
        Some(trial) if trial.pitches.is_none() && trial.transform.is_none() => {
            Err("这版只试听了音色或混音，没有可采用的音符改动。".into())
        }
        Some(_) if !entry.patches.is_empty() => Ok(&entry.patches),
        None if parent_reference || entry.patches.is_empty() => Ok(&entry.patches),
        _ => Err("试听版本缺少有效的音符改动，请重新生成。".into()),
    }
}

#[tauri::command]
pub(crate) async fn agent_adopt_candidate(
    app: AppHandle,
    desktop: State<'_, Arc<DesktopState>>,
    version: ProjectVersion,
    id: Uuid,
    parts: Vec<(usize, Vec<NoteId>)>,
    lock: bool,
) -> Result<Value, String> {
    let root = local::project_storage(&app, Some(&version.session_id)).await?;
    let mut client = ensure_client(&desktop).await?;
    adopt(&mut client, &root, version, id, parts, lock).await
}

pub(super) async fn adopt(
    client: &mut HumhumClient,
    root: &Path,
    version: ProjectVersion,
    id: Uuid,
    parts: Vec<(usize, Vec<NoteId>)>,
    lock: bool,
) -> Result<Value, String> {
    let _lock = ACTION.lock().await;
    let dir = folder(root)?;
    let mut set = load(&dir, id)?;
    if set.base.session_id != version.session_id || set.base.branch != version.branch {
        return Err("这组试听来自另一次打开的工程或其他分支，请在当前工程重新试听。".into());
    }
    let old = scope(client, version.clone(), None, None).await?;
    let mut seen = HashSet::new();
    let mut patches = vec![];
    for (i, ids) in &parts {
        let entry = set.entries.get(*i).ok_or("方案不存在")?;
        let changes = adoption_patches(entry, *i == 0 && set.parent.is_some())?;
        if audio(root, entry.audio_id.ok_or("方案未渲染成功")?)?.is_none() {
            return Err("缺少候选试听。".into());
        }
        for key in ids {
            if !set.selection.note_ids.contains(key) || !seen.insert(*key) {
                return Err("选择的音符不存在或重复。".into());
            }
            if let Some(p) = changes.iter().find(|p| p.note_id == *key) {
                patches.push(p.clone());
            }
        }
    }
    if seen.is_empty() {
        return Err("请至少选择一个音符。".into());
    }
    if patches.is_empty() {
        return Err("选中的音符与原版相同，没有可采用的改动。".into());
    }
    let changed = patches.len();
    let mut selection = set.selection.clone();
    selection.note_ids.retain(|id| seen.contains(id));
    let ProposalResult::Adopted {
        version: next,
        mut warnings,
    } = client
        .proposal_operation(&ProposalOperation::AdoptNotes {
            base: set.base.clone(),
            version,
            previous: old,
            selection,
            patches,
            lock,
        })
        .await
        .map_err(|e| match e {
            humhum_api::ApiError::Status(status) => status.message().to_owned(),
            other => other.to_string(),
        })?
    else {
        return Err("请核对采纳回执。".into());
    };
    set.adoptions
        .push(json!({"version":next,"parts":parts,"warnings":warnings,"locked":lock&&warnings.is_empty(),"at":now_ms(),"elapsed_ms":now_ms().saturating_sub(set.created)}));
    if let Err(e) = save(&dir, &set) {
        warnings.push(format!("采纳已执行，记录失败：{e}"))
    }
    Ok(json!({"version":next,"changed":changed,"warnings":warnings}))
}

#[test]
fn candidate_read_is_branch_scoped_unambiguous_and_omits_private_details() {
    let root = tempfile::tempdir().unwrap();
    let read = |key: &str| read_candidates(root.path(), "main", ReadNoteCandidates {
        candidate_id: key.to_owned(),
    });
    assert!(read("abcdef01").is_err());
    assert!(!root.path().join("variations").exists());
    let dir = folder(root.path()).unwrap();
    let note = NoteId::new();
    let track = humhum_schema::TrackId::new();
    let first = "abcdef01-0000-4000-8000-000000000001";
    let second = "abcdef01-0000-4000-8000-000000000002";
    let write = |key: &str, branch: &str| {
        let group: Set = serde_json::from_value(json!({
            "id": key, "created": 1, "shared_mix": true,
            "base": {"session_id": "earlier", "branch":branch, "sequence":1,"revision":2,"head_commit":"h"},
            "selection": {
                "track_id":track, "clip_id":humhum_schema::ClipId::new(), "note_ids":[note],
                "range": {"start_beat": 4., "end_beat": 8.}, "fields":["pitch"]
            },
            "range":{"start_beat":0., "end_beat":8.}, "solo":false,
            "sources":{"secret":"private metadata"}, "tempo":[], "adoptions":[], "votes":[],
            "entries":[
                {"name":"原版", "patches":[], "audition_only":false, "reused":false},
                {"name":"B", "patches":[{"note_id":note,"pitch":64}], "audition_only":true,
                    "reused":true, "metrics":{"debug":"private metadata"}, "error":"private metadata",
                    "trial":{"name":"B","pitches":[64],"mix":[{"track_id":track,"gain_delta_db":-15.0}]}}
            ]
        })).unwrap();
        save(&dir, &group).unwrap();
    };
    write(first, "main");
    write(second, "alternate");
    assert!(read(second).is_err());
    let result = read("ABCDEF01").unwrap();
    assert_eq!(result["candidate_id"], first);
    assert_eq!(result["selection"]["note_ids"][0], json!(note));
    assert_eq!(result["entries"][1]["patches"][0]["pitch"], 64);
    assert_eq!(result["entries"][0]["mix"][0]["gain_delta_db"], -15.0);
    assert_eq!(result["entries"][0]["mix"], result["entries"][1]["mix"]);
    assert!(!result.to_string().contains("private metadata"));
    assert!(read("abc").is_err());
    assert!(read("../file1").is_err());
    write(second, "main");
    assert!(read("abcdef01").unwrap_err().contains("完整 UUID"));
    assert_eq!(read(first).unwrap(), result);
}

#[test]
fn reference_mix_and_bar_labels_follow_the_audition_source() {
    let track = humhum_schema::TrackId::new();
    let mut a: AuditionVariant = serde_json::from_value(json!({
        "name": "A", "pitches": [71], "mix": [{"track_id":track,"gain_delta_db":-15.0}]
    })).unwrap();
    let mut b = a.clone();
    b.name = "B".into();
    b.pitches = Some(vec![64]);
    assert!(shared_mix(&[a.clone(), b.clone()]));
    b.mix[0].gain_delta_db = Some(-5.);
    assert!(!shared_mix(&[a.clone(), b]));
    a.pitches = None;
    assert!(!shared_mix(&[a]));
    assert_eq!(bar_at(&[], 96.), 25);
    assert_eq!(bar_at(&[], 128_f64.next_down()), 32);
    let meter = [humhum_schema::TimeSignaturePoint { beat: 8., numerator: 3, denominator: 4 }];
    assert_eq!(bar_at(&meter, 11_f64.next_down()), 3);
    assert_eq!(bar_at(&meter, 11.), 4);
}

#[test]
fn mixed_auditions_only_offer_note_changes_for_adoption() {
    let mut entry: Entry = serde_json::from_value(json!({
        "name": "B", "audition_only": true, "reused": false,
        "trial": {
            "name": "B", "pitches": [67],
            "mix": [{"track_id": humhum_schema::TrackId::new(), "gain_delta_db": -15.0}]
        },
        "patches": [{"note_id": NoteId::new(), "pitch": 67}]
    })).unwrap();
    let changes = adoption_patches(&entry, false).unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].pitch, Some(67));
    entry.trial.as_mut().unwrap().pitches = None;
    assert!(adoption_patches(&entry, false).is_err());
    entry.patches.clear();
    assert!(adoption_patches(&entry, false).is_err());
}

#[cfg(test)]
pub(super) fn qualified(root: &Path, r: &NoteRegion) -> Result<bool, String> {
    for group in sets(root, "main")? {
        let mut versions = HashSet::new();
        if group.selection.track_id != r.track_id
            || group.selection.clip_id != r.clip_id
            || group.entries.len() != 4
            || group.selection.range != r.range
        {
            continue;
        }
        for (i, e) in group.entries.iter().enumerate() {
            if e.audio_id.is_none()
                || e.lufs.is_none_or(|l| l < -69.)
                || e.audition_only
                || (i > 0 && e.patches.is_empty())
                || e.patches.iter().any(|p| {
                    p.pitch.is_none()
                        || p.start_beat.is_some()
                        || p.duration_beats.is_some()
                        || p.velocity.is_some()
                })
            {
                continue;
            }
            versions.insert(json!(e.patches).to_string());
        }
        if versions.len() == 4 {
            return Ok(true);
        }
    }
    Ok(false)
}
