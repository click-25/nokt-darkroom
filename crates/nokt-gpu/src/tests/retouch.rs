use super::*;
use nokt_types::{Defringe, FilmGrain, RepairMode, RepairSpot, VignetteShape};

#[test]
fn repaired_source_grain_and_vignette_match_reference_preview_and_export()
-> Result<(), Box<dyn std::error::Error>> {
    let ctx = GpuContext::new_headless()?;
    let pipeline = Arc::new(DevelopPipeline::new(&ctx));
    let dims = ImageDimensions::new(64, 32);
    let mut input = generate_solid_linear_chart(dims, [0.18; 3]);
    for row in input.as_chunks_mut::<64>().0 {
        row[32..].fill([0.45, 0.42, 0.39, 1.].map(f16::from_f32));
    }
    for (x, y, rgb) in [
        (9, 12, [0.92; 3]),
        (43, 12, [0.5; 3]),
        (9, 23, [0.07; 3]),
        (43, 23, [0.7; 3]),
        (24, 13, [0.9, 0.01, 0.7]),
        (25, 24, [0.03, 0.86, 0.02]),
    ] {
        input[x + y * 64] = [rgb[0], rgb[1], rgb[2], 1.].map(f16::from_f32);
    }
    let spot = |mode, y: f32| RepairSpot {
        center: [9.5 / 64., y / 32.],
        source: [43.5 / 64., y / 32.],
        radius: 0.12,
        mode,
        ..Default::default()
    };
    let p = EditParams {
        repairs: vec![spot(RepairMode::Heal, 12.5), spot(RepairMode::Clone, 23.5)],
        defringe: Defringe {
            purple: 80.,
            green: 65.,
        },
        vignette: -35.,
        vignette_shape: VignetteShape {
            midpoint: 46.,
            feather: 65.,
            roundness: 32.,
        },
        grain: FilmGrain {
            amount: 60.,
            size: 32.,
            roughness: 50.,
        },
        exposure: 0.15,
        ..Default::default()
    };
    let u = DevelopUniforms::from_edit_params_with_aspect(&p, 2.);
    let frame = render_headless_full(&ctx, &pipeline, dims, &input, &p)?;
    let read = |[x, y]: [i32; 2]| input[(x + y * 64) as usize].map(f16::to_f32);
    for (i, pixel) in frame.linear_f16.iter().enumerate() {
        let x = i % 64;
        let y = i / 64;
        let uv = [(x as f32 + 0.5) / 64., (y as f32 + 0.5) / 32.];
        let rgb = nokt_color::detail::filter_at(&u, [64, 32], [x as i32, y as i32], read);
        let expected = evaluate_develop_linear_at_uv(rgb, uv, &u);
        for (value, reference) in pixel.iter().zip(expected) {
            assert!(
                (value.to_f32() - reference).abs() < 0.0012,
                "({x},{y}) {value} vs {reference}"
            );
        }
    }
    let mut viewport = ViewportSession::new(ctx.clone(), pipeline.clone(), dims, &input)?;
    let preview = viewport.render_frame(&p, Default::default());
    let displayed = readback_texture_2d(&ctx, &preview.preview_texture, dims, 4)?;
    assert_eq!(frame.display_rgba8, displayed);
    assert_eq!(displayed, export_rgba(&ctx, &pipeline, dims, &input, &p)?);
    Ok(())
}
