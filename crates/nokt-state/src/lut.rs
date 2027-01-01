use std::io::Read;

use super::*;

const MAX_LUT_BYTES: usize = 16 * 1024 * 1024;

pub fn load_cube_lut(path: &Path) -> Result<CubeLut, StateError> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take((MAX_LUT_BYTES + 1) as u64)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_LUT_BYTES {
        return Err(StateError::InvalidLut("file exceeds 16 MiB".into()));
    }
    let text = std::str::from_utf8(&bytes)
        .map_err(|err| StateError::InvalidLut(format!("invalid UTF-8: {err}")))?;
    nokt_color::lut::parse_cube(text).map_err(|err| StateError::InvalidLut(err.to_string()))
}

impl AppState {
    pub fn active_lut(&self) -> Option<Arc<CubeLut>> {
        self.live_params
            .lut_path
            .as_ref()
            .and_then(|path| self.lut_cache.get(path))
            .cloned()
    }

    pub fn cache_lut(&mut self, path: String, lut: Arc<CubeLut>) {
        let affects_active = self.live_params.lut_path.as_deref() == Some(path.as_str());
        self.lut_cache.insert(path, lut);
        if affects_active && let Some(photo_id) = self.active_entry().map(|entry| entry.id) {
            self.ai_note_params_changed(photo_id, true);
        }
    }

    pub fn set_active_lut(&mut self, path: String, lut: Arc<CubeLut>) {
        self.lut_cache.insert(path.clone(), lut);
        self.apply_committed(|p| {
            p.lut_path = Some(path);
            if p.lut_intensity <= 0.0 {
                p.lut_intensity = 100.0;
            }
        });
    }

    pub fn clear_active_lut(&mut self) {
        self.apply_committed(|p| p.lut_path = None);
    }
}
