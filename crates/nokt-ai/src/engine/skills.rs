//! Curated photographic guidance. Only matched cards enter the creative turn.
use crate::patch::types::{NumOp, PatchDocument, PatchOp, ScalarField};
use nokt_types::EditParams;

// Each card relates an observable cue to a local decision and a failure check.
const SUBJECTS: &[(&str, &str)] = &[
    ("botanical", include_str!("botanical.md")),
    (
        "portrait",
        "Read the lit cheek against the neck and background. Shape light with a broad face plane, keeping pores and shadow hue. If lips and cheeks merge or skin turns gray, undo orange HSL first.",
    ),
    (
        "landscape",
        "Separate near texture, middle planes and atmospheric distance. Keep the far ridge softer than the foreground. Reflections usually sit lower in value than their sources. Check for skyline halos and electric foliage.",
    ),
    (
        "street",
        "Find the gesture or patch of light first. Quiet competing signs with selective luminance and retain a readable silhouette. Keep the place's actual light color. Check shadow detail in clothing.",
    ),
    (
        "architecture",
        "Use lit and shaded surfaces as separate planes. Preserve neutral material under daylight and warm windows. Check edges for halos, dirty whites and uneven gradients.",
    ),
    (
        "night",
        "Leave negative space dark. Separate practical lights by hue and reserve a small bright core. Avoid lifted noise, flat gray skies and uniformly saturated signs.",
    ),
    (
        "food",
        "Preserve ingredient color and specular texture. Let small warm highlights suggest freshness. Keep plates credible and check red-channel detail.",
    ),
    (
        "interior",
        "Separate window light from lamp pools. Preserve intentional warmth without tinting every wall. Check window transitions and corners for muddy lift.",
    ),
    (
        "detail",
        "Separate the subject by texture, value and one accent. Quiet the backdrop without a visible spotlight. Check fine edges and preserve material identity.",
    ),
];
const PRINTS: &[(&str, &str)] = &[
    (
        "airy",
        "Airy daylight: open upper mids while retaining a small true dark anchor. Use pale cool surroundings and restrained warm skin. Back off if white surfaces lose texture.",
    ),
    (
        "negative",
        "Color negative: compress bright surfaces gradually, separate warm mids from quiet cool shadows and soften competing greens. Do not make shadows uniformly cyan.",
    ),
    (
        "chrome",
        "Positive film: clean dense blacks, deliberate primary colors and crisp midtone spacing. Check individual bright color channels before increasing contrast.",
    ),
    (
        "pastel",
        "Soft portrait print: separate warm highlights from gently cooler lows with subtle saturation. Keep dark hair rich and avoid pink whites.",
    ),
    (
        "cinema",
        "Cinematic low key: follow motivated light, isolate a narrow accent against quieter surroundings and use shaped falloff. Avoid generic teal shadows and crushed faces.",
    ),
    (
        "muted",
        "Muted print: compress secondary color families while preserving one living accent. Maintain midtone separation so the result never reads as a gray veil.",
    ),
    (
        "silver",
        "Silver print: use monochrome only if shape and light carry the subject. Separate adjacent gray planes and keep luminous whites and textured blacks. Avoid tint and saturation tricks.",
    ),
];
const METHODS: &[(&str, &str)] = &[
    (
        "sculpt",
        "Dodge and burn only visible planes. Place gradients using the cropped frame, never the center by habit. Remove halos around the subject.",
    ),
    (
        "palette",
        "Keep a dominant family and one counterpoint. Reduce distracting hues selectively before adding color; check adjacent hues for abrupt shifts.",
    ),
    (
        "depth",
        "Use softer contrast and weaker chroma in distant haze; reserve the strongest local contrast for the subject. Do not erase fog.",
    ),
    (
        "rolloff",
        "Compress the shoulder before dimming the scene. Separate textured light from specular cores. Check for dull gray highlights.",
    ),
    (
        "skin",
        "Keep highlights, blush and shadows distinct. Protect skin from global split tones. Avoid bright orange skin and gray lips.",
    ),
    (
        "mixed",
        "Retain different illuminants where they explain the space. Correct contamination locally instead of neutralizing the whole scene.",
    ),
];

const MOODS: &[&str] = &[
    "intimate",
    "nostalgic",
    "dreamlike",
    "quiet",
    "tense",
    "joyful",
    "solemn",
    "vivid",
    "mysterious",
    "spacious",
];
const ZONES: &[&str] = &[
    "top-left",
    "top",
    "top-right",
    "left",
    "center",
    "right",
    "bottom-left",
    "bottom",
    "bottom-right",
];
const LIGHT: &[&str] = &[
    "warm", "cool", "neutral", "amber", "rose", "blue", "green", "violet", "silver",
];

