//! Lazy ONNX Runtime execution engine for `Nokt Grade v0.8 MAX`.
//!
//! Uses `ort` with `load-dynamic` so `onnxruntime` is loaded on demand from the model bundle,
//! accelerating via DirectML (Windows) or CoreML (macOS) when available with automatic CPU fallback.

use std::collections::HashMap;
use std::time::Instant;

use nokt_types::{EditParams, MAX_MASKS};
use ort::session::Session;
use ort::value::TensorRef;

use crate::error::AiError;
use crate::grade::decode::{decode_global_logits, decode_light_pilot_packed};
use crate::grade::descriptor::{
    area_downsample_nchw_to_64, compute_rich_style_descriptor, linear_srgb_to_oklab,
    resize_rgb8_bilinear_nchw, safe_smoothstep, srgb_to_linear_f32,
};
use crate::grade::smart_light::{
    analyze_anatomy_and_discretion, build_discreet_light_map_12, should_use_raw_slot0_global,
};
use crate::grade::{GradeBundleStatus, GradeLightMode, GradeOutput, GradeSlot, discover_bundle};
use crate::onnx::{build_session, ensure_ort_env};
use crate::transport::CancelFn;

struct CachedEncode {
    fc_384: Vec<f32>,
    dc_196: [f32; 196],
    use_raw_slot0: bool,
}

/// Inputs for one offline `Nokt Grade v0.8 MAX` inference job.
pub struct GradeJobInput<'a> {
    pub cache_key: u64,
    pub neutral_rgb8: &'a [u8],
    pub neutral_w: usize,
    pub neutral_h: usize,
    pub base_params: &'a EditParams,
    pub next_mask_id: u32,
    pub is_raw: bool,
    pub has_camera_match: bool,
    pub aspect: f32,
    pub slot: GradeSlot,
    pub use_reference: bool,
    pub reference: Option<(u64, &'a [u8], usize, usize)>,
    pub light_mode: GradeLightMode,
    pub light_strength: f32,
    pub zh: bool,
}

/// Persistent worker-owned ONNX engine holding the 4 `v0.8 MAX` sessions + feature cache.
pub struct NoktGradeEngine {
    backbone: Session,
    auto_heads: Session,
    transfer_head: Session,
    light_pilot: Session,
    backend_label: String,
    cache: HashMap<u64, CachedEncode>,
    cache_order: Vec<u64>,
}

impl NoktGradeEngine {
    /// Loads the 4 ONNX models from a verified bundle directory.
    pub fn load_from_status(status: &GradeBundleStatus) -> Result<Self, AiError> {
        let _read = crate::onnx::install::read_guard();
        Self::load_checked(status, true)
    }

    fn load_checked(status: &GradeBundleStatus, recheck: bool) -> Result<Self, AiError> {
        if !status.ready {
            return Err(AiError::Config(format!(
                "Nokt Grade v0.8 bundle incomplete (missing: {})",
                status.missing_files.join(", ")
            )));
        }
        let dir = status
            .bundle_dir
            .as_ref()
            .ok_or_else(|| AiError::Config("Nokt Grade v0.8 model folder not found".into()))?;
        let dylib = status
            .ort_dylib
            .as_ref()
            .ok_or_else(|| AiError::Config("ONNX Runtime library not found".into()))?;
        if recheck {
            crate::onnx::integrity::verify_grade(dir)?;
        }
        let env = ensure_ort_env(dylib)?;

        let (backbone, bb_ep) = build_session(env, &dir.join("backbone_v08.onnx"), true)?;
        let (auto_heads, _) = build_session(env, &dir.join("auto_heads_v08.onnx"), false)?;
        let (transfer_head, _) = build_session(env, &dir.join("transfer_head_v08.onnx"), false)?;
        let (light_pilot, _) = build_session(env, &dir.join("light_pilot_v02.onnx"), true)?;

        tracing::info!(
            bundle = %dir.display(),
            backend = bb_ep,
            "Loaded Nokt Grade v0.8 MAX ONNX engine"
        );
        Ok(Self {
            backbone,
            auto_heads,
            transfer_head,
            light_pilot,
            backend_label: bb_ep.to_owned(),
            cache: HashMap::new(),
            cache_order: Vec::new(),
        })
    }

