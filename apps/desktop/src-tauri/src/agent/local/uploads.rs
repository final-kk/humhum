use super::*;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io::Write,
    sync::Mutex,
    time::{Duration, Instant},
};
use tempfile::NamedTempFile;
use tokio::process::Command;

const MAX_BYTES: usize = 2 * 1024 * 1024 * 1024;
const MAX_SECONDS: f64 = 7200.;

struct Upload {
    file: NamedTempFile,
    digest: Sha256,
    size: usize,
    updated: Instant,
}

#[derive(Default)]
pub(crate) struct Uploads(Mutex<HashMap<(String, Uuid), Upload>>);

impl Uploads {
    fn append(
        &self,
        directory: &Path,
        key: (String, Uuid),
        offset: usize,
        data: &[u8],
        last: bool,
    ) -> Result<Option<Upload>, String> {
        if data.is_empty()
            || data.len() > 4 * 1024 * 1024
            || offset.saturating_add(data.len()) > MAX_BYTES
        {
            return Err("附件为空或超过 2 GiB。".into());
        }
        let mut pending = self.0.lock().map_err(|e| e.to_string())?;
        pending.retain(|_, u| u.updated.elapsed() < Duration::from_secs(300));
        let mut upload = if offset == 0 {
            Upload {
                file: NamedTempFile::new_in(directory).map_err(|e| e.to_string())?,
                digest: Sha256::new(),
                size: 0,
                updated: Instant::now(),
            }
        } else {
            pending.remove(&key).ok_or("附件传输已中断。")?
        };
        if upload.size != offset || upload.file.path().parent() != Some(directory) {
            return Err("附件传输位置错误。".into());
        }
        upload.file.write_all(data).map_err(|e| e.to_string())?;
        upload.digest.update(data);
        upload.size += data.len();
        upload.updated = Instant::now();
        if last {
            Ok(Some(upload))
        } else {
            pending.insert(key, upload);
            Ok(None)
        }
    }
}

#[tauri::command]
pub(crate) async fn stage_agent_attachment(
    app: AppHandle,
    uploads: tauri::State<'_, Uploads>,
    request: tauri::ipc::Request<'_>,
) -> Result<Option<SourceAttachment>, String> {
    let header = |k: &str| {
        request
            .headers()
            .get(k)
            .and_then(|v| v.to_str().ok())
            .ok_or("附件传输参数缺失")
    };
    let instance = header("x-instance")?.to_owned();
    let id = Uuid::parse_str(header("x-upload")?).map_err(|e| e.to_string())?;
    let offset = header("x-offset")?
        .parse()
        .map_err(|_| "附件传输位置无效")?;
    let last = header("x-final")? == "1";
    let name: String = serde_json::from_str(header("x-name")?).map_err(|_| "文件名无效")?;
    let tauri::ipc::InvokeBody::Raw(data) = request.body() else {
        return Err("需要二进制文件流。".into());
    };
    let dir = project_storage(&app, Some(&instance))
        .await?
        .join("attachments");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let Some(upload) = uploads.append(&dir, (instance.clone(), id), offset, data, last)? else {
        return Ok(None);
    };
    let attachment = describe(
        upload.file.path(),
        name,
        id,
        upload.size,
        format!("{:x}", upload.digest.finalize()),
    )
    .await?;
    project_storage(&app, Some(&instance)).await?;
    upload
        .file
        .persist_noclobber(dir.join(id.to_string()))
        .map_err(|e| e.to_string())?;
    Ok(Some(attachment))
}

fn program(name: &str) -> Result<Command, String> {
    let exe = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    };
    let path = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .filter(|p| p.is_absolute())
        .map(|p| p.join(&exe))
        .find(|p| p.is_file())
        .ok_or_else(|| format!("需要 {name}，请将 FFmpeg 和 FFprobe 加入 PATH。"))?;
    let mut cmd = Command::new(path);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    cmd.kill_on_drop(true).args([
        "-v",
        "error",
        "-protocol_whitelist",
        "file",
        "-format_whitelist",
        "wav,mp3,flac,mov,mp4,m4a,3gp,3g2,mj2,matroska,webm",
    ]);
    Ok(cmd)
}

