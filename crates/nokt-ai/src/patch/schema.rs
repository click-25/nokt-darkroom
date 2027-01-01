//! Single-source JSON schemas generated from the AI grading contract.
//!
//! Protocol adapters only translate these schemas into each API's structured-output envelope;
//! none of them maintain an independent field list.

use serde_json::{Map, Value, json};

const NUM_OP_DOC: &str = "Use exactly one of add (relative delta) or set (absolute value).";
const TONE_CURVE_DOC: &str = "5-zone tone curve adjustments (-100..100). Mutually exclusive with master_curve: omit master_curve or set it to null when using tone_curve.";
const MASTER_CURVE_DOC: &str = "Free-form master tone curve control points in [0,1] with strictly increasing x. Mutually exclusive with tone_curve: omit tone_curve or set it to null when using master_curve.";
const SCALAR_FIELDS: [&str; 11] = [
    "exposure",
    "temperature",
    "tint",
    "contrast",
    "highlights",
    "shadows",
    "whites",
    "blacks",
    "vibrance",
    "saturation",
    "vignette",
];
const TONE_ZONES: [&str; 5] = ["blacks", "shadows", "midtones", "highlights", "whites"];
const HSL_BANDS: [&str; 8] = [
    "red", "orange", "yellow", "green", "aqua", "blue", "purple", "magenta",
];
const HSL_COMPONENTS: [&str; 3] = ["hue", "saturation", "luminance"];
const SPLIT_FIELDS: [&str; 10] = [
    "shadows_hue",
    "shadows_saturation",
    "midtones_hue",
    "midtones_saturation",
    "highlights_hue",
    "highlights_saturation",
    "shadows_luminance",
    "midtones_luminance",
    "highlights_luminance",
    "balance",
];
const MASK_ADJUSTMENTS: [&str; 7] = [
    "exposure",
    "contrast",
    "highlights",
    "shadows",
    "temp_shift",
    "tint_shift",
    "saturation",
];
const MASK_GEOMETRY_ALL: [&str; 12] = [
    "start_x", "start_y", "end_x", "end_y", "center_x", "center_y", "radius_x", "radius_y",
    "rotation", "feather", "luma_min", "luma_max",
];

fn number_schema() -> Value {
    json!({"type": "number"})
}

fn bool_schema() -> Value {
    json!({"type": "boolean"})
}

fn string_schema() -> Value {
    json!({"type": "string"})
}

fn strict_object(props: Vec<(&str, Value)>) -> Value {
    let mut map = Map::new();
    let mut required = Vec::new();
    for (key, value) in props {
        map.insert(key.to_owned(), value);
        required.push(Value::String(key.to_owned()));
    }
    json!({
        "type": "object",
        "properties": Value::Object(map),
        "required": required,
        "additionalProperties": false
    })
}

fn strict_nullable(value: Value) -> Value {
    json!({"anyOf": [value, {"type": "null"}]})
}

fn strict_nullable_with_doc(value: Value, doc: &str) -> Value {
    json!({"anyOf": [value, {"type": "null"}], "description": doc})
}

fn strict_num_op() -> Value {
    json!({
        "anyOf": [
            strict_object(vec![("add", number_schema())]),
            strict_object(vec![("set", number_schema())])
        ],
        "description": NUM_OP_DOC
    })
}

fn strict_bool_set() -> Value {
    strict_object(vec![("set", bool_schema())])
}

fn strict_tone_curve() -> Value {
    strict_object(
        TONE_ZONES
            .iter()
            .map(|key| (*key, strict_nullable(strict_num_op())))
            .collect(),
    )
}

fn strict_master_curve() -> Value {
    strict_object(vec![(
        "set",
        json!({
            "type": "array",
            "minItems": 2,
            "maxItems": 64,
            "items": {
                "type": "array",
                "minItems": 2,
                "maxItems": 2,
                "items": {"type": "number", "minimum": 0, "maximum": 1}
            }
        }),
    )])
}

