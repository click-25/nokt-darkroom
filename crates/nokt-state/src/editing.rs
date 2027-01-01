use super::*;

impl AppState {
    /// Mutates live edit parameters through a closure and clamps automatically.
    pub fn update_live(&mut self, f: impl FnOnce(&mut EditParams)) {
        self.clear_active_preset();
        f(&mut self.live_params);
        let taken = std::mem::take(&mut self.live_params);
        self.live_params = taken.clamped();
        self.clamp_active_mask_selection();
        if let Some(photo_id) = self.active_entry().map(|entry| entry.id) {
            self.ai_note_params_changed(photo_id, true);
        }
    }

    /// Applies an undoable discrete edit mutation immediately.
    pub fn apply_committed(&mut self, f: impl FnOnce(&mut EditParams)) {
        self.update_live(f);
        let _ = self.commit_live_edit();
    }

    // --- Global Grading Live Setters ---

    pub fn set_exposure_live(&mut self, ev: f32) {
        self.update_live(|p| p.exposure = ev);
    }

    pub fn set_temperature_live(&mut self, kelvin: f32) {
        self.update_live(|p| p.temperature = kelvin);
    }

    pub fn set_tint_live(&mut self, tint: f32) {
        self.update_live(|p| p.tint = tint);
    }

    pub fn set_contrast_live(&mut self, contrast: f32) {
        self.update_live(|p| p.contrast = contrast);
    }

    pub fn set_highlights_live(&mut self, highlights: f32) {
        self.update_live(|p| p.highlights = highlights);
    }

    pub fn set_shadows_live(&mut self, shadows: f32) {
        self.update_live(|p| p.shadows = shadows);
    }

    pub fn set_whites_live(&mut self, whites: f32) {
        self.update_live(|p| p.whites = whites);
    }

    pub fn set_blacks_live(&mut self, blacks: f32) {
        self.update_live(|p| p.blacks = blacks);
    }

    pub fn set_vibrance_live(&mut self, vibrance: f32) {
        self.update_live(|p| p.vibrance = vibrance);
    }

    pub fn set_saturation_live(&mut self, saturation: f32) {
        self.update_live(|p| p.saturation = saturation);
    }

    pub fn set_vignette_live(&mut self, vignette: f32) {
        self.update_live(|p| p.vignette = vignette);
    }

    pub fn set_clarity_live(&mut self, clarity: f32) {
        self.update_live(|p| p.detail.clarity = clarity);
    }

    pub fn set_texture_live(&mut self, texture: f32) {
        self.update_live(|p| p.detail.texture = texture);
    }

    pub fn set_dehaze_live(&mut self, dehaze: f32) {
        self.update_live(|p| p.detail.dehaze = dehaze);
    }

    pub fn toggle_monochrome(&mut self) {
        self.apply_committed(|p| p.monochrome = !p.monochrome);
    }

    // --- Tone Curve Actions ---

    /// Actual control positions after applying the monotonicity constraints.
    #[must_use]
    pub fn curve_knot_ys(&self) -> [f32; 5] {
        nokt_color::tone_curve_knot_ys(self.live_params().tone_curve)
    }

    /// Update a single fixed input zone. The caller commits once on release.
    pub fn drag_curve_knot_live(&mut self, index: usize, y: f32) {
        if !y.is_finite() {
            return;
        }
        let offset = nokt_color::curve_offset_from_knot_y(index, y);
        match index {
            0 => self.set_curve_blacks_live(offset),
            1 => self.set_curve_shadows_live(offset),
            2 => self.set_curve_midtones_live(offset),
            3 => self.set_curve_highlights_live(offset),
            4 => self.set_curve_whites_live(offset),
            _ => {}
        }
    }

    pub fn set_curve_blacks_live(&mut self, v: f32) {
        self.update_live(|p| {
            p.tone_curve.blacks = v;
            p.master_curve.clear();
        });
    }

    pub fn set_curve_shadows_live(&mut self, v: f32) {
        self.update_live(|p| {
            p.tone_curve.shadows = v;
            p.master_curve.clear();
        });
    }

    pub fn set_curve_midtones_live(&mut self, v: f32) {
        self.update_live(|p| {
            p.tone_curve.midtones = v;
            p.master_curve.clear();
        });
    }

    pub fn set_curve_highlights_live(&mut self, v: f32) {
        self.update_live(|p| {
            p.tone_curve.highlights = v;
            p.master_curve.clear();
        });
    }

