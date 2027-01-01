//! Curated built-in photographic grading presets (global grade & detail only).

use nokt_types::{
    Detail, EditParams, GradingPreset, HslChannel, SplitToningParams, ToneCurveParams,
};

fn clean_punch_grade() -> EditParams {
    EditParams {
        contrast: 16.0,
        highlights: -18.0,
        shadows: 14.0,
        whites: 8.0,
        blacks: -6.0,
        vibrance: 14.0,
        tone_curve: ToneCurveParams {
            blacks: -4.0,
            shadows: -6.0,
            midtones: 4.0,
            highlights: 8.0,
            whites: 4.0,
        },
        detail: Detail {
            clarity: 10.0,
            texture: 6.0,
            ..Detail::default()
        },
        ..EditParams::neutral()
    }
    .clamped()
}

fn warm_portrait_grade() -> EditParams {
    let mut p = EditParams {
        exposure: 0.15,
        contrast: -6.0,
        highlights: -26.0,
        shadows: 24.0,
        whites: -6.0,
        blacks: 8.0,
        vibrance: 10.0,
        saturation: -4.0,
        tone_curve: ToneCurveParams {
            blacks: 10.0,
            shadows: 6.0,
            midtones: 4.0,
            highlights: -8.0,
            whites: -4.0,
        },
        split_toning: SplitToningParams {
            shadows_hue: 35.0,
            shadows_saturation: 8.0,
            highlights_hue: 42.0,
            highlights_saturation: 12.0,
            balance: 10.0,
            ..SplitToningParams::neutral()
        },
        vignette: -10.0,
        ..EditParams::neutral()
    };
    p.hsl.get_mut(HslChannel::Orange).saturation = -8.0;
    p.hsl.get_mut(HslChannel::Orange).luminance = 10.0;
    p.hsl.get_mut(HslChannel::Green).saturation = -18.0;
    p.hsl.get_mut(HslChannel::Yellow).hue = -8.0;
    p.detail.clarity = -8.0;
    p.clamped()
}

fn rich_film_grade() -> EditParams {
    let mut p = EditParams {
        contrast: 22.0,
        highlights: -22.0,
        shadows: -6.0,
        whites: 10.0,
        blacks: -14.0,
        vibrance: 12.0,
        saturation: 6.0,
        tone_curve: ToneCurveParams {
            blacks: 6.0,
            shadows: -12.0,
            midtones: 4.0,
            highlights: 12.0,
            whites: -6.0,
        },
        split_toning: SplitToningParams {
            shadows_hue: 215.0,
            shadows_saturation: 10.0,
            highlights_hue: 46.0,
            highlights_saturation: 10.0,
            ..SplitToningParams::neutral()
        },
        vignette: -18.0,
        ..EditParams::neutral()
    };
    p.hsl.get_mut(HslChannel::Red).saturation = 10.0;
    p.hsl.get_mut(HslChannel::Blue).luminance = -14.0;
    p.hsl.get_mut(HslChannel::Green).hue = 12.0;
    p.hsl.get_mut(HslChannel::Green).saturation = -14.0;
    p.clamped()
}

fn cool_matte_grade() -> EditParams {
    let mut p = EditParams {
        contrast: -8.0,
        highlights: -24.0,
        shadows: 18.0,
        blacks: 16.0,
        vibrance: 8.0,
        saturation: -12.0,
        tone_curve: ToneCurveParams {
            blacks: 26.0,
            shadows: 8.0,
            midtones: 0.0,
            highlights: -8.0,
            whites: -12.0,
        },
        split_toning: SplitToningParams {
            shadows_hue: 192.0,
            shadows_saturation: 18.0,
            midtones_hue: 180.0,
            midtones_saturation: 6.0,
            highlights_hue: 52.0,
            highlights_saturation: 6.0,
            balance: -18.0,
            ..SplitToningParams::neutral()
        },
        ..EditParams::neutral()
    };
    p.hsl.get_mut(HslChannel::Green).hue = 24.0;
    p.hsl.get_mut(HslChannel::Green).saturation = -24.0;
    p.hsl.get_mut(HslChannel::Yellow).saturation = -18.0;
    p.hsl.get_mut(HslChannel::Blue).hue = -12.0;
    p.clamped()
}