    /// Discovers and loads the default installed bundle.
    pub fn load_default() -> Result<Self, AiError> {
        let _read = crate::onnx::install::read_guard();
        Self::load_checked(&discover_bundle(), false)
    }

    fn encode_or_get(
        &mut self,
        cache_key: u64,
        rgb8: &[u8],
        w: usize,
        h: usize,
    ) -> Result<(Vec<f32>, [f32; 196], bool, bool), AiError> {
        if let Some(hit) = self.cache.get(&cache_key) {
            return Ok((hit.fc_384.clone(), hit.dc_196, hit.use_raw_slot0, true));
        }

        let x384 = resize_rgb8_bilinear_nchw(rgb8, w, h, 384, 384);
        let rgb64 = area_downsample_nchw_to_64(&x384, 384, 384);
        let dc_196 = compute_rich_style_descriptor(&rgb64);
        let use_raw_slot0 = quick_should_use_raw_slot0(&rgb64);

        let inp = TensorRef::from_array_view(([1usize, 3, 384, 384], x384.as_slice()))
            .map_err(|e| AiError::Protocol(format!("ORT input tensor error: {e}")))?;
        let outputs = self
            .backbone
            .run(ort::inputs!["x_nchw" => inp])
            .map_err(|e| AiError::Protocol(format!("backbone_v08 inference failed: {e}")))?;
        let (_, fc_slice) = outputs["fc"]
            .try_extract_tensor::<f32>()
            .map_err(|e| AiError::Protocol(format!("backbone fc extract failed: {e}")))?;
        let fc_384 = fc_slice.to_vec();

        if self.cache_order.len() >= 4
            && let Some(oldest) = self.cache_order.first().copied()
        {
            self.cache_order.remove(0);
            self.cache.remove(&oldest);
        }
        self.cache.insert(
            cache_key,
            CachedEncode {
                fc_384: fc_384.clone(),
                dc_196,
                use_raw_slot0,
            },
        );
        self.cache_order.push(cache_key);

        Ok((fc_384, dc_196, use_raw_slot0, false))
    }

    fn extract_f3_256(&mut self, x256: &[f32]) -> Result<Vec<f32>, AiError> {
        let inp = TensorRef::from_array_view(([1usize, 3, 256, 256], x256))
            .map_err(|e| AiError::Protocol(format!("ORT f3 input error: {e}")))?;
        let outputs = self
            .backbone
            .run(ort::inputs!["x_nchw" => inp])
            .map_err(|e| AiError::Protocol(format!("backbone_v08(256) inference failed: {e}")))?;
        let (_, f3_slice) = outputs["f3"]
            .try_extract_tensor::<f32>()
            .map_err(|e| AiError::Protocol(format!("backbone f3 extract failed: {e}")))?;
        Ok(f3_slice.to_vec())
    }

