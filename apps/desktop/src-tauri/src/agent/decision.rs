use super::{listen::Listening, local, media, render_audio::ScratchRender, tools::ToolRun};
use humhum_api::{HumhumClient, pb::ProjectVersion};
use humhum_schema::agent::{DecisionQuestion, JudgeAudioArgs, ListenArgs};
use serde_json::{Value, json};

pub(super) struct Prepared {
    input: Value,
    questions: Value,
    samples: Option<Listening>,
    pub review: Vec<Value>,
}

fn validate(args: &JudgeAudioArgs, slug: &str) -> Result<(), String> {
    if args.model.as_deref().is_some_and(|m| m != slug) {
        return Err("模型与用户指定的判断模型不一致，请省略 model。".into());
    }
    if !(1..=1000).contains(&args.questions.len()) {
        return Err("需要 1–1000 个判断问题".into());
    }
    for (key, question) in &args.questions {
        if !(1..=64).contains(&key.len())
            || !key
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        {
            return Err("判断问题键仅允许 1–64 个字母、数字、下划线或短横线".into());
        }
        let valid = match question {
            DecisionQuestion::Choice { criteria, .. } => (2..=255).contains(&criteria.len()),
            DecisionQuestion::Score { criteria, .. } => {
                (2..=255).contains(&criteria.len()) && criteria.iter().all(|s| !s.trim().is_empty())
            }
            DecisionQuestion::Noul { .. } => true,
        };
        if !valid {
            return Err(format!("问题 {key} 需要 2–255 个有效选项或分档"));
        }
    }
    Ok(())
}

fn blocks(input: &mut Value) -> &mut [Value] {
    match input {
        Value::Array(items) => items.as_mut_slice(),
        one => std::slice::from_mut(one),
    }
}

impl Prepared {
    pub async fn new(
        run: &ToolRun<'_>,
        client: &mut HumhumClient,
        value: &Value,
    ) -> Result<Self, String> {
        let model = run
            .settings
            .decision
            .as_ref()
            .ok_or("未配置音频判断模型。")?;
        let args: JudgeAudioArgs =
            serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
        validate(&args, &model.model.id.slug)?;
        let mut input = json!(args.input);
        let mut audio = vec![];
        let mut review = vec![];
        if blocks(&mut input).is_empty() {
            return Err("判断输入为空".into());
        }
        for block in blocks(&mut input) {
            if block["type"] == "audio" {
                let mut sample: humhum_schema::agent::ListenSample =
                    serde_json::from_value(block["sample"].take()).map_err(|e| e.to_string())?;
                sample.index = None;
                if sample.gain_db.is_some() {
                    return Err("判断输入不支持隐式电平修改".into());
                }
                audio.push(sample);
            } else if let Some(id) = block.get("source_id") {
                let asset = local::decision_attachment(
                    run.attachment_directory,
                    run.attachments,
                    serde_json::from_value(id.clone()).map_err(|e| e.to_string())?,
                    block["type"].as_str().unwrap_or_default(),
                )?;
                review.push(json!({"summary":format!("发送附件 {} · {}",id,asset["mime_type"])}));
                block["asset"] = asset;
            }
        }
        let samples = if audio.is_empty() {
            None
        } else {
            let selection = Listening::prepare(
                run.storage,
                client,
                run.render_directory.ok_or("缺少渲染目录")?,
                run.attachment_directory,
                run.attachments,
                ListenArgs {
                    query: "judgement".into(),
                    samples: audio,
                    blind: true,
                    transcription: false,
                    independent: true,
                    match_loudness: Some(false),
                },
            )
            .await?;
            review.extend(selection.review());
            Some(selection)
        };
        Ok(Self {
            input,
            questions: value["questions"].clone(),
            samples,
            review,
        })
    }

    pub async fn execute(
        mut self,
        run: &ToolRun<'_>,
        client: &mut HumhumClient,
        binding: &ProjectVersion,
    ) -> Result<Value, String> {
        let model = run
            .settings
            .decision
            .as_ref()
            .ok_or("未配置音频判断模型。")?;
        let scratch = ScratchRender::new(run.render_directory.ok_or("缺少渲染目录")?).await?;
        if let Some(samples) = self.samples {
            let mut files = samples
                .decision_files(client, scratch.path())
                .await?
                .into_iter();
            for block in blocks(&mut self.input) {
                if block["type"] == "audio" {
                    *block = json!({"type":"audio","asset":{"path":files.next().ok_or("缺少判断音频")?,"mime_type":"audio/wav"}});
                }
            }
        }
        let status = client.get_agent_status().await.map_err(|e| e.to_string())?;
        if status.version.as_ref() != Some(binding) {
            return Err("判断前工程已变化，请重新选择。".into());
        }
        let started = std::time::Instant::now();
        let result = media::media_rpc(
            json!({"kind":"decision","settings":run.settings.network,"model":model,
            "input":self.input,"questions":self.questions}),
            "decision_ready",
        )
        .await;
        run.events.emit(json!({"kind":"service_usage","service":{"role":"decision",
            "id":format!("{}/{}",model.model.id.provider_id,model.model.id.slug),
            "rates":model.model.rates,"ok":result.is_ok(),"ms":started.elapsed().as_millis(),"attempt":1,
            "cached":0,"output":0,"input":result.as_ref().ok().and_then(|v|v["usage"]["total_input_tokens"].as_u64())}}));
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ordered_mixed_questions_use_authorized_media_selectors() {
        let sample = uuid::Uuid::new_v4();
        let request = json!({
            "input":[{"type":"text","text":"A"},{"type":"audio","sample":{"id":sample,"last_seconds":2}},
                     {"type":"document","source_id":sample,"processing":"layout"}],
            "questions":{
                "velocity":{"type":"noul","instructions":[{"type":"text","text":"Quiet?"}]},
                "q_A":{"type":"choice","instructions":{"type":"text","text":"Which?"},"criteria":{"start":"A","end":"B"}},
                "score01":{"type":"score","instructions":"Level?","criteria":["quiet","medium","loud"]}
            }
        });
        let mut args: JudgeAudioArgs = serde_json::from_value(request.clone()).unwrap();
        validate(&args, "bound").unwrap();
        assert_eq!(json!(args.questions), request["questions"]);
        args.model = Some("other".into());
        assert!(validate(&args, "bound").is_err());
        for forbidden in [
            json!({"type":"audio","data":"raw"}),
            json!({"type":"image","uri":"file://local"}),
            json!({"type":"audio","sample":{"id":sample,"path":"local.wav"}}),
        ] {
            let mut bad = request.clone();
            bad["input"] = forbidden;
            assert!(serde_json::from_value::<JudgeAudioArgs>(bad).is_err());
        }
    }
}
