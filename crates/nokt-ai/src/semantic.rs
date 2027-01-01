//! Offline U²-Net saliency and sky segmentation in uncropped source coordinates.
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use nokt_types::SemanticMask;
use ort::session::{RunOptions, Session};
use ort::value::TensorRef;
use thiserror::Error;

use crate::AiError;
use crate::grade::descriptor::resize_rgb8_bilinear_nchw;
use crate::onnx::integrity::{pinned_sha256, verify_model};
use crate::onnx::models::{LocalModelPack, semantic_runtime};
use crate::onnx::{
    activate_cpu_fallback, build_session, cached_config, ensure_ort_env, model_epoch,
    ort_dylib_filename,
};

const EDGE: usize = 320;
const PLANE: usize = EDGE * EDGE;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SemanticTarget {
    Subject,
    Sky,
    Background,
}

impl SemanticTarget {
    fn filename(self) -> &'static str {
        match self {
            Self::Subject | Self::Background => "u2netp.onnx",
            Self::Sky => "skyseg.onnx",
        }
    }
}

#[derive(Debug, Clone, Error)]
pub enum SelectionError {
    #[error("Missing {0} in the semantic model directory")]
    MissingModel(&'static str),
    #[error("Missing {0} for ONNX Runtime")]
    MissingRuntime(&'static str),
    #[error("No confident selection")]
    Empty,
    #[error("Selection cancelled")]
    Cancelled,
    #[error(transparent)]
    Processing(#[from] AiError),
}

/// Constructed without loading ORT. Only the worker installs a run handle,
/// which lets a photo switch interrupt an inference already inside ORT.
#[derive(Default)]
pub struct SelectionToken {
    cancelled: AtomicBool,
    options: OnceLock<RunOptions>,
}

impl SelectionToken {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        if let Some(options) = self.options.get() {
            let _ = options.terminate();
        }
    }

    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    fn check(&self) -> Result<(), SelectionError> {
        if self.is_cancelled() {
            return Err(SelectionError::Cancelled);
        }
        Ok(())
    }
}

fn model_path(target: SemanticTarget, dirs: &[PathBuf]) -> Result<PathBuf, SelectionError> {
    dirs.iter()
        .map(|dir| dir.join(target.filename()))
        .find(|path| path.is_file())
        .ok_or(SelectionError::MissingModel(target.filename()))
}

fn load_model(path: &Path) -> Result<Session, SelectionError> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    verify_model(path, pinned_sha256(name))?;
    let dylib = path
        .parent()
        .and_then(|dir| semantic_runtime(dir, &cached_config()))
        .ok_or(SelectionError::MissingRuntime(ort_dylib_filename()))?;
    let env = ensure_ort_env(&dylib)?;
    let (session, _) = build_session(env, path, true)?;
    Ok(session)
}

/// One cached session per type, lazily loaded and owned by a single L4 worker.
#[derive(Default)]
pub struct SemanticEngine {
    epoch: u64,
    subject: Option<Session>,
    sky: Option<Session>,
}

impl SemanticEngine {
    pub fn select(
        &mut self,
        target: SemanticTarget,
        rgb: &[u8],
        width: usize,
        height: usize,
        token: &SelectionToken,
    ) -> Result<SemanticMask, SelectionError> {
        token.check()?;
        let data = input_tensor(target, rgb, width, height)?;
        token.check()?;
        let current_epoch = model_epoch();
        if self.epoch != current_epoch {
            self.subject = None;
            self.sky = None;
            self.epoch = current_epoch;
        }
        let slot = match target {
            SemanticTarget::Sky => &mut self.sky,
            SemanticTarget::Subject | SemanticTarget::Background => &mut self.subject,
        };
        if slot.is_none() {
            let _read = crate::onnx::install::read_guard();
            let dirs = [LocalModelPack::Semantic.directory(&cached_config())];
            *slot = Some(load_model(&model_path(target, &dirs)?)?);
        }
        let run_result = (|| -> Result<SemanticMask, SelectionError> {
            let session = slot
                .as_mut()
                .ok_or_else(|| AiError::Config("No segmenter".into()))?;
            let tensor = TensorRef::from_array_view(([1usize, 3, EDGE, EDGE], data.as_slice()))
                .map_err(|e| AiError::Protocol(format!("Selection input: {e}")))?;
            let opts = RunOptions::new().map_err(|e| AiError::Config(e.to_string()))?;
            let options = token.options.get_or_init(|| opts);
            token.check()?;
            let outputs = session
                .run_with_options(ort::inputs![tensor], options)
                .map_err(|e| AiError::Protocol(format!("Segmentation: {e}")));
            token.check()?;
            let outputs = outputs?;
            let (_, output) = outputs.iter().next().ok_or(AiError::EmptyOutput)?;
            let (dims, mask) = output
                .try_extract_tensor::<f32>()
                .map_err(|e| AiError::Protocol(format!("Selection output: {e}")))?;
            if **dims != [1, 1, EDGE as i64, EDGE as i64] {
                return Err(AiError::Protocol(format!("Unexpected mask shape {dims:?}")).into());
            }
            decode_matte(mask, target)
        })();
        if matches!(run_result, Err(SelectionError::Processing(_))) {
            // Drop failed session and switch to CPU fallback so the next retry recovers cleanly.
            *slot = None;
            activate_cpu_fallback();
        }
        run_result
    }
}

fn input_tensor(
    target: SemanticTarget,
    rgb: &[u8],
    width: usize,
    height: usize,
) -> Result<Vec<f32>, SelectionError> {
    if rgb.is_empty() || width.checked_mul(height).and_then(|n| n.checked_mul(3)) != Some(rgb.len())
    {
        return Err(AiError::Protocol("Invalid source pixels".into()).into());
    }
    let mut data = resize_rgb8_bilinear_nchw(rgb, width, height, EDGE, EDGE);
    // rembg normalizes saliency relative to the brightest channel. SkySeg
    // expects absolute sRGB encoded samples divided by 255.
    let scale = match target {
        SemanticTarget::Sky => 1.0,
        _ => data.iter().copied().fold(1.0 / 255.0, f32::max),
    };
    for (plane, (mean, std)) in data.as_chunks_mut::<PLANE>().0.iter_mut().zip([
        (0.485, 0.229),
        (0.456, 0.224),
        (0.406, 0.225),
    ]) {
        for v in plane {
            *v = (*v / scale - mean) / std;
        }
    }
    Ok(data)
}

fn decode_matte(mask: &[f32], target: SemanticTarget) -> Result<SemanticMask, SelectionError> {
    if mask.len() != PLANE || mask.iter().any(|v| !v.is_finite()) {
        return Err(AiError::Protocol("Invalid segmentation output".into()).into());
    }
    let lo = mask.iter().copied().fold(f32::INFINITY, f32::min);
    let hi = mask.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    // Don't stretch near-black noise into an arbitrary selection in a skyless
    // frame. Equally, a clear frame of pure sky is a valid selection.
    if hi < 0.5 || (hi - lo < 1e-5 && lo < 0.95) {
        return Err(SelectionError::Empty);
    }
    let alpha: Vec<_> = mask
        .iter()
        .map(|v| {
            let coverage = if lo >= 0.95 {
                255
            } else {
                ((v - lo) / (hi - lo) * 255.0).round() as u8
            };
            if target == SemanticTarget::Background {
                255 - coverage
            } else {
                coverage
            }
        })
        .collect();
    if !alpha.iter().any(|v| *v > 0) {
        return Err(SelectionError::Empty);
    }
    SemanticMask::new(EDGE as u32, EDGE as u32, alpha)
        .ok_or_else(|| AiError::Protocol("Invalid selection dimensions".into()).into())
}

#[cfg(test)]
mod tests;