fn strict_hsl() -> Value {
    strict_object(
        HSL_BANDS
            .iter()
            .map(|band| {
                let object = strict_object(
                    HSL_COMPONENTS
                        .iter()
                        .map(|component| (*component, strict_nullable(strict_num_op())))
                        .collect(),
                );
                (*band, strict_nullable(object))
            })
            .collect(),
    )
}

fn strict_split_toning() -> Value {
    strict_object(
        SPLIT_FIELDS
            .iter()
            .map(|field| (*field, strict_nullable(strict_num_op())))
            .collect(),
    )
}

fn strict_adjustments() -> Value {
    strict_object(
        MASK_ADJUSTMENTS
            .iter()
            .map(|field| (*field, strict_nullable(strict_num_op())))
            .collect(),
    )
}

fn mask_geometry_doc(field: &str) -> &'static str {
    match field {
        "start_x" | "start_y" | "end_x" | "end_y" => {
            "Linear gradient endpoint in [0,1] (allowed -0.5..1.5). Only for kind=linear_gradient; set null for other mask kinds."
        }
        "center_x" | "center_y" | "radius_x" | "radius_y" | "rotation" => {
            "Radial gradient geometry. Only for kind=radial_gradient; set null for other mask kinds."
        }
        "feather" => {
            "Mask feather (0..100). Only for kind=radial_gradient or luminance_range; set null for linear_gradient."
        }
        "luma_min" | "luma_max" => {
            "Luminance threshold (0..100). Only for kind=luminance_range; set null for other mask kinds."
        }
        _ => NUM_OP_DOC,
    }
}

fn strict_mask() -> Value {
    let mut props: Vec<(&str, Value)> = vec![
        (
            "alias",
            json!({"type": "string", "pattern": "^[a-zA-Z0-9_-]{1,32}$"}),
        ),
        (
            "kind",
            json!({"type": "string", "enum": ["linear_gradient", "radial_gradient", "luminance_range"]}),
        ),
        ("inverted", strict_nullable(strict_bool_set())),
        ("opacity", strict_nullable(strict_num_op())),
        ("adjustments", strict_nullable(strict_adjustments())),
    ];
    for field in MASK_GEOMETRY_ALL {
        props.push((
            field,
            strict_nullable_with_doc(strict_num_op(), mask_geometry_doc(field)),
        ));
    }
    strict_object(props)
}

fn strict_patch() -> Value {
    let mut props: Vec<(&str, Value)> = Vec::new();
    for field in SCALAR_FIELDS {
        props.push((field, strict_nullable(strict_num_op())));
    }
    props.push(("monochrome", strict_nullable(strict_bool_set())));
    props.push((
        "tone_curve",
        strict_nullable_with_doc(strict_tone_curve(), TONE_CURVE_DOC),
    ));
    props.push((
        "master_curve",
        strict_nullable_with_doc(strict_master_curve(), MASTER_CURVE_DOC),
    ));
    props.push(("hsl", strict_nullable(strict_hsl())));
    props.push(("split_toning", strict_nullable(strict_split_toning())));
    props.push((
        "masks",
        strict_nullable(json!({
            "type": "array",
            "maxItems": 8,
            "items": strict_mask()
        })),
    ));
    strict_object(props)
}

/// Strict structured-output schema for OpenAI Chat Completions / Responses.
#[must_use]
pub fn openai_strict_schema() -> Value {
    strict_object(vec![
        (
            "version",
            json!({"type": "integer", "enum": [1], "description": "Contract version, always 1."}),
        ),
        ("explanation", json!({"type": "string", "maxLength": 4096})),
        ("patch", strict_nullable(strict_patch())),
    ])
}

fn nullable_loose(value: Value) -> Value {
    let mut object = match value {
        Value::Object(map) => map,
        other => return other,
    };
    object.insert("nullable".into(), Value::Bool(true));
    Value::Object(object)
}

