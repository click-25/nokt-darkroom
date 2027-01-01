use super::*;
impl AppState {
    pub fn sample_photo(&mut self, point: [f32; 2], wb: bool) -> bool {
        if !self.is_active_linear_ready() {
            return false;
        }
        let Some(img) = self.active_cached_preview() else {
            return false;
        };
        let dim = img.dimensions;
        let [x, y] = if wb {
            nokt_color::geometry::Warp::new(self.live_params.geometry, dim)
                .map(point.map(|v| 2. * v - 1.))
                .map(|v| 0.5 * v + 0.5)
        } else {
            point
        };
        if !x.is_finite()
            || !y.is_finite()
            || !(0.0..=1.0).contains(&x)
            || !(0.0..=1.0).contains(&y)
        {
            return false;
        }
        let (w, h) = (dim.width as usize, dim.height as usize);
        let x = (x * w as f32) as usize;
        let y = (y * h as f32) as usize;
        let mut rgb = [0.; 3];
        let mut count = 0.;
        for row in y.saturating_sub(1)..h.min(y.saturating_add(2)) {
            for col in x.saturating_sub(1)..w.min(x.saturating_add(2)) {
                for (v, c) in rgb.iter_mut().zip(img.pixels[row * w + col]) {
                    *v += c.to_f32();
                }
                count += 1.;
            }
        }
        if count == 0. {
            return false;
        }
        let sample = rgb.map(|v| v / count);
        if wb {
            let Some([k, t]) = nokt_color::white_balance::neutral_sample(
                sample,
                self.live_params.reference_temperature,
            ) else {
                return false;
            };
            self.apply_committed(|p| {
                p.temperature = k;
                p.tint = t
            });
        } else if self
            .active_mask()
            .is_some_and(|m| m.kind == MaskKind::ColorRange)
        {
            self.apply_active_mask_committed(|m| m.sample = sample);
        } else {
            return false;
        }
        true
    }
    pub fn paint(&mut self, line: [f32; 4]) -> bool {
        self.paint_segment(line, false)
    }

    pub fn paint_segment(&mut self, line: [f32; 4], erase: bool) -> bool {
        let Some(mask) = self.active_mask().filter(|m| m.kind == MaskKind::Brush) else {
            return false;
        };
        let sanitized = line.map(|v| {
            if v.is_finite() {
                v.clamp(0.0, 1.0)
            } else {
                0.0
            }
        });
        let radius = mask.radius_x;
        let last_erased = mask
            .erased
            .get(mask.strokes.len().saturating_sub(1))
            .copied()
            .unwrap_or(false);
        let can_merge = last_erased == erase
            && can_merge_brush_segment(&mask.strokes, &mask.stroke_radii, sanitized, radius);
        if !can_merge && mask.strokes.len() >= nokt_types::MAX_BRUSH_STROKES {
            return false;
        }
        self.update_active_mask_live(|m| {
            if can_merge && let Some(last) = m.strokes.last_mut() {
                last[2] = sanitized[2];
                last[3] = sanitized[3];
            } else {
                if erase {
                    m.erased.resize(m.strokes.len(), false);
                    m.erased.push(true);
                }
                m.strokes.push(sanitized);
                m.stroke_radii.push(radius);
            }
        });
        true
    }
    pub fn channel_edit(&mut self, c: usize, index: i32, x: f32, y: f32, delete: bool) -> i32 {
        if c >= self.live_params.channels.len() {
            return -1;
        }
        self.clear_active_preset();
        let Some(points) = self.live_params.channels.get_mut(c) else {
            return -1;
        };
        if index == -2 {
            points.clear();
            self.commit_live_edit();
            return -1;
        }
        let x = x.clamp(0.001, 0.999);
        let y = y.clamp(0., 1.);
        let i = if index < 0 {
            let i = points.partition_point(|p| p[0] < x);
            if points.get(i).is_none_or(|p| p[0] != x) {
                points.insert(i, [x, y]);
            }
            i
        } else {
            index as usize
        };
        if i >= points.len() {
            return -1;
        }
        if delete {
            points.remove(i);
            self.commit_live_edit();
            return -1;
        }
        let lo = if i == 0 {
            0.001
        } else {
            points[i - 1][0] + 0.001
        };
        let hi = points.get(i + 1).map_or(0.999, |p| p[0] - 0.001);
        if lo <= hi {
            points[i] = [x.clamp(lo, hi), y]
        }
        i as i32
    }
}

