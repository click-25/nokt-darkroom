//! Independent, local-only selection. No chat session, prompt, profile or network.
use std::sync::Arc;

use nokt_ai::AiError;
use nokt_ai::semantic::{SelectionError, SelectionToken, SemanticEngine, SemanticTarget};
use nokt_color::preview_transform::{PreviewError, PreviewRequest, render_preview_cancellable};
use nokt_raw::LinearImageF16;
use nokt_types::{EditParams, MAX_MASKS, PhotoId, SemanticMask, UiLocale};

use super::local_worker::{LocalJob, LocalQueue};
use super::queues::{AiEventSink, InternalEvent};
use super::{AiActionError, AiUiEvent};
use crate::AppState;

struct Request {
    id: u64,
    photo_id: PhotoId,
    workspace: u64,
    source: u64,
    edit: u64,
    target: SemanticTarget,
    token: Arc<SelectionToken>,
}

#[derive(Default)]
pub(super) struct SelectionState {
    active: Option<Request>,
    error: Option<SelectionError>,
    worker: Option<LocalQueue<SelectionJob>>,
}

impl SelectionState {
    pub(super) fn invalidate(&mut self, id: PhotoId) {
        if self.active.as_ref().is_some_and(|r| r.photo_id == id) {
            self.cancel();
        }
    }

    pub(super) fn clear_error(&mut self) {
        self.error = None;
    }

    fn cancel(&mut self) {
        if let Some(request) = self.active.take() {
            request.token.cancel();
        }
        self.error = None;
    }

    pub(super) fn shutdown(&mut self) {
        self.cancel();
        if let Some(worker) = self.worker.take() {
            worker.shutdown();
        }
    }
}

impl Drop for SelectionState {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl AppState {
    #[must_use]
    pub fn semantic_selection_busy(&self) -> bool {
        self.ai.semantic.active.is_some()
    }

    #[must_use]
    pub fn can_select_semantic(&self) -> bool {
        self.live_params.masks.len() < MAX_MASKS
            && !self.semantic_selection_busy()
            && self.ai_source_available()
    }

    pub fn cancel_semantic_selection(&mut self) {
        self.ai.semantic.cancel();
    }

    /// Returns a task id, independent of the AI grading conversation.
    pub fn select_semantic(&mut self, target: SemanticTarget) -> Result<u64, AiActionError> {
        if self.interactive_gesture_active() {
            return Err(AiActionError::InteractiveGestureActive);
        }
        let id = self.active_entry().ok_or(AiActionError::NoActivePhoto)?.id;
        let image = self
            .preview_cache
            .peek(&id)
            .filter(|_| self.linear_ready_ids.contains(&id))
            .ok_or(AiActionError::SourceNotReady)?;
        if self.live_params.masks.len() >= MAX_MASKS {
            let msg = if self.locale == UiLocale::ZhCn {
                "蒙版已满"
            } else {
                "Mask limit reached"
            };
            return Err(AiActionError::InvalidArgument(msg.into()));
        }
        self.cancel_semantic_selection();
        let task_id = self.ai.next_task_id();
        let token = Arc::new(SelectionToken::default());
        self.ai.semantic.active = Some(Request {
            id: task_id,
            photo_id: id,
            workspace: self.ai.workspace_generation,
            source: self.ai.source_revision(id),
            edit: self.ai.edit_revision(id),
            target,
            token: Arc::clone(&token),
        });
        // Masks live before crop and warp. Feed the entire calibrated source
        // so masks stay registered when the user later changes composition.
        let base = &self.live_params;
        let mut params = EditParams::neutral_with_as_shot(base.reference_temperature);
        params.calibration = base.calibration;
        params.profile = base.profile;
        params.camera_match = base.camera_match;
        let job = SelectionJob {
            task_id,
            target,
            token,
            image,
            params,
            sink: Arc::clone(&self.ai.ctx.sink),
        };
        self.ai
            .semantic
            .worker
            .get_or_insert_with(LocalQueue::new)
            .submit(job);
        Ok(task_id)
    }

