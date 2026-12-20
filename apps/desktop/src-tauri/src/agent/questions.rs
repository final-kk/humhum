use super::{AgentController, ApprovalMode, Arc, Mutex, State, Value, json};
use humhum_schema::agent::AskUserArgs;
use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::{sync::Notify, time::Instant};
use uuid::Uuid;

const RESPONSE_WINDOW: Duration = Duration::from_secs(60);
type Answers = BTreeMap<String, Option<String>>;

#[derive(Clone, Default)]
pub(super) struct Mailbox {
    batches: Arc<Mutex<BTreeMap<Uuid, Batch>>>,
    changed: Arc<Notify>,
}

struct Batch {
    input: AskUserArgs,
    state: ReplyState,
}

enum ReplyState {
    Timed(Instant),
    Waiting,
    Answered(Answers),
}

impl Mailbox {
    pub async fn ask(&self, input: Value, approval: ApprovalMode) -> Result<Value, String> {
        let input: AskUserArgs = serde_json::from_value(input).map_err(|e| e.to_string())?;
        let mut ids = HashSet::new();
        if !(1..=12).contains(&input.questions.len())
            || input.questions.iter().any(|q| {
                q.id.trim().is_empty()
                    || q.id.len() > 80
                    || !ids.insert(&q.id)
                    || q.question.trim().is_empty()
                    || q.question.len() > 2048
                    || q.options.len() > 4
                    || q.options
                        .iter()
                        .any(|s| s.trim().is_empty() || s.len() > 512)
                    || q.range
                        .is_some_and(|r| r.start_beat < 0. || r.end_beat <= r.start_beat)
            })
        {
            return Err("每组 1 至 12 个问题，使用唯一 ID、非空问题和最多四个选项。".into());
        }
        let id = Uuid::new_v4();
        let mut receipt = json!({"question_id":id,"status":"pending","instruction":"Wait for user_answers. Skips and timeouts grant no approval."});
        let mut batches = self.batches.lock().await;
        let state = if approval == ApprovalMode::Full {
            // Only the display needs wall time. All reply transitions use the same monotonic clock.
            let wall = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|e| e.to_string())?;
            receipt["deadline_ms"] = json!((wall + RESPONSE_WINDOW).as_millis());
            ReplyState::Timed(Instant::now() + RESPONSE_WINDOW)
        } else {
            ReplyState::Waiting
        };
        batches.insert(id, Batch { input, state });
        Ok(receipt)
    }

    async fn engage(&self, ids: Vec<Uuid>) -> Vec<Uuid> {
        let mut batches = self.batches.lock().await;
        let now = Instant::now();
        let mut engaged = Vec::new();
        for id in ids {
            if let Some(batch) = batches.get_mut(&id)
                && let ReplyState::Timed(deadline) = batch.state
                && now < deadline
            {
                batch.state = ReplyState::Waiting;
                engaged.push(id);
            }
        }
        if !engaged.is_empty() {
            self.wake();
        }
        engaged
    }

    async fn answer(&self, id: Uuid, answers: Answers) -> Result<(), String> {
        let mut batches = self.batches.lock().await;
        let batch = batches.get_mut(&id).ok_or("问题已过期")?;
        match batch.state {
            ReplyState::Answered(_) => return Err("已回答。".into()),
            ReplyState::Timed(deadline) if Instant::now() >= deadline => {
                return Err("问题已过期".into());
            }
            _ => {}
        }
        if answers.len() != batch.input.questions.len()
            || batch
                .input
                .questions
                .iter()
                .any(|q| !answers.contains_key(&q.id))
            || answers
                .values()
                .flatten()
                .any(|s| s.len() > 8192 || s.trim().is_empty())
        {
            return Err("请回答每项或跳过。".into());
        }
        batch.state = ReplyState::Answered(answers);
        self.wake();
        Ok(())
    }

    pub(super) fn wake(&self) {
        // A run has one sidecar reader. Keep a permit if it hasn't started waiting yet.
        self.changed.notify_one();
    }

    pub(super) async fn wait(&self, ids: &[Uuid], pause: &AtomicBool) -> Result<(), String> {
        if ids.is_empty() {
            return Err("缺少要等待的问题。".into());
        }
        while !pause.load(Ordering::Acquire) {
            let mut next: Option<Instant> = None;
            {
                let batches = self.batches.lock().await;
                let now = Instant::now();
                for id in ids {
                    match batches.get(id).ok_or("问题不存在。")?.state {
                        ReplyState::Timed(deadline) if now < deadline => {
                            next = Some(next.map_or(deadline, |time| time.min(deadline)));
                        }
                        ReplyState::Waiting => {}
                        ReplyState::Answered(_) | ReplyState::Timed(_) => return Ok(()),
                    }
                }
            }
            if let Some(deadline) = next {
                let _ = tokio::time::timeout_at(deadline, self.changed.notified()).await;
            } else {
                self.changed.notified().await;
            }
        }
        Ok(())
    }

    pub async fn delivered(&self) -> Value {
        let batches = self.batches.lock().await;
        let now = Instant::now();
        let mut delivered = Vec::new();
        for (id, batch) in batches.iter() {
            match &batch.state {
                ReplyState::Timed(deadline) if now >= *deadline => delivered.push(json!({
                    "question_id": id, "status": "unanswered", "approval": "full", "responses": []
                })),
                ReplyState::Answered(answers) => {
                    let responses = batch
                        .input
                        .questions
                        .iter()
                        .map(|q| {
                            let answer = &answers[&q.id];
                            json!({
                                "id":q.id, "question":q.question, "candidate_id":q.candidate_id,
                                "audio_id":q.audio_id, "receipt_id":q.receipt_id, "range":q.range,
                                "answer":answer, "skipped":answer.is_none()
                            })
                        })
                        .collect::<Vec<_>>();
                    delivered.push(json!({"question_id":id,"responses":responses}));
                }
                _ => {}
            }
        }
        Value::Array(delivered)
    }
}

