use nokt_types::HSL_BAND_COUNT;

/// Center angles (degrees on `[0, 360)`) of the 8 photographic HSL hue bands:
/// `[Red, Orange, Yellow, Green, Aqua, Blue, Purple, Magenta]`.
pub const HSL_BAND_CENTERS_DEG: [f32; HSL_BAND_COUNT] =
    [0.0, 30.0, 60.0, 120.0, 180.0, 225.0, 275.0, 320.0];

/// Normalize overlapping bands for unequal spacing. Weight and its first
/// two derivatives vanish at the boundary of each band.
pub(super) fn hsl_adjustment(hue: f32, bands: &[[f32; 4]; HSL_BAND_COUNT]) -> [f32; 3] {
    let mut sum = [0.; 3];
    let mut total = 0.;
    for (center, band) in HSL_BAND_CENTERS_DEG.into_iter().zip(bands) {
        let d = (hue - center).abs();
        let x = d.min(360. - d) / 70.;
        let w = (1. - x * x).max(0.).powi(3);
        for c in 0..3 {
            sum[c] += w * band[c];
        }
        total += w;
    }
    // The nearest center is always within 30 degrees.
    sum.map(|v| v / total)
}

/// Luminance gain affects all channels. Fade it by squared relative chroma
/// so small hue errors near gray cannot drive a large exposure change.
pub(super) fn luminance_weight([r, g, b]: [f32; 3]) -> f32 {
    let chroma_sq = 0.5 * ((r - g).powi(2) + (g - b).powi(2) + (b - r).powi(2));
    let half_mean = (r + g + b).max(0.) / 6.;
    chroma_sq / (chroma_sq + half_mean * half_mean).max(1e-12)
}
