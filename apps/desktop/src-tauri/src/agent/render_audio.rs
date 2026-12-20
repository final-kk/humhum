mod review;
use super::{local, media::MAX_PREVIEW_BYTES, precision};
use humhum_api::HumhumClient;
use humhum_schema::{BeatRange, agent::AgentRenderArgs};
pub(super) use review::bar_range;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use uuid::Uuid;

#[derive(Serialize, Deserialize)]
struct Asset {
    name: String,
    directory: Uuid,
    track_id: Option<humhum_schema::TrackId>,
}

pub(super) struct ScratchRender {
    directory: PathBuf,
    retained: bool,
}

impl ScratchRender {
    pub(super) async fn new(storage: &Path) -> Result<Self, String> {
        let directory = storage.join("audio").join(Uuid::new_v4().to_string());
        tokio::fs::create_dir_all(&directory)
            .await
            .map_err(|e| e.to_string())?;
        Ok(Self {
            directory,
            retained: false,
        })
    }

    fn id(&self) -> Result<Uuid, String> {
        self.path()
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.parse().ok())
            .ok_or_else(|| "无法定位生成的渲染文件。".into())
    }

    pub(super) fn path(&self) -> &Path {
        &self.directory
    }
}

impl Drop for ScratchRender {
    fn drop(&mut self) {
        if !self.retained {
            let _ = fs::remove_dir_all(&self.directory);
        }
    }
}