fn nullable_loose_with_doc(value: Value, doc: &str) -> Value {
    let mut object = match nullable_loose(value) {
        Value::Object(map) => map,
        other => return other,
    };
    object.insert("description".into(), Value::String(doc.to_owned()));
    Value::Object(object)
}

fn loose_num_op() -> Value {
    json!({
        "type": "object",
        "description": NUM_OP_DOC,
        "properties": {
            "add": {"type": "number", "nullable": true},
            "set": {"type": "number", "nullable": true}
        }
    })
}

fn loose_props(keys: &[&str], make: impl Fn() -> Value) -> Value {
    let mut map = Map::new();
    for key in keys {
        map.insert((*key).to_owned(), nullable_loose(make()));
    }
    json!({"type": "object", "properties": Value::Object(map)})
}

fn loose_object(props: Vec<(&str, Value)>, required: &[&str]) -> Value {
    let mut map = Map::new();
    let mut required_values = Vec::new();
    for (key, value) in props {
        map.insert(key.to_owned(), value);
    }
    for req in required {
        required_values.push(Value::String((*req).to_owned()));
    }
    json!({
        "type": "object",
        "properties": Value::Object(map),
        "required": required_values
    })
}

fn loose_patch() -> Value {
    let mut props: Vec<(&str, Value)> = Vec::new();
    for field in SCALAR_FIELDS {
        props.push((field, nullable_loose(loose_num_op())));
    }
    props.push((
        "monochrome",
        nullable_loose(json!({
            "type": "object",
            "properties": {"set": {"type": "boolean"}}
        })),
    ));
    props.push((
        "tone_curve",
        nullable_loose_with_doc(loose_props(&TONE_ZONES, loose_num_op), TONE_CURVE_DOC),
    ));
    props.push((
        "master_curve",
        nullable_loose_with_doc(
            json!({
                "type": "object",
                "properties": {
                    "set": {
                        "type": "array",
                        "minItems": 2,
                        "maxItems": 64,
                        "items": {
                            "type": "array",
                            "minItems": 2,
                            "maxItems": 2,
                            "items": {"type": "number"}
                        }
                    }
                },
                "required": ["set"]
            }),
            MASTER_CURVE_DOC,
        ),
    ));
    let mut hsl_props = Map::new();
    for band in HSL_BANDS {
        hsl_props.insert(
            band.to_owned(),
            nullable_loose(loose_props(&HSL_COMPONENTS, loose_num_op)),
        );
    }
    props.push((
        "hsl",
        nullable_loose(json!({"type": "object", "properties": Value::Object(hsl_props)})),
    ));
    props.push((
        "split_toning",
        nullable_loose(loose_props(&SPLIT_FIELDS, loose_num_op)),
    ));
    let mut mask_props: Vec<(&str, Value)> = vec![
        ("alias", string_schema()),
        (
            "kind",
            json!({"type": "string", "enum": ["linear_gradient", "radial_gradient", "luminance_range"]}),
        ),
        (
            "inverted",
            nullable_loose(json!({"type": "object", "properties": {"set": {"type": "boolean"}}})),
        ),
        ("opacity", nullable_loose(loose_num_op())),
        (
            "adjustments",
            nullable_loose(loose_props(&MASK_ADJUSTMENTS, loose_num_op)),
        ),
    ];
    for field in MASK_GEOMETRY_ALL {
        mask_props.push((
            field,
            nullable_loose_with_doc(loose_num_op(), mask_geometry_doc(field)),
        ));
    }
    props.push((
        "masks",
        nullable_loose(json!({
            "type": "array",
            "maxItems": 8,
            "items": loose_object(mask_props, &["alias", "kind"])
        })),
    ));
    loose_object(props, &[])
}

/// Permissive JSON schema (optional fields) for tools and JSON modes.
#[must_use]
pub fn portable_patch_schema() -> Value {
    loose_object(
        vec![
            ("version", json!({"type": "integer", "enum": [1]})),
            ("explanation", json!({"type": "string"})),
            ("patch", nullable_loose(loose_patch())),
        ],
        &["version", "explanation"],
    )
}

