use super::*;

#[test]
fn channel_and_hsl_ramp_matches_linear_reference() -> Result<(), Box<dyn std::error::Error>> {
    let ctx = GpuContext::new_headless()?;
    let pipeline = DevelopPipeline::new(&ctx);
    let dims = ImageDimensions::new(512, 1);
    let input: Vec<_> = (0..512)
        .map(|i| {
            let x = i as f32 / 511.;
            [0.6, 0.2 + 0.4 * x, 0.4 - 0.3 * x, 1.].map(f16::from_f32)
        })
        .collect();
    let mut p = EditParams::neutral();
    p.hsl.get_mut(HslChannel::Red).hue = 100.;
    p.hsl.get_mut(HslChannel::Orange).luminance = -60.;
    p.hsl.get_mut(HslChannel::Magenta).saturation = 80.;
    p.channels = [vec![[0.5, 0.55]], vec![[0.4, 0.45]], vec![[0.3, 0.35]]];
    let u = DevelopUniforms::from_edit_params(&p);
    let out = render_headless_full(&ctx, &pipeline, dims, &input, &p)?;
    for (src, px) in input.iter().zip(out.linear_f16) {
        let [r, g, b, _] = src.map(f16::to_f32);
        let expected = evaluate_develop_linear([r, g, b], &u);
        for (v, actual) in expected.into_iter().zip(px) {
            assert!(
                (v - actual.to_f32()).abs() < 0.002,
                "{src:?}: {px:?} vs {expected:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn magenta_luminance_at_max_keeps_a_smooth_gray_transition()
-> Result<(), Box<dyn std::error::Error>> {
    let ctx = GpuContext::new_headless()?;
    let pipeline = DevelopPipeline::new(&ctx);
    let dims = ImageDimensions::new(81, 1);
    let input: Vec<_> = (0..=80)
        .map(|i| {
            let t = i as f32;
            let [r, g, b] = nokt_color::srgb_to_linear_rgb([
                (140. + t) / 255.,
                140. / 255.,
                (140. + t * 2. / 3.) / 255.,
            ]);
            [r, g, b, 1.].map(f16::from_f32)
        })
        .collect();
    let mut p = EditParams::neutral();
    p.hsl.get_mut(HslChannel::Magenta).luminance = 100.;
    let u = DevelopUniforms::from_edit_params(&p);
    let out = render_headless_full(&ctx, &pipeline, dims, &input, &p)?;
    let mut prev = 140.;
    for (src, px) in input.iter().zip(out.linear_f16) {
        let [r, g, b, _] = src.map(f16::to_f32);
        let expected = evaluate_develop_linear([r, g, b], &u);
        let green = px[1].to_f32();
        assert!((green - expected[1]).abs() < 0.001);
        let code = linear_to_srgb(green) * 255.;
        assert!((code - prev).abs() < 1., "{prev} -> {code}");
        prev = code;
    }
    assert!(prev > 160.);
    Ok(())
}
