//! Bounded LRU cache for decoded linear preview images.

use std::num::NonZeroUsize;
use std::sync::Arc;

use lru::LruCache;
use nokt_raw::LinearImageF16;
use nokt_types::PhotoId;

/// Bounded LRU cache retaining recently viewed decoded previews to eliminate re-decode latency.
#[derive(Debug)]
pub struct PreviewCache {
    entries: LruCache<PhotoId, Arc<LinearImageF16>>,
    max_bytes: usize,
    current_bytes: usize,
}

impl PreviewCache {
    /// Creates an LRU preview cache bounded by both entry count and approximate byte budget.
    #[must_use]
    pub fn new(max_entries: usize, max_bytes: usize) -> Self {
        let cap = NonZeroUsize::new(max_entries.max(1)).unwrap_or(NonZeroUsize::MIN);
        Self {
            entries: LruCache::new(cap),
            max_bytes: max_bytes.max(1),
            current_bytes: 0,
        }
    }

    /// Looks up a cached preview and promotes it to most-recently-used.
    pub fn get(&mut self, id: &PhotoId) -> Option<Arc<LinearImageF16>> {
        self.entries.get(id).cloned()
    }

    /// Peeks a cached preview without changing LRU recency (read-only UI queries).
    #[must_use]
    pub fn peek(&self, id: &PhotoId) -> Option<Arc<LinearImageF16>> {
        self.entries.peek(id).cloned()
    }

    /// Inserts a preview image, evicting least-recently-used entries to stay within limits.
    pub fn insert(&mut self, id: PhotoId, image: Arc<LinearImageF16>) {
        let item_bytes = image.as_bytes().len();

        if let Some(existing) = self.entries.pop(&id) {
            self.current_bytes = self.current_bytes.saturating_sub(existing.as_bytes().len());
        }

        while self.current_bytes.saturating_add(item_bytes) > self.max_bytes {
            let Some((_, evicted)) = self.entries.pop_lru() else {
                break;
            };
            self.current_bytes = self.current_bytes.saturating_sub(evicted.as_bytes().len());
        }

        if let Some((_, evicted)) = self.entries.push(id, image) {
            self.current_bytes = self.current_bytes.saturating_sub(evicted.as_bytes().len());
        }
        self.current_bytes = self.current_bytes.saturating_add(item_bytes);
    }

    /// Returns the number of cached entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` when the cache is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns the approximate heap memory held by cached previews in bytes.
    #[must_use]
    pub const fn current_bytes(&self) -> usize {
        self.current_bytes
    }

    /// Clears all cached previews.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.current_bytes = 0;
    }

    pub(crate) fn remove(&mut self, id: &PhotoId) {
        if let Some(removed) = self.entries.pop(id) {
            self.current_bytes = self.current_bytes.saturating_sub(removed.as_bytes().len());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use nokt_types::ImageDimensions;

    fn dummy_image(side: u32) -> Result<Arc<LinearImageF16>, Box<dyn std::error::Error>> {
        let rgba8 = vec![0_u8; (side as usize) * (side as usize) * 4];
        let img = LinearImageF16::from_srgb_rgba8(side, side, &rgba8)?;
        Ok(Arc::new(img))
    }

    #[test]
    fn evicts_least_recently_used_by_entry_and_byte_budget()
    -> Result<(), Box<dyn std::error::Error>> {
        // Each 4x4 Rgba16Float image = 16 * 8 = 128 bytes.
        let mut cache = PreviewCache::new(4, 256);
        let id1 = PhotoId::from_raw(1);
        let id2 = PhotoId::from_raw(2);
        let id3 = PhotoId::from_raw(3);

        cache.insert(id1, dummy_image(4)?);
        cache.insert(id2, dummy_image(4)?);
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.current_bytes(), 256);

        // Touch id1 so id2 becomes LRU.
        assert!(cache.get(&id1).is_some());

        // Inserting id3 (128 bytes) must evict id2 to stay within 256-byte budget.
        cache.insert(id3, dummy_image(4)?);
        assert_eq!(cache.len(), 2);
        assert!(cache.get(&id1).is_some());
        assert!(cache.get(&id2).is_none());
        assert!(cache.get(&id3).is_some());
        Ok(())
    }

    #[test]
    fn reinserting_updates_byte_accounting_and_clear_releases_everything()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut cache = PreviewCache::new(2, 1024);
        let id1 = PhotoId::from_raw(1);
        let id2 = PhotoId::from_raw(2);
        let id3 = PhotoId::from_raw(3);
        cache.insert(id1, dummy_image(4)?);
        cache.insert(id2, dummy_image(4)?);
        assert_eq!(cache.current_bytes(), 256);

        cache.insert(id1, dummy_image(6)?);
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.current_bytes(), 128 + 288);
        assert_eq!(
            cache.get(&id1).map(|img| img.dimensions),
            Some(ImageDimensions::new(6, 6))
        );
        assert_eq!(
            cache.get(&id2).map(|img| img.dimensions),
            Some(ImageDimensions::new(4, 4))
        );
        assert!(cache.get(&id1).is_some());

        cache.insert(id3, dummy_image(4)?);
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.current_bytes(), 288 + 128);
        assert!(cache.get(&id2).is_none());
        assert!(cache.get(&id1).is_some());
        assert!(cache.get(&id3).is_some());

        cache.clear();
        assert!(cache.is_empty());
        assert_eq!(cache.len(), 0);
        assert_eq!(cache.current_bytes(), 0);
        assert!(cache.get(&id1).is_none());
        Ok(())
    }
}
