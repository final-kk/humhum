use super::*;
use std::time::Instant;
use uuid::Uuid;
pub(super) struct TrialHost {
    pub(super) app: humhum_paths::AppPaths,
    pub(super) root: PathBuf,
    pub(super) c: HumhumClient,
    pub(super) session_id: Uuid,
    pub(super) execution: AgentExecution,
}
impl TrialHost {
    #[cfg(test)]
    pub(super) async fn turn(
        &self,
        model: ModelRef,
        prompt: &str,
        history: Value,
    ) -> Result<(Value, Value), String> {
        self.perform(Some(model), prompt, history, true, &|_| {})
            .await
    }
    pub(super) async fn perform(
        &self,
        model: Option<ModelRef>,
        prompt: &str,
        history: Value,
        fixture: bool,
        observe: &(dyn Fn(&Value) + Send + Sync),
    ) -> Result<(Value, Value), String> {
        let started = Instant::now();
        let snap = self
            .c
            .clone()
            .get_project_state()
            .await
            .map_err(|e| e.to_string())?;
        let v = snap.project_version.ok_or("缺少工程版本")?;
        let reasoning = fixture.then_some(Reasoning::Medium);
        let mut settings = if let Some(entry) = &model {
            config::run_settings_at(self.app.clone(), Some(entry), reasoning)?
        } else {
            AgentSettings::default()
        };
        let experiment = snap.state.global.composition.is_some();
        let limits = if !fixture {
            None
        } else if experiment {
            settings.search = None;
            settings.search_keys.clear();
            settings.native_listen = false;
            settings.listen = None;
            settings.music = None;
            settings.decision = None;
            settings.live_media = false;
            settings.speech = None;
            settings.prompt_script.clear();
            Some(json!({"steps":32,"minutes":12}))
        } else {
            Some(json!({"steps":12,"minutes":6}))
        };
        let id = Uuid::new_v4();
        let request = StartRequest {
            execution: self.execution,
            run_id: id,
            instance_id: v.session_id.clone(),
            session_id: self.session_id,
            prompt: prompt.into(),
            candidate_feedback: None,
            audition: None,
            attachments: vec![],
            library: vec![],
            history,
            compact: false,
            persistent: false,
            limits: limits.clone(),
            verify_generators: !fixture,
            lab_script: model.is_none(),
            context: TurnContext {
                project_id: Some(snap.state.id.to_string()),
                branch: Some(v.branch.clone()),
                references: vec![],
                playhead_beat: Some(if experiment { 0. } else { 140. }),
                loop_enabled: Some(false),
            },
            approval: ApprovalMode::Full,
            model: model.clone(),
            reasoning,
        };
        let messages = std::sync::Mutex::new(vec![]);
        let trace = std::sync::Mutex::new(Vec::<Value>::new());
        let deliver = |event: Value| {
            let mut e = event["event"].clone();
            observe(&e);
            if experiment
                && let Some(call) = e["callId"].as_str()
                && !call.starts_with("script-call:")
                && matches!(
                    e["kind"].as_str(),
                    Some("tool_queued" | "tool_running" | "tool_result" | "tool_size")
                )
            {
                let mut rows = trace.lock().unwrap();
                let index = rows
                    .iter()
                    .position(|r| r["callId"] == call)
                    .unwrap_or_else(|| {
                        rows.push(json!({"callId":call,"state":"unconfirmed","name":e["name"]}));
                        rows.len() - 1
                    });
                let row = &mut rows[index];
                for key in ["name", "step", "input", "result", "bytes", "summary"] {
                    if !e[key].is_null() {
                        row[key] = e[key].clone();
                    }
                }
                if e["kind"] == "tool_result" {
                    row["state"] = json!(if e["result"]["error"].is_string() {
                        if e["result"]["committed"]
                            .as_array()
                            .is_some_and(|a| !a.is_empty())
                        {
                            "partial"
                        } else {
                            "failed"
                        }
                    } else if e["result"]["denied"] == true {
                        "denied"
                    } else if e["result"]["stale"] == true {
                        "stale"
                    } else {
                        "complete"
                    });
                }
            }
            if e["kind"] == "usage"
                || e["kind"] == "service_usage"
                || e["kind"] == "tool_result"
                || e["kind"] == "model_retry"
                || e["kind"] == "task_progress"
                || e["kind"] == "failed"
                || e["kind"] == "done"
                || e["kind"] == "text"
            {
                if e["kind"] == "tool_result" {
                    e = json!({"kind":"tool_result","elapsed_ms":started.elapsed().as_millis(),"name":e["name"],"error_code":e["result"]["error_code"],"id":e["callId"],"result_bytes":e["result"].to_string().len(),"error":e["result"]["error"].as_str().map(|s|s.chars().take(240).collect::<String>())});
                }
                messages.lock().unwrap().push(e)
            }
        };
        let events = RunEvents {
            deliver: &deliver,
            user_notes: if fixture {
                self.root.join("experiment-user")
            } else {
                self.app.agent()
            },
            cache: self.app.cache(),
            id,
            sequence: Default::default(),
        };
        let (_send, rx) = mpsc::channel(8);
        let inputs = (
            tokio::sync::watch::channel(self.execution).1,
            Default::default(),
            Default::default(),
        );
        let task = run(
            &events,
            settings,
            self.c.clone(),
            request,
            self.root.join("attachments"),
            rx,
            inputs,
        );
        let outcome = if fixture {
            tokio::time::timeout(
                std::time::Duration::from_secs(if experiment { 780 } else { 540 }),
                task,
            )
            .await
        } else {
            Ok(task.await)
        };
        let mut messages = messages.into_inner().unwrap();
        let mut terminal = if messages
            .last()
            .is_some_and(|m| matches!(m["kind"].as_str(), Some("failed" | "done")))
        {
            messages.pop().unwrap()
        } else {
            json!({"kind":"interrupted","message":match &outcome {
                Err(_)=>"evaluation timeout".to_string(),
                Ok(Err(e))=>e.clone(),
                _=>"missing terminal event".to_string()
            }})
        };
        let history = terminal["history"].take();
        let truncated = messages
            .iter()
            .any(|m| m["kind"] == "text" && m["segment"] == "receipt-report");
        let mut counts = [0u64; 3];
        let mut services = vec![];
        let mut steps = vec![];
        let mut retries = 0;
        let mut tools = vec![];
        let mut progress = Value::Null;
        let mut answer = String::new();
        for m in messages {
            match m["kind"].as_str() {
                Some("service_usage") => services.push(m["service"].clone()),
                Some("usage") => {
                    counts[0] += m["inputTokens"].as_u64().unwrap_or(0);
                    counts[1] += m["inputTokenDetails"]["cacheReadTokens"]
                        .as_u64()
                        .unwrap_or(0);
                    counts[2] += m["outputTokens"].as_u64().unwrap_or(0);
                    steps.push(m);
                }
                Some("tool_result") => tools.push(m),
                Some("model_retry") => retries += 1,
                Some("task_progress") => progress = m["progress"].clone(),
                Some("text") => answer.push_str(m["text"].as_str().unwrap_or_default()),
                _ => (),
            }
        }
        Ok((
            history,
            json!({"id":id,"model":model.as_ref().map(|m|m.slug.as_str()).unwrap_or("TypeScript"),"budget":limits,"ms":started.elapsed().as_millis(),
            "terminal":if truncated {"interrupted"}else{terminal["kind"].as_str().unwrap_or("interrupted")},"truncated":truncated,"detail":terminal["detail"],"error":terminal["message"].as_str().map(|s|s.chars().take(300).collect::<String>()),
            "services":services,"steps":steps,"trace":trace.into_inner().unwrap(),"finished":matches!(outcome,Ok(Ok(()))),"input":counts[0],"cached":counts[1],"output":counts[2],"retries":retries,"tools":tools,"progress":progress,"answer":answer}),
        ))
    }
}
