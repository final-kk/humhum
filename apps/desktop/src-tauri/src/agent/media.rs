use super::{
    AgentController, Control, config, local,
    send_control, sidecar, write_line,
};
use crate::{DesktopState, ensure_client};
use humhum_api::{HumhumClient, pb::ProjectVersion};
pub(crate) mod music;
use humhum_schema::{agent::MusicInput,project::AudioGeneration,ClipId,TrackId, TrackKind, media::ImportMediaArgs};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
};
use symphonia::core::{
    audio::SampleBuffer, codecs::DecoderOptions, errors::Error as DecodeError,
    formats::FormatOptions, io::MediaSourceStream, meta::MetadataOptions, probe::Hint,
};
use tauri::{AppHandle, State};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    sync::mpsc,
};
use uuid::Uuid;

pub(super) async fn media_rpc(payload:Value,expected:&str)->Result<Value,String>{
    let mut command = sidecar()?;
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| format!("音频生成进程无法启动：{error}"))?;
    let mut input = child.stdin.take().ok_or("无法打开音频生成输入管道。")?;
    write_line(&mut input, payload).await?;
    drop(input);
    let mut reply =
        BufReader::new(child.stdout.take().ok_or("无法打开媒体模型输出管道。")?).lines();
    let line = reply
        .next_line()
        .await
        .map_err(|error| error.to_string())?
        .ok_or("媒体模型进程未返回结果，远端状态待核对。")?;
    let response: Value =
        serde_json::from_str(&line).map_err(|_| "媒体模型进程返回了无效消息。")?;
    if response["event"]["kind"] != expected {
        return Err(response["event"]["message"]
            .as_str()
            .unwrap_or("媒体模型失败。")
            .into());
    }
    Ok(response["event"]["result"].clone())
}

const MAX_BYTES: u64 = 64 * 1024 * 1024;
pub(super) const MAX_PREVIEW_BYTES: u64 = MAX_BYTES + 128;
const MAX_SECONDS: u64 = 600;

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Placement {
    project_id: Uuid,
    session_id: String,
    sequence: u64,
    replace_clip_id: Option<ClipId>,
    branch: String,
    track_id: Option<TrackId>,
    beat: f64,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AudioArtifact {
    id: Uuid,
    kind: AudioKind,
    model: String,
    title: String,
    seconds: f64,
    waveform: Vec<f32>,
    #[serde(default,skip_serializing_if="Option::is_none")]
    generation: Option<AudioGeneration>,
    placement: Option<Placement>,
    inserted_revision: Option<u64>,
    placement_error: Option<String>,
}

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum AudioKind {
    Speech,
    Music,
    Vocal,
    History,
    Audition,
    Reference,
}

impl AudioKind {
    fn title(self) -> &'static str {
        match self {
            Self::Speech => "合成语音",
            Self::Reference => "参考音频",
            Self::Music => "生成音乐",
            Self::Vocal => "虚拟歌手干声",
            Self::History => "历史版本试听",
            Self::Audition => "工程选段试听",
        }
    }
}

pub(super) fn validate_prompt(
    kind: AudioKind,
    text: &str,
    directions: Option<&str>,
) -> Result<(), String> {
    let limit = if kind == AudioKind::Speech {
        4096
    } else {
        8000
    };
    if text.trim().is_empty()
        || text.chars().count() > limit
        || directions.is_some_and(|text| text.chars().count() > 1000)
    {
        return Err(format!("请输入 1–{limit} 个字符，语气指导最多 1000 字。"));
    }
    Ok(())
}

