//! Immutable value-snapshot Undo/Redo edit history with per-step origin labels.

use std::collections::VecDeque;

use nokt_types::EditParams;

/// Maximum number of retained undo snapshots per photo.
pub const DEFAULT_HISTORY_LIMIT: usize = 256;

/// Origin label of a committed history step. Never persisted into the Sidecar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EditOrigin {
    #[default]
    Manual,
    /// Applied from an AI grading proposal (single step; not written into Sidecar).
    AiGrade,
}

#[derive(Debug, Clone)]
struct Entry {
    params: EditParams,
    origin: EditOrigin,
}

/// Immutable snapshot-based Undo/Redo stack for non-destructive darkroom edits.
#[derive(Debug, Clone)]
pub struct EditHistory {
    past: VecDeque<Entry>,
    present: Entry,
    future: Vec<Entry>,
    limit: usize,
}

impl Default for EditHistory {
    fn default() -> Self {
        Self::new(EditParams::neutral())
    }
}

fn change(a: &EditParams, b: &EditParams, zh: bool) -> &'static str {
    let (cn, en) = match () {
        _ if a.channels != b.channels => ("RGB 曲线", "RGB curves"),
        _ if a.tone_curve != b.tone_curve || a.master_curve != b.master_curve => {
            ("影调曲线", "Tone curve")
        }
        _ if a.masks != b.masks => ("局部蒙版", "Local mask"),
        _ if a.geometry != b.geometry => ("几何校正", "Geometry"),
        _ if a.crop != b.crop => ("裁剪", "Crop"),
        _ if a.temperature != b.temperature => ("白平衡", "White balance"),
        _ if a.tint != b.tint => ("色调", "Tint"),
        _ if a.exposure != b.exposure => ("曝光", "Exposure"),
        _ if a.contrast != b.contrast => ("对比度", "Contrast"),
        _ if a.highlights != b.highlights => ("高光", "Highlights"),
        _ if a.shadows != b.shadows => ("阴影", "Shadows"),
        _ if a.blacks != b.blacks => ("黑场", "Blacks"),
        _ if a.whites != b.whites => ("白场", "Whites"),
        _ if a.vibrance != b.vibrance => ("自然饱和度", "Vibrance"),
        _ if a.saturation != b.saturation => ("饱和度", "Saturation"),
        _ if a.monochrome != b.monochrome => ("黑白", "Monochrome"),
        _ if a.vignette != b.vignette || a.vignette_shape != b.vignette_shape => {
            ("暗角", "Vignette")
        }
        _ if a.repairs != b.repairs => ("污点修复", "Spot removal"),
        _ if a.grain != b.grain => ("胶片颗粒", "Film grain"),
        _ if a.defringe != b.defringe => ("去边", "Defringe"),
        _ if a.detail != b.detail => ("细节", "Detail"),
        _ if a.optics != b.optics => ("光学校正", "Optics"),
        _ if a.hsl != b.hsl => ("HSL", "HSL"),
        _ if a.split_toning != b.split_toning => ("分离色调", "Split toning"),
        _ if a.lut_path != b.lut_path || a.lut_intensity != b.lut_intensity => ("3D LUT", "3D LUT"),
        _ if a.profile != b.profile => ("配置文件", "Profile"),
        _ => ("调整", "Edit"),
    };
    if zh { cn } else { en }
}

fn origin_label(origin: EditOrigin, zh: bool) -> Option<&'static str> {
    match origin {
        EditOrigin::Manual => None,
        EditOrigin::AiGrade => Some(if zh { "AI 调色" } else { "AI Grade" }),
    }
}

impl EditHistory {
    fn timeline_entries(&self) -> impl Iterator<Item = &Entry> {
        self.past
            .iter()
            .chain(std::iter::once(&self.present))
            .chain(self.future.iter().rev())
    }

    pub fn timeline(&self) -> impl Iterator<Item = &EditParams> {
        self.timeline_entries().map(|entry| &entry.params)
    }

