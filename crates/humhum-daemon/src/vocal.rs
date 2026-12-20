use humhum_compiler::CompiledAudioClip;
use humhum_schema::{ClipId, ProjectState, SoundSource, TrackId, vocal::VocalRenderResult};
use humhum_vocal::{WorkerReply, WorkerRequest, diffsinger, score};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::Mutex,
};

struct Worker {
    child: Child,
    _job: humhum_worker_ipc::child_process::ChildJob,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl Worker {
    fn start(app_root: &Path) -> Result<Self, String> {
        let executable = app_root.join(format!("humhum-vocal{}", std::env::consts::EXE_SUFFIX));
        let mut command = Command::new(executable);
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000);
        }
        let (mut child, job) = humhum_worker_ipc::child_process::spawn_owned(&mut command)
            .map_err(|err| format!("unable to start vocal renderer: {err}"))?;
        let input = child.stdin.take().ok_or("vocal renderer has no input")?;
        let output = BufReader::new(child.stdout.take().ok_or("vocal renderer has no output")?);
        Ok(Self {
            child,
            _job: job,
            input,
            output,
        })
    }

    fn render(&mut self, job: &WorkerRequest) -> Result<WorkerReply, String> {
        serde_json::to_writer(&mut self.input, job).map_err(|e| e.to_string())?;
        writeln!(self.input)
            .and_then(|_| self.input.flush())
            .map_err(|e| e.to_string())?;
        let mut line = String::new();
        if self
            .output
            .read_line(&mut line)
            .map_err(|e| e.to_string())?
            == 0
        {
            return Err("vocal renderer exited".into());
        }
        serde_json::from_str(&line).map_err(|err| err.to_string())
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[derive(Debug, Clone)]
enum State {
    Rendering,
    Ready(VocalRenderResult),
    Failed(String),
}

#[derive(Clone)]
pub(crate) struct Entry {
    pub id: String,
    pub track: TrackId,
    pub clip: ClipId,
    pub start_seconds: f64,
    pub start_beat: f64,
    pub end_beat: f64,
    pub(crate) job: WorkerRequest,
}

#[derive(Default)]
pub(crate) struct Runtime {
    results: Mutex<HashMap<PathBuf, State>>,
    worker: Mutex<Option<Worker>>,
}

fn cache_root(project: &humhum_paths::ProjectPaths) -> PathBuf {
    project.cache().join("vocal")
}

pub(crate) fn is_cache_asset(project: &humhum_paths::ProjectPaths, path: &str) -> bool {
    Path::new(path).starts_with(cache_root(project))
}

fn fingerprint(root: &Path, hasher: &mut Sha256) -> Result<(), String> {
    let mut files = fs::read_dir(root)
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    files.sort_by_key(|file| file.file_name());
    for file in files {
        let metadata = file.metadata().map_err(|e| e.to_string())?;
        let path = file.path();
        if file.file_type().map_err(|e| e.to_string())?.is_dir() {
            fingerprint(&path, hasher)?;
        } else if matches!(
            path.extension().and_then(|s| s.to_str()),
            Some("onnx" | "emb" | "yaml" | "json" | "txt")
        ) {
            hasher.update(file.file_name().to_string_lossy().as_bytes());
            hasher.update(metadata.len().to_le_bytes());
            let stamp = metadata
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
            hasher.update(stamp.map_or(0, |t| t.as_nanos()).to_le_bytes());
        }
    }
    Ok(())
}

pub(crate) fn entries(
    project: &humhum_paths::ProjectPaths,
    state: &ProjectState,
    roots: &[PathBuf],
    only: Option<(TrackId, ClipId)>,
) -> (Vec<Entry>, Vec<Value>) {
    let mut jobs = Vec::new();
    let mut diagnostics = Vec::new();
    for track in &state.tracks {
        if state.fully_frozen(track) {
            continue;
        }
        let SoundSource::Vocal(voice) = &track.source else {
            continue;
        };
        if only.is_some_and(|(id, _)| id != track.id) {
            continue;
        }
        let bank = diffsinger::resolve_voice(roots, &voice.voice_id).and_then(|(bank, vocoder)| {
            let mut hash = Sha256::new();
            fingerprint(&bank, &mut hash)?;
            if !vocoder.starts_with(&bank) {
                fingerprint(&vocoder, &mut hash)?;
            }
            Ok((bank, vocoder, hash.finalize()))
        });
        for clip in &track.clips {
            if clip.muted || only.is_some_and(|(_, id)| id != clip.id) {
                continue;
            }
            let phrases = score::build_phrases(&state.global, clip, voice);
            let result = match (&bank, phrases) {
                (_, Ok(phrases)) if phrases.is_empty() => continue,
                (Ok((bank, voc, base)), Ok(phrases)) => {
                    phrases.into_iter().try_for_each(|phrase| {
                        let mut hash = Sha256::new();
                        hash.update(b"humhum-vocal-tuning-2");
                        let choice = phrase.request.tuning.setup.vocoder.as_deref();
                        let selected = if let Some(id) = choice {
                            let chosen = diffsinger::compatible_vocoders(roots, bank, voc)
                                .remove(id)
                                .ok_or_else(|| format!("missing or incompatible vocoder {id}"))?;
                            fingerprint(&chosen, &mut hash)?;
                            chosen
                        } else {
                            voc.clone()
                        };
                        hash.update(base);
                        hash.update(
                            serde_json::to_vec(&phrase.request).map_err(|e| e.to_string())?,
                        );
                        let id = format!("{:x}", hash.finalize());
                        let path = cache_root(project).join(format!("{id}.wav"));
                        jobs.push(Entry {
                            id,
                            track: track.id,
                            clip: clip.id,
                            start_seconds: phrase.start_seconds,
                            start_beat: phrase.start_beat,
                            end_beat: phrase.end_beat,
                            job: WorkerRequest {
                                bank: bank.clone(),
                                vocoder: selected,
                                output: path,
                                request: phrase.request,
                            },
                        });
                        Ok(())
                    })
                }
                (Err(e), _) => Err(e.clone()),
                (_, Err(e)) => Err(e),
            };
            if let Err(error) = result {
                diagnostics.push(
                    json!({"track_id":track.id,"clip_id":clip.id,"status":"failed","error":error,
                    "start_beat":clip.start_beat,"end_beat":clip.start_beat+clip.duration_beats}),
                );
            }
        }
    }
    (jobs, diagnostics)
}

impl Runtime {
    fn lookup(&self, entry: &Entry) -> Option<State> {
        if let Some(state) = self.results.lock().ok()?.get(&entry.job.output).cloned() {
            return Some(state);
        }
        let content = fs::read(entry.job.output.with_extension("json")).ok()?;
        let render = serde_json::from_slice(&content).ok()?;
        entry.job.output.is_file().then_some(State::Ready(render))
    }

    pub(crate) fn progress(&self, entry: &Entry) -> Option<Result<(), String>> {
        match self.lookup(entry) {
            Some(State::Ready(_)) => Some(Ok(())),
            Some(State::Failed(error)) => Some(Err(error)),
            _ => None,
        }
    }
    pub(crate) fn traces(
        &self,
        entry: &Entry,
        q: &humhum_schema::vocal::TraceQuery,
    ) -> Result<Value, String> {
        let Some(State::Ready(_)) = self.lookup(entry) else {
            return Err("phrase not ready".into());
        };
        let raw =
            fs::read(entry.job.output.with_extension("traces.json")).map_err(|e| e.to_string())?;
        let mut t: humhum_schema::vocal::VocalTraces =
            serde_json::from_slice(&raw).map_err(|e| e.to_string())?;
        let limit = q.max_points.unwrap_or(512) as usize;
        let lo = q.start_seconds.unwrap_or(0.);
        let hi = q.end_seconds.unwrap_or_else(|| {
            entry
                .job
                .request
                .notes
                .last()
                .map_or(0., |n| n.start_seconds + n.duration_seconds)
        });
        if !(2..=8192).contains(&limit) || lo >= hi {
            return Err("invalid trace range or point limit".into());
        }
        let start = t.seconds.partition_point(|s| *s < lo);
        let end = t.seconds.partition_point(|s| *s < hi);
        let n = (end - start).min(limit);
        let indices = (0..n)
            .map(|i| start + i * (end - start - 1) / (n - 1).max(1))
            .collect::<Vec<_>>();
        for map in [&mut t.target, &mut t.predicted] {
            map.retain(|k, _| q.parameter.is_none_or(|p| *k == p));
            for data in map.values_mut() {
                if data.len() != t.seconds.len() {
                    return Err("invalid trace length".into());
                }
                *data = indices.iter().map(|i| data[*i]).collect();
            }
        }
        t.seconds = indices.iter().map(|i| t.seconds[*i]).collect();
        Ok(json!(t))
    }

    pub(crate) fn status(&self, entry: &Entry) -> Value {
        let mut info = match self.lookup(entry) {
            Some(State::Ready(result)) => {
                json!({"status":"ready","measurements":result})
            }
            Some(State::Rendering) => json!({"status":"rendering"}),
            Some(State::Failed(error)) => json!({"status":"failed","error":error}),
            None => json!({"status":"queued"}),
        };
        info["phrase_id"] = json!(entry.id);
        info["start_beat"] = json!(entry.start_beat);
        info["end_beat"] = json!(entry.end_beat);
        info["syllables"] = json!(entry.job.request.syllables);
        info
    }

    pub(crate) fn retry(&self, entries: &[Entry]) {
        if let Ok(mut results) = self.results.lock() {
            for entry in entries {
                if matches!(results.get(&entry.job.output), Some(State::Failed(_))) {
                    results.remove(&entry.job.output);
                }
            }
        }
    }

    pub(crate) fn clear_failed(&self) {
        if let Ok(mut results) = self.results.lock() {
            results.retain(|_, state| !matches!(state, State::Failed(_)));
        }
    }

    pub(crate) fn render(&self, app: &Path, entry: Entry) -> bool {
        if self.lookup(&entry).is_some() {
            return false;
        }
        let Ok(mut worker) = self.worker.lock() else {
            return false;
        };
        if self.lookup(&entry).is_some() {
            return false;
        }
        if let Ok(mut results) = self.results.lock() {
            results.insert(entry.job.output.clone(), State::Rendering);
        }
        let output = &entry.job.output;
        let result = (|| -> Result<VocalRenderResult, String> {
            fs::create_dir_all(output.parent().ok_or("vocal cache directory is missing")?)
                .map_err(|e| e.to_string())?;
            if worker.is_none() {
                *worker = Some(Worker::start(app)?);
            }
            let reply = match worker
                .as_mut()
                .ok_or("vocal worker missing")?
                .render(&entry.job)
            {
                Ok(reply) => reply,
                Err(error) => {
                    *worker = None;
                    return Err(error);
                }
            };
            let mut render = reply
                .render
                .ok_or_else(|| reply.error.unwrap_or_else(|| "vocal render failed".into()))?;
            // Keep frame data out of status polling and the in-memory render index.
            humhum_paths::write_json(
                &output.with_extension("traces.json"),
                &std::mem::take(&mut render.traces),
            )
            .map_err(|e| e.to_string())?;
            humhum_paths::write_json(&output.with_extension("json"), &render)
                .map_err(|e| e.to_string())?;
            Ok(render)
        })();
        let success = result.is_ok();
        if let Ok(mut results) = self.results.lock() {
            results.insert(
                entry.job.output,
                match result {
                    Ok(render) => State::Ready(render),
                    Err(error) => State::Failed(error),
                },
            );
        }
        success
    }

    pub(crate) fn audio(
        &self,
        entry: &Entry,
        offset: Option<f64>,
        duration: Option<f64>,
    ) -> Result<Vec<u8>, String> {
        let Some(State::Ready(_)) = self.lookup(entry) else {
            return Err("vocal phrase is not ready".into());
        };
        let mut reader = hound::WavReader::open(&entry.job.output).map_err(|e| e.to_string())?;
        let spec = reader.spec();
        let offset = offset.unwrap_or_default();
        let duration = duration.unwrap_or(8.0);
        if !offset.is_finite()
            || offset < 0.0
            || !duration.is_finite()
            || !(0.0 < duration && duration <= 8.0)
        {
            return Err("invalid vocal audio range (maximum duration 8 seconds)".into());
        }
        let first = (offset * f64::from(spec.sample_rate)).round() as u32;
        let count = reader
            .duration()
            .saturating_sub(first)
            .min((duration * f64::from(spec.sample_rate)).round() as u32);
        if count == 0 || count as usize * 2 + 44 > 1024 * 1024 {
            return Err("vocal audio range is empty or exceeds 1 MiB".into());
        }
        reader.seek(first).map_err(|e| e.to_string())?;
        let mut pcm = Vec::with_capacity(count as usize * 2 + 44);
        pcm.extend(b"RIFF");
        pcm.extend((36 + count * 2).to_le_bytes());
        pcm.extend(b"WAVEfmt ");
        pcm.extend(16_u32.to_le_bytes());
        pcm.extend(1_u16.to_le_bytes());
        pcm.extend(1_u16.to_le_bytes());
        pcm.extend(spec.sample_rate.to_le_bytes());
        pcm.extend((spec.sample_rate * 2).to_le_bytes());
        pcm.extend(2_u16.to_le_bytes());
        pcm.extend(16_u16.to_le_bytes());
        pcm.extend(b"data");
        pcm.extend((count * 2).to_le_bytes());
        for sample in reader.into_samples::<f32>().take(count as usize) {
            let value = sample.map_err(|e| e.to_string())?;
            pcm.extend(((value.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes());
        }
        Ok(pcm)
    }

    pub(crate) fn offline_layers(
        &self,
        app: &Path,
        project: &humhum_paths::ProjectPaths,
        state: &ProjectState,
        roots: &[PathBuf],
        range: Option<humhum_schema::BeatRange>,
    ) -> Result<Vec<CompiledAudioClip>, String> {
        let (entries, diagnostics) = entries(project, state, roots, None);
        if let Some(error) = diagnostics.iter().find(|error| {
            range.is_none_or(|r| {
                error["start_beat"].as_f64().unwrap_or_default() < r.end_beat
                    && error["end_beat"].as_f64().unwrap_or_default() > r.start_beat
            })
        }) {
            return Err(error["error"]
                .as_str()
                .unwrap_or("invalid vocal phrase")
                .into());
        }
        for entry in entries.into_iter().filter(|entry| {
            range.is_none_or(|r| entry.start_beat < r.end_beat && entry.end_beat > r.start_beat)
        }) {
            // Wait for an in-flight render of the same content before taking the offline snapshot.
            drop(self.worker.lock().map_err(|_| "vocal worker unavailable")?);
            self.render(app, entry);
        }
        self.layers(project, state, roots, Some(range))
    }

    pub(crate) fn layers(
        &self,
        project: &humhum_paths::ProjectPaths,
        state: &ProjectState,
        roots: &[PathBuf],
        requirement: Option<Option<humhum_schema::BeatRange>>,
    ) -> Result<Vec<CompiledAudioClip>, String> {
        let rate = f64::from(state.global.sample_rate);
        let (entries, _) = entries(project, state, roots, None);
        let mut clips = Vec::new();
        for entry in entries {
            match self.lookup(&entry) {
                Some(State::Ready(result)) => {
                    let conversion = rate / f64::from(result.sample_rate);
                    let start = (entry.start_seconds * rate).round() as i64
                        - (result.onset_offset_samples as f64 * conversion).round() as i64;
                    let end = start + (result.samples as f64 * conversion).round() as i64;
                    if end <= 0 {
                        continue;
                    }
                    clips.push(CompiledAudioClip {
                        warp: None,
                        track_id: entry.track,
                        file_path: entry.job.output.to_string_lossy().into_owned(),
                        start_sample: start.max(0) as u64,
                        end_sample: end as u64,
                        trim_start_samples: (-start).max(0) as u64,
                        fade_in_elapsed_samples: 0,
                        fade_out_remaining_samples: 0,
                        gain_linear: 1.0,
                        fade_in_samples: 0,
                        fade_out_samples: 0,
                    });
                }
                unfinished
                    if requirement.is_some_and(|range| {
                        range.is_none_or(|r| {
                            entry.start_beat < r.end_beat && entry.end_beat > r.start_beat
                        })
                    }) =>
                {
                    return Err(match unfinished {
                        Some(State::Failed(error)) => error,
                        _ => format!("vocal phrase {} is still rendering", entry.id),
                    });
                }
                _ => {}
            }
        }
        Ok(clips)
    }
}