/// Gemini OpenAPI-subset schema for `responseSchema`.
#[must_use]
pub fn gemini_schema() -> Value {
    fn upper_type(value: Value) -> Value {
        let Value::Object(mut map) = value else {
            return value;
        };
        if let Some(Value::String(t)) = map.get_mut("type") {
            *t = t.to_ascii_uppercase();
        }
        if let Some(Value::Object(props)) = map.get_mut("properties") {
            for v in props.values_mut() {
                *v = upper_type(v.take());
            }
        }
        if let Some(items) = map.get_mut("items") {
            *items = upper_type(items.take());
        }
        Value::Object(map)
    }
    upper_type(portable_patch_schema())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_strict_objects(value: &Value) {
        if let Value::Object(map) = value {
            if map.get("type").and_then(Value::as_str) == Some("object") {
                assert_eq!(map.get("additionalProperties"), Some(&Value::Bool(false)));
                let props = map
                    .get("properties")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                let required = map
                    .get("required")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                assert_eq!(
                    props.len(),
                    required.len(),
                    "strict objects require all properties"
                );
            }
            for child in map.values() {
                assert_strict_objects(child);
            }
        } else if let Value::Array(items) = value {
            for child in items {
                assert_strict_objects(child);
            }
        }
    }

    #[test]
    fn openai_schema_is_strict_and_covers_every_contract_field() {
        let schema = openai_strict_schema();
        assert_strict_objects(&schema);
        let props = schema["properties"]
            .as_object()
            .and_then(|p| p.get("patch"))
            .and_then(|p| p.get("anyOf"))
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .and_then(|p| p.get("properties"))
            .and_then(Value::as_object);
        assert!(props.is_some());
        if let Some(props) = props {
            for field in SCALAR_FIELDS {
                assert!(props.contains_key(field), "missing {field}");
            }
            for field in [
                "monochrome",
                "tone_curve",
                "master_curve",
                "hsl",
                "split_toning",
                "masks",
            ] {
                assert!(props.contains_key(field), "missing {field}");
            }
            for curve in ["tone_curve", "master_curve"] {
                assert!(
                    props[curve]["description"]
                        .as_str()
                        .is_some_and(|d| d.contains("Mutually exclusive")),
                    "{curve} should document mutual exclusion"
                );
            }
            let mask_props = props["masks"]["anyOf"][0]["items"]["properties"].as_object();
            assert!(mask_props.is_some());
            if let Some(mask_props) = mask_props {
                assert!(
                    mask_props["start_x"]["description"]
                        .as_str()
                        .is_some_and(|d| d.contains("linear_gradient"))
                );
                assert!(
                    mask_props["center_x"]["description"]
                        .as_str()
                        .is_some_and(|d| d.contains("radial_gradient"))
                );
                assert!(
                    mask_props["luma_min"]["description"]
                        .as_str()
                        .is_some_and(|d| d.contains("luminance_range"))
                );
            }
        }
    }

    #[test]
    fn portable_and_gemini_schemas_are_objects_without_strict_requirements() {
        let portable = portable_patch_schema();
        assert_eq!(portable["type"], "object");
        let gemini = gemini_schema();
        assert_eq!(gemini["type"], "OBJECT");
        for curve in ["tone_curve", "master_curve"] {
            assert!(
                portable["properties"]["patch"]["properties"][curve]["description"]
                    .as_str()
                    .is_some_and(|d| d.contains("Mutually exclusive")),
                "portable {curve} should document mutual exclusion"
            );
            assert!(
                gemini["properties"]["patch"]["properties"][curve]["description"]
                    .as_str()
                    .is_some_and(|d| d.contains("Mutually exclusive")),
                "gemini {curve} should document mutual exclusion"
            );
        }
    }
}