    /// Derive visible step descriptions; AI-applied steps are labelled "AI 调色" / "AI Grade".
    /// Origin labels move with Undo/Redo, seek, branch truncation and capacity eviction.
    pub fn descriptions(&self, zh: bool) -> Vec<String> {
        let mut previous: Option<&EditParams> = None;
        self.timeline_entries()
            .enumerate()
            .map(|(i, entry)| {
                let name = if let Some(label) = origin_label(entry.origin, zh) {
                    label
                } else if let Some(prev) = previous {
                    change(prev, &entry.params, zh)
                } else {
                    if zh { "初始状态" } else { "Initial" }
                };
                previous = Some(&entry.params);
                format!("{i}   {name}")
            })
            .collect()
    }
    pub fn position(&self) -> usize {
        self.past.len()
    }
    pub fn seek(&mut self, index: usize) {
        while self.position() > index && self.undo().is_some() {}
        while self.position() < index && self.redo().is_some() {}
    }
    /// Initializes edit history with `initial` parameters and default capacity.
    #[must_use]
    pub fn new(initial: EditParams) -> Self {
        Self::with_limit(initial, DEFAULT_HISTORY_LIMIT)
    }

    /// Initializes edit history with an explicit maximum undo depth.
    #[must_use]
    pub fn with_limit(initial: EditParams, limit: usize) -> Self {
        Self {
            past: VecDeque::new(),
            present: Entry {
                params: initial.clamped(),
                origin: EditOrigin::Manual,
            },
            future: Vec::new(),
            limit: limit.max(1),
        }
    }

    /// Returns a reference to the active edit parameters.
    #[must_use]
    pub const fn current(&self) -> &EditParams {
        &self.present.params
    }

    /// Origin label of the current committed step.
    #[must_use]
    pub const fn current_origin(&self) -> EditOrigin {
        self.present.origin
    }

    /// Returns `true` if an undo step is available.
    #[must_use]
    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    /// Returns `true` if a redo step is available.
    #[must_use]
    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    /// Fill in late camera metadata on every existing snapshot without changing history depth.
    pub(crate) fn update_camera_metadata(&mut self, apply: impl Fn(&mut EditParams)) {
        for entry in self
            .past
            .iter_mut()
            .chain(std::iter::once(&mut self.present))
            .chain(&mut self.future)
        {
            apply(&mut entry.params);
        }
    }

    /// Pushes a new manual committed state onto the history stack if it differs.
    pub fn commit(&mut self, next: EditParams) -> bool {
        self.commit_with_origin(next, EditOrigin::Manual)
    }

    /// Pushes a new committed state with an explicit origin label if it differs.
    pub fn commit_with_origin(&mut self, next: EditParams, origin: EditOrigin) -> bool {
        let sanitized = next.clamped();
        if self.present.params.approx_eq(&sanitized, 1e-4) {
            return false;
        }
        if self.past.len() >= self.limit {
            let _ = self.past.pop_front();
        }
        let previous = std::mem::replace(
            &mut self.present,
            Entry {
                params: sanitized,
                origin,
            },
        );
        self.past.push_back(previous);
        self.future.clear();
        true
    }

    /// Steps backward one snapshot, returning a clone of the restored `EditParams`.
    pub fn undo(&mut self) -> Option<EditParams> {
        let prev = self.past.pop_back()?;
        let old_present = std::mem::replace(&mut self.present, prev);
        self.future.push(old_present);
        Some(self.present.params.clone())
    }

    /// Steps forward one snapshot, returning a clone of the restored `EditParams`.
    pub fn redo(&mut self) -> Option<EditParams> {
        let next = self.future.pop()?;
        let old_present = std::mem::replace(&mut self.present, next);
        self.past.push_back(old_present);
        Some(self.present.params.clone())
    }

