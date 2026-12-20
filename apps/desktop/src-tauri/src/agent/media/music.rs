use super::*;
use crate::agent::render_audio::ScratchRender;
use humhum_schema::{ClipContent, agent_config::MusicCapabilities};
use sha2::{Digest, Sha256};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct UiOptions {
    pub target: MusicPlacementRequest,
    pub preview: bool,
    pub replace_clip_id: Option<ClipId>,
    pub music: MusicInput,
}

pub(super) async fn digest(path: &Path) -> Result<String, String> {
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || {
        let mut file = fs::File::open(path).map_err(|e| e.to_string())?;
        let mut hash = Sha256::new();
        std::io::copy(&mut file, &mut hash).map_err(|e| e.to_string())?;
        Ok(format!("{:x}", hash.finalize()))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn music_assets(
    app: AppHandle,
    instance_id: String,
) -> Result<Vec<AudioArtifact>, String> {
    let storage = local::project_storage(&app, Some(&instance_id)).await?;
    tokio::task::spawn_blocking(move || {
        let root = storage.join("audio");
        let mut list = vec![];
        if root.try_exists().map_err(|e| e.to_string())? {
            for entry in fs::read_dir(&root).map_err(|e| e.to_string())? {
                let entry = entry.map_err(|e| e.to_string())?;
                if let Ok(id) = entry.file_name().to_string_lossy().parse()
                    && let Ok((_, item)) = read_metadata(&storage, id)
                    && matches!(item.kind, AudioKind::Music | AudioKind::Reference)
                {
                    list.push(item);
                }
            }
        }
        list.sort_by_key(|a| std::cmp::Reverse(a.generation.as_ref().map(|g| g.generated_at_unix)));
        Ok(list)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn music_receipt(
    app: AppHandle,
    instance_id: String,
    id: Uuid,
) -> Result<Value, String> {
    let storage = local::project_storage(&app, Some(&instance_id)).await?;
    let (dir, _) = read_metadata(&storage, id)?;
    let path = dir.join("generation.json");
    humhum_paths::reject_link(&path).map_err(|_| "原始回执不可用")?;
    let data = tokio::fs::read(path)
        .await
        .map_err(|_| "未找到原始生成信息")?;
    serde_json::from_slice(&data).map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) async fn stage_music_reference(
    app: AppHandle,
    desktop: State<'_, Arc<DesktopState>>,
    version: ProjectVersion,
    clip_id: Option<Uuid>,
) -> Result<Option<AudioArtifact>, String> {
    let storage = local::project_storage(&app, Some(&version.session_id)).await?;
    let mut client = ensure_client(&desktop).await?;
    if let Some(id) = clip_id {
        return stage_clip(&storage, &mut client, &version, id)
            .await
            .map(Some);
    }
    use tauri_plugin_dialog::DialogExt;
    let picked = tokio::task::spawn_blocking(move || {
        app.dialog()
            .file()
            .add_filter("参考音频", &["wav", "mp3"])
            .blocking_pick_file()
    })
    .await
    .map_err(|e| e.to_string())?;
    let Some(file) = picked else { return Ok(None) };
    let path = file.into_path().map_err(|e| e.to_string())?;
    check(&mut client, &version).await?;
    humhum_paths::reject_link(&path).map_err(|_| "请选择普通文件")?;
    let meta = tokio::fs::metadata(&path)
        .await
        .map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return Err("请选择不超过 64 MiB 的 WAV 或 MP3 文件。".into());
    }
    let title = path
        .file_name()
        .ok_or("无效文件名")?
        .to_string_lossy()
        .into_owned();
    let scratch = ScratchRender::new(&storage).await?;
    let copy = scratch.path().join("source");
    tokio::fs::copy(path, &copy)
        .await
        .map_err(|e| e.to_string())?;
    persist(&storage, copy, title).await.map(Some)
}

async fn check(client: &mut HumhumClient, version: &ProjectVersion) -> Result<(), String> {
    if client
        .get_agent_status()
        .await
        .map_err(|e| e.to_string())?
        .version
        .as_ref()
        != Some(version)
    {
        return Err("工程已变化，请重新确认本次生成。".into());
    }
    Ok(())
}

async fn stage_clip(
    storage: &Path,
    client: &mut HumhumClient,
    version: &ProjectVersion,
    id: Uuid,
) -> Result<AudioArtifact, String> {
    let state = client
        .get_project_state()
        .await
        .map_err(|e| e.to_string())?;
    if state.project_version.as_ref() != Some(version) {
        return Err("工程已变化，请重新选择片段。".into());
    }
    let clip = state
        .state
        .tracks
        .iter()
        .flat_map(|t| &t.clips)
        .find(|c| c.id.as_uuid() == id && matches!(c.content, ClipContent::Audio(_)))
        .ok_or("请选择工程音频片段")?;
    let title = format!("{} · 片段快照", clip.name);
    let scratch = ScratchRender::new(storage).await?;
    let path = scratch.path().join("excerpt.wav");
    client
        .render_audition_range(
            &id.to_string(),
            None,
            path.to_str().ok_or("无法表示输出路径")?,
            MAX_BYTES,
        )
        .await
        .map_err(|e| e.to_string())?;
    check(client, version).await?;
    persist(storage, path, title).await
}

static STAGING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
async fn persist(storage: &Path, copy: PathBuf, title: String) -> Result<AudioArtifact, String> {
    let root = storage.join("audio");
    let path = copy.with_file_name("normalized.wav");
    let output = path.clone();
    let (seconds, waveform) = tokio::task::spawn_blocking(move || normalize_audio(&copy, &output))
        .await
        .map_err(|e| e.to_string())??;
    let hash = digest(&path).await?;
    let id = Uuid::new_v5(&Uuid::NAMESPACE_OID, hash.as_bytes());
    let dir = root.join(id.to_string());
    let _guard = STAGING.lock().await;
    if dir.try_exists().map_err(|e| e.to_string())? {
        let (_, existing) = read_metadata(storage, id)?;
        if digest(&dir.join("audio.wav")).await? != hash {
            return Err("同名参考资产内容已变化。".into());
        }
        return Ok(existing);
    }
    let item = AudioArtifact {
        id,
        kind: AudioKind::Reference,
        model: "项目资产".into(),
        title,
        seconds,
        waveform,
        generation: None,
        placement: None,
        inserted_revision: None,
        placement_error: None,
    };
    let staging = tempfile::tempdir_in(&root).map_err(|e| e.to_string())?;
    fs::rename(path, staging.path().join("audio.wav")).map_err(|e| e.to_string())?;
    write_metadata(staging.path(), &item)?;
    fs::rename(staging.path(), dir).map_err(|e| e.to_string())?;
    Ok(item)
}

fn validate(input: &MusicInput, cap: Option<&MusicCapabilities>) -> Result<(), String> {
    if input.wav && !cap.is_some_and(|c| c.wav_output) {
        return Err("当前模型不支持 WAV 输出。".into());
    }
    if input.store && !cap.is_some_and(|c| c.continuation) {
        return Err("当前模型不支持接续。".into());
    }
    if input.continue_from.is_some() && (!input.store || input.reference_id.is_some()) {
        return Err("接续需要允许云端存储，不能同时提供参考音频。".into());
    }
    if input.reference_id.is_some() {
        let spec = cap
            .and_then(|c| c.reference_audio.as_ref())
            .ok_or("当前模型不支持参考音频。")?;
        if spec.instrumental_only && !input.instrumental {
            return Err("请先确认参考音频只含器乐。".into());
        }
    }
    Ok(())
}

pub(super) async fn prepare(
    storage: &Path,
    client: &mut HumhumClient,
    version: &ProjectVersion,
    model: &config::RuntimeModel,
    input: Option<&MusicInput>,
) -> Result<Value, String> {
    let Some(input) = input else {
        return Ok(Value::Null);
    };
    let cap = model.model.spec.music.as_ref();
    validate(input, cap)?;
    let mut options = json!({"store":input.store,"wav":input.wav});
    if let Some(id) = input.reference_id {
        let item = if storage
            .join("audio")
            .join(id.to_string())
            .try_exists()
            .map_err(|e| e.to_string())?
        {
            read_metadata(storage, id)?.1
        } else {
            stage_clip(storage, client, version, id).await?
        };
        let spec = cap
            .and_then(|c| c.reference_audio.as_ref())
            .ok_or("当前模型不支持参考音频")?;
        if !matches!(item.kind, AudioKind::Music | AudioKind::Reference)
            || !(f64::from(spec.min_seconds)..=f64::from(spec.max_seconds)).contains(&item.seconds)
        {
            return Err(format!(
                "请选择 {}–{} 秒的项目音乐或参考资产。",
                spec.min_seconds, spec.max_seconds
            ));
        }
        let (dir, _) = read_metadata(storage, item.id)?;
        let path = dir.join("audio.wav");
        let hash = digest(&path).await?;
        if item.generation.as_ref().map_or_else(
            || Uuid::new_v5(&Uuid::NAMESPACE_OID, hash.as_bytes()) != item.id,
            |g| g.source_sha256 != hash,
        ) {
            return Err("参考资产内容发生变化，请重新导入。".into());
        }
        options["referencePath"] = json!(path);
        options["sha256"] = json!(hash);
        options["assetId"] = json!(item.id);
    }
    if let Some(id) = input.continue_from {
        let state = client
            .get_project_state()
            .await
            .map_err(|e| e.to_string())?;
        let clip = state
            .state
            .tracks
            .iter()
            .flat_map(|t| &t.clips)
            .find(|c| c.id.as_uuid() == id);
        let generation = match clip.map(|c| &c.content) {
            Some(ClipContent::Audio(audio)) => audio.generation.clone(),
            Some(_) => None,
            None => read_metadata(storage, id)?.1.generation,
        }
        .ok_or("该版本没有生成记录。")?;
        if generation.model != model.model.id.slug
            || generation.provider_id != model.model.id.provider_id
            || generation.protocol != model.model.spec.protocol
        {
            return Err("请使用原接入和原模型进行接续。".into());
        }
        let (_, receipt) = read_metadata(storage, generation.artifact_id)?;
        if receipt.generation.as_ref() != Some(&generation) {
            return Err("原始生成信息不匹配。".into());
        }
        options["previous"] = json!(generation.continuation_id.ok_or("原生成未保留接续 ID。")?);
    }
    check(client, version).await?;
    Ok(options)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn incompatible_references_and_implicit_storage_fail_before_upload() {
        let c: MusicCapabilities = serde_json::from_value(
            json!({"continuation":true,"wavOutput":true,"maxSeconds":307,
            "referenceAudio":{"minSeconds":3,"maxSeconds":307,"instrumentalOnly":true}}),
        )
        .unwrap();
        let mut m: MusicInput =
            serde_json::from_value(json!({"reference_id":Uuid::new_v4()})).unwrap();
        assert!(validate(&m, None).is_err());
        assert!(validate(&m, Some(&c)).is_err());
        m.instrumental = true;
        assert!(validate(&m, Some(&c)).is_ok());
        m.continue_from = Some(Uuid::new_v4());
        assert!(validate(&m, Some(&c)).is_err());
        m.reference_id = None;
        assert!(validate(&m, Some(&c)).is_err());
        m.store = true;
        assert!(validate(&m, Some(&c)).is_ok());
    }

    #[tokio::test]
    async fn references_are_deduplicated_and_independent_of_clips() {
        let root = tempfile::tempdir().unwrap();
        let mut id = None;
        for _ in 0..2 {
            let scratch = ScratchRender::new(root.path()).await.unwrap();
            let path = scratch.path().join("ref.wav");
            let mut writer = hound::WavWriter::create(
                &path,
                hound::WavSpec {
                    sample_format: hound::SampleFormat::Int,
                    channels: 1,
                    bits_per_sample: 16,
                    sample_rate: 16000,
                },
            )
            .unwrap();
            for _ in 0..48000 {
                writer.write_sample(1600_i16).unwrap();
            }
            writer.finalize().unwrap();
            let asset = persist(root.path(), path, "ref".into()).await.unwrap();
            assert_eq!(*id.get_or_insert(asset.id), asset.id);
            assert!(asset.placement.is_none());
            assert_eq!(asset.seconds, 3.0);
        }
        assert_eq!(fs::read_dir(root.path().join("audio")).unwrap().count(), 1);
    }

    #[tokio::test]
    async fn current_clip_reference_renders_the_cut_and_rejects_a_stale_version() {
        use humhum_schema::{
            Command,
            media::{AudioEventChanges, EditAudioEvent},
        };
        let temp = tempfile::tempdir().unwrap();
        let paths = humhum_schema::ResourcePaths {
            project_directory: Some(temp.path().join("projects").display().to_string()),
            ..Default::default()
        };
        fs::write(
            temp.path().join("paths.json"),
            serde_json::to_vec(&paths).unwrap(),
        )
        .unwrap();
        let daemon = humhum_daemon::start_server(humhum_daemon::DaemonConfig {
            addr: "127.0.0.1:0".into(),
            headless: true,
            config_dir: Some(temp.path().into()),
            ..Default::default()
        })
        .await
        .unwrap();
        let mut client = HumhumClient::connect(&daemon.bound_addr.to_string())
            .await
            .unwrap();
        client.new_project("Reference".into(), None).await.unwrap();
        let path = temp.path().join("input.wav");
        let mut writer = hound::WavWriter::create(
            &path,
            hound::WavSpec {
                channels: 1,
                bits_per_sample: 16,
                sample_rate: 48000,
                sample_format: hound::SampleFormat::Int,
            },
        )
        .unwrap();
        for i in 0..288000 {
            writer
                .write_sample(if i < 144000 {
                    0_i16
                } else {
                    ((i % 100) - 50) as i16 * 100
                })
                .unwrap();
        }
        writer.finalize().unwrap();
        let initial = client
            .import_media(&ImportMediaArgs {
                generated: None,
                scope: Default::default(),
                paths: vec![path.display().to_string()],
                start_beat: 0.,
                target_track_id: None,
            })
            .await
            .unwrap();
        let track = &initial.state.tracks[0];
        let clip = &track.clips[0];
        let root =
            PathBuf::from(client.get_workspace().await.unwrap().active.unwrap().root).join("agent");
        let before = client
            .get_project_state()
            .await
            .unwrap()
            .project_version
            .unwrap();
        client
            .execute_command(&Command::EditAudioEvent(EditAudioEvent {
                track_id: track.id,
                clip_id: clip.id,
                changes: AudioEventChanges {
                    left_beat: Some(clip.duration_beats / 2.),
                    gain_db: Some(-6.),
                    ..Default::default()
                },
            }))
            .await
            .unwrap();
        let after = client
            .get_project_state()
            .await
            .unwrap()
            .project_version
            .unwrap();
        assert!(
            stage_clip(&root, &mut client, &before, clip.id.as_uuid())
                .await
                .is_err()
        );
        let item = stage_clip(&root, &mut client, &after, clip.id.as_uuid())
            .await
            .unwrap();
        assert!((item.seconds - 3.).abs() < 0.02, "got {} s", item.seconds);
        let peak = item.waveform.iter().copied().fold(0_f32, f32::max);
        assert!((0.03..0.1).contains(&peak), "unexpected peak {peak}");
        assert_eq!(
            client.get_project_state().await.unwrap().project_version,
            Some(after)
        );
        assert!(path.exists());
        daemon.shutdown().await;
    }
}
