//! Bounded undo/redo history for an active crop & geometry editing session.

use super::CropRect;
use nokt_types::Geometry;

const MAX_CROP_HISTORY: usize = 128;

/// Complete reversible snapshot of an in-progress crop & geometry draft.
#[derive(Debug, Clone, PartialEq)]
pub struct CropDraft {
    pub frame: CropRect,
    pub ratio: f32,
    pub ratio_preset: i32,
    pub ratio_base: CropRect,
    pub custom_w: String,
    pub custom_h: String,
    pub geometry: Geometry,
}

impl CropDraft {
    #[must_use]
    pub fn approx_eq(&self, other: &Self) -> bool {
        let eps = 1e-5;
        let rect_eq = |a: CropRect, b: CropRect| {
            (a.left - b.left).abs() <= eps
                && (a.top - b.top).abs() <= eps
                && (a.right - b.right).abs() <= eps
                && (a.bottom - b.bottom).abs() <= eps
        };
        rect_eq(self.frame, other.frame)
            && (self.ratio - other.ratio).abs() <= eps
            && self.ratio_preset == other.ratio_preset
            && rect_eq(self.ratio_base, other.ratio_base)
            && self.custom_w == other.custom_w
            && self.custom_h == other.custom_h
            && self.geometry == other.geometry
    }
}

/// Linear undo/redo stack for crop-session gestures before the final Apply commit.
#[derive(Debug, Default)]
pub struct CropHistory {
    entries: Vec<CropDraft>,
    cursor: usize,
}

impl CropHistory {
    /// Starts a fresh crop session with `initial` as the base snapshot.
    pub fn reset(&mut self, initial: CropDraft) {
        self.entries.clear();
        self.entries.push(initial);
        self.cursor = 0;
    }

    /// Clears all draft history when exiting crop mode.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.cursor = 0;
    }

    /// Records a new snapshot if it differs from the current state.
    pub fn push(&mut self, draft: CropDraft) -> bool {
        if let Some(current) = self.entries.get(self.cursor)
            && current.approx_eq(&draft)
        {
            return false;
        }
        if self.entries.is_empty() {
            self.entries.push(draft);
            self.cursor = 0;
            return true;
        }
        self.entries.truncate(self.cursor + 1);
        self.entries.push(draft);
        if self.entries.len() > MAX_CROP_HISTORY {
            let overflow = self.entries.len() - MAX_CROP_HISTORY;
            self.entries.drain(0..overflow);
        }
        self.cursor = self.entries.len() - 1;
        true
    }

    #[must_use]
    pub fn can_undo(&self) -> bool {
        self.cursor > 0 && self.cursor < self.entries.len()
    }

    #[must_use]
    pub fn can_redo(&self) -> bool {
        !self.entries.is_empty() && self.cursor + 1 < self.entries.len()
    }

    pub fn undo(&mut self) -> Option<&CropDraft> {
        if !self.can_undo() {
            return None;
        }
        self.cursor -= 1;
        self.entries.get(self.cursor)
    }

    pub fn redo(&mut self) -> Option<&CropDraft> {
        if !self.can_redo() {
            return None;
        }
        self.cursor += 1;
        self.entries.get(self.cursor)
    }
}

/// Parses a user-entered custom aspect ratio from `(w_text, h_text)`.
///
/// Accepts plain `W` + `H` numbers (defaulting empty `H` to `1`), as well as compound
/// strings entered in the first box such as `2.35:1`, `2.35：1`, `2.35/1`, `2.35x1`,
/// or `2.35.1` (a second dot acting as separator).
#[must_use]
pub fn parse_custom_ratio(w_text: &str, h_text: &str) -> Option<(f32, f32, f32)> {
    let w_trim = w_text.trim();
    let h_trim = h_text.trim();
    if w_trim.is_empty() {
        return None;
    }

    let (w_str, h_str) = split_compound_ratio(w_trim)
        .unwrap_or((w_trim, if h_trim.is_empty() { "1" } else { h_trim }));

    let w: f32 = w_str.trim().parse().ok()?;
    let h: f32 = h_str.trim().parse().ok()?;
    if !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 {
        return None;
    }
    let ratio = w / h;
    if !ratio.is_finite() || !(0.05..=20.0).contains(&ratio) {
        return None;
    }
    Some((ratio, w, h))
}

/// Formats a numeric aspect-ratio component cleanly without trailing zeroes.
#[must_use]
pub fn format_ratio_part(v: f32) -> String {
    if !v.is_finite() || v <= 0.0 {
        return String::new();
    }
    let rounded = (v * 100.0).round() / 100.0;
    let text = format!("{rounded:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn split_compound_ratio(input: &str) -> Option<(&str, &str)> {
    for sep in [':', '：', '/', 'x', 'X', '×'] {
        if let Some((a, b)) = input.split_once(sep) {
            return Some((a, b));
        }
    }
    // Support informal dot-separated ratios such as "2.35.1" (two dots, no explicit colon).
    if input.bytes().filter(|&b| b == b'.').count() == 2
        && let Some((a, b)) = input.rsplit_once('.')
        && !a.is_empty()
        && !b.is_empty()
    {
        return Some((a, b));
    }
    None
}
