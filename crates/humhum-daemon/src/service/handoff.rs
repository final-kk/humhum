use super::{HumhumGrpcService, MediaRequest, project_guard};
use humhum_schema::{
    DspKind, ProjectState, SoundSource,
    media::{ExportAudioArgs, ExportFormat, ExportMidiArgs},
};
use serde_json::{Value, json};
use std::{fs, path::Path, sync::Arc};
use tonic::{Request, Status};
fn err(e: impl std::fmt::Display) -> Status {
    Status::internal(e.to_string())
}
fn string(path: &Path) -> Result<String, Status> {
    path.to_str()
        .map(str::to_owned)
        .ok_or_else(|| Status::invalid_argument("导出位置不能表示为 UTF-8"))
}

pub(crate) async fn run(
    grpc: &HumhumGrpcService,
    request: Request<MediaRequest>,
    dry: bool,
) -> Result<Value, Status> {
    let guard = project_guard(&request)?;
    let shared = Arc::clone(&grpc.shared);
    let (state, version, profiles, paths, blobs, batch) = {
        let core = shared.core.lock().map_err(err)?;
        core.check_guard(guard.as_ref())?;
        core.check_version(request.get_ref().expected_version.as_ref())?;
        let version = core.project_version();
        (
            core.store.current_state(),
            version,
            core.profiles.clone(),
            core.paths()?,
            core.store.blobs().clone(),
            super::workspace::ExportBatch::new(core.paths()?, String::new())?,
        )
    };
    tokio::task::spawn_blocking(move || {
        let root=batch.root();
        let mut state = crate::project_media::prepared(&state, &paths)?;
        shared.vst3.resolve_interchange_devices(&mut state);
        let state = Arc::new(state);
        let midi = crate::midi_export::export(
            &state,
            version.clone().into(),
            ExportMidiArgs {
                path: string(&root.join("arrangement.mid"))?,
            },
        )?;
        let daw = crate::dawproject::export(
            &state,
            &blobs,
            &root.join("arrangement.dawproject"),
            &paths.temp(),
        )
        .map_err(err)?;
        let _render = shared.render_lock.lock().map_err(err)?;
        let render =
            |project: &ProjectState, filename: &str, length: Option<u64>| -> Result<_, Status> {
                let (bridge, context) = shared.vst3.prepare_offline_bounce(project).map_err(err)?;
                let mut plan = humhum_compiler::compile_with_vst3(
                    project,
                    version.revision,
                    &profiles,
                    Some(&context),
                )
                .map_err(err)?;
                plan.audio_clips.extend(
                    shared
                        .vocal
                        .offline_layers(
                            &shared.app_root,
                            &paths,
                            project,
                            &shared.diffsinger_roots(),
                            None,
                        )
                        .map_err(err)?,
                );
                let skipped = shared.vst3.skipped_labels(project).map_err(err)?;
                if !skipped.is_empty() {
                    return Err(Status::failed_precondition(format!(
                        "缺少插件，交接包未发布。{skipped:?}"
                    )));
                }
                let content_frames = plan.total_samples;
                // Use the transport's meter-aware postroll, never shorten a longer clip for a handoff.
                plan.total_samples =
                    length.unwrap_or_else(|| plan.playback_end_samples.max(content_frames));
                plan.total_beats = plan.tempo_map.sample_to_beat(plan.total_samples);
                let args = ExportAudioArgs {
                    path: string(&root.join(filename))?,
                    format: ExportFormat::Wav32Float,
                    sample_rate: plan.sample_rate,
                    target_lufs: None,
                    stems: true,
                    range: None,
                };
                let out = humhum_audio::export::export_aligned(&plan, &args, bridge).map_err(err)?;
                for path in std::iter::once(&out.path).chain(out.stems.iter()) {
                    let reader = hound::WavReader::open(path).map_err(err)?;
                    if u64::from(reader.duration()) != plan.total_samples
                        || reader.spec().sample_rate != plan.sample_rate
                    {
                        return Err(err(format!("分轨长度或采样率不一致。{path}")));
                    }
                }
                Ok((
                    plan.total_samples,
                    plan.pdc_report.total_latency_samples,
                    out.telemetry,
                    content_frames,
                ))
            };
        let (frames, latency, telemetry, content_frames) = render(&state, "reference.wav", None)?;
        let tail_frames = frames.saturating_sub(content_frames);
        let peak = {
            let mut wav = hound::WavReader::open(root.join("reference.wav")).map_err(err)?;
            wav.seek(wav.duration().saturating_sub(wav.spec().sample_rate / 20))
                .map_err(err)?;
            let mut peak = 0.0f32;
            for sample in wav.samples::<f32>() {
                peak = peak.max(sample.map_err(err)?.abs());
            }
            peak
        };
        if dry {
            let mut bypass = (*state).clone();
            bypass.master.dsp_chain.clear();
            bypass.master.volume_db = 0.;
            bypass.audio_routes.clear();
            bypass.automation.clear();
            for t in &mut bypass.tracks {
                t.dsp_chain.clear();
                t.sends.clear();
                t.mixer = Default::default();
            }
            render(&bypass, "dry.wav", Some(frames))?;
        }
        let mut text = format!(
            "# {} · {} · r{}\n\n从第 1 小节第 1 拍对齐。采样率 {} Hz，{} 帧，已补偿 {} 个采样的延迟。\n\n参考混音 reference.wav。分轨 reference.stems 为推子后信号。共享总线和主输出处理不能靠分轨相加还原，请避免重复叠加总线。\n\n",
            state.name, version.branch, version.revision, state.global.sample_rate, frames, latency
        );
        text.push_str(&format!(
            "时间线末尾附加 {tail_frames} 帧，参考混音最后 50 毫秒的线性峰值为 {peak:.6}。\n\n"
        ));
        if peak > 0.001 {
            text.push_str("结尾仍有可测信号，请回听尾音。如有截断，请延长工程结束位置再导出。\n\n");
        }
        if dry {
            text.push_str("dry.stems 保留音源内部处理和片段内容，关闭轨道及主输出插入、发送、混音自动化，复位推子、静音、独奏和声像。换用干轨时关闭相应湿轨。\n\n");
        }
        text.push_str("arrangement.mid 保留可编辑音符及 MIDI 事件、速度和拍号。音色和歌声合成依赖宿主。arrangement.dawproject 的转换限制见下方。\n\n");
        let mut tracks = vec![];
        for (i, t) in state.tracks.iter().enumerate() {
            let stem = format!("reference.stems/{}.wav", t.id);
            let dry_path = format!("dry.stems/{}.wav", t.id);
            let source = match &t.source {
                SoundSource::ExternalVst3(p) => {
                    json!({"plugin":p.plugin_name,"vendor":p.vendor,"class":p.class_id,"preset":p.instrument_selection})
                }
                SoundSource::Vocal(v) => json!({"voice":v}),
                SoundSource::NativeSynth(p) => json!({"native":p}),
                SoundSource::Sampler(_) => json!("sampler"),
                SoundSource::AudioPlayer => json!("audio"),
                SoundSource::None => Value::Null,
            };
            let effects=t.dsp_chain.iter().map(|s|match &s.kind{
                    DspKind::ExternalVst3(p)=>json!({"enabled":s.enabled,"plugin":p.plugin_name,"class":p.class_id,"vendor":p.vendor}),
                    _=>json!(s),
                }).collect::<Vec<_>>();
            let wet = root.join(&stem).is_file().then_some(stem);
            let raw = root.join(&dry_path).is_file().then_some(dry_path);
            text.push_str(&format!(
                "{}. {} · {} · {}\n",
                i + 1,
                t.name,
                wet.as_deref().unwrap_or("无独立分轨"),
                source
            ));
            tracks.push(json!({"index":i+1,"name":t.name,"kind":t.kind,"id":t.id,"stem":wet,"dry":raw,"source":source,"effects":effects,
                   "mixer":t.mixer,"sends":t.sends,"clips":t.clips.iter().map(|c|json!({"id":c.id,"name":c.name,"start":c.start_beat,"duration":c.duration_beats})).collect::<Vec<_>>()}));
        }
        text.push_str("\n## 迁移提示\n\n");
        for issue in &daw.issues {
            text.push_str(&format!("- {}\n", issue.detail));
        }
        text.push_str("请在目标宿主检查插件、歌词、踏板、自动化和延迟，并与参考混音比较。\n");
        let manifest = json!({"version":version,"project":state.id,"name":state.name,"sample_rate":state.global.sample_rate,
              "origin_beat":0,"frames":frames,"tail_frames":tail_frames,"last_50ms_peak":peak,"compensated_samples":latency,"tempo":state.global.tempo_map,"meter":state.global.time_signatures,
              "chords":state.global.chord_track,"key":state.global.key_signature,
              "organization":state.global.composition.as_ref().map(|c|c.model),
              "performance":"constraint-resolved editable MIDI and DAWproject notes",
              "sections":state.global.sections,"tracks":tracks,"master":state.master,"routing":state.audio_routes,
              "midi":{"notes":midi.notes,"tracks":midi.tracks,"ticks_per_quarter":midi.ticks_per_quarter},"dawproject":daw,"reference":telemetry});
        fs::write(root.join("README.md"), text).map_err(err)?;
        humhum_paths::write_json(&root.join("manifest.json"), &manifest).map_err(err)?;
        let destination=batch.publish()?;
        Ok(
            json!({"version":version,"directory":destination,"frames":frames,"tracks":tracks.len(),"dry":dry,"issues":daw.issues}),
        )
    })
    .await
    .map_err(err)?
}