async fn describe(
    path: &Path,
    name: String,
    id: Uuid,
    bytes: usize,
    sha256: String,
) -> Result<SourceAttachment, String> {
    let name = name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("附件")
        .chars()
        .take(160)
        .collect::<String>();
    let mut result = SourceAttachment {
        id,
        name,
        bytes,
        sha256,
        media_type: SourceMedia::Wav,
        duration_seconds: None,
        has_audio: false,
    };
    if let Ok(reader) = hound::WavReader::open(path) {
        if !super::super::listen::supported_wav(reader.spec()) || reader.duration() == 0 {
            return Err("需要单声道或立体声 PCM/float WAV。".into());
        }
        result.has_audio = true;
        result.duration_seconds =
            Some(f64::from(reader.duration()) / f64::from(reader.spec().sample_rate));
        return Ok(result);
    }
    if bytes <= MAX_REFERENCE_BYTES {
        let data = fs::read(path).map_err(|e| e.to_string())?;
        if let Some(kind) = attachment_type(&data, &result.name) {
            result.media_type = kind;
            return Ok(result);
        }
    }
    let ext = Path::new(&result.name)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !matches!(
        ext.as_str(),
        "mp3" | "flac" | "mp4" | "m4a" | "mov" | "webm" | "mkv"
    ) {
        return Err(
            "请选择图片（≤5 MiB）、PDF、MIDI、MusicXML（≤20 MiB）或支持的音视频文件。".into(),
        );
    }
    let output = tokio::time::timeout(
        Duration::from_secs(20),
        program("ffprobe")?
            .args([
                "-show_entries",
                "format=format_name,duration:stream=codec_type:stream_disposition=attached_pic",
                "-of",
                "json",
                "-i",
            ])
            .arg(path)
            .output(),
    )
    .await
    .map_err(|_| "探测媒体超时")?
    .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err("无法识别此音视频文件。".into());
    }
    let info: Value = serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())?;
    let streams = info["streams"].as_array().ok_or("媒体没有可用的流")?;
    let video = streams
        .iter()
        .any(|s| s["codec_type"] == "video" && s["disposition"]["attached_pic"] != 1);
    result.has_audio = streams.iter().any(|s| s["codec_type"] == "audio");
    if !video && !result.has_audio {
        return Err("找不到音轨或画面。".into());
    }
    result.media_type = match info["format"]["format_name"]
        .as_str()
        .and_then(|s| s.split(',').next())
    {
        Some("mp3") => SourceMedia::Mp3,
        Some("flac") => SourceMedia::Flac,
        Some("mov") if !video => SourceMedia::M4a,
        Some("mov") => SourceMedia::Mp4,
        Some("matroska") if ext == "webm" => SourceMedia::Webm,
        Some("matroska") => SourceMedia::Mkv,
        _ => return Err("不支持此媒体容器。".into()),
    };
    result.duration_seconds = Some(
        info["format"]["duration"]
            .as_str()
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|&s| s > 0. && s <= MAX_SECONDS)
            .ok_or("媒体时长无效或超过 2 小时。")?,
    );
    Ok(result)
}

pub(super) fn original(directory: &Path, item: &SourceAttachment) -> Result<PathBuf, String> {
    let path = directory.join(item.id.to_string());
    humhum_paths::reject_link(&path).map_err(|_| "附件已丢失或路径无效。")?;
    let info = fs::metadata(&path).map_err(|_| "附件已丢失，请重新添加。")?;
    if !info.is_file() || info.len() != item.bytes as u64 || item.bytes > MAX_BYTES {
        return Err("附件大小已变化。".into());
    }
    Ok(path)
}

pub(in crate::agent) fn validate_selected_attachments(
    directory: &Path,
    items: &[SourceAttachment],
) -> Result<(), String> {
    for item in items {
        let path = original(directory, item)?;
        if item.duration_seconds.is_none()
            && (item.bytes > MAX_REFERENCE_BYTES
                || attachment_type(&fs::read(path).map_err(|e| e.to_string())?, &item.name)
                    != Some(item.media_type))
        {
            return Err("附件格式或大小无效。".into());
        }
    }
    Ok(())
}