async fn mailbox(controller: &AgentController, run_id: Uuid) -> Result<Mailbox, String> {
    Ok(controller
        .0
        .lock()
        .await
        .get(&run_id)
        .ok_or("本轮已经结束，请在对话中补充。")?
        .questions
        .clone())
}

#[tauri::command]
pub(crate) async fn agent_engage_questions(
    controller: State<'_, AgentController>,
    run_id: Uuid,
    question_ids: Vec<Uuid>,
) -> Result<Vec<Uuid>, String> {
    Ok(mailbox(&controller, run_id)
        .await?
        .engage(question_ids)
        .await)
}

#[tauri::command]
pub(crate) async fn agent_answer_questions(
    controller: State<'_, AgentController>,
    run_id: Uuid,
    question_id: Uuid,
    answers: Answers,
) -> Result<(), String> {
    mailbox(&controller, run_id)
        .await?
        .answer(question_id, answers)
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn ask(mailbox: &Mailbox, approval: ApprovalMode) -> Uuid {
        let clock = || {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_millis()
        };
        let before = clock();
        let receipt = mailbox
            .ask(
                json!({"questions":[{"id":"q","question":"A or B?"}]}),
                approval,
            )
            .await
            .unwrap();
        if approval == ApprovalMode::Full {
            let end = u128::from(receipt["deadline_ms"].as_u64().unwrap());
            assert!((before + 60_000..=clock() + 60_000).contains(&end));
        } else {
            assert!(receipt.get("deadline_ms").is_none());
        }
        serde_json::from_value(receipt["question_id"].clone()).unwrap()
    }

    #[tokio::test]
    async fn proposal_and_session_wait_without_a_deadline_until_answer_or_skip() {
        let mailbox = Mailbox::default();
        for (approval, answer) in [
            (ApprovalMode::Session, None),
            (ApprovalMode::Proposal, Some("B".to_string())),
        ] {
            let id = ask(&mailbox, approval).await;
            assert!(matches!(mailbox.batches.lock().await[&id].state, ReplyState::Waiting));
            assert!(mailbox.engage(vec![id]).await.is_empty());
            let ids = [id];
            let pause = AtomicBool::new(false);
            let pending = mailbox.wait(&ids, &pause);
            tokio::pin!(pending);
            tokio::select! {
                biased;
                _ = &mut pending => panic!("untimed question returned without an answer"),
                result = mailbox.answer(id, Answers::from([("q".into(), answer.clone())])) => result.unwrap(),
            }
            tokio::time::timeout(Duration::from_secs(2), pending).await.unwrap().unwrap();
            let delivered = mailbox.delivered().await;
            let reply = delivered.as_array().unwrap().iter().find(|q| q["question_id"] == json!(id)).unwrap();
            assert_eq!(reply["responses"][0]["answer"], json!(answer));
            assert_eq!(reply["responses"][0]["skipped"], answer.is_none());
        }
    }

    #[tokio::test]
    async fn timeout_has_no_answers_and_cannot_be_overwritten_or_engaged() {
        let mailbox = Mailbox::default();
        let active = ask(&mailbox, ApprovalMode::Full).await;
        let expiring = ask(&mailbox, ApprovalMode::Full).await;
        mailbox
            .batches
            .lock()
            .await
            .get_mut(&expiring)
            .unwrap()
            .state = ReplyState::Timed(Instant::now() + Duration::from_millis(1));
        tokio::time::timeout(
            Duration::from_secs(2),
            mailbox.wait(&[active, expiring], &AtomicBool::new(false)),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(
            mailbox
                .engage(vec![expiring, active, active, Uuid::nil()])
                .await,
            [active]
        );
        assert!(
            mailbox
                .answer(expiring, Answers::from([("q".into(), None)]))
                .await
                .is_err()
        );
        assert_eq!(
            mailbox.delivered().await,
            json!([{
                "question_id":expiring, "status":"unanswered", "approval":"full", "responses":[]
            }])
        );
    }

    #[tokio::test]
    async fn engaging_while_waiting_holds_only_selected_batches_until_answer_or_pause() {
        let mailbox = Mailbox::default();
        let first = ask(&mailbox, ApprovalMode::Full).await;
        let second = ask(&mailbox, ApprovalMode::Full).await;
        let pause = AtomicBool::new(false);
        let ids = [first, second];
        let waiting = mailbox.wait(&ids, &pause);
        tokio::pin!(waiting);
        tokio::select! {
            biased;
            _ = &mut waiting => panic!("pending batches must hold the run"),
            result = mailbox.engage(ids.to_vec()) => assert_eq!(result, ids),
        }
        assert!(matches!(
            mailbox.batches.lock().await[&first].state,
            ReplyState::Waiting
        ));
        assert_eq!(mailbox.delivered().await, json!([]));
        tokio::select! {
            biased;
            _ = &mut waiting => panic!("engaging is not an answer"),
            result = mailbox.answer(second, Answers::from([("q".into(), Some("B".into()))])) => result.unwrap(),
        }
        tokio::time::timeout(Duration::from_secs(2), waiting)
            .await
            .unwrap()
            .unwrap();
        let delivered = mailbox.delivered().await;
        assert_eq!(delivered[0]["question_id"], json!(second));
        assert_eq!(delivered[0]["responses"][0]["answer"], "B");

        let ids = [first];
        let pending = mailbox.wait(&ids, &pause);
        tokio::pin!(pending);
        tokio::select! {
            biased;
            _ = &mut pending => panic!("first batch has not been answered"),
            _ = std::future::ready(()) => {
                pause.store(true, Ordering::Release);
                mailbox.wake();
            }
        }
        tokio::time::timeout(Duration::from_secs(2), pending)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(mailbox.delivered().await, delivered);
    }

    #[tokio::test]
    async fn skip_is_explicit_and_answers_do_not_consume_other_control_messages() {
        let mailbox = Mailbox::default();
        let a=mailbox.ask(json!({"questions":[{"id":"v","question":"Vocal?"},{"id":"g","question":"Groove?"}]}), ApprovalMode::Session).await.unwrap();
        let id = serde_json::from_value(a["question_id"].clone()).unwrap();
        assert!(mailbox.answer(id, BTreeMap::new()).await.is_err());
        mailbox
            .answer(
                id,
                BTreeMap::from([("v".into(), None), ("g".into(), Some("保留".into()))]),
            )
            .await
            .unwrap();
        let result = mailbox.delivered().await;
        assert_eq!(result[0]["responses"][0]["skipped"], true);
        assert_eq!(result[0]["responses"][1]["answer"], "保留");
        assert!(mailbox.answer(id, BTreeMap::new()).await.is_err());
    }
}
