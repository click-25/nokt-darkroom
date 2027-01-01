//! One immutable in-memory reference, deliberately independent of photo navigation.
use super::{AiActionError, AiTurnMode};
use crate::AppState;
use nokt_color::{lut::CubeLut, preview_transform::PreviewRequest};
use nokt_raw::LinearImageF16;
use nokt_types::EditParams;
use std::sync::Arc;

pub(super) struct PinnedReference {
    pub name: String,
    image: Arc<LinearImageF16>,
    params: EditParams,
    lut: Option<Arc<CubeLut>>,
}

impl PinnedReference {
    pub(super) fn preview(&self, edge: u32) -> PreviewRequest<'_> {
        PreviewRequest {
            dimensions: self.image.dimensions,
            working_space: self.image.working_space,
            pixels: &self.image.pixels,
            params: &self.params,
            lut: self.lut.as_deref(),
            max_long_edge: edge,
        }
    }
}

impl AppState {
    pub fn can_pin_ai_reference(&self) -> bool {
        self.ai_source_available()
    }

    /// Capture the edited side, even if the split comparison is visible.
    pub fn pin_ai_reference(&mut self) -> Result<(), AiActionError> {
        if self.interactive_gesture_active() {
            return Err(AiActionError::InteractiveGestureActive);
        }
        let entry = self.active_entry().ok_or(AiActionError::NoActivePhoto)?;
        let image = self
            .preview_cache
            .peek(&entry.id)
            .filter(|_| self.linear_ready_ids.contains(&entry.id))
            .ok_or(AiActionError::SourceNotReady)?;
        let render = self.render_snapshot();
        let reference = PinnedReference {
            name: entry.file_name.clone(),
            image,
            params: render.effective_params,
            lut: render.active_lut,
        };
        self.replace_reference(Some(Arc::new(reference)));
        Ok(())
    }

    pub fn clear_ai_reference(&mut self) {
        if self.ai.reference.is_some() {
            self.replace_reference(None);
        }
    }
    fn replace_reference(&mut self, reference: Option<Arc<PinnedReference>>) {
        self.cancel_inflight_for_config_switch();
        self.ai.reference_revision = self.ai.reference_revision.saturating_add(1);
        self.ai.reference = reference;
    }
    pub(super) fn reference_for(&self, mode: AiTurnMode) -> Option<&Arc<PinnedReference>> {
        self.ai
            .reference
            .as_ref()
            .filter(|_| mode == AiTurnMode::GradeWithVision)
    }
}

pub(super) fn automatic_brief(zh: bool, reference: bool) -> &'static str {
    match (zh, reference) {
        (true, true) => {
            "参考样片的光比、色彩关系和影调，为当前照片调色，保留自身的光线方向、主体和细节。"
        }
        (false, true) => {
            "Apply the reference's tonal and color relationships while preserving the target subject, light direction and detail."
        }
        (true, false) => {
            "自由调色。先想象这张照片最动人的一刻。希望观者第一眼看到哪里，停留时感受到什么？自主选择摄影风格，用光线的走向、明暗层次和配色表达这种感受。保留真实细节，简述画面中打动你的地方。"
        }
        (false, false) => {
            "Choose a photographic style by imagining the most compelling moment in this scene. Where should the eye land and what feeling should linger? Use the direction of light, tonal depth and palette to convey it. Preserve real detail and briefly describe what moves you in the image."
        }
    }
}
