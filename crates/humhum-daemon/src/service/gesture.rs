use super::*;
use crate::automation_write::Pass;
use humhum_schema::numeric::automation;
use humhum_schema::automation::{
    AutomationGesture, AutomationInterpolation, AutomationLane, AutomationMode, AutomationPoint,
    AutomationTarget,
};

impl HumhumGrpcService {
    fn audition_pass(&self, core: &mut DaemonCore, pass: Option<&Pass>) -> Result<(), Status> {
        let mut state = (*core.store.current_state()).clone();
        state.global.sample_rate = core.current_plan.sample_rate;
        if let Some(pass) = pass
            && pass.lane.points.is_empty()
        {
            state.automation.push(AutomationLane {
                points: vec![AutomationPoint {
                    beat: 0.,
                    value: pass.initial,
                    interpolation: AutomationInterpolation::Hold,
                }],
                ..pass.lane.clone()
            });
        }
        humhum_state::validate_project(&state)
            .map_err(|e| Status::invalid_argument(e.to_string()))?;
        let routing = self
            .shared
            .vst3
            .prepare_rt(&state, None)
            .map_err(Status::failed_precondition)?;
        if let Some(Pass {
            lane:
                AutomationLane {
                    target:
                        AutomationTarget::Vst3Parameter {
                            instance_id,
                            param_id,
                        },
                    ..
                },
            ..
        }) = pass
            && !routing
                .context
                .automation_parameters
                .get(instance_id)
                .is_some_and(|parameters| parameters.contains_key(param_id))
        {
            return Err(Status::failed_precondition(
                "VST3 automation target is unavailable",
            ));
        }
        let revision = core.store.revision();
        let (plan, assets) = self.compile_playback(core, &state, revision, &routing, None)?;
        self.audio_swap(Arc::clone(&plan), assets, routing)?;
        core.current_plan = plan;
        self.shared
            .audio
            .audition_automation(pass.and_then(Pass::live))
            .map_err(|e| Status::internal(e.to_string()))
    }

    pub(super) fn finish_automation(
        &self,
        core: &mut DaemonCore,
        write: bool,
        call_id: String,
    ) -> Result<(), Status> {
        let Some(mut pass) = core.automation_pass.clone() else {
            return Ok(());
        };
        pass.observe(core.playhead_beat, None);
        if let Some(lane) = write
            .then(|| pass.recorded(&core.current_plan.tempo_map))
            .flatten()
        {
            let version = core.project_version();
            let state = core.store.current_state();
            let original = state
                .automation
                .iter()
                .find(|a| a.track_id == pass.lane.track_id && a.target == pass.lane.target);
            if version.session_id != pass.version.session_id
                || version.branch != pass.version.branch
                || original.map_or(&[][..], |a| a.points.as_slice()) != pass.lane.points
            {
                return Err(Status::aborted(
                    "automation target changed during this pass; cancel and review the current lane",
                ));
            }
            let mut candidate = core.store.clone();
            let result = candidate
                .apply_media_capture(Command::SetAutomationLane { lane })
                .map_err(|e| Status::invalid_argument(e.to_string()))?;
            self.commit_and_broadcast_locked(core, candidate, result, call_id, false)?;
        } else {
            self.audition_pass(core, None)?;
        }
        core.automation_pass = None;
        Ok(())
    }

    pub(super) fn gesture_locked(
        &self,
        core: &mut DaemonCore,
        action: AutomationGesture,
        call_id: String,
    ) -> Result<serde_json::Value, Status> {
        match action {
            AutomationGesture::Status => {}
            AutomationGesture::Arm {
                mode,
                track_id,
                target,
                initial_value,
            } => {
                if mode == AutomationMode::Read {
                    self.finish_automation(core, true, call_id)?;
                } else {
                    if core.automation_pass.is_some() {
                        return Err(Status::failed_precondition(
                            "finish the current automation pass before arming another",
                        ));
                    }
                    let initial_value =
                        automation(target, initial_value).map_err(Status::invalid_argument)?;
                    let state = core.store.current_state();
                    let points = state
                        .automation
                        .iter()
                        .find(|a| a.track_id == track_id && a.target == target)
                        .map(|a| a.points.clone())
                        .unwrap_or_default();
                    let mut pass = Pass::new(
                        mode,
                        track_id,
                        target,
                        points,
                        initial_value,
                        core.project_version(),
                    );
                    if core.is_playing {
                        pass.start_playback(core.playhead_beat);
                    }
                    self.audition_pass(core, Some(&pass))?;
                    core.automation_pass = Some(pass);
                }
            }
            action => {
                let pass_id = match action {
                    AutomationGesture::Touch { pass_id, .. }
                    | AutomationGesture::Move { pass_id, .. }
                    | AutomationGesture::Release { pass_id }
                    | AutomationGesture::Finish { pass_id }
                    | AutomationGesture::Cancel { pass_id } => pass_id,
                    _ => return Err(Status::internal("invalid gesture")),
                };
                let pass = core
                    .automation_pass
                    .as_ref()
                    .filter(|p| p.id == pass_id)
                    .ok_or_else(|| {
                        Status::failed_precondition("automation pass is no longer active")
                    })?;
                match action {
                    AutomationGesture::Finish { .. } | AutomationGesture::Cancel { .. } => self
                        .finish_automation(
                            core,
                            matches!(action, AutomationGesture::Finish { .. }),
                            call_id,
                        )?,
                    _ => {
                        if !core.is_playing {
                            return Err(Status::failed_precondition(
                                "start playback before writing automation",
                            ));
                        }
                        core.check_version(Some(&pass.version))?;
                        let mut pending = pass.clone();
                        let beat = core.playhead_beat;
                        match action {
                            AutomationGesture::Touch { value, .. } => {
                                pending.touch(beat, automation(pass.lane.target,value).map_err(Status::invalid_argument)?, true)
                            }
                            AutomationGesture::Move { value, .. } => {
                                pending.touch(beat, automation(pass.lane.target,value).map_err(Status::invalid_argument)?, false)
                            }
                            AutomationGesture::Release { .. } => pending.release(beat),
                            _ => return Err(Status::internal("invalid gesture")),
                        }
                        .map_err(Status::invalid_argument)?;
                        self.shared
                            .audio
                            .audition_automation(pending.live())
                            .map_err(|e| Status::internal(e.to_string()))?;
                        core.automation_pass = Some(pending);
                    }
                }
            }
        }
        let version = core.project_version();
        Ok(core.automation_pass.as_ref().map_or_else(||serde_json::json!({"mode":"read","version":version,"revision":version.revision}),
            |p|serde_json::json!({"mode":p.mode,"pass_id":p.id,"track_id":p.lane.track_id,"target":p.lane.target,
                "writing":p.live().is_some(),"value":p.live().map(|v|v.value),"revision":version.revision})))
    }
}
