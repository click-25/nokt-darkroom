//! Compare the analysis composition with the same visible region in a headless export.
use super::*;
use nokt_color::preview_transform::{PreviewRequest, render_preview};
use nokt_types::{OutputDepth, WorkingColorSpace};

#[test]
fn analysis_matches_visible_gpu_crop_and_grading() -> Result<(), Box<dyn std::error::Error>> {
    let ctx = GpuContext::new_headless()?;
    let pipeline = DevelopPipeline::new(&ctx);
    let dims = ImageDimensions::new(64, 40);
    let pixels: Vec<_> = (0..dims.pixel_count())
        .map(|i| {
            let x = (i % 64) as f32 / 64.;
            let y = (i / 64) as f32 / 40.;
            [
                f16::from_f32(x * x * 1.3),
                f16::from_f32(y),
                f16::from_f32(0.1 + x * 0.4),
                f16::ONE,
            ]
        })
        .collect();
    let mut params = EditParams::neutral();
    params.crop = [0.125, 0.125, 0.125, 0.125];
    let mut mask = MaskLayer::new_default(1, MaskKind::LinearGradient);
    mask.adjustments.exposure = -0.7;
    let mut cube = String::from("LUT_3D_SIZE 2\n");
    for b in 0..2 {
        for g in 0..2 {
            for r in 0..2 {
                cube.push_str(&format!("{b} {g} {r}\n"));
            }
        }
    }
    let lut = nokt_color::lut::parse_cube(&cube)?;
    for case in 0..4 {
        match case {
            1 => {
                params.geometry.turns = 1;
                params.masks.push(mask.clone());
                params.exposure = 0.2;
            }
            2 => {
                params.geometry.angle = 4.;
                params.geometry.vertical = 6.;
            }
            3 => {
                params.lut_intensity = 40.;
                params.vignette = -12.;
            }
            _ => {}
        }
        let table = (case == 3).then_some(&lut);
        let preview = render_preview(&PreviewRequest {
            dimensions: dims,
            working_space: WorkingColorSpace::LinearSrgb,
            pixels: &pixels,
            params: &params,
            lut: table,
            max_long_edge: 768,
        })?;
        let gpu = export_pixels_with_lut(
            &ctx,
            &pipeline,
            dims,
            &pixels,
            &params,
            OutputDepth::Display8,
            table,
        )?;
        let out = params.geometry.output(dims);
        let w = out.width as usize;
        let h = out.height as usize;
        assert_eq!(
            preview.dimensions,
            ImageDimensions::new(out.width * 3 / 4, out.height * 3 / 4)
        );
        let mut errors = Vec::new();
        for (i, rgb) in preview.rgb8.as_chunks::<3>().0.iter().enumerate() {
            let x = i % (w * 3 / 4) + w / 8;
            let y = i / (w * 3 / 4) + h / 8;
            let offset = (y * w + x) * 4;
            errors.extend(
                rgb.iter()
                    .zip(&gpu[offset..offset + 3])
                    .map(|(a, b)| a.abs_diff(*b)),
            );
        }
        errors.sort_unstable();
        let p99 = errors[errors.len() * 99 / 100];
        let max = errors[errors.len() - 1];
        eprintln!("case {case}: p99={p99} max={max}");
        assert!(p99 <= 3 && max <= 8, "case {case}: p99={p99} max={max}");
    }
    Ok(())
}
