//! Non-default smoke-feature automation for SP05 GUI verification. This file
//! is compiled only with `--features smoke-index`; normal Release has no
//! automatic local index, material confirmation or evidence-selection hook.

use super::*;
use screenplay_core::source_index::summary::IndexStatus;

impl ScreenplayApp {
    pub(super) fn smoke_index(&mut self, ctx: &e::Context) {
        let view = self.smoke_index_view.clone();
        if !self.smoke_index_evidence_selected
            && (view.as_deref() == Some("evidence")
                || std::env::var("ANIMATION_AGENT_SCREENPLAY_INDEX_EVIDENCE").is_ok_and(|value| value == "first"))
            && let Some(session) = self.session.as_ref()
        {
            let doc = session.document().clone();
            if let Some(evidence) = doc.sources.evidence.first() {
                if self.library.select_evidence(&doc, &evidence.id) {
                    self.smoke_index_evidence_selected = true;
                    self.left_tab = LeftTab::Library;
                    self.agent_mode = AgentMode::Create;
                    self.status = format!("已定位证据 {}", evidence.id);
                }
            } else if self.library.runtime.is_some() {
                self.smoke_index_evidence_selected = true;
                self.library.notice = Some("当前文档尚无已采纳原文证据可定位".into());
            }
        }
        if let Some(chapter) = std::env::var("ANIMATION_AGENT_SCREENPLAY_INDEX_CHAPTER")
            .ok()
            .and_then(|value| value.parse::<usize>().ok())
            && let Some(runtime) = self.library.runtime.as_ref()
            && let Some(chapter) = runtime.chapters.get(chapter)
            && !self.library.selected_chapter.as_deref().is_some_and(|key| key == chapter.key)
            && !chapter.chunks.is_empty()
        {
            let key = chapter.key.clone();
            let chunk = chapter.chunks[0].id.clone();
            self.library.select_chunk(&key, &chunk);
            self.left_tab = LeftTab::Library;
            self.agent_mode = AgentMode::Create;
        }
        // Optional test-only pacing controls. They act on the real background
        // job and UI pause/cancel actions; they do not synthesize progress.
        let parse_spec = |value: &str| -> Option<(u32, usize, u64)> {
            let mut parts = value.split(':');
            Some((
                parts.next()?.parse().ok()?,
                parts.next()?.parse().ok()?,
                parts.next().and_then(|v| v.parse().ok()).unwrap_or(0),
            ))
        };
        if let Some(spec) = self
            .smoke_index_auto_pause
            .as_deref()
            .and_then(parse_spec)
            && self.library.material_running()
        {
            let progress_done = if spec.0 == 0 {
                self.library.material.done
            } else {
                self.library.material.level_done
            };
            if !self.smoke_index_pause_applied
                && self.library.material.level == spec.0
                && progress_done >= spec.1
            {
                self.toggle_material_pause();
                self.smoke_index_pause_applied = true;
                self.smoke_index_resume_at = Some(
                    std::time::Instant::now()
                        + std::time::Duration::from_millis(spec.2.max(50)),
                );
            }
            if self.smoke_index_pause_applied
                && self.library.paused.load(Ordering::SeqCst)
                && self
                    .smoke_index_resume_at
                    .is_some_and(|at| std::time::Instant::now() >= at)
            {
                self.toggle_material_pause();
                self.smoke_index_resume_at = None;
            }
        }
        if let Some(spec) = self
            .smoke_index_auto_cancel
            .as_deref()
            .and_then(parse_spec)
            && !self.smoke_index_cancel_applied
            && self.library.material_running()
            && self.library.material.level == spec.0
            && self.library.material.level_done >= spec.1
            && self
                .library
                .job
                .as_ref()
                .is_some_and(|job| {
                    job.started.elapsed().as_millis() as u64 >= spec.2
                        && !job
                            .request_id
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner())
                            .is_empty()
                })
        {
            self.cancel_index_job();
            self.smoke_index_cancel_applied = true;
        }
        if self.library.running() {
            return;
        }
        if self.smoke_index_auto_confirm && self.library.open_consent.is_some() {
            // Source verification is asynchronous now. The first smoke pass
            // opened no consent; later the verified result opens the modal and
            // this explicit test-only auto-confirm path is needed to proceed.
            self.begin_material(ctx);
            return;
        }
        let auto_local = self.smoke_index_auto.iter().any(|value| value == "local");
        let auto_material = self.smoke_index_auto.iter().any(|value| value == "material");
        if auto_local && !self.smoke_index_local_triggered {
            self.smoke_index_local_triggered = true;
            self.request_local_index(ctx);
            return;
        }
        if auto_material && !self.smoke_index_material_triggered {
            let Some(session) = self.session.as_ref() else {
                return;
            };
            let status = session.document().sources.index.status;
            if self.library.runtime.is_none()
                || !matches!(status, IndexStatus::LocalReady | IndexStatus::Ready | IndexStatus::Partial)
                || self.workflow.has_active()
            {
                return;
            }
            self.smoke_index_material_triggered = true;
            self.request_material_start(ctx);
            if self.smoke_index_auto_confirm
                && self.library.open_consent.is_some()
            {
                self.begin_material(ctx);
            }
        }
        if self.smoke_index_auto_confirm
            && !self.workflow.has_active()
            && self.workflow_confirm.is_none()
        {
            let wait_for_index = auto_material && !self.smoke_index_material_triggered;
            let next_confirmation = self.session.as_ref().map(|session| {
                let workflow = &session.document().header().workflow;
                (
                    workflow.phase,
                    workflow
                        .interaction
                        .as_ref()
                        .map(|interaction| interaction.warnings)
                        .unwrap_or(0),
                )
            });
            if !wait_for_index {
                match next_confirmation {
                    Some((WorkflowPhase::AwaitingOutlineApproval, _)) => {
                        self.handle_workflow_ui_action(WorkflowUiAction::ConfirmOutline, ctx);
                    }
                    Some((WorkflowPhase::AwaitingPlanApproval, _)) => {
                        self.handle_workflow_ui_action(WorkflowUiAction::ConfirmPlan, ctx);
                    }
                    Some((WorkflowPhase::AwaitingSceneAcceptance, warnings)) => {
                        if warnings == 0 {
                            self.handle_workflow_ui_action(WorkflowUiAction::Accept, ctx);
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    #[cfg(feature = "smoke-workflow")]
    pub(super) fn smoke_index_ready_for_workflow(&self) -> bool {
        let material_auto = self
            .smoke_index_auto
            .iter()
            .any(|value| value == "material");
        let local_auto = self
            .smoke_index_auto
            .iter()
            .any(|value| value == "local");
        if !material_auto && !local_auto {
            let Some(session) = self.session.as_ref() else {
                return false;
            };
            let doc = session.document();
            if doc.sources.index.generation.is_empty() {
                return true;
            }
            // Opening an indexed document loads the rebuildable cache in a
            // background job. Smoke workflow must wait for that real load
            // exactly as the normal UI does, instead of trying once too early.
            return self.library.runtime.is_some()
                && !self.library.running()
                && matches!(doc.sources.index.status, IndexStatus::Ready | IndexStatus::Partial);
        }
        let Some(session) = self.session.as_ref() else {
            return false;
        };
        let doc = session.document();
        if doc.header().input.kind == InputKind::Idea || doc.sources.index.generation.is_empty() {
            return !local_auto || self.smoke_index_local_triggered && self.library.runtime.is_some();
        }
        if self.library.running() || (local_auto && !self.smoke_index_local_triggered) {
            return false;
        }
        if material_auto && !self.smoke_index_material_triggered {
            return false;
        }
        self.library.runtime.is_some()
            && !doc.sources.index.cards.is_empty()
            && doc
                .sources
                .index
                .tasks
                .iter()
                .filter(|task| task.status == screenplay_core::source_index::summary::TaskStatus::Failed)
                .count()
                == 0
            && matches!(doc.sources.index.status, IndexStatus::Ready | IndexStatus::Partial)
    }
}
