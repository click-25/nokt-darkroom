//! Read-only Lensfun XML adapter. Never guess a profile from focal length alone.
mod calibration;
mod catalog;
#[cfg(test)]
mod tests;
use crate::{LensCorrectionParams, LensCorrectionProvider, RawError, read_exif_metadata};
use nokt_types::PhotoMetadata;
use roxmltree::{Document, Node};
use std::{io::Read, path::Path};

const NIKON: &str = include_str!("../data/mil-nikon.xml");
pub struct Lensfun<'a>(Document<'a>);

fn key(s: &str) -> String {
    s.trim_matches(char::from(0))
        .to_ascii_lowercase()
        .split_whitespace()
        .collect()
}
fn matches_model(n: Node<'_, '_>, name: &str) -> bool {
    n.children()
        .filter(|c| c.has_tag_name("model"))
        .filter_map(|c| c.text())
        .any(|text| key(text) == key(name))
}
fn crop(n: Node<'_, '_>) -> Option<f32> {
    n.children()
        .find(|c| c.has_tag_name("cropfactor"))?
        .text()?
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite() && *v > 0.)
}
fn attr(n: Node<'_, '_>, name: &str) -> Option<f32> {
    n.attribute(name)?
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())
}
fn coefficients(n: Node<'_, '_>) -> Option<(f32, [f32; 3])> {
    let abc = match n.attribute("model")? {
        "ptlens" => [attr(n, "a")?, attr(n, "b")?, attr(n, "c")?],
        "poly3" => [0., attr(n, "k1")?, 0.],
        _ => return None,
    };
    if abc.iter().any(|x| x.abs() > 0.5) {
        return None;
    }
    Some((attr(n, "focal")?, abc))
}
impl<'a> Lensfun<'a> {
    fn parse(src: &'a str) -> Result<Self, RawError> {
        let body = src
            .find("<lensdatabase")
            .map(|i| &src[i..])
            .ok_or_else(|| RawError::DecodeFailed("Lensfun XML".into()))?;
        Document::parse_with_options(
            body,
            roxmltree::ParsingOptions {
                nodes_limit: 250000,
                ..Default::default()
            },
        )
        .map(Self)
        .map_err(|e| RawError::DecodeFailed(e.to_string()))
    }
}
impl LensCorrectionProvider for Lensfun<'_> {
    fn resolve(&self, meta: &PhotoMetadata) -> Option<LensCorrectionParams> {
        let cam = meta.camera_model.as_deref()?;
        let model = meta.lens_model.as_deref()?;
        let focal = meta.focal_length_mm?;
        resolve(&[self], cam, model, focal, meta.aperture_f_number)
    }
}

fn resolve(
    dbs: &[&Lensfun<'_>],
    cam: &str,
    model: &str,
    focal: f32,
    aperture: Option<f32>,
) -> Option<LensCorrectionParams> {
    let sensor = dbs
        .iter()
        .copied()
        .chain(catalog::builtins())
        .flat_map(|db| db.0.root_element().children())
        .find(|n| n.has_tag_name("camera") && matches_model(*n, cam))?;
    let mount = sensor
        .children()
        .find(|n| n.has_tag_name("mount"))?
        .text()?;
    let mut candidates = dbs
        .iter()
        .flat_map(|db| db.0.root_element().children())
        .filter(|n| {
            n.has_tag_name("lens")
                && matches_model(*n, model)
                && n.children()
                    .any(|m| m.has_tag_name("mount") && m.text() == Some(mount))
        });
    let lens = candidates.next()?;
    if candidates.next().is_some()
        || lens
            .children()
            .any(|n| n.has_tag_name("type") && n.text() != Some("rectilinear"))
    {
        return None;
    }
    let ratio = crop(lens)? / crop(sensor)?;
    if !(0.1..=1.05).contains(&ratio) {
        return None;
    }
    let abc = calibration::interpolate(
        lens.descendants()
            .filter(|n| n.has_tag_name("distortion"))
            .filter_map(coefficients),
        focal,
    )?;
    let (tca, falloff) = calibration::optical(lens, focal, aperture);
    Some(LensCorrectionParams {
        k1: abc[0],
        k2: abc[1],
        k3: abc[2],
        crop_ratio: ratio,
        tca,
        falloff,
    })
}

pub fn lens_profile(path: &Path, xml: Option<&Path>) -> Result<Option<[f32; 4]>, RawError> {
    Ok(lens_calibration(path, xml)?.map(|p| [p.k1, p.k2, p.k3, p.crop_ratio]))
}

pub fn lens_calibration(
    path: &Path,
    xml: Option<&Path>,
) -> Result<Option<LensCorrectionParams>, RawError> {
    let meta = read_exif_metadata(path)?;
    if let Some(file) = xml {
        let mut custom = String::new();
        std::fs::File::open(file)?
            .take(16 * 1024 * 1024 + 1)
            .read_to_string(&mut custom)?;
        if custom.len() > 16 * 1024 * 1024 {
            return Err(RawError::DecodeFailed("Lensfun XML > 16 MiB".into()));
        }
        return Ok(Lensfun::parse(&custom)?.resolve(&meta));
    }
    Ok(resolve_builtin(&meta))
}

fn resolve_builtin(meta: &PhotoMetadata) -> Option<LensCorrectionParams> {
    let cam = meta.camera_model.as_deref()?;
    let model = meta.lens_model.as_deref()?;
    let dbs: Vec<_> = catalog::builtins().iter().collect();
    resolve(
        &dbs,
        cam,
        model,
        meta.focal_length_mm?,
        meta.aperture_f_number,
    )
}
