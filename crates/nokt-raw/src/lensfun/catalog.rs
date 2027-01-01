//! Parse the embedded profiles once on the first lens request.
use super::{Lensfun, NIKON};
use std::sync::OnceLock;

const SOURCES: &[&str] = &[
    NIKON,
    include_str!("../../data/mil-canon.xml"),
    include_str!("../../data/mil-fujifilm.xml"),
    include_str!("../../data/mil-hasselblad.xml"),
    include_str!("../../data/mil-leica.xml"),
    include_str!("../../data/mil-olympus.xml"),
    include_str!("../../data/mil-panasonic.xml"),
    include_str!("../../data/mil-pentax.xml"),
    include_str!("../../data/mil-samsung.xml"),
    include_str!("../../data/mil-samyang.xml"),
    include_str!("../../data/mil-sigma.xml"),
    include_str!("../../data/mil-sony.xml"),
    include_str!("../../data/mil-tamron.xml"),
    include_str!("../../data/mil-tokina.xml"),
    include_str!("../../data/mil-zeiss.xml"),
    include_str!("../../data/om-system.xml"),
    include_str!("../../data/rf-leica.xml"),
    include_str!("../../data/slr-canon.xml"),
    include_str!("../../data/slr-hasselblad.xml"),
    include_str!("../../data/slr-konica-minolta.xml"),
    include_str!("../../data/slr-leica.xml"),
    include_str!("../../data/slr-nikon.xml"),
    include_str!("../../data/slr-olympus.xml"),
    include_str!("../../data/slr-panasonic.xml"),
    include_str!("../../data/slr-pentax.xml"),
    include_str!("../../data/slr-ricoh.xml"),
    include_str!("../../data/slr-samsung.xml"),
    include_str!("../../data/slr-samyang.xml"),
    include_str!("../../data/slr-schneider.xml"),
    include_str!("../../data/slr-sigma.xml"),
    include_str!("../../data/slr-soligor.xml"),
    include_str!("../../data/slr-sony.xml"),
    include_str!("../../data/slr-tamron.xml"),
    include_str!("../../data/slr-tokina.xml"),
    include_str!("../../data/slr-ussr.xml"),
    include_str!("../../data/slr-vivitar.xml"),
    include_str!("../../data/slr-zeiss.xml"),
];

pub(super) fn builtins() -> &'static [Lensfun<'static>] {
    static CATALOG: OnceLock<Vec<Lensfun<'static>>> = OnceLock::new();
    CATALOG.get_or_init(|| {
        SOURCES
            .iter()
            .filter_map(|s| Lensfun::parse(s).ok())
            .collect()
    })
}

#[test]
fn parses_all_vendored_profiles() {
    assert_eq!(builtins().len(), SOURCES.len());
}