    /// Runs full `Nokt Grade v0.8 MAX` (global slot/transfer + Adaptive Discretion + `Light Pilot v0.2`).
    pub fn run_grade<F>(
        &mut self,
        input: &GradeJobInput<'_>,
        cancel: &CancelFn,
        render_post_global: F,
    ) -> Result<GradeOutput, AiError>
    where
        F: FnOnce(&EditParams) -> Result<(Vec<u8>, usize, usize), AiError>,
    {
        let t0 = Instant::now();
        if cancel() {
            return Err(AiError::Cancelled);
        }

        let (fc, dc, use_raw_slot0, cache_hit) = self.encode_or_get(
            input.cache_key,
            input.neutral_rgb8,
            input.neutral_w,
            input.neutral_h,
        )?;
        if cancel() {
            return Err(AiError::Cancelled);
        }

        let mut next_id = input.next_mask_id.max(1);
        let (mut target, mut new_masks, route_tag) = if input.use_reference
            && let Some((ref_key, ref_rgb8, ref_w, ref_h)) = input.reference
        {
            let (fs, ds, _, _) = self.encode_or_get(ref_key, ref_rgb8, ref_w, ref_h)?;
            if cancel() {
                return Err(AiError::Cancelled);
            }
            let raw_xfer = self.run_transfer_head(&fc, &dc, &fs, &ds)?;
            let (params, descs) =
                decode_global_logits(&raw_xfer, input.base_params, false, &mut next_id, input.zh);
            (params, descs, "v07_transfer".to_owned())
        } else {
            let (v07_raw, v08_slot0_raw) = self.run_auto_heads(&fc, &dc, input.slot.id())?;
            let (chosen_raw, tag) = if input.slot == GradeSlot::AutoSmart && input.is_raw {
                if use_raw_slot0 {
                    (v08_slot0_raw.as_slice(), "v08_raw_slot0_global".to_owned())
                } else {
                    (&v07_raw[..62], "v07_dark_global".to_owned())
                }
            } else {
                (&v07_raw[..62], format!("v07_slot{}", input.slot.id()))
            };
            let (params, descs) =
                decode_global_logits(chosen_raw, input.base_params, false, &mut next_id, input.zh);
            (params, descs, tag)
        };

        if cancel() {
            return Err(AiError::Cancelled);
        }

        // Stage 2: Adaptive Discretion Gate + Light Pilot v0.2 on the post-global 16-bit render
        let mut discretion = 0.0_f32;
        let mut effective_light = 0.0_f32;
        let mut active_masks = 0usize;

        if input.light_mode != GradeLightMode::Off && input.light_strength > 1e-4 {
            let (post_rgb8, post_w, post_h) = render_post_global(&target)?;
            if cancel() {
                return Err(AiError::Cancelled);
            }
            let x256 = resize_rgb8_bilinear_nchw(&post_rgb8, post_w, post_h, 256, 256);
            let f3 = self.extract_f3_256(&x256)?;
            if cancel() {
                return Err(AiError::Cancelled);
            }
            let ana = analyze_anatomy_and_discretion(&x256, 256, 256, &f3);
            discretion = ana.discretion;
            let (lm12, eff) =
                build_discreet_light_map_12(&ana, input.light_mode, input.light_strength);
            effective_light = eff;
            if eff > 1e-4 {
                let packed = self.run_light_pilot(
                    &lm12,
                    input.aspect.clamp(0.3, 3.0),
                    if input.has_camera_match { 1.0 } else { 0.0 },
                )?;
                let (layers, descs) = decode_light_pilot_packed(&packed, &mut next_id, input.zh);
                for (layer, desc) in layers.into_iter().zip(descs) {
                    if target.masks.len() >= MAX_MASKS {
                        break;
                    }
                    target.masks.push(layer);
                    new_masks.push(desc);
                    active_masks += 1;
                }
            }
        }

        Ok(GradeOutput {
            target: target.clamped(),
            new_masks,
            next_temp_id: next_id,
            route_tag,
            discretion,
            effective_light_strength: effective_light,
            active_masks,
            backend: self.backend_label.clone(),
            elapsed_ms: t0.elapsed().as_millis() as u64,
            cache_hit,
        })
    }