fn can_merge_brush_segment(
    strokes: &[[f32; 4]],
    radii: &[f32],
    line: [f32; 4],
    radius: f32,
) -> bool {
    let [x, y, u, v] = line;
    let seg_dx = u - x;
    let seg_dy = v - y;
    let seg_len = seg_dx.hypot(seg_dy);
    if seg_len <= 1e-7 {
        return false;
    }
    let Some(last) = strokes.last() else {
        return false;
    };
    let last_r = radii.last().copied().unwrap_or(radius);
    if (last_r - radius).abs() > 1e-6 {
        return false;
    }
    if (last[2] - x).hypot(last[3] - y) > 1e-5 {
        return false;
    }
    let prev_dx = last[2] - last[0];
    let prev_dy = last[3] - last[1];
    if prev_dx.hypot(prev_dy) <= 1e-7 {
        return true;
    }
    let total_dx = u - last[0];
    let total_dy = v - last[1];
    let total_len = total_dx.hypot(total_dy);
    if total_len <= 1e-7 || prev_dx * seg_dx + prev_dy * seg_dy < 0.0 {
        return false;
    }
    let perp_err = (prev_dx * total_dy - prev_dy * total_dx).abs() / total_len;
    let sagitta_est = perp_err * (total_len / (4.0 * seg_len)).max(1.0);
    let tol = (radius * 0.15).max(0.00015);
    sagitta_est <= tol
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn state_with_linear_preview(
        color: [u8; 4],
        side: u32,
    ) -> Result<AppState, Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("probe.png");
        std::fs::write(&path, b"stub")?;
        let mut state = AppState::default();
        state.open_path(&path)?;
        let id = state.active_entry().ok_or("missing active entry")?.id;
        let rgba = color.repeat((side * side) as usize);
        let image = Arc::new(LinearImageF16::from_srgb_rgba8(side, side, &rgba)?);
        state.preview_cache.insert(id, image);
        state.linear_ready_ids.insert(id);
        Ok(state)
    }

    #[test]
    fn paint_requires_brush_mask_and_caps_strokes_with_clamped_coordinates()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut state = AppState::default();
        assert!(!state.paint([0.1, 0.2, 0.3, 0.4]));
        state.add_mask(MaskKind::LinearGradient);
        assert!(!state.paint([0.1, 0.2, 0.3, 0.4]));
        state.add_mask(MaskKind::Brush);
        assert!(state.paint([f32::NAN, 2.0, -1.0, 0.5]));
        {
            let stroke = state.active_mask().ok_or("brush mask")?.strokes[0];
            assert_eq!(stroke, [0.0, 1.0, 0.0, 0.5]);
        }
        let cap = nokt_types::MAX_BRUSH_STROKES;
        for i in 0..(cap + 32) {
            let accepted = state.paint([0.5, 0.5, 0.5, 0.5]);
            if i < cap - 1 {
                assert!(accepted, "stroke {i} should be accepted");
            } else {
                assert!(!accepted, "stroke {i} should exceed the cap");
            }
        }
        assert_eq!(state.active_mask().map(|m| m.strokes.len()), Some(cap));
        assert_eq!(state.active_mask().map(|m| m.stroke_radii.len()), Some(cap));
        Ok(())
    }

    #[test]
    fn paint_merges_collinear_fine_segments_and_preserves_independent_radii()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut state = AppState::default();
        state.add_mask(MaskKind::Brush);
        state.preview_adjustment(
            crate::Adjustment::Mask(crate::MaskParameter::Rx),
            nokt_types::BRUSH_RADIUS_MIN * 100.0,
        );

        // Click dab + 100 straight fine drag steps merge into a single segment.
        assert!(state.paint([0.1, 0.5, 0.1, 0.5]));
        let mut x = 0.1_f32;
        for _ in 0..100 {
            let next_x = x + 0.0004;
            assert!(state.paint([x, 0.5, next_x, 0.5]));
            x = next_x;
        }
        {
            let m = state.active_mask().ok_or("brush")?;
            assert_eq!(m.strokes.len(), 1);
            assert!((m.strokes[0][0] - 0.1).abs() < 1e-5);
            assert!((m.strokes[0][2] - x).abs() < 1e-5);
            assert!((m.stroke_radii[0] - nokt_types::BRUSH_RADIUS_MIN).abs() < 1e-6);
        }

        // Changing brush size starts a separate segment with its own radius without shrinking stroke 0.
        state.preview_adjustment(crate::Adjustment::Mask(crate::MaskParameter::Rx), 8.0);
        assert!(state.paint([x, 0.5, x + 0.05, 0.5]));
        let m = state.active_mask().ok_or("brush")?;
        assert_eq!(m.strokes.len(), 2);
        assert!((m.stroke_radii[0] - nokt_types::BRUSH_RADIUS_MIN).abs() < 1e-6);
        assert!((m.stroke_radii[1] - 0.08).abs() < 1e-6);
        Ok(())
    }

    #[test]
    fn paint_splits_curved_strokes_instead_of_drifting() -> Result<(), Box<dyn std::error::Error>> {
        let mut state = AppState::default();
        state.add_mask(MaskKind::Brush);
        state.preview_adjustment(crate::Adjustment::Mask(crate::MaskParameter::Rx), 0.2);

        // Quarter-circle arc of radius 0.10: must split into multiple chord segments.
        let steps = 40;
        let mut prev = [0.6_f32, 0.5_f32];
        assert!(state.paint([prev[0], prev[1], prev[0], prev[1]]));
        for i in 1..=steps {
            let theta = (i as f32 / steps as f32) * std::f32::consts::FRAC_PI_2;
            let next = [0.5 + 0.1 * theta.cos(), 0.5 + 0.1 * theta.sin()];
            assert!(state.paint([prev[0], prev[1], next[0], next[1]]));
            prev = next;
        }
        let segs = state.active_mask().ok_or("brush")?.strokes.len();
        assert!(
            segs >= 4 && segs < steps,
            "quarter circle should compress while staying faithful: {segs}"
        );
        Ok(())
    }

    #[test]
    fn sample_photo_requires_linear_source_selection_and_in_bounds_point() -> TestResult {
        let mut fresh = AppState::default();
        assert!(!fresh.sample_photo([0.5, 0.5], false));

        let mut state = state_with_linear_preview([180, 160, 140, 255], 4)?;
        assert!(!state.sample_photo([0.5, 0.5], false));
        assert!(!state.sample_photo([2.0, 2.0], false));
        assert!(!state.sample_photo([0.5, 0.5], false));

        state.add_mask(MaskKind::ColorRange);
        assert!(!state.sample_photo([-0.2, 0.5], false));
        assert!(!state.sample_photo([0.5, -0.1], false));
        assert!(!state.sample_photo([f32::NAN, 0.5], false));
        assert!(state.sample_photo([0.5, 0.5], false));
        let sample = state.active_mask().ok_or("mask")?.sample;
        let expected = LinearImageF16::from_srgb_rgba8(1, 1, &[180, 160, 140, 255])?;
        for (value, expected) in sample.iter().zip(expected.pixels[0].iter().take(3)) {
            assert!((value - expected.to_f32()).abs() < 1e-4);
        }

        let mut wb = state_with_linear_preview([128, 128, 128, 255], 4)?;
        assert!(wb.sample_photo([0.5, 0.5], true));
        assert!(wb.can_undo());
        let mut black = state_with_linear_preview([0, 0, 0, 255], 4)?;
        assert!(!black.sample_photo([0.5, 0.5], true));
        Ok(())
    }

    #[test]
    fn channel_edit_supports_insert_move_delete_clear_and_clamps() {
        let mut state = AppState::default();
        assert_eq!(state.channel_edit(3, -1, 0.5, 0.5, false), -1);
        assert_eq!(state.channel_edit(99, -1, 0.5, 0.5, false), -1);

        assert_eq!(state.channel_edit(0, -1, 0.5, 0.7, false), 0);
        assert_eq!(state.channel_edit(0, -1, 0.5, 0.2, false), 0);
        assert_eq!(state.live_params().channels[0], vec![[0.5, 0.2]]);

        assert_eq!(state.channel_edit(0, -1, 0.25, 0.4, false), 0);
        assert_eq!(
            state.live_params().channels[0],
            vec![[0.25, 0.4], [0.5, 0.2]]
        );

        assert_eq!(state.channel_edit(0, 0, 0.9, 2.0, false), 0);
        let moved = state.live_params().channels[0][0];
        assert!((moved[0] - 0.499).abs() < 1e-6);
        assert_eq!(moved[1], 1.0);
        assert_eq!(state.channel_edit(0, 5, 0.3, 0.3, false), -1);

        assert_eq!(state.channel_edit(0, -1, -2.0, 0.5, false), 0);
        assert_eq!(state.live_params().channels[0][0], [0.001, 0.5]);

        assert_eq!(state.channel_edit(0, 0, 0.0, 0.0, true), -1);
        assert_eq!(state.live_params().channels[0].len(), 2);
        assert!(state.can_undo());
        assert!(state.channel_edit(0, -2, 0.0, 0.0, false) == -1);
        assert!(state.live_params().channels[0].is_empty());
        assert!(state.undo().is_some());
        assert_eq!(state.live_params().channels[0].len(), 2);
        assert!(state.undo().is_some());
        assert!(state.live_params().channels[0].is_empty());
        assert!(!state.can_undo());
    }
}