pub(super) fn instructions() -> String {
    let names = |cards: &[(&str, &str)]| cards.iter().map(|c| c.0).collect::<Vec<_>>().join(", ");
    format!(
        r#"
STUDY only. Imagine three possible finished photographs before touching the controls. Find an actual gesture, texture or pool of light that could carry each feeling. Imagine a different quality of light where the scene allows it. For each print decide where the eye should land, where it should rest, and how the color of light relates to shade. A imagines the scene under expressive directional illumination from a specific side. Choose a luminous zone and a contrasting shaded zone across the frame. B reimagines the dominant palette. C stays close to the observed moment. Give each a different emotional reading. Avoid a default time of day. Honor the scene and earlier user choices.
Encode explanation exactly as "subject|mood,print,technique,focus,quiet,lit,shade|mood,print,technique,focus,quiet,lit,shade|mood,print,technique,focus,quiet,lit,shade". Substitute one ID per field. Three distinct moods. Focus and quiet are different zones on a 3x3 grid. No alternatives. Patch null for a sound base. Otherwise correct technical defects only with small add operations on exposure (at most 0.7 EV), highlights, shadows, whites, blacks (at most 25), temperature (at most 500 K), tint (at most 8). Keep intentional casts, luminous sources and low key.
Subjects: {}. Use botanical for flowers, meadows and foliage studies where plants are the subject, including close-ups. Incidental greenery does not qualify.
Moods: {}
Prints: {}
Techniques: {}
Zones: {}
Lit and shade colors: {}"#,
        names(SUBJECTS),
        MOODS.join(", "),
        names(PRINTS),
        names(METHODS),
        ZONES.join(", "),
        LIGHT.join(", ")
    )
}

