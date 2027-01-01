//! Only the visible scene-linear peak is independent of the editable grading parameters.
use nokt_raw::LinearImageF16;
use nokt_types::{EditParams, Geometry};
use std::sync::{Arc, Mutex, Weak};

#[derive(Default)]
pub(super) struct PeakCache(Mutex<Option<Entry>>);

struct Entry {
    image: Weak<LinearImageF16>,
    geometry: Geometry,
    crop: [f32; 4],
    peak: f32,
}

impl PeakCache {
    pub(super) fn get(&self, image: &Arc<LinearImageF16>, params: &EditParams) -> Option<f32> {
        let slot = self.0.lock().ok()?;
        let entry = slot.as_ref()?;
        (entry.image.ptr_eq(&Arc::downgrade(image))
            && entry.geometry == params.geometry
            && entry.crop == params.crop)
            .then_some(entry.peak)
    }
    pub(super) fn store(&self, image: &Arc<LinearImageF16>, params: &EditParams, peak: f32) {
        if let Ok(mut slot) = self.0.lock() {
            *slot = Some(Entry {
                image: Arc::downgrade(image),
                geometry: params.geometry,
                crop: params.crop,
                peak,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peak_is_reused_only_for_the_same_source_and_framing()
    -> Result<(), Box<dyn std::error::Error>> {
        let image = || LinearImageF16::from_srgb_rgba8(1, 1, &[120, 120, 120, 255]).map(Arc::new);
        let source = image()?;
        let mut params = EditParams::neutral();
        let cache = PeakCache::default();
        cache.store(&source, &params, 1.0);
        params.exposure = 1.;
        assert_eq!(cache.get(&source, &params), Some(1.0));
        assert_eq!(cache.get(&image()?, &params), None);
        params.crop[0] = 0.1;
        assert_eq!(cache.get(&source, &params), None);
        params.crop[0] = 0.;
        params.geometry.turns = 1;
        assert_eq!(cache.get(&source, &params), None);
        assert_eq!(Arc::strong_count(&source), 1);
        Ok(())
    }
}