    pub fn set_curve_whites_live(&mut self, v: f32) {
        self.update_live(|p| {
            p.tone_curve.whites = v;
            p.master_curve.clear();
        });
    }

    pub fn apply_curve_preset(&mut self, preset: CurvePreset) {
        self.apply_committed(|p| {
            p.tone_curve = preset.params();
            p.master_curve.clear();
        });
    }

    pub fn reset_tone_curve(&mut self) {
        self.apply_committed(|p| {
            p.tone_curve = ToneCurveParams::identity();
            p.master_curve.clear();
        });
    }

    /// Keep the graph and the first edit on exactly the same set of handles.
    pub fn master_curve_points(&self) -> Vec<[f32; 2]> {
        let params = self.live_params();
        if params.master_curve.len() >= 2 {
            return params.master_curve.clone();
        }
        if params.tone_curve.is_identity() {
            return vec![[0., 0.], [1., 1.]];
        }
        [0., 0.25, 0.5, 0.75, 1.]
            .into_iter()
            .zip(nokt_color::tone_curve_knot_ys(params.tone_curve))
            .map(|(x, y)| [x, y])
            .collect()
    }

    pub fn master_curve_edit(&mut self, index: i32, x: f32, y: f32, delete: bool) -> i32 {
        if index == -2 {
            self.reset_tone_curve();
            return -1;
        }
        let mut points = self.master_curve_points();
        if delete {
            if points.len() > 2 && (index as usize) < points.len() {
                points.remove(index as usize);
                self.apply_committed(|p| {
                    p.master_curve = points;
                    p.tone_curve = ToneCurveParams::identity();
                });
            }
            return -1;
        }
        if !x.is_finite() || !y.is_finite() {
            return -1;
        }
        let x = x.clamp(0., 1.);
        let y = y.clamp(0., 1.);
        const GAP: f32 = 0.001;
        let i = if index < 0 {
            let i = points.partition_point(|p| p[0] < x);
            if i > 0 && x - points[i - 1][0] < GAP {
                i - 1
            } else {
                if points.get(i).is_none_or(|p| p[0] - x >= GAP) {
                    if points.len() >= 64 {
                        return -1;
                    }
                    points.insert(i, [x, y]);
                }
                i
            }
        } else {
            index as usize
        };
        if i >= points.len() {
            return -1;
        }
        let lo = if i == 0 { 0. } else { points[i - 1][0] + GAP };
        let hi = points.get(i + 1).map_or(1., |p| p[0] - GAP);
        // Even densely packed points from existing sidecars can move vertically.
        if lo <= hi {
            points[i][0] = x.clamp(lo, hi);
        }
        points[i][1] = y;
        self.update_live(|p| {
            p.master_curve = points;
            p.tone_curve = ToneCurveParams::identity();
        });
        i as i32
    }

    // --- 8-Band HSL Actions ---

    pub fn set_hsl_hue_live(&mut self, channel: HslChannel, v: f32) {
        self.update_live(|p| p.hsl.get_mut(channel).hue = v);
    }

    pub fn set_hsl_saturation_live(&mut self, channel: HslChannel, v: f32) {
        self.update_live(|p| p.hsl.get_mut(channel).saturation = v);
    }

    pub fn set_hsl_luminance_live(&mut self, channel: HslChannel, v: f32) {
        self.update_live(|p| p.hsl.get_mut(channel).luminance = v);
    }

    pub fn reset_hsl_channel(&mut self, channel: HslChannel) {
        self.apply_committed(|p| *p.hsl.get_mut(channel) = HslBand::neutral());
    }

    pub fn reset_hsl_all(&mut self) {
        self.apply_committed(|p| p.hsl = HslParams::neutral());
    }

    // --- Split Toning Actions ---

    pub fn set_split_shadows_hue_live(&mut self, hue: f32) {
        self.update_live(|p| p.split_toning.shadows_hue = hue);
    }

    pub fn set_split_shadows_sat_live(&mut self, sat: f32) {
        self.update_live(|p| p.split_toning.shadows_saturation = sat);
    }

    pub fn set_split_midtones_hue_live(&mut self, hue: f32) {
        self.update_live(|p| p.split_toning.midtones_hue = hue);
    }

    pub fn set_split_midtones_sat_live(&mut self, sat: f32) {
        self.update_live(|p| p.split_toning.midtones_saturation = sat);
    }