pub(super) async fn capture_placement(
    client: &mut HumhumClient,
    version: &ProjectVersion,
    track_id: Option<TrackId>,
    beat: f64,
) -> Result<Placement, String> {
    if !beat.is_finite() || beat < 0.0 {
        return Err("请指定有效的起始拍。".into());
    }
    let project = client
        .get_project_state()
        .await
        .map_err(|error| error.to_string())?;
    if project.project_version.as_ref() != Some(version) {
        return Err("工程状态已变化，请重试。".into());
    }
    if track_id.is_some_and(|id| {
        !project
            .state
            .tracks
            .iter()
            .any(|track| track.id == id && track.kind == TrackKind::Audio)
    }) {
        return Err("请选择现有音频轨，或使用新建音频轨。".into());
    }
    Ok(Placement {
        project_id: project.state.id,
        session_id: version.session_id.clone(),
        sequence: version.sequence,
        replace_clip_id: None,
        branch: version.branch.clone(),
        track_id,
        beat,
    })
}

struct PendingArtifact(PathBuf, bool);
impl Drop for PendingArtifact {
    fn drop(&mut self) {
        if !self.1 {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

pub(super) struct GenerateAudio<'a> {
    pub kind: AudioKind,
    pub model: &'a config::RuntimeModel,
    pub text: &'a str,
    pub directions: Option<&'a str>,
    pub placement: Option<Placement>,
    pub client: &'a mut HumhumClient,
    pub version: &'a ProjectVersion,
    pub music: Option<&'a MusicInput>,
}

pub(super) async fn generate(
    storage:&Path,
    settings: &humhum_schema::agent_config::Network,
    request: GenerateAudio<'_>,
) -> Result<AudioArtifact, String> {
    let GenerateAudio {
        kind,
        model,
        text,
        directions,
        placement,client,version,music,
    } = request;
    validate_prompt(kind, text, directions)?;
    let id = Uuid::new_v4();
    let dir = storage.join("audio").join(id.to_string());
    fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let mut pending = PendingArtifact(dir.clone(), false);
    let output = dir.join("provider-audio");
    let options=music::prepare(storage,client,version,model,music).await?;
    let response = media_rpc(json!({ "kind":"audio", "operation":kind, "settings":settings,
        "model":model, "music":options, "text":text, "instructions":directions, "output":output }), "audio_ready").await?;
    let title = kind.title();
    let wav_path = dir.join("audio.wav");
    let (seconds, waveform) =
        tokio::task::spawn_blocking(move || normalize_audio(&output, &wav_path))
            .await
            .map_err(|error| error.to_string())??;
    let generation=if kind==AudioKind::Music {
        let generation=AudioGeneration {
            artifact_id:id,provider_id:model.model.id.provider_id,model:model.model.id.slug.clone(),
            protocol:model.model.spec.protocol,
            generated_at_unix:std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e|e.to_string())?.as_secs(),
            source_sha256:music::digest(&dir.join("audio.wav")).await?,
            continuation_id:response["continuationId"].as_str().filter(|id|!id.is_empty()).map(str::to_owned),
            parent_continuation_id:options["previous"].as_str().map(str::to_owned),
        };
        let receipt=json!({"generation":generation,"prompt":text,"music":music,"plan":response["plan"],
            "reference_id":options["assetId"],"mime":response["mime"],"usage":response["usage"]});
        local::atomic_write(&dir.join("generation.json"),&serde_json::to_vec(&receipt).map_err(|e|e.to_string())?)?;
        Some(generation)
    }else{None};
    let artifact = AudioArtifact {
        id,
        generation,
        kind,
        model: model.model.id.slug.clone(),
        title: title.into(),
        seconds,
        waveform,
        placement,
        inserted_revision: None,
        placement_error: None,
    };
    write_metadata(&dir, &artifact)?;
    pending.1 = true;
    Ok(artifact)
}

pub(super) async fn local_preview(storage:&Path, audio: Vec<u8>, kind: AudioKind, renderer: &str) -> Result<AudioArtifact, String> {
    let id = Uuid::new_v4();
    let dir = storage.join("audio").join(id.to_string());
    let title = kind.title();
    fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let mut pending = PendingArtifact(dir.clone(), false);
    let input = dir.join("cached-phrase.wav");
    fs::write(&input, audio).map_err(|error| error.to_string())?;
    let output = dir.join("audio.wav");
    let (seconds, waveform) = tokio::task::spawn_blocking(move || {
        let result = normalize_audio(&input, &output);
        let _ = fs::remove_file(input);
        result
    }).await.map_err(|error| error.to_string())??;
    let artifact = AudioArtifact {
        id, kind, model: renderer.into(), title: title.into(),
        seconds, waveform, generation:None, placement: None, inserted_revision: None, placement_error: None,
    };
    write_metadata(&dir, &artifact)?;
    pending.1 = true;
    Ok(artifact)
}

pub(crate) async fn historical_preview(
    storage:&Path,
    client: &mut HumhumClient,
    args: humhum_schema::history::AuditionProjectVersionArgs,
) -> Result<(AudioArtifact, String), String> {
    let id = Uuid::new_v4();
    let dir = storage.join("audio").join(id.to_string());
    fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let mut pending = PendingArtifact(dir.clone(), false);
    let input = dir.join("excerpt.wav");
    let reply = client.render_history_excerpt(&args.target, args.range, &input.to_string_lossy())
        .await.map_err(|error| error.to_string())?;
    let commit = reply.commit_hash.ok_or("历史试听缺少提交标识。")?;
    let kind = AudioKind::History;
    let output = artifact_wav(&dir, kind);
    let (seconds, waveform) = tokio::task::spawn_blocking(move || normalize_audio(&input, &output))
        .await.map_err(|error| error.to_string())??;
    let artifact = AudioArtifact {
        id, kind, title: format!("{} · {}", kind.title(), &commit[..12]),
        model: "humhum".into(), seconds, waveform, generation:None, placement: None,
        inserted_revision: None, placement_error: None,
    };
    write_metadata(&dir, &artifact)?;
    pending.1 = true;
    Ok((artifact, commit))
}

fn write_metadata(dir: &Path, artifact: &AudioArtifact) -> Result<(), String> {
    let data = serde_json::to_vec(artifact).map_err(|error| error.to_string())?;
    local::atomic_write(&dir.join("artifact.json"), &data)
}

fn read_metadata(storage:&Path, id: Uuid) -> Result<(PathBuf, AudioArtifact), String> {
    let dir = storage.join("audio").join(id.to_string());
    for file in [&dir,&dir.join("artifact.json"),&dir.join("audio.wav")] {
        humhum_paths::reject_link(file).map_err(|_|"素材已丢失或路径无效")?;
    }
    let bytes = fs::read(dir.join("artifact.json")).map_err(|_| "本地生成音频已丢失。")?;
    let artifact =
        serde_json::from_slice::<AudioArtifact>(&bytes).map_err(|_| "本地音频信息无效。")?;
    if artifact.id != id {
        return Err("音频标识不匹配。".into());
    }
    Ok((dir, artifact))
}

fn artifact_wav(dir: &Path, _kind: AudioKind) -> PathBuf {
    dir.join("audio.wav")
}

pub(super) fn artifact_audio_path(storage:&Path, id: Uuid) -> Option<(PathBuf, String)> {
    let (dir, artifact) = read_metadata(storage, id).ok()?;
    Some((artifact_wav(&dir, artifact.kind), artifact.title))
}

fn normalize_audio(source: &Path, output: &Path) -> Result<(f64, Vec<f32>), String> {
    use std::io::Read;
    let mut file = fs::File::open(source).map_err(|error| error.to_string())?;
    if file.metadata().map_err(|error| error.to_string())?.len() > MAX_BYTES {
        return Err("生成音频文件过大。".into());
    }
    let mut magic = [0; 12];
    file.read_exact(&mut magic)
        .map_err(|_| "音频数据为空或已截断。")?;
    drop(file);
    if &magic[..4] == b"RIFF" && &magic[8..] == b"WAVE" {
        if magic[4..8] == u32::MAX.to_le_bytes() {
            finish_streamed_wav(source)?;
        }
        fs::rename(source, output).map_err(|error| error.to_string())?;
    } else {
        decode_mp3(source, output)?;
        fs::remove_file(source).map_err(|error| error.to_string())?;
    }
    let mut reader = hound::WavReader::open(output).map_err(|error| error.to_string())?;
    let spec = reader.spec();
    let frames = u64::from(reader.duration());
    if frames == 0
        || spec.channels == 0
        || spec.channels > 2
        || spec.sample_rate == 0
        || frames > u64::from(spec.sample_rate) * MAX_SECONDS
    {
        return Err("生成音频的声道、采样率或时长无效。".into());
    }
    let length = frames * u64::from(spec.channels);
    let mut peaks = vec![0.0_f32; 96];
    let mut peak = |index: usize, level: f32| {
        if level.is_finite() {
            let bucket = ((index as u64 * 96) / length).min(95) as usize;
            peaks[bucket] = peaks[bucket].max(level.abs()).min(1.0);
        }
    };
    if spec.sample_format == hound::SampleFormat::Float {
        for (index, value) in reader.samples::<f32>().enumerate() {
            peak(index, value.map_err(|error| error.to_string())?);
        }
    } else {
        let full_scale = (1_u64 << spec.bits_per_sample.saturating_sub(1)) as f32;
        for (index, value) in reader.samples::<i32>().enumerate() {
            peak(
                index,
                value.map_err(|error| error.to_string())? as f32 / full_scale,
            );
        }
    }
    Ok((frames as f64 / f64::from(spec.sample_rate), peaks))
}

fn finish_streamed_wav(source: &Path) -> Result<(), String> {
    use std::io::{Read, Seek, SeekFrom, Write};

    let mut file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(source)
        .map_err(|error| error.to_string())?;
    let length = file.metadata().map_err(|error| error.to_string())?.len();
    let mut offset = 12_u64;
    while offset + 8 < length {
        let mut header = [0; 8];
        file.seek(SeekFrom::Start(offset))
            .and_then(|_| file.read_exact(&mut header))
            .map_err(|error| error.to_string())?;
        let size = u32::from_le_bytes([header[4], header[5], header[6], header[7]]);
        if &header[..4] == b"data" && size == u32::MAX {
            // OpenAI speech streams leave the RIFF and data sizes open until the payload is collected.
            let data_size = (length - offset - 8) as u32;
            file.seek(SeekFrom::Start(offset + 4))
                .and_then(|_| file.write_all(&data_size.to_le_bytes()))
                .and_then(|_| file.seek(SeekFrom::Start(4)))
                .and_then(|_| file.write_all(&((length - 8) as u32).to_le_bytes()))
                .map_err(|error| error.to_string())?;
            return Ok(());
        }
        offset += 8 + u64::from(size) + u64::from(size % 2);
    }
    Err("流式 WAV 缺少可确定长度的音频数据。".into())
}

fn decode_mp3(source: &Path, output: &Path) -> Result<(), String> {
    let stream = MediaSourceStream::new(
        Box::new(fs::File::open(source).map_err(|error| error.to_string())?),
        Default::default(),
    );
    let mut hint = Hint::new();
    hint.with_extension("mp3");
    let mut format = symphonia::default::get_probe()
        .format(
            &hint,
            stream,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|error| format!("无法解析生成的音频：{error}"))?
        .format;
    let track = format.default_track().ok_or("生成媒体没有音频轨。")?;
    let track_id = track.id;
    let params = &track.codec_params;
    let rate = params
        .sample_rate
        .filter(|rate| *rate > 0 && *rate <= 192_000)
        .ok_or("无效的 MP3 采样率。")?;
    let channels = params
        .channels
        .map(|channels| channels.count())
        .filter(|channels| (1..=2).contains(channels))
        .ok_or("无效的 MP3 声道数。")?;
    let mut decoder = symphonia::default::get_codecs()
        .make(params, &DecoderOptions::default())
        .map_err(|error| error.to_string())?;
    let spec = hound::WavSpec {
        channels: channels as u16,
        sample_rate: rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(output, spec).map_err(|error| error.to_string())?;
    let mut samples = 0_u64;
    loop {
        let packet = match format.next_packet() {
            Ok(packet) => packet,
            Err(DecodeError::IoError(error))
                if error.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(error) => return Err(error.to_string()),
        };
        if packet.track_id() != track_id {
            continue;
        }
        let decoded = decoder.decode(&packet).map_err(|error| error.to_string())?;
        if decoded.spec().rate != rate || decoded.spec().channels.count() != channels {
            return Err("音频中途改变了采样格式。".into());
        }
        let mut block = SampleBuffer::<i16>::new(decoded.capacity() as u64, *decoded.spec());
        block.copy_interleaved_ref(decoded);
        samples += block.samples().len() as u64;
        if samples > (u64::from(rate) * channels as u64 * MAX_SECONDS).min(MAX_BYTES / 2) {
            return Err("生成音频超过解码上限。".into());
        }
        for sample in block.samples() {
            writer
                .write_sample(*sample)
                .map_err(|error| error.to_string())?;
        }
    }
    writer.finalize().map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) async fn get_agent_audio(app: AppHandle, id: Uuid) -> Result<AudioArtifact, String> {
    read_metadata(&local::project_storage(&app,None).await?, id).map(|(_, artifact)| artifact)
}

#[tauri::command]
pub(crate) async fn read_agent_audio(
    app: AppHandle,
    id: Uuid,
) -> Result<tauri::ipc::Response, String> {
    let (dir, artifact) = read_metadata(&local::project_storage(&app,None).await?, id)?;
    let path = artifact_wav(&dir, artifact.kind);
    if tokio::fs::metadata(&path)
        .await
        .map_err(|_| "本地音频已丢失。")?
        .len()
        > MAX_PREVIEW_BYTES
    {
        return Err("本地音频过大。".into());
    }
    let bytes = tokio::fs::read(path)
        .await
        .map_err(|_| "无法读取本地音频。")?;
    Ok(tauri::ipc::Response::new(bytes))
}

static INSERTIONS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn insert(
    storage:&Path,
    mut client: HumhumClient,
    id: Uuid,
    here: Option<(ProjectVersion, Option<TrackId>, f64)>,
    automatic: bool,
) -> Result<AudioArtifact, String> {
    let _lock = INSERTIONS.lock().await;
    let (dir, mut artifact) = read_metadata(storage, id)?;
    if artifact.kind != AudioKind::Music {
        return Err("此卡片只支持试听。".into());
    }
    if artifact.inserted_revision.is_some() {
        return Ok(artifact);
    }
    let project = client
        .get_project_state()
        .await
        .map_err(|error| error.to_string())?;
    let current = project.project_version.ok_or("缺少当前工程版本。")?;
    let placement = if let Some((shown, track, beat)) = here {
        if shown != current {
            return Err("工程刚刚变化，请重新确认位置。".into());
        }
        capture_placement(&mut client, &current, track, beat).await?
    } else {
        let placement = artifact
            .placement
            .clone()
            .ok_or("请在当前工程选择插入位置。")?;
        if project.state.id != placement.project_id
            || current.branch != placement.branch
            || current.session_id != placement.session_id
            || ((automatic || placement.replace_clip_id.is_some()) && current.sequence != placement.sequence)
        {
            return Err("工程状态或分支已变化，请重新确认插入位置。".into());
        }
        placement
    };
    let mut guarded = client.with_command_guard(current, format!("generated-audio-{id}"));
    let reply = guarded
        .import_media(&ImportMediaArgs {
            generated: artifact.generation.clone().map(|generation|humhum_schema::media::GeneratedMedia {
                generation, replace_clip_id:placement.replace_clip_id
            }),
            scope: Default::default(),
            paths: vec![format!("agent/audio/{id}/audio.wav")],
            start_beat: placement.beat,
            target_track_id: placement.track_id,
        })
        .await
        .map_err(|error| error.to_string())?;
    artifact.inserted_revision = Some(reply.revision);
    artifact.placement_error = None;
    write_metadata(&dir, &artifact)?;
    Ok(artifact)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MusicPlacementRequest {
    version: ProjectVersion,
    track_id: Option<TrackId>,
    beat: f64,
}

#[tauri::command]
pub(crate) async fn insert_generated_audio(
    app: AppHandle,
    desktop: State<'_, Arc<DesktopState>>,
    id: Uuid,
    here: Option<MusicPlacementRequest>,
) -> Result<AudioArtifact, String> {
    insert(
        &local::project_storage(&app,here.as_ref().map(|h|h.version.session_id.as_str())).await?,
        ensure_client(&desktop).await?,
        id,
        here.map(|target| (target.version, target.track_id, target.beat)),
        false,
    )
    .await
}

#[tauri::command]
pub(crate) async fn generate_music_ui(
    app: AppHandle,
    desktop: State<'_, Arc<DesktopState>>,
    controller: State<'_, AgentController>,
    job_id: Uuid,
    prompt: String,
    model: humhum_schema::agent_config::ModelRef,
    options: music::UiOptions,
) -> Result<AudioArtifact, String> {
    let mut client = ensure_client(&desktop).await?;
    let target=options.target;
    let mut placement =
        capture_placement(&mut client, &target.version, target.track_id, target.beat).await?;
    placement.replace_clip_id=options.replace_clip_id;
    let (settings,model)=config::music_settings(&app,&model)?;
    let storage=local::project_storage(&app,Some(&target.version.session_id)).await?;
    let (send, mut receive) = mpsc::channel(2);
    {
        let mut jobs = controller.0.lock().await;
        if jobs.contains_key(&job_id) {
            return Err("已在生成该音频。".into());
        }
        jobs.insert(job_id, super::ActiveRun { pause:Default::default(),control: send, execution: tokio::sync::watch::channel(Default::default()).0, questions:Default::default() });
    }
    let generated = tokio::select! {
        result = generate(&storage, &settings, GenerateAudio { kind: AudioKind::Music, model: &model, text: &prompt, directions: None, placement: Some(placement), music:Some(&options.music),client:&mut client, version:&target.version }) => result,
        _ = receive.recv() => Err("已取消生成，远端状态待核对。".into()),
    };
    controller.0.lock().await.remove(&job_id);
    let mut artifact = generated?;
    if options.preview {return Ok(artifact);}
    match insert(&storage, client, artifact.id, None, true).await {
        Ok(inserted) => Ok(inserted),
        Err(error) => {
            artifact.placement_error = Some(error);
            Ok(artifact)
        }
    }
}

#[tauri::command]
pub(crate) async fn cancel_music_ui(
    controller: State<'_, AgentController>,
    job_id: Uuid,
) -> Result<(), String> {
    send_control(&controller, job_id, Control::Cancel).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_open_ended_speech_wav_to_measured_duration() {
        let dir = std::env::temp_dir().join(format!("humhum-streamed-wav-{}", Uuid::new_v4()));
        fs::create_dir(&dir).unwrap();
        let _cleanup = PendingArtifact(dir.clone(), false);
        let source = dir.join("provider-audio");
        let output = dir.join("speech.wav");
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 24000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(&source, spec).unwrap();
        for _ in 0..2400 {
            writer.write_sample(16_384_i16).unwrap();
        }
        writer.finalize().unwrap();
        let mut data = fs::read(&source).unwrap();
        let offset = data
            .windows(4)
            .position(|window| window == b"data")
            .unwrap();
        data[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
        data[offset + 4..offset + 8].copy_from_slice(&u32::MAX.to_le_bytes());
        fs::write(&source, data).unwrap();

        let (seconds, peaks) = normalize_audio(&source, &output).unwrap();
        assert_eq!(seconds, 0.1);
        assert!(peaks.iter().all(|&peak| peak == 0.5));
        assert_eq!(hound::WavReader::open(output).unwrap().duration(), 2400);
    }
}