fn cine_teal_orange_grade() -> EditParams {
    let mut p = EditParams {
        contrast: 18.0,
        highlights: -28.0,
        shadows: 12.0,
        blacks: -8.0,
        vibrance: 14.0,
        saturation: -6.0,
        tone_curve: ToneCurveParams {
            blacks: 12.0,
            shadows: -10.0,
            midtones: 2.0,
            highlights: 10.0,
            whites: -8.0,
        },
        split_toning: SplitToningParams {
            shadows_hue: 202.0,
            shadows_saturation: 28.0,
            highlights_hue: 36.0,
            highlights_saturation: 22.0,
            balance: -6.0,
            ..SplitToningParams::neutral()
        },
        vignette: -20.0,
        detail: Detail {
            clarity: 12.0,
            dehaze: 8.0,
            ..Detail::default()
        },
        ..EditParams::neutral()
    };
    p.hsl.get_mut(HslChannel::Aqua).hue = -10.0;
    p.hsl.get_mut(HslChannel::Blue).hue = -18.0;
    p.hsl.get_mut(HslChannel::Blue).saturation = -12.0;
    p.hsl.get_mut(HslChannel::Orange).saturation = 12.0;
    p.clamped()
}

fn golden_hour_grade() -> EditParams {
    let mut p = EditParams {
        exposure: 0.1,
        contrast: 10.0,
        highlights: -32.0,
        shadows: 26.0,
        whites: 6.0,
        blacks: -4.0,
        vibrance: 18.0,
        split_toning: SplitToningParams {
            shadows_hue: 245.0,
            shadows_saturation: 8.0,
            midtones_hue: 38.0,
            midtones_saturation: 12.0,
            highlights_hue: 42.0,
            highlights_saturation: 24.0,
            balance: 20.0,
            ..SplitToningParams::neutral()
        },
        vignette: -14.0,
        ..EditParams::neutral()
    };
    p.hsl.get_mut(HslChannel::Yellow).hue = -14.0;
    p.hsl.get_mut(HslChannel::Yellow).saturation = 16.0;
    p.hsl.get_mut(HslChannel::Orange).saturation = 14.0;
    p.clamped()
}

fn bw_classic_grade() -> EditParams {
    let mut p = EditParams {
        contrast: 28.0,
        highlights: -18.0,
        shadows: 10.0,
        whites: 16.0,
        blacks: -18.0,
        monochrome: true,
        tone_curve: ToneCurveParams {
            blacks: -6.0,
            shadows: -14.0,
            midtones: 4.0,
            highlights: 14.0,
            whites: 6.0,
        },
        vignette: -16.0,
        detail: Detail {
            clarity: 16.0,
            texture: 8.0,
            ..Detail::default()
        },
        ..EditParams::neutral()
    };
    p.hsl.get_mut(HslChannel::Red).luminance = 14.0;
    p.hsl.get_mut(HslChannel::Orange).luminance = 12.0;
    p.hsl.get_mut(HslChannel::Blue).luminance = -28.0;
    p.hsl.get_mut(HslChannel::Aqua).luminance = -16.0;
    p.clamped()
}

fn bw_matte_grade() -> EditParams {
    let mut p = EditParams {
        contrast: 8.0,
        highlights: -26.0,
        shadows: 24.0,
        whites: -10.0,
        blacks: 22.0,
        monochrome: true,
        tone_curve: ToneCurveParams {
            blacks: 30.0,
            shadows: 10.0,
            midtones: -2.0,
            highlights: -10.0,
            whites: -14.0,
        },
        vignette: -12.0,
        ..EditParams::neutral()
    };
    p.hsl.get_mut(HslChannel::Orange).luminance = 10.0;
    p.hsl.get_mut(HslChannel::Blue).luminance = -16.0;
    p.clamped()
}

/// Curated built-in photographic grading presets (global grade & detail only; preserves WB/crop/masks).
#[must_use]
pub fn builtin_grading_presets(zh: bool) -> Vec<GradingPreset> {
    let item = |id: &str, cn: &str, en: &str, grade: EditParams| GradingPreset {
        id: id.into(),
        name: if zh { cn.into() } else { en.into() },
        builtin: true,
        grade,
    };
    vec![
        item(
            "builtin_clean_punch",
            "通透微反差",
            "Clean Punch",
            clean_punch_grade(),
        ),
        item(
            "builtin_warm_portrait",
            "暖调人像",
            "Warm Portrait",
            warm_portrait_grade(),
        ),
        item(
            "builtin_rich_film",
            "浓郁胶片",
            "Rich Film",
            rich_film_grade(),
        ),
        item(
            "builtin_cool_matte",
            "清冷青绿",
            "Cool Matte",
            cool_matte_grade(),
        ),
        item(
            "builtin_cine_teal_orange",
            "电影青橙",
            "Cine Teal & Orange",
            cine_teal_orange_grade(),
        ),
        item(
            "builtin_golden_hour",
            "日落暖金",
            "Golden Hour",
            golden_hour_grade(),
        ),
        item(
            "builtin_bw_classic",
            "经典黑白",
            "Classic B&W",
            bw_classic_grade(),
        ),
        item(
            "builtin_bw_matte",
            "柔和黑白",
            "Soft Matte B&W",
            bw_matte_grade(),
        ),
    ]
}
