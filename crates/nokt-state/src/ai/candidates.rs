use super::session::Candidate;
use nokt_ai::{
    error::AiError,
    patch::{
        apply_patch,
        coords::PatchCoordinateContext,
        types::{NewMaskDescriptor, PatchApplyInput},
    },
    quality::{QualityInput, assess_with_baseline},
    transport::CancelFn,
};
use nokt_color::lut::CubeLut;
use nokt_raw::LinearImageF16;
use nokt_types::EditParams;
type CandidateSet = (Candidate, Option<Box<[Candidate; 2]>>);

pub(super) struct CandidateBuilder<'a> {
    pub(super) image: &'a LinearImageF16,
    pub(super) turn_input: &'a EditParams,
    pub(super) existing_new_masks: &'a [NewMaskDescriptor],
    pub(super) next_temp_id: u32,
    pub(super) base: &'a EditParams,
    pub(super) lut_ref: Option<&'a CubeLut>,
    pub(super) cancel_handle: &'a CancelFn,
}
impl CandidateBuilder<'_> {
    pub(super) fn build(
        self,
        response: &nokt_ai::engine::TurnResponse,
        baseline: &mut Option<nokt_ai::quality::QualityBaseline>,
    ) -> Result<CandidateSet, AiError> {
        let Self {
            image,
            turn_input,
            existing_new_masks,
            next_temp_id,
            base,
            lut_ref,
            cancel_handle,
        } = self;
        let coordinate_context = PatchCoordinateContext::from_params(image.dimensions, turn_input);

        let mut build = |reply: &nokt_ai::patch::ModelReply| -> Result<Candidate, AiError> {
            let patch = reply
                .patch
                .as_ref()
                .ok_or(AiError::InvalidPatch("patch missing".into()))?;
            let outcome = apply_patch(
                patch,
                &PatchApplyInput {
                    input_params: turn_input,
                    coordinate_context: Some(&coordinate_context),
                    existing_new_masks,
                    next_temp_id,
                },
            )?;
            let quality = assess_with_baseline(
                &QualityInput {
                    dimensions: image.dimensions,
                    working_space: image.working_space,
                    pixels: &image.pixels,
                    base,
                    effective: &outcome.target,
                    lut: lut_ref,
                    clamped_fields: &outcome.clamped_fields,
                },
                baseline,
                &**cancel_handle,
            )?
            .hints;
            Ok(Candidate {
                outcome,
                quality,
                explanation: reply.explanation.clone(),
            })
        };
        let initial = build(&response.reply)?;
        let alternatives = if let Some([b, c]) = &response.alternatives {
            match (build(b), build(c)) {
                (Ok(b), Ok(c))
                    if !b.outcome.target.approx_eq(&c.outcome.target, 1e-4)
                        && [&b, &c].iter().all(|x| {
                            !x.outcome.target.approx_eq(&initial.outcome.target, 1e-4)
                                && !x.outcome.target.approx_eq(base, 1e-4)
                        }) =>
                {
                    Some(Box::new([b, c]))
                }
                (Err(AiError::Cancelled), _) | (_, Err(AiError::Cancelled)) => {
                    return Err(AiError::Cancelled);
                }
                _ => None,
            }
        } else {
            None
        };
        Ok((initial, alternatives))
    }
}
