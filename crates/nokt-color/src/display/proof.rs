//! A Display P3 grid uses finer sampling near black and covers both export gamuts.
use super::{Header, Monitor, ProfileError, display_p3};
use moxcms::{
    ColorProfile, DataColorSpace, Layout, ProfileClass, RenderingIntent, TransformOptions,
};

const EDGE: usize = 33;
pub(super) const COUNT: usize = EDGE * EDGE * EDGE;

fn transform(
    source: &ColorProfile,
    target: &ColorProfile,
    input: &[f32],
) -> Result<Vec<f32>, ProfileError> {
    let layout = |p: &ColorProfile| match p.color_space {
        DataColorSpace::Rgb => Ok((Layout::Rgb, 3)),
        DataColorSpace::Cmyk => Ok((Layout::Rgba, 4)),
        _ => Err(ProfileError::Unsupported),
    };
    let (src, n) = layout(source)?;
    let (dst, m) = layout(target)?;
    let options = TransformOptions {
        rendering_intent: RenderingIntent::RelativeColorimetric,
        prefer_fixed_point: false,
        ..Default::default()
    };
    let conversion = source.create_transform_f32(src, target, dst, options)?;
    let mut output = vec![0.; input.len() / n * m];
    conversion.transform(input, &mut output)?;
    if output.iter().any(|x| !x.is_finite()) {
        return Err(ProfileError::Unsupported);
    }
    output.iter_mut().for_each(|v| *v = v.clamp(0., 1.));
    Ok(output)
}

pub(super) fn build(
    display: &ColorProfile,
    proof: Option<&ColorProfile>,
    warning: bool,
) -> Result<Monitor, ProfileError> {
    if display.profile_class != ProfileClass::DisplayDevice
        || display.color_space != DataColorSpace::Rgb
    {
        return Err(ProfileError::Unsupported);
    }
    let mut grid = Vec::with_capacity(COUNT * 3);
    for i in 0..COUNT {
        for stride in [1, EDGE, EDGE * EDGE] {
            let v = ((i / stride) % EDGE) as f32 / (EDGE - 1) as f32;
            grid.push(crate::linear_to_srgb(v * v));
        }
    }
    let wide = ColorProfile::new_display_p3();
    let simulated = if let Some(device) = proof {
        if !matches!(
            device.profile_class,
            ProfileClass::DisplayDevice | ProfileClass::OutputDevice
        ) {
            return Err(ProfileError::Unsupported);
        }
        let ink = transform(&wide, device, &grid)?;
        transform(device, &wide, &ink)?
    } else {
        grid.clone()
    };
    let output = transform(&wide, display, &simulated)?;
    let cube = output
        .as_chunks::<3>()
        .0
        .iter()
        .zip(grid.as_chunks::<3>().0)
        .zip(simulated.as_chunks::<3>().0)
        .map(|((result, original), mapped)| {
            let delta = original
                .iter()
                .zip(mapped)
                .map(|(a, b)| (a - b).abs())
                .fold(0f32, f32::max);
            [result[0], result[1], result[2], delta]
        })
        .collect();
    let mut header: Header = bytemuck::Zeroable::zeroed();
    header.matrix[0][3] = 2.;
    header.matrix[1][3] = f32::from(warning);
    Ok(Monitor { header, cube })
}

pub(super) fn sample(p: &Monitor, rgb: [f32; 3]) -> [f32; 3] {
    let pos = display_p3(rgb).map(|v| v.clamp(0., 1.).sqrt() * (EDGE - 1) as f32);
    let mut out = [0.; 4];
    for mask in 0..8 {
        let mut i = 0;
        let mut weight = 1.;
        for (d, &x) in pos.iter().enumerate() {
            let hi = mask & (1 << d) != 0;
            weight *= if hi { x.fract() } else { 1. - x.fract() };
            i += (x as usize + usize::from(hi)).min(EDGE - 1) * EDGE.pow(d as u32);
        }
        for (v, c) in out.iter_mut().zip(p.cube[i]) {
            *v += c * weight;
        }
    }
    if p.header.matrix[1][3] > 0.5
        && (out[3] > 0.035 || display_p3(rgb).iter().any(|x| !(0.0..=1.).contains(x)))
    {
        return [1., 0., 0.75];
    }
    [out[0], out[1], out[2]]
}

#[test]
fn proof_uses_display_profile_and_marks_unreproducible_red()
-> Result<(), Box<dyn std::error::Error>> {
    let monitor = super::display_p3_icc()?;
    let srgb = ColorProfile::new_srgb().encode()?;
    let proof = Monitor::compose(Some(&monitor), Some(&srgb), true)?.ok_or("missing proof")?;
    let neutral = proof.encode([0.18; 3]);
    assert!(
        neutral.iter().all(|c| (c - 0.461).abs() < 0.01),
        "{neutral:?}"
    );
    assert_eq!(proof.encode([1.2, -0.04, -0.01]), [1., 0., 0.75]);
    Ok(())
}
