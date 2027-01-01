//! Interpolate only within measured focal and f-number ranges.
use super::{Node, attr};

pub(super) fn interpolate<const N: usize>(
    samples: impl Iterator<Item = (f32, [f32; N])>,
    value: f32,
) -> Option<[f32; N]> {
    let (mut lo, mut hi) = (None, None);
    for (x, v) in samples {
        if !x.is_finite() || !v.iter().all(|k| k.is_finite()) {
            continue;
        }
        if (x - value).abs() < 0.01 {
            return Some(v);
        }
        if x < value && lo.is_none_or(|(l, _)| x > l) {
            lo = Some((x, v))
        }
        if x > value && hi.is_none_or(|(h, _)| x < h) {
            hi = Some((x, v))
        }
    }
    let (a, l) = lo?;
    let (b, h) = hi?;
    Some(std::array::from_fn(|i| {
        l[i] + (h[i] - l[i]) * (value - a) / (b - a)
    }))
}

fn tca(n: Node<'_, '_>) -> Option<(f32, [f32; 6])> {
    let values = match n.attribute("model")? {
        "linear" => [attr(n, "kr")? - 1., 0., 0., attr(n, "kb")? - 1., 0., 0.],
        "poly3" => [
            attr(n, "vr").unwrap_or(1.) - 1.,
            attr(n, "cr").unwrap_or_default(),
            attr(n, "br").unwrap_or_default(),
            attr(n, "vb").unwrap_or(1.) - 1.,
            attr(n, "cb").unwrap_or_default(),
            attr(n, "bb").unwrap_or_default(),
        ],
        _ => return None,
    };
    values
        .iter()
        .all(|v| v.abs() <= 0.03)
        .then_some((attr(n, "focal")?, values))
}

fn vignette(lens: Node<'_, '_>, focal: f32, aperture: f32) -> Option<[f32; 3]> {
    let mut samples: Vec<_> = lens
        .descendants()
        .filter(|n| n.has_tag_name("vignetting") && n.attribute("model") == Some("pa"))
        .filter_map(|n| {
            Some((
                attr(n, "focal")?,
                attr(n, "aperture")?,
                attr(n, "distance").unwrap_or_default(),
                [attr(n, "k1")?, attr(n, "k2")?, attr(n, "k3")?],
            ))
        })
        .collect();
    // Focus distance is generally absent in EXIF. Prefer the far-focus calibration.
    samples.sort_by(|a, b| a.0.total_cmp(&b.0).then(b.2.total_cmp(&a.2)));
    let mut slices = Vec::new();
    for group in samples.chunk_by(|a, b| a.0 == b.0) {
        if let Some(k) = interpolate(group.iter().map(|s| (s.1, s.3)), aperture) {
            slices.push((group[0].0, k));
        }
    }
    interpolate(slices.into_iter(), focal).filter(|k| k.iter().all(|v| v.abs() <= 16.))
}

pub(super) fn optical(
    lens: Node<'_, '_>,
    focal: f32,
    aperture: Option<f32>,
) -> ([[f32; 3]; 2], [f32; 3]) {
    let [r, c, b, v, d, e] = interpolate(
        lens.descendants()
            .filter(|n| n.has_tag_name("tca"))
            .filter_map(tca),
        focal,
    )
    .unwrap_or_default();
    let falloff = aperture
        .and_then(|a| vignette(lens, focal, a))
        .unwrap_or_default();
    ([[r, c, b], [v, d, e]], falloff)
}

#[test]
fn canon_measured_optics_and_missing_f_number() -> Result<(), Box<dyn std::error::Error>> {
    let mut meta = nokt_types::PhotoMetadata {
        camera_model: Some("Canon EOS M5".into()),
        lens_model: Some("Canon EF-M 18-55mm f/3.5-5.6 IS STM".into()),
        focal_length_mm: Some(18.),
        aperture_f_number: Some(3.75),
        ..Default::default()
    };
    let profile = super::resolve_builtin(&meta).ok_or("missing Canon lens")?;
    assert!((profile.tca[0][0] - 0.0005722).abs() < 1e-6);
    assert!((profile.falloff[0] + 1.16515).abs() < 0.0001);
    meta.aperture_f_number = None;
    assert_eq!(
        super::resolve_builtin(&meta).ok_or("no profile")?.falloff,
        [0.; 3]
    );
    Ok(())
}