    pub(super) fn finish_semantic_selection(
        &mut self,
        task_id: u64,
        result: Result<SemanticMask, SelectionError>,
    ) -> Option<AiUiEvent> {
        let request = self.ai.semantic.active.take_if(|r| r.id == task_id)?;
        let id = request.photo_id;
        let current = !request.token.is_cancelled()
            && self.active_entry().is_some_and(|entry| entry.id == id)
            && self.ai.workspace_generation == request.workspace
            && self.ai.source_revision(id) == request.source
            && self.ai.edit_revision(id) == request.edit
            && !self.interactive_gesture_active();
        let applied = if current {
            match result {
                Ok(mask) => {
                    let name = target_name(request.target, self.locale == UiLocale::ZhCn);
                    self.add_semantic_mask(mask, name.into()).is_some()
                }
                Err(err) => {
                    self.ai.semantic.error = Some(err);
                    false
                }
            }
        } else {
            false
        };
        Some(AiUiEvent::SemanticSelectionFinished { applied })
    }

    #[must_use]
    pub fn semantic_selection_error(&self) -> Option<String> {
        let error = self.ai.semantic.error.as_ref()?;
        let zh = self.locale == UiLocale::ZhCn;
        Some(match (zh, error) {
            (_, SelectionError::Cancelled) => return None,
            (true, SelectionError::MissingModel(file)) => {
                format!("未安装 {file}，请前往「设置 → 模型」安装或配置 NOKT_SEMANTIC_MODEL_DIR。")
            }
            (false, SelectionError::MissingModel(file)) => {
                format!("Missing {file}. Install in Settings → Models or set NOKT_SEMANTIC_MODEL_DIR.")
            }
            (true, SelectionError::MissingRuntime(file)) => {
                format!("未找到 ONNX Runtime（{file}），请前往「设置 → 模型」选择或配置 ORT_DYLIB_PATH。")
            }
            (false, SelectionError::MissingRuntime(file)) => {
                format!(
                    "Missing ONNX Runtime ({file}). Configure it in Settings → Models or set ORT_DYLIB_PATH."
                )
            }
            (true, SelectionError::Empty) => "未识别到可靠选区，可以用画笔手动涂抹。".into(),
            (false, SelectionError::Empty) => "No confident selection. Try the brush.".into(),
            (true, SelectionError::Processing(_)) => {
                "本地推理失败，已自动切换安全回落模式；可直接重试或在「设置 → 模型」校验文件。".into()
            }
            (false, SelectionError::Processing(_)) => {
                "Local inference failed; CPU fallback armed. Retry or verify files in Settings → Models.".into()
            }
        })
    }
}

fn target_name(target: SemanticTarget, zh: bool) -> &'static str {
    match (target, zh) {
        (SemanticTarget::Subject, true) => "主体",
        (SemanticTarget::Subject, false) => "Subject",
        (SemanticTarget::Sky, true) => "天空",
        (SemanticTarget::Sky, false) => "Sky",
        (SemanticTarget::Background, true) => "背景",
        (SemanticTarget::Background, false) => "Background",
    }
}

struct SelectionJob {
    task_id: u64,
    target: SemanticTarget,
    token: Arc<SelectionToken>,
    sink: Arc<AiEventSink>,
    image: Arc<LinearImageF16>,
    params: EditParams,
}

impl LocalJob for SelectionJob {
    type Engine = SemanticEngine;
    const WORKER_NAME: &'static str = "nokt-semantic";

    fn cancel(self) {
        self.token.cancel();
    }

    fn fail(self, error: AiError) {
        self.publish(Err(error.into()));
    }

    fn run(self, engine: &mut SemanticEngine) {
        let result = self.infer(engine);
        self.publish(result);
    }
}

impl SelectionJob {
    fn publish(&self, result: Result<SemanticMask, SelectionError>) {
        if self.token.is_cancelled() {
            return;
        }
        if let Err(error) = &result {
            tracing::warn!(target = ?self.target, %error, "Local selection failed");
        }
        self.sink.push(InternalEvent::SemanticFinished {
            task_id: self.task_id,
            result,
        });
    }

    fn infer(&self, engine: &mut SemanticEngine) -> Result<SemanticMask, SelectionError> {
        let preview = render_preview_cancellable(
            &PreviewRequest {
                dimensions: self.image.dimensions,
                working_space: self.image.working_space,
                pixels: &self.image.pixels,
                params: &self.params,
                lut: None,
                max_long_edge: 640,
            },
            &|| self.token.is_cancelled(),
        )
        .map_err(|e| match e {
            PreviewError::Cancelled => SelectionError::Cancelled,
            other => AiError::Io(other.to_string()).into(),
        })?;
        engine.select(
            self.target,
            &preview.rgb8,
            preview.dimensions.width as usize,
            preview.dimensions.height as usize,
            &self.token,
        )
    }
}

#[cfg(test)]
mod tests;