pub(in crate::agent) async fn audio_attachment<'a>(
    directory: &Path,
    items: &'a [SourceAttachment],
    id: Uuid,
) -> Result<Option<(PathBuf, &'a str)>, String> {
    let Some(item) = items.iter().find(|a| a.audio_id() == Some(id)) else {
        return Ok(None);
    };
    let input = original(directory, item)?;
    let source = input.clone();
    let sha = tokio::task::spawn_blocking(move || -> Result<String, String> {
        let mut hash = Sha256::new();
        std::io::copy(
            &mut fs::File::open(source).map_err(|e| e.to_string())?,
            &mut hash,
        )
        .map_err(|e| e.to_string())?;
        Ok(format!("{:x}", hash.finalize()))
    })
    .await
    .map_err(|e| e.to_string())??;
    if sha != item.sha256 {
        return Err("附件内容已变化，请重新添加。".into());
    }
    if item.media_type == SourceMedia::Wav {
        return Ok(Some((input, &item.name)));
    }
    let path = directory.join(format!("{id}.wav"));
    if !path.try_exists().map_err(|e| e.to_string())? {
        let tmp = NamedTempFile::new_in(directory).map_err(|e| e.to_string())?;
        let out = tokio::time::timeout(
            Duration::from_secs(180),
            program("ffmpeg")?
                .arg("-i")
                .arg(input)
                .args([
                    "-map",
                    "0:a:0",
                    "-vn",
                    "-t",
                    "7200",
                    "-ac",
                    "2",
                    "-ar",
                    "48000",
                    "-c:a",
                    "pcm_s16le",
                    "-f",
                    "wav",
                    "-y",
                ])
                .arg(tmp.path())
                .output(),
        )
        .await
        .map_err(|_| "提取音轨超时")?
        .map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err("无法提取音轨。".into());
        }
        if let Err(e) = tmp.persist_noclobber(&path)
            && e.error.kind() != std::io::ErrorKind::AlreadyExists
        {
            return Err(e.to_string());
        }
    }
    humhum_paths::reject_link(&path).map_err(|e| e.to_string())?;
    Ok(Some((path, &item.name)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chunks_are_ordered_and_bound_to_the_instance() {
        let dir = tempfile::tempdir().unwrap();
        let uploads = Uploads::default();
        let id = Uuid::new_v4();
        let key = ("a".to_owned(), id);
        assert!(
            uploads
                .append(dir.path(), key.clone(), 0, b"abc", false)
                .unwrap()
                .is_none()
        );
        assert!(
            uploads
                .append(dir.path(), ("b".into(), id), 3, b"x", true)
                .is_err()
        );
        let upload = uploads
            .append(dir.path(), key.clone(), 3, b"def", true)
            .unwrap()
            .unwrap();
        assert_eq!(fs::read(upload.file.path()).unwrap(), b"abcdef");
        assert_eq!(upload.digest.finalize(), Sha256::digest(b"abcdef"));
        assert!(uploads.append(dir.path(), key, 6, b"g", true).is_err());
    }

    #[tokio::test]
    async fn audio_and_video_streams_are_reusable_only_by_listed_id() {
        if program("ffmpeg").is_err() || program("ffprobe").is_err() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        for extension in ["wav", "mp3", "flac", "m4a", "mp4", "webm", "mkv", "mov"] {
            let id = Uuid::new_v4();
            let original = dir.path().join(id.to_string());
            let path = dir.path().join(format!("test.{extension}"));
            let video = matches!(extension, "mp4" | "mkv" | "webm" | "mov");
            let mut cmd = Command::new(program("ffmpeg").unwrap().as_std().get_program());
            #[cfg(windows)]
            cmd.creation_flags(0x0800_0000);
            cmd.args(["-v","error"]);
            cmd.args(["-f", "lavfi", "-i", "sine=frequency=440:duration=0.5"]);
            if video {
                cmd.args(["-f", "lavfi", "-i", "color=blue:size=64x64:duration=0.5"]);
            }
            assert!(
                cmd.arg(&path).status().await.unwrap().success(),
                "{extension}"
            );
            fs::rename(&path, &original).unwrap();
            let bytes = fs::read(&original).unwrap();
            let file = describe(
                &original,
                format!("原曲.{extension}"),
                id,
                bytes.len(),
                format!("{:x}", Sha256::digest(&bytes)),
            )
            .await
            .unwrap();
            assert!(file.has_audio && file.duration_seconds.unwrap() > 0.4);
            assert_eq!(
                serde_json::to_value(&file).unwrap()["mediaType"]
                    .as_str()
                    .unwrap()
                    .starts_with("video/"),
                video
            );
            assert!(
                audio_attachment(dir.path(), &[], id)
                    .await
                    .unwrap()
                    .is_none()
            );
            let files = [file];
            for _ in 0..2 {
                let (wav, _) = audio_attachment(dir.path(), &files, id)
                    .await
                    .unwrap()
                    .unwrap();
                let mut reader = hound::WavReader::open(wav).unwrap();
                assert!(reader.samples::<i16>().any(|s| s.unwrap() != 0));
            }
            fs::write(&original, vec![0; bytes.len()]).unwrap();
            assert!(audio_attachment(dir.path(), &files, id).await.is_err());
        }
    }
}