pub(super) async fn find_asset(
    storage: &Path,
    id: Uuid,
) -> Result<Option<(PathBuf, String)>, String> {
    let record = match humhum_paths::resolve_under(storage, &format!("assets/{id}.json")) {
        Ok(path) => path,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    let record = match tokio::fs::File::open(record).await {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    const MAX_RECORD_BYTES: u64 = 1024 * 1024;
    let mut bytes = Vec::new();
    record
        .take(MAX_RECORD_BYTES + 1)
        .read_to_end(&mut bytes)
        .await
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_RECORD_BYTES {
        return Err("渲染音频索引过大。".into());
    }
    let asset: Asset = serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
    let relative = match asset.track_id {
        Some(id) => format!("audio/{}/stems/{id}.wav", asset.directory),
        None => format!("audio/{}/audio.wav", asset.directory),
    };
    let path = humhum_paths::resolve_under(storage, &relative).map_err(|e| e.to_string())?;
    Ok(Some((path, asset.name)))
}

async fn open_preview(directory: &Path, id: Uuid) -> Result<(tokio::fs::File, usize), String> {
    let (path, _) = find_asset(directory, id).await?.ok_or_else(|| {
        format!("本会话找不到渲染音频 {id}。请使用 render_and_analyze 返回的音频 ID。")
    })?;
    let mut file = tokio::fs::File::open(path)
        .await
        .map_err(|e| format!("无法打开渲染音频 {id}，请重新渲染。{e}"))?;
    let info = file.metadata().await.map_err(|e| e.to_string())?;
    if !info.is_file() || info.len() < 44 {
        return Err("渲染音频无效，请重新渲染。".into());
    }
    if info.len() > MAX_PREVIEW_BYTES {
        return Err("渲染音频超过单次试听大小限制，请选择较短的拍段重新渲染。".into());
    }
    let mut header = [0; 12];
    file.read_exact(&mut header)
        .await
        .map_err(|e| e.to_string())?;
    if !header.starts_with(b"RIFF") || &header[8..] != b"WAVE" {
        return Err("渲染音频不是有效的 WAV 文件。".into());
    }
    Ok((file, info.len() as usize))
}

async fn session_audio(storage: &Path, session_id: Uuid, id: Uuid) -> Result<Vec<u8>, String> {
    let directory = humhum_paths::resolve_under(
        storage,
        &format!("tool-results/{session_id}/listen-renders"),
    )
    .map_err(|e| e.to_string())?;
    let (mut file, size) = open_preview(&directory, id).await?;
    file.rewind().await.map_err(|e| e.to_string())?;
    let mut bytes = vec![0; size];
    file.read_exact(&mut bytes)
        .await
        .map_err(|e| e.to_string())?;
    Ok(bytes)
}

#[tauri::command]
pub(crate) async fn read_agent_render_audio(
    app: tauri::AppHandle,
    instance_id: String,
    session_id: Uuid,
    id: Uuid,
) -> Result<tauri::ipc::Response, String> {
    let storage = local::project_storage(&app, Some(&instance_id)).await?;
    let bytes = session_audio(&storage, session_id, id).await?;
    if local::project_storage(&app, Some(&instance_id)).await? != storage {
        return Err("工程已切换，试听已取消。".into());
    }
    Ok(tauri::ipc::Response::new(bytes))
}

pub(super) async fn validate_questions(
    input: &mut Value,
    storage: &Path,
    render_directory: &Path,
    branch: &str,
) -> Result<(), String> {
    let questions = input
        .get_mut("questions")
        .and_then(Value::as_array_mut)
        .filter(|items| (1..=12).contains(&items.len()))
        .ok_or("每组应包含 1 至 12 个问题。")?;
    for (index, question) in questions.iter_mut().enumerate() {
        let number = index + 1;
        let fields = question
            .as_object_mut()
            .ok_or_else(|| format!("第 {number} 题格式无效。"))?;
        let candidate = fields.get("candidate_id").filter(|id| !id.is_null());
        let audio = fields.get("audio_id").filter(|id| !id.is_null());
        let (field, value) = match (candidate, audio) {
            (None, None) => continue,
            (None, Some(id)) => ("audio_id", id),
            (Some(id), None) => ("candidate_id", id),
            (Some(_), Some(_)) => {
                return Err(format!(
                    "第 {number} 题只能指定 candidate_id 或 audio_id 其中一项。"
                ));
            }
        };
        let id = value
            .as_str()
            .and_then(|value| Uuid::parse_str(value).ok())
            .ok_or_else(|| format!("第 {number} 题的 {field} 无效，请使用工具返回的 ID。"))?;
        if candidate.is_some() && precision::has_candidate(storage, branch, id)? {
            fields.insert("candidate_id".into(), json!(id));
            continue;
        }
        // A render ID can be unambiguously redirected only within the originating session.
        open_preview(render_directory, id).await.map_err(|error| {
            let hint = if candidate.is_some() {
                "candidate_id 仅用于当前分支的音符变奏组。"
            } else {
                ""
            };
            format!("第 {number} 题的 {field} 无效。{hint}{error}")
        })?;
        fields.remove("candidate_id");
        fields.insert("audio_id".into(), json!(id));
    }
    Ok(())
}

pub(super) async fn render(
    client: &mut HumhumClient,
    storage: &Path,
    args: AgentRenderArgs,
) -> Result<Value, String> {
    let snapshot = if args.review || args.bars.is_some() || args.repeat || !args.variants.is_empty()
    {
        Some(
            client
                .get_project_state()
                .await
                .map_err(|e| e.to_string())?,
        )
    } else {
        None
    };
    let range = match (args.start_beat, args.end_beat) {
        (None, None) => None,
        (Some(start_beat), Some(end_beat))
            if start_beat.is_finite()
                && end_beat.is_finite()
                && start_beat >= 0.0
                && end_beat > start_beat =>
        {
            Some(BeatRange {
                start_beat,
                end_beat,
            })
        }
        _ => return Err("请同时提供有效的起止拍，终点须大于起点。".into()),
    };
    let range = if let (Some(bars), Some(st)) = (args.bars, &snapshot) {
        if range.is_some() {
            return Err("小节和拍位只能选一种。".into());
        }
        Some(bar_range(&st.state.global.time_signatures, bars)?)
    } else {
        range
    };
    let score = snapshot
        .as_ref()
        .filter(|_| args.review)
        .map(|st| review::check_score(&st.state, range));
    if args.repeat || !args.variants.is_empty() {
        let version = snapshot
            .as_ref()
            .and_then(|st| st.project_version.clone())
            .ok_or("缺少工程版本。")?;
        let mut result = review::compare(
            client,
            storage,
            &args,
            range.ok_or("对比试听请给出 bars 或起止拍位。")?,
            version,
        )
        .await?;
        result["score_review"] = json!(score);
        return Ok(result);
    }
    let mut tracks = args.stem_track_ids;
    if tracks.is_empty() && !args.capture_audio {
        let reply = client
            .render_and_analyze(range, None)
            .await
            .map_err(|e| e.to_string())?;
        if snapshot
            .as_ref()
            .is_some_and(|st| st.project_version != reply.version)
        {
            return Err("工程版本已变化，请重新渲染。".into());
        }
        return Ok(
            json!({"version":reply.version,"render_ms":reply.render_ms,"analysis":reply.analysis,"range":range,
            "score_review":score,"telemetry":reply.telemetry}),
        );
    }
    tracks.sort_unstable();
    tracks.dedup();
    if tracks.len() > 4 {
        return Err("单次试听渲染最多选择四条分轨。".into());
    }
    let mut pending = ScratchRender::new(storage).await?;
    let master = pending.path().join("audio.wav");
    let stem_dir = pending.path().join("stems");
    if !tracks.is_empty() {
        tokio::fs::create_dir(&stem_dir)
            .await
            .map_err(|e| e.to_string())?;
    }
    let reply = client
        .render_scratch(
            range,
            master.to_str(),
            stem_dir.to_str().filter(|_| !tracks.is_empty()),
            &tracks,
        )
        .await
        .map_err(|e| e.to_string())?;
    if snapshot
        .as_ref()
        .is_some_and(|st| st.project_version != reply.version)
    {
        return Err("工程版本已变化，请重新渲染。".into());
    }
    let directory = pending.id()?;
    let master_id = Uuid::new_v4();
    let mut entries = vec![(
        master_id,
        Asset {
            name: "Master".into(),
            directory,
            track_id: None,
        },
    )];
    let mut stems = Vec::new();
    for track in reply
        .telemetry
        .track_metrics
        .iter()
        .filter(|track| tracks.contains(&track.track_id))
    {
        let id = Uuid::new_v4();
        entries.push((
            id,
            Asset {
                name: track.track_name.clone(),
                directory,
                track_id: Some(track.track_id),
            },
        ));
        stems.push(json!({ "sample":{"id":id}, "id": id, "name": track.track_name, "track_id": track.track_id }));
    }
    publish(storage, entries).await?;
    pending.retained = true;
    Ok(json!({
        "version": reply.version, "render_ms": reply.render_ms, "analysis":reply.analysis,
        "score_review":score,
        "audio_render": { "sample":{"id":master_id}, "id": master_id, "name": "Master", "range": range, "seconds": reply.telemetry.duration_sec, "stems": stems },
        "telemetry": reply.telemetry,
    }))
}

async fn publish(storage: &Path, entries: Vec<(Uuid, Asset)>) -> Result<(), String> {
    let assets = storage.join("assets");
    tokio::fs::create_dir_all(&assets)
        .await
        .map_err(|e| e.to_string())?;
    let mut published = Vec::new();
    for (id, asset) in entries {
        let path = assets.join(format!("{id}.json"));
        let result = serde_json::to_vec(&asset)
            .map_err(|e| e.to_string())
            .and_then(|bytes| local::atomic_write(&path, &bytes));
        if let Err(error) = result {
            for path in published {
                let _ = fs::remove_file(path);
            }
            return Err(error);
        }
        published.push(path);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use humhum_schema::{TrackId, agent::AskUserArgs};

    async fn fixture(directory: &Path, track_id: Option<TrackId>) -> (Uuid, PathBuf) {
        let id = Uuid::new_v4();
        let folder = Uuid::new_v4();
        let base = directory.join("audio").join(folder.to_string());
        let path = match track_id {
            Some(track) => base.join("stems").join(format!("{track}.wav")),
            None => base.join("audio.wav"),
        };
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut wav = hound::WavWriter::create(
            &path,
            hound::WavSpec {
                channels: 2,
                sample_rate: 48_000,
                bits_per_sample: 32,
                sample_format: hound::SampleFormat::Float,
            },
        )
        .unwrap();
        wav.write_sample(0.5f32).unwrap();
        wav.write_sample(-0.5f32).unwrap();
        wav.finalize().unwrap();
        let asset = Asset {
            name: "A".into(),
            directory: folder,
            track_id,
        };
        publish(directory, vec![(id, asset)]).await.unwrap();
        (id, path)
    }

    #[tokio::test]
    async fn question_references_play_the_original_render_and_stem_in_their_session() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let session = Uuid::new_v4();
        let directory = root.join(format!("tool-results/{session}/listen-renders"));
        let (a, master) = fixture(&directory, None).await;
        let (b, stem) = fixture(&directory, Some(TrackId::new())).await;
        let mut input = json!({"questions":[
            {"id":"A","question":"听听 A","candidate_id":a},
            {"id":"B","question":"听听 B","audio_id":b},
            {"id":"C","question":"更喜欢哪个？","options":["A","B"]}
        ]});
        validate_questions(&mut input, root, &directory, "main")
            .await
            .unwrap();
        assert!(input["questions"][0].get("candidate_id").is_none());
        let args: AskUserArgs = serde_json::from_value(input).unwrap();
        assert_eq!(args.questions[0].audio_id, Some(a.to_string()));
        assert_eq!(args.questions[1].audio_id, Some(b.to_string()));
        assert!(args.questions[2].audio_id.is_none());
        assert!(!root.join("variations").exists());
        for (id, file) in [(a, master), (b, stem)] {
            assert_eq!(
                session_audio(root, session, id).await.unwrap(),
                fs::read(file).unwrap()
            );
            assert!(session_audio(root, Uuid::new_v4(), id).await.is_err());
        }
    }

    #[tokio::test]
    async fn rejects_unknown_ambiguous_and_missing_audio_before_asking() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let directory = root.join("listen-renders");
        let (id, file) = fixture(&directory, None).await;
        for bad in [
            json!({"candidate_id":Uuid::new_v4()}),
            json!({"audio_id":Uuid::new_v4()}),
            json!({"audio_id":"../audio.wav"}),
            json!({"candidate_id":id,"audio_id":id}),
        ] {
            let mut input = json!({"questions":[bad]});
            assert!(
                validate_questions(&mut input, root, &directory, "main")
                    .await
                    .is_err()
            );
        }
        let mut input = json!({"questions":[{"id":"a","question":"A","audio_id":id}]});
        fs::OpenOptions::new()
            .write(true)
            .open(&file)
            .unwrap()
            .set_len(MAX_PREVIEW_BYTES + 1)
            .unwrap();
        assert!(
            validate_questions(&mut input, root, &directory, "main")
                .await
                .is_err()
        );
        fs::write(&file, [0; 64]).unwrap();
        assert!(
            validate_questions(&mut input, root, &directory, "main")
                .await
                .is_err()
        );
        fs::remove_file(file).unwrap();
        assert!(
            validate_questions(&mut input, root, &directory, "main")
                .await
                .is_err()
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn cannot_follow_a_link_into_another_session() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let session = Uuid::new_v4();
        let borrowed = Uuid::new_v4();
        let source = root.join(format!("tool-results/{session}"));
        let (id, _) = fixture(&source.join("listen-renders"), None).await;
        std::os::unix::fs::symlink(source, root.join(format!("tool-results/{borrowed}"))).unwrap();
        assert!(session_audio(root, borrowed, id).await.is_err());
    }

    #[tokio::test]
    async fn note_candidate_must_be_a_group_on_the_current_branch() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let directory = root.join("listen-renders");
        let id = Uuid::new_v4();
        let range = json!({"start_beat":0.0,"end_beat":4.0});
        let group = json!({
            "id":id,"created":0,"base":{"session_id":"p","branch":"main","revision":1,"sequence":1},
            "selection":{"track_id":TrackId::new(),"clip_id":Uuid::new_v4(),"range":range,"note_ids":[],"fields":[]},
            "range":range,"solo":false,"tempo":[],"sources":[],"entries":[],"votes":[],"adoptions":[]
        });
        humhum_paths::write_json(&root.join(format!("variations/{id}.json")), &group).unwrap();
        let mut input = json!({"questions":[{"id":"v","question":"候选","candidate_id":id}]});
        validate_questions(&mut input, root, &directory, "main")
            .await
            .unwrap();
        assert_eq!(input["questions"][0]["candidate_id"], json!(id));
        assert!(input["questions"][0].get("audio_id").is_none());
        assert!(
            validate_questions(&mut input, root, &directory, "other")
                .await
                .is_err()
        );
    }
}