    /// Resets parameters to neutral defaults as an undoable commit.
    pub fn reset_to_neutral(&mut self) -> bool {
        self.commit(EditParams::neutral())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_redo_and_branch_truncation_behave_deterministically() {
        let mut history = EditHistory::default();
        assert!(!history.can_undo());
        assert!(!history.can_redo());

        let step1 = EditParams {
            exposure: 1.0,
            ..EditParams::neutral()
        };
        let step2 = EditParams {
            exposure: 1.0,
            temperature: 6800.0,
            ..EditParams::neutral()
        };

        assert!(history.commit(step1.clone()));
        assert!(!history.commit(step1.clone()));
        assert!(history.commit(step2.clone()));
        assert_eq!(history.current(), &step2);

        assert_eq!(history.undo(), Some(step1.clone()));
        assert!(history.can_redo());
        assert_eq!(history.undo(), Some(EditParams::neutral()));
        assert_eq!(history.undo(), None);

        assert_eq!(history.redo(), Some(step1.clone()));

        let step3 = EditParams {
            contrast: 30.0,
            ..step1
        };
        assert!(history.commit(step3.clone()));
        assert!(!history.can_redo());
        assert_eq!(history.current(), &step3);
    }

    #[test]
    fn history_respects_capacity_limit() {
        let mut history = EditHistory::with_limit(EditParams::neutral(), 2);
        history.commit(EditParams {
            exposure: 0.5,
            ..EditParams::neutral()
        });
        history.commit(EditParams {
            exposure: 1.0,
            ..EditParams::neutral()
        });
        history.commit(EditParams {
            exposure: 1.5,
            ..EditParams::neutral()
        });

        assert!(history.undo().is_some());
        assert!(history.undo().is_some());
        assert!(history.undo().is_none());
    }

    #[test]
    fn ai_grade_origin_moves_with_undo_redo_seek_branch_and_eviction() {
        let manual1 = EditParams {
            exposure: 0.5,
            ..EditParams::neutral()
        };
        let ai_step = EditParams {
            exposure: 1.0,
            ..EditParams::neutral()
        };
        let manual2 = EditParams {
            exposure: 1.0,
            contrast: 20.0,
            ..EditParams::neutral()
        };
        let mut history = EditHistory::new(EditParams::neutral());
        assert!(history.commit(manual1.clone()));
        assert!(history.commit_with_origin(ai_step.clone(), EditOrigin::AiGrade));
        assert_eq!(history.current_origin(), EditOrigin::AiGrade);
        let zh = history.descriptions(true);
        assert_eq!(zh[1], "1   曝光");
        assert_eq!(zh[2], "2   AI 调色");
        let en = history.descriptions(false);
        assert_eq!(en[2], "2   AI Grade");

        // Undo to manual1: the AI origin stays attached to the redo entry.
        let _ = history.undo();
        assert_eq!(history.descriptions(true)[2], "2   AI 调色");
        // Seek to the end and to the start, labels follow.
        history.seek(2);
        assert_eq!(history.descriptions(false)[2], "2   AI Grade");
        history.seek(0);
        assert_eq!(history.descriptions(true)[0], "0   初始状态");
        assert_eq!(history.descriptions(true)[2], "2   AI 调色");
        history.seek(2);

        // Branch truncation removes the future AI step when committing from manual1.
        history.seek(1);
        assert!(history.commit(manual2.clone()));
        let descriptions = history.descriptions(true);
        assert!(!descriptions.iter().any(|d| d.contains("AI 调色")));
        assert_eq!(descriptions.len(), 3);

        // Capacity eviction keeps the AI origin with its snapshot.
        let mut limited = EditHistory::with_limit(EditParams::neutral(), 2);
        assert!(limited.commit_with_origin(ai_step.clone(), EditOrigin::AiGrade));
        assert!(limited.commit(manual2.clone()));
        assert!(limited.commit(EditParams {
            exposure: 1.0,
            contrast: 20.0,
            saturation: 10.0,
            ..EditParams::neutral()
        }));
        let descriptions = limited.descriptions(false);
        assert_eq!(descriptions.len(), 3);
        assert_eq!(descriptions[0], "0   AI Grade");
        assert!(descriptions[1].contains("Contrast"));
        assert!(limited.undo().is_some());
        assert!(limited.undo().is_some());
        assert_eq!(limited.current_origin(), EditOrigin::AiGrade);
    }
}