    pub fn set_split_shadows_lum_live(&mut self, lum: f32) {
        self.update_live(|p| p.split_toning.shadows_luminance = lum);
    }

    pub fn set_split_midtones_lum_live(&mut self, lum: f32) {
        self.update_live(|p| p.split_toning.midtones_luminance = lum);
    }

    pub fn set_split_highlights_lum_live(&mut self, lum: f32) {
        self.update_live(|p| p.split_toning.highlights_luminance = lum);
    }

    pub fn set_split_highlights_hue_live(&mut self, hue: f32) {
        self.update_live(|p| p.split_toning.highlights_hue = hue);
    }

    pub fn set_split_highlights_sat_live(&mut self, sat: f32) {
        self.update_live(|p| p.split_toning.highlights_saturation = sat);
    }

    pub fn set_split_balance_live(&mut self, balance: f32) {
        self.update_live(|p| p.split_toning.balance = balance);
    }

    pub fn reset_split_toning(&mut self) {
        self.apply_committed(|p| p.split_toning = SplitToningParams::neutral());
    }

    /// Resets temperature to the active photo's As-Shot reference temperature.
    pub fn reset_temperature_to_as_shot(&mut self) {
        let as_shot = self.live_params.reference_temperature;
        self.apply_committed(|p| p.temperature = as_shot);
    }

    /// Commits the current live parameters to Undo/Redo history (e.g. on slider/drag release).
    pub fn commit_live_edit(&mut self) -> bool {
        let params = self.live_params.clone();
        let changed = self.active_history_mut().commit(params);
        if changed {
            self.refresh_grade_section();
            self.autosave();
        }
        changed
    }

    /// Undoes the last committed edit step.
    pub fn undo(&mut self) -> Option<&EditParams> {
        let restored = self.active_history_mut().undo()?;
        self.clear_active_preset();
        self.live_params = restored;
        if let Some(photo_id) = self.active_entry().map(|entry| entry.id) {
            self.ai_note_params_changed(photo_id, true);
        }
        self.refresh_grade_section();
        self.autosave();
        self.clamp_active_mask_selection();
        Some(&self.live_params)
    }

    /// Redoes the previously undone edit step.
    pub fn redo(&mut self) -> Option<&EditParams> {
        let restored = self.active_history_mut().redo()?;
        self.clear_active_preset();
        self.live_params = restored;
        if let Some(photo_id) = self.active_entry().map(|entry| entry.id) {
            self.ai_note_params_changed(photo_id, true);
        }
        self.refresh_grade_section();
        self.autosave();
        self.clamp_active_mask_selection();
        Some(&self.live_params)
    }

    #[must_use]
    pub fn is_raw_photo(&self) -> bool {
        self.active_entry()
            .is_some_and(|entry| entry.format.is_raw())
    }

    #[must_use]
    pub fn uses_embedded_preview(&self) -> bool {
        self.active_entry().is_some_and(|entry| {
            entry.format.is_raw() && !self.linear_ready_ids.contains(&entry.id)
        })
    }

    pub fn set_raw_profile(&mut self, profile: RawProfile) {
        if self.is_raw_photo()
            && (profile != RawProfile::Camera || self.live_params.camera_match.is_some())
        {
            self.apply_committed(|p| p.profile = profile);
        }
    }

    #[must_use]
    pub fn default_profile(&self) -> RawProfile {
        self.live_params.default_profile()
    }

    /// Resets live parameters to the active photo's neutral As-Shot defaults (undoable commit).
    pub fn reset_edits(&mut self) {
        self.clear_active_preset();
        let neutral = EditParams {
            calibration: self.live_params.calibration,
            profile: self.default_profile(),
            camera_match: self.live_params.camera_match,
            ..EditParams::neutral_with_as_shot(self.live_params.reference_temperature)
        };
        let _ = self.active_history_mut().commit(neutral.clone());
        self.live_params = neutral;
        if let Some(photo_id) = self.active_entry().map(|entry| entry.id) {
            self.ai_note_params_changed(photo_id, true);
        }
        self.refresh_grade_section();
        self.autosave();
        self.active_mask_index = None;
    }

    /// Returns `true` when Undo is available for the active photo.
    #[must_use]
    pub fn can_undo(&self) -> bool {
        self.active_history().can_undo()
    }

    /// Returns `true` when Redo is available for the active photo.
    #[must_use]
    pub fn can_redo(&self) -> bool {
        self.active_history().can_redo()
    }
}