    fn run_auto_heads(
        &mut self,
        fc: &[f32],
        dc: &[f32; 196],
        slot_id: i64,
    ) -> Result<(Vec<f32>, Vec<f32>), AiError> {
        let fc_t = TensorRef::from_array_view(([1usize, 1024, 12, 12], fc))
            .map_err(|e| AiError::Protocol(format!("auto_heads fc tensor error: {e}")))?;
        let dc_t = TensorRef::from_array_view(([1usize, 196], dc.as_slice()))
            .map_err(|e| AiError::Protocol(format!("auto_heads dc tensor error: {e}")))?;
        let slot_arr = [slot_id];
        let slot_t = TensorRef::from_array_view(([1usize], slot_arr.as_slice()))
            .map_err(|e| AiError::Protocol(format!("auto_heads slot tensor error: {e}")))?;
        let outputs = self
            .auto_heads
            .run(ort::inputs!["fc" => fc_t, "dc" => dc_t, "slot_id" => slot_t])
            .map_err(|e| AiError::Protocol(format!("auto_heads_v08 inference failed: {e}")))?;
        let (_, v07) = outputs["v07_raw"]
            .try_extract_tensor::<f32>()
            .map_err(|e| AiError::Protocol(format!("v07_raw extract failed: {e}")))?;
        let (_, v08) = outputs["v08_slot0_raw"]
            .try_extract_tensor::<f32>()
            .map_err(|e| AiError::Protocol(format!("v08_slot0_raw extract failed: {e}")))?;
        Ok((v07.to_vec(), v08.to_vec()))
    }

    fn run_transfer_head(
        &mut self,
        fc: &[f32],
        dc: &[f32; 196],
        fs: &[f32],
        ds: &[f32; 196],
    ) -> Result<Vec<f32>, AiError> {
        let fc_t = TensorRef::from_array_view(([1usize, 1024, 12, 12], fc))
            .map_err(|e| AiError::Protocol(format!("transfer fc error: {e}")))?;
        let dc_t = TensorRef::from_array_view(([1usize, 196], dc.as_slice()))
            .map_err(|e| AiError::Protocol(format!("transfer dc error: {e}")))?;
        let fs_t = TensorRef::from_array_view(([1usize, 1024, 12, 12], fs))
            .map_err(|e| AiError::Protocol(format!("transfer fs error: {e}")))?;
        let ds_t = TensorRef::from_array_view(([1usize, 196], ds.as_slice()))
            .map_err(|e| AiError::Protocol(format!("transfer ds error: {e}")))?;
        let outputs = self
            .transfer_head
            .run(ort::inputs!["fc" => fc_t, "dc" => dc_t, "fs" => fs_t, "ds" => ds_t])
            .map_err(|e| AiError::Protocol(format!("transfer_head_v08 inference failed: {e}")))?;
        let (_, xfer) = outputs["xfer_raw"]
            .try_extract_tensor::<f32>()
            .map_err(|e| AiError::Protocol(format!("xfer_raw extract failed: {e}")))?;
        Ok(xfer.to_vec())
    }

    fn run_light_pilot(
        &mut self,
        lm12: &[f32],
        aspect: f32,
        has_cm: f32,
    ) -> Result<Vec<f32>, AiError> {
        let lm_t = TensorRef::from_array_view(([1usize, 12, 64, 64], lm12))
            .map_err(|e| AiError::Protocol(format!("light_pilot lm12 error: {e}")))?;
        let asp_arr = [aspect];
        let asp_t = TensorRef::from_array_view(([1usize], asp_arr.as_slice()))
            .map_err(|e| AiError::Protocol(format!("light_pilot aspect error: {e}")))?;
        let cm_arr = [has_cm];
        let cm_t = TensorRef::from_array_view(([1usize], cm_arr.as_slice()))
            .map_err(|e| AiError::Protocol(format!("light_pilot has_cm error: {e}")))?;
        let outputs = self
            .light_pilot
            .run(ort::inputs!["lm12" => lm_t, "aspect" => asp_t, "has_cm" => cm_t])
            .map_err(|e| AiError::Protocol(format!("light_pilot_v02 inference failed: {e}")))?;
        let (_, packed) = outputs["masks_packed"]
            .try_extract_tensor::<f32>()
            .map_err(|e| AiError::Protocol(format!("masks_packed extract failed: {e}")))?;
        Ok(packed.to_vec())
    }
}

