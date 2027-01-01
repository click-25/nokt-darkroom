use crate::AppState;
use nokt_types::SplitToningParams;

#[derive(Clone, Copy)]
pub enum GradingWheel {
    Shadows,
    Midtones,
    Highlights,
}

impl GradingWheel {
    fn fields(self, p: &mut SplitToningParams) -> (&mut f32, &mut f32, &mut f32) {
        match self {
            Self::Shadows => (
                &mut p.shadows_hue,
                &mut p.shadows_saturation,
                &mut p.shadows_luminance,
            ),
            Self::Midtones => (
                &mut p.midtones_hue,
                &mut p.midtones_saturation,
                &mut p.midtones_luminance,
            ),
            Self::Highlights => (
                &mut p.highlights_hue,
                &mut p.highlights_saturation,
                &mut p.highlights_luminance,
            ),
        }
    }
}

impl AppState {
    pub fn preview_wheel(&mut self, zone: GradingWheel, hue: f32, saturation: f32) {
        if !hue.is_finite() || !saturation.is_finite() {
            return;
        }
        self.update_live(|p| {
            let (h, s, _) = zone.fields(&mut p.split_toning);
            *h = hue;
            *s = saturation;
        });
    }

    pub fn reset_wheel(&mut self, zone: GradingWheel) {
        self.update_live(|p| {
            let mut defaults = SplitToningParams::neutral();
            let (h, s, l) = zone.fields(&mut defaults);
            let (hue, sat, lum) = zone.fields(&mut p.split_toning);
            (*hue, *sat, *lum) = (*h, *s, *l);
        });
        self.commit_live_edit();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Adjustment;

    #[test]
    fn wheel_drag_and_zone_reset_are_independent_history_steps() {
        let mut state = AppState::default();
        assert!(!state.modified_groups().color);
        state.preview_adjustment(Adjustment::SplitMidLum, 35.);
        state.preview_adjustment(Adjustment::SplitBalance, -21.);
        state.preview_wheel(GradingWheel::Highlights, 82., 44.);
        state.commit_live_edit();
        let before = state.live_params().split_toning;
        for hue in 1..90 {
            state.preview_wheel(GradingWheel::Midtones, hue as f32, 67.);
        }
        assert!(state.commit_live_edit());
        let edited = state.live_params().split_toning;
        assert_eq!(
            (edited.midtones_hue, edited.midtones_saturation),
            (89., 67.)
        );
        state.undo();
        assert_eq!(state.live_params().split_toning, before);
        state.redo();
        state.reset_wheel(GradingWheel::Midtones);
        let reset = state.live_params().split_toning;
        assert_eq!(
            (reset.midtones_luminance, reset.midtones_saturation),
            (0., 0.)
        );
        assert_eq!((reset.highlights_saturation, reset.balance), (44., -21.));
        state.undo();
        assert_eq!(state.live_params().split_toning, edited);
        state.reset_split_toning();
        assert!(!state.modified_groups().color);
    }
}