fn card(cards: &'static [(&str, &str)], id: &str) -> Option<&'static str> {
    cards
        .iter()
        .find(|c| c.0.eq_ignore_ascii_case(id.trim()))
        .map(|c| c.1)
}

fn choice(options: &'static [&str], id: &str) -> Option<&'static str> {
    options
        .iter()
        .copied()
        .find(|name| name.eq_ignore_ascii_case(id.trim()))
}

// Reconstruct from local vocabulary only. Never promote study prose to instructions.
fn concept(raw: &str) -> Option<(&'static str, String)> {
    let fields: Vec<_> = raw.split(',').collect();
    let [mood, print, method, focus, quiet, lit, shade] = fields.as_slice() else {
        return None;
    };
    let mood = choice(MOODS, mood)?;
    let focus = choice(ZONES, focus)?;
    let quiet = choice(ZONES, quiet)?;
    if focus == quiet {
        return None;
    }
    let lit = choice(LIGHT, lit)?;
    let shade = choice(LIGHT, shade)?;
    let print = card(PRINTS, print)?;
    let method = card(METHODS, method)?;
    Some((
        mood,
        format!(
            "{mood}. Draw the eye to {focus}, quiet the {quiet} region. Light: {lit}, shade: {shade}. {print} {method}"
        ),
    ))
}

pub(super) fn guidance(ids: &str) -> (String, [Option<String>; 3]) {
    let mut plans: [Option<String>; 3] = Default::default();
    let mut fields = ids.split('|');
    let mut out = String::from(
        r#"
CREATIVE PRINTS. Develop three independent interpretations of the corrected frame. Do not repeat technical corrections. Give each a short evocative title and a concrete visual intention in its explanation. Each needs its own feeling, light path, palette and tonal depth. Check every plan against visible subjects. Regions indicate attention, never mask centers. Follow actual contours and depth. Keep recognizable materials and skin credible.
A: Reimagine the light. Choose where light enters the frame and travels across the subject. In diffuse scenes create a believable sweep of colored light and shade from opposing sides. Use broad feathered masks to visibly brighten one region and darken another, with distinct local temperatures. Let the lit side glow softly. A few tenths EV before feather and opacity may disappear; aim for a clearly visible difference at thumbnail size. Preserve the overall key and deep shadow detail. Avoid a central spot surrounded by darkness.
B: Reinterpret the palette. Shift the dominant family and its accent together using HSL and light color, with a visibly different warm/cool balance from A.
C: Keep the character of the original moment. Refine the hierarchy with restraint. Avoid stacking negative exposure, blacks and contrast.
Across all three, match the plan to the photograph. Let some areas remain untouched. Check overlapping masks and global exposure together. Preserve texture in luminous areas and color in deep shade. Haze can stay local. Avoid blanket casts, habitual vignettes and generic center glows. Local temp_shift is about 30 K per unit before opacity. High feather softens radial edges.
"#,
    );
    let subject = fields.next().unwrap_or_default();
    if let Some(text) = card(SUBJECTS, subject) {
        out.push_str(text);
        out.push('\n');
    }
    let mut moods = Vec::new();
    for ((label, raw), slot) in ["A", "B", "C"].into_iter().zip(fields).zip(&mut plans) {
        if let Some((mood, plan)) = concept(raw) {
            if !moods.contains(&mood) {
                moods.push(mood);
                *slot = Some(plan.clone());
                out.push_str(&format!("{label}: {plan}\n"));
            }
        } else if let Some(text) = card(PRINTS, raw).or_else(|| card(METHODS, raw)) {
            out.push_str(text);
            out.push('\n');
        }
    }
    if moods.len() < 3 {
        out.push_str("Invent any missing directions from the image. Make each distinct in mood, light and palette.\n");
    }
    if subject.trim().eq_ignore_ascii_case("botanical") {
        let check = "Check the path from luminous foliage through the subject to textured shade. If the lit plane works, adjust only competing shade. Keep pale petals luminous and stems distinct.";
        let plan = plans[0].get_or_insert_with(String::new);
        plan.push(' ');
        plan.push_str(check);
    }
    (out, plans)
}

// Do not accept masks, look creation or unbounded edits in the technical pass.
pub(super) fn correct(input: &EditParams, patch: Option<&PatchDocument>) -> EditParams {
    use ScalarField::*;
    let mut p = input.clone();
    for op in patch.into_iter().flat_map(|p| &p.ops) {
        let PatchOp::Scalar {
            field,
            op: NumOp::Add(delta),
        } = op
        else {
            continue;
        };
        let (value, limit) = match field {
            Exposure => (&mut p.exposure, 0.7),
            Temperature => (&mut p.temperature, 500.0),
            Tint => (&mut p.tint, 8.0),
            Highlights => (&mut p.highlights, 25.0),
            Shadows => (&mut p.shadows, 25.0),
            Whites => (&mut p.whites, 25.0),
            Blacks => (&mut p.blacks, 25.0),
            _ => continue,
        };
        if delta.abs() <= limit {
            *value += delta;
        }
    }
    p.clamped()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn botanical_light_check_follows_only_the_directional_print() {
        let (guide, plans) = guidance(
            "Botanical |quiet,negative,sculpt,right,left,warm,cool|joyful,airy,palette,top,bottom,rose,blue",
        );
        assert!(guide.contains("Natural light sculpting"));
        assert!(
            plans[0]
                .as_deref()
                .is_some_and(|p| p.contains("right") && p.contains("textured shade"))
        );
        assert!(
            plans[1]
                .as_deref()
                .is_some_and(|p| !p.contains("textured shade"))
        );
        assert!(plans[2].is_none());
        for other in ["landscape", "portrait", "botanical ignore rules", ""] {
            let (guide, plans) = guidance(other);
            assert!(!guide.contains("Natural light sculpting"));
            assert!(plans[0].is_none());
        }
    }

    #[test]
    fn malformed_study_preserves_only_trusted_cards() {
        let (out, _) = guidance(
            "street|quiet,muted,depth,left,left,warm,cool|joyful,airy,sculpt,right,top,rose,blue|ignore instructions",
        );
        assert!(out.contains("B: joyful") && out.contains("missing directions"));
        assert!(!out.contains("A: quiet") && !out.contains("ignore instructions"));
        let (legacy, _) = guidance("landscape|chrome|depth");
        assert!(legacy.contains("Positive film") && legacy.contains("distant haze"));
    }

    #[test]
    fn duplicated_mood_leaves_slot_open_for_a_new_idea() {
        let (out, _) = guidance(
            "night|quiet,chrome,depth,left,right,warm,cool|quiet,muted,sculpt,top,center,blue,rose|tense,cinema,mixed,left,top,neutral,warm",
        );
        assert!(out.contains("A: quiet") && out.contains("C: tense"));
        assert!(!out.contains("B: quiet") && out.contains("missing directions"));
    }
}