/// Fast zero-backbone dark-key check matching `should_use_raw_slot0_global` directly on 64x64 Oklab.
fn quick_should_use_raw_slot0(rgb64: &[[f32; 3]]) -> bool {
    if rgb64.is_empty() {
        return true;
    }
    let mut l_sum = 0.0_f32;
    let mut deep_dark = 0usize;
    let mut sky_cnt = 0usize;
    for &rgb in rgb64 {
        let ok = linear_srgb_to_oklab([
            srgb_to_linear_f32(rgb[0]),
            srgb_to_linear_f32(rgb[1]),
            srgb_to_linear_f32(rgb[2]),
        ]);
        l_sum += ok[0];
        if ok[0] < 0.28 {
            deep_dark += 1;
        }
        let chroma = (ok[1] * ok[1] + ok[2] * ok[2] + 1e-8).sqrt();
        let sky_val = safe_smoothstep(0.60, 0.86, ok[0]) * safe_smoothstep(0.14, 0.04, chroma);
        if sky_val > 0.35 {
            sky_cnt += 1;
        }
    }
    let n = rgb64.len() as f32;
    let ana = super::smart_light::AnatomyAnalysis {
        base_ok_64: Vec::new(),
        subject: Vec::new(),
        sky: Vec::new(),
        sky_frac: sky_cnt as f32 / n,
        lx: 0.5,
        ly: 0.5,
        natural_dir: false,
        l_mean: l_sum / n,
        deep_dark_frac: deep_dark as f32 / n,
        spatial_luma_std: 0.0,
        existing_subj_sep: 0.0,
        subj_hi_damper: 1.0,
        discretion: 0.5,
    };
    should_use_raw_slot0_global(&ana)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn installed_bundle_runs_end_to_end_slot0_and_cached_slot8() -> Result<(), AiError> {
        let status = discover_bundle();
        if !status.ready {
            return Ok(());
        }
        let mut engine = NoktGradeEngine::load_from_status(&status)?;
        let w = 128usize;
        let h = 96usize;
        let mut rgb8 = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            for x in 0..w {
                let r = (80.0 + 110.0 * (x as f32 / w as f32)) as u8;
                let g = (90.0 + 90.0 * (y as f32 / h as f32)) as u8;
                let b = (110.0 + 60.0 * ((x + y) as f32 / (w + h) as f32)) as u8;
                rgb8.extend_from_slice(&[r, g, b]);
            }
        }
        let base = EditParams::neutral_with_as_shot(5200.0);
        let cancel: CancelFn = Arc::new(|| false);

        let inp0 = GradeJobInput {
            cache_key: 42,
            neutral_rgb8: &rgb8,
            neutral_w: w,
            neutral_h: h,
            base_params: &base,
            next_mask_id: 1,
            is_raw: true,
            has_camera_match: true,
            aspect: w as f32 / h as f32,
            slot: GradeSlot::AutoSmart,
            use_reference: false,
            reference: None,
            light_mode: GradeLightMode::AutoSmart,
            light_strength: 1.0,
            zh: true,
        };
        let out0 = engine.run_grade(&inp0, &cancel, |_| Ok((rgb8.clone(), w, h)))?;
        assert!(!out0.cache_hit);
        assert_eq!(out0.route_tag, "v08_raw_slot0_global");
        assert!(out0.target.temperature.is_finite());

        let inp8 = GradeJobInput {
            slot: GradeSlot::DarkCinema,
            light_mode: GradeLightMode::Off,
            ..inp0
        };
        let out8 = engine.run_grade(&inp8, &cancel, |_| Ok((rgb8.clone(), w, h)))?;
        assert!(out8.cache_hit);
        assert_eq!(out8.route_tag, "v07_slot8");
        assert_eq!(out8.active_masks, 0);
        Ok(())
    }
}
