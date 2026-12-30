//! Evaluate `<s3dx:label>` and `<s3dx:dimension>` captions and measure points.

use indexmap::IndexMap;

use crate::geometry::Mat4x3;
use crate::params::{expand_caption, ParamScope, Value};
use crate::parser::Element;

const EPS: f64 = 1e-9;
const ARC_LEN_MARK: &str = "⌒";

pub fn is_annotation_kind(kind: crate::instruction::PrimitiveKind) -> bool {
    matches!(
        kind,
        crate::instruction::PrimitiveKind::Label | crate::instruction::PrimitiveKind::Dimension
    )
}

/// Collect body text, expand embedded expressions, then validate label / dimension.
/// Returns `false` when the element must be skipped.
pub fn finalize_annotation(
    el: &Element,
    kind: crate::instruction::PrimitiveKind,
    params: &mut IndexMap<String, Value>,
    scope: &ParamScope,
    warnings: &mut Vec<String>,
    local_xf: Mat4x3,
) -> bool {
    fill_annotation_text(el, params, scope, warnings);
    match kind {
        crate::instruction::PrimitiveKind::Label => {
            finalize_label(el, params, warnings, local_xf)
        }
        crate::instruction::PrimitiveKind::Dimension => finalize_dimension(params, warnings),
        _ => true,
    }
}

fn fill_annotation_text(
    el: &Element,
    params: &mut IndexMap<String, Value>,
    scope: &ParamScope,
    warnings: &mut Vec<String>,
) {
    for child in el.child_elements() {
        warnings.push(format!(
            "s3dx:{} ignores <{}> (single-line text only)",
            el.name, child.name
        ));
    }
    let preserve = el
        .attr("xml:space")
        .or_else(|| el.attr("{http://www.w3.org/XML/1998/namespace}space"))
        == Some("preserve");
    let raw = el.text_content();
    let collapsed = if preserve {
        raw
    } else {
        raw.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    let text = match expand_caption(&collapsed, scope) {
        Ok(s) => s,
        Err(w) => {
            warnings.push(format!("s3dx:{} text: {}", el.name, w.message));
            collapsed
        }
    };
    params.insert("text".into(), Value::String(text));

    if let Some(Value::String(tag)) = params.get("tag").cloned() {
        match expand_caption(&tag, scope) {
            Ok(s) => {
                params.insert("tag".into(), Value::String(s));
            }
            Err(w) => warnings.push(format!("s3dx:{} @tag: {}", el.name, w.message)),
        }
    } else if let Some(v) = params.get("tag") {
        params.insert("tag".into(), Value::String(v.expand_for_attr()));
    }
}

fn finalize_label(
    el: &Element,
    params: &mut IndexMap<String, Value>,
    warnings: &mut Vec<String>,
    local_xf: Mat4x3,
) -> bool {
    let body = param_string(params, "text");
    let tag = param_string(params, "tag");
    if body.trim().is_empty() && tag.trim().is_empty() {
        warnings.push("s3dx:label has empty tag and text — skipped".into());
        return false;
    }

    let wrote_from = el.attr("from").map(|s| !s.trim().is_empty()).unwrap_or(false);
    let wrote_via = el.attr("via").map(|s| !s.trim().is_empty()).unwrap_or(false);
    let wrote_term = el
        .attr("terminator")
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);

    if !wrote_from {
        if wrote_via {
            warnings.push("s3dx:label ignores via without from".into());
            params.shift_remove("via");
        }
        if wrote_term {
            warnings.push("s3dx:label ignores terminator without from".into());
            params.shift_remove("terminator");
        }
        params.shift_remove("from");
        return true;
    }

    let Some(from) = point3(params.get("from")) else {
        warnings.push("s3dx:label from is not a point — skipped".into());
        return false;
    };
    // `from` / `via` are parent-space feature points; the plate sits at the transformed origin.
    let anchor = local_xf.transform_point([0.0, 0.0, 0.0]);
    if dist(from, anchor) <= EPS {
        warnings.push("s3dx:label from coincides with the plate anchor — leader omitted".into());
        params.shift_remove("from");
        params.shift_remove("via");
        params.shift_remove("terminator");
        return true;
    }

    let term = param_string(params, "terminator");
    let term = match term.as_str() {
        "" | "arrow" => "arrow",
        "dot" => "dot",
        "none" => "none",
        other => {
            warnings.push(format!(
                "s3dx:label unknown terminator '{other}' — using arrow"
            ));
            "arrow"
        }
    };
    params.insert("terminator".into(), Value::String(term.into()));

    if wrote_via {
        match point3(params.get("via")) {
            Some(via) if dist(via, from) <= EPS || dist(via, anchor) <= EPS => {
                warnings.push("s3dx:label via coincides with from or the plate — ignored".into());
                params.shift_remove("via");
            }
            Some(_) => {}
            None => {
                warnings.push("s3dx:label via is not a point — ignored".into());
                params.shift_remove("via");
            }
        }
    }
    true
}

fn finalize_dimension(params: &mut IndexMap<String, Value>, warnings: &mut Vec<String>) -> bool {
    normalize_text_plane(params, warnings);
    let form_raw = param_string(params, "form");
    let form = if form_raw.is_empty() {
        infer_form(params)
    } else {
        form_raw
    };
    match form.as_str() {
        "linear" => finish_linear(params, warnings, false),
        "diameter" => finish_linear(params, warnings, true),
        "radius" => finish_radius(params, warnings),
        "angle" => finish_angle(params, warnings),
        "arc" => finish_arc(params, warnings),
        other => {
            warnings.push(format!("s3dx:dimension unknown form '{other}' — skipped"));
            false
        }
    }
}

/// `text-plane`: `line` (default) keeps the caption in the dimension-line /
/// arc plane; `local` puts it back on the annotation local XY.
fn normalize_text_plane(params: &mut IndexMap<String, Value>, warnings: &mut Vec<String>) {
    if !params.contains_key("text-plane") {
        return;
    }
    let raw = param_string(params, "text-plane");
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "line" {
        params.shift_remove("text-plane");
        return;
    }
    if trimmed == "local" {
        params.insert("text-plane".into(), Value::String("local".into()));
        return;
    }
    warnings.push(format!(
        "s3dx:dimension unknown text-plane '{trimmed}' — using line"
    ));
    params.shift_remove("text-plane");
}

fn infer_form(params: &IndexMap<String, Value>) -> String {
    let has_center = point3(params.get("center")).is_some();
    let has_from = point3(params.get("from")).is_some();
    let has_to = point3(params.get("to")).is_some();
    if has_center && has_from && has_to {
        "angle".into()
    } else if has_center && has_to && !has_from {
        "radius".into()
    } else {
        "linear".into()
    }
}

fn finish_linear(
    params: &mut IndexMap<String, Value>,
    warnings: &mut Vec<String>,
    diameter: bool,
) -> bool {
    let Some(from) = point3(params.get("from")) else {
        warnings.push("s3dx:dimension linear/diameter requires from — skipped".into());
        return false;
    };
    let Some(to) = point3(params.get("to")) else {
        warnings.push("s3dx:dimension linear/diameter requires to — skipped".into());
        return false;
    };
    let len = dist(from, to);
    if len <= EPS {
        warnings.push("s3dx:dimension from and to coincide — skipped".into());
        return false;
    }
    default_offset(params, warnings);
    if diameter {
        warn_if_not_diameter(params, from, to, warnings);
    }
    let spherical = param_bool(params, "spherical");
    params.insert(
        "form".into(),
        Value::String(if diameter { "diameter" } else { "linear" }.into()),
    );
    if param_string(params, "text").trim().is_empty() {
        let precision = caption_precision(params, warnings, 2);
        let caption = if diameter {
            let prefix = if spherical { "SØ" } else { "Ø" };
            format!("{prefix} {}", fmt_num(len, precision))
        } else {
            fmt_num(len, precision)
        };
        params.insert("text".into(), Value::String(with_unit(caption, params)));
    }
    true
}

fn finish_radius(params: &mut IndexMap<String, Value>, warnings: &mut Vec<String>) -> bool {
    let Some(center) = point3(params.get("center")) else {
        warnings.push("s3dx:dimension radius requires center — skipped".into());
        return false;
    };
    let Some(to) = point3(params.get("to")) else {
        warnings.push("s3dx:dimension radius requires to — skipped".into());
        return false;
    };
    let r = dist(center, to);
    if r <= EPS {
        warnings.push("s3dx:dimension center and to coincide — skipped".into());
        return false;
    }
    default_offset(params, warnings);
    let spherical = param_bool(params, "spherical");
    params.insert("form".into(), Value::String("radius".into()));
    if param_string(params, "text").trim().is_empty() {
        let prefix = if spherical { "SR" } else { "R" };
        let precision = caption_precision(params, warnings, 2);
        params.insert(
            "text".into(),
            Value::String(with_unit(
                format!("{prefix} {}", fmt_num(r, precision)),
                params,
            )),
        );
    }
    true
}

fn finish_angle(params: &mut IndexMap<String, Value>, warnings: &mut Vec<String>) -> bool {
    let Some(center) = point3(params.get("center")) else {
        warnings.push("s3dx:dimension angle requires center — skipped".into());
        return false;
    };
    let Some(from) = point3(params.get("from")) else {
        warnings.push("s3dx:dimension angle requires from — skipped".into());
        return false;
    };
    let Some(to) = point3(params.get("to")) else {
        warnings.push("s3dx:dimension angle requires to — skipped".into());
        return false;
    };
    let u = sub(from, center);
    let v = sub(to, center);
    let lu = len(u);
    let lv = len(v);
    if lu <= EPS || lv <= EPS {
        warnings.push("s3dx:dimension angle side length is zero — skipped".into());
        return false;
    }
    let n = cross(u, v);
    if len(n) <= EPS * lu * lv {
        warnings.push("s3dx:dimension angle points are collinear — skipped".into());
        return false;
    }
    let mut sweep = angle_between(u, v);
    if param_bool(params, "major") {
        sweep = std::f64::consts::TAU - sweep;
    }
    let default_r = lu.min(lv);
    let radius = params
        .get("radius")
        .and_then(|v| v.as_number())
        .filter(|r| *r > EPS)
        .unwrap_or(default_r);
    params.insert("form".into(), Value::String("angle".into()));
    params.insert("radius".into(), Value::Number(radius));
    if param_string(params, "text").trim().is_empty() {
        let precision = caption_precision(params, warnings, 0);
        params.insert(
            "text".into(),
            Value::String(format!("{}°", fmt_num(sweep.to_degrees(), precision))),
        );
    }
    true
}

fn finish_arc(params: &mut IndexMap<String, Value>, warnings: &mut Vec<String>) -> bool {
    let Some(center) = point3(params.get("center")) else {
        warnings.push("s3dx:dimension arc requires center — skipped".into());
        return false;
    };
    let Some(from) = point3(params.get("from")) else {
        warnings.push("s3dx:dimension arc requires from — skipped".into());
        return false;
    };
    let Some(to) = point3(params.get("to")) else {
        warnings.push("s3dx:dimension arc requires to — skipped".into());
        return false;
    };
    let u = sub(from, center);
    let v = sub(to, center);
    let lu = len(u);
    let lv = len(v);
    if lu <= EPS || lv <= EPS || dist(from, to) <= EPS {
        warnings.push("s3dx:dimension arc is degenerate — skipped".into());
        return false;
    }
    if (lu - lv).abs() > 1e-4 * lu.max(lv) {
        warnings.push("s3dx:dimension arc radii disagree — skipped".into());
        return false;
    }
    let n = cross(u, v);
    if len(n) <= EPS * lu * lv {
        warnings.push("s3dx:dimension arc cannot be oriented — skipped".into());
        return false;
    }
    let mut sweep = angle_between(u, v);
    if param_bool(params, "major") {
        sweep = std::f64::consts::TAU - sweep;
    }
    let measured_r = 0.5 * (lu + lv);
    let place = params
        .get("radius")
        .and_then(|v| v.as_number())
        .filter(|r| *r > EPS)
        .unwrap_or(measured_r + measured_r.max(8.0) * 0.25);
    let arc_len = measured_r * sweep;
    params.insert("form".into(), Value::String("arc".into()));
    params.insert("radius".into(), Value::Number(place));
    if param_string(params, "text").trim().is_empty() {
        let precision = caption_precision(params, warnings, 2);
        params.insert(
            "text".into(),
            Value::String(with_unit(
                format!("{ARC_LEN_MARK} {}", fmt_num(arc_len, precision)),
                params,
            )),
        );
    }
    true
}

/// Drop labels / dimensions from a boolean operand tree.
pub fn strip_boolean_annotations(
    inst: crate::instruction::GeometryInstruction,
    warnings: &mut Vec<String>,
) -> Option<crate::instruction::GeometryInstruction> {
    use crate::instruction::GeometryInstruction;
    match inst {
        GeometryInstruction::Primitive { kind, .. } if is_annotation_kind(kind) => {
            warnings.push(format!(
                "s3dx:{} cannot be a boolean operand — skipped",
                kind.as_str()
            ));
            None
        }
        GeometryInstruction::Group {
            node_id,
            id,
            styles,
            children,
            transform,
            inactive,
        } => {
            let children: Vec<_> = children
                .into_iter()
                .filter_map(|c| strip_boolean_annotations(c, warnings))
                .collect();
            if children.is_empty() {
                None
            } else {
                Some(GeometryInstruction::Group {
                    node_id,
                    id,
                    styles,
                    children,
                    transform,
                    inactive,
                })
            }
        }
        GeometryInstruction::BoolOp {
            node_id,
            op,
            styles,
            operands,
            transform,
        } => {
            let operands: Vec<_> = operands
                .into_iter()
                .filter_map(|c| strip_boolean_annotations(c, warnings))
                .collect();
            if operands.is_empty() {
                None
            } else {
                Some(GeometryInstruction::BoolOp {
                    node_id,
                    op,
                    styles,
                    operands,
                    transform,
                })
            }
        }
        other => Some(other),
    }
}

fn param_string(params: &IndexMap<String, Value>, key: &str) -> String {
    params
        .get(key)
        .map(|v| v.expand_for_attr())
        .unwrap_or_default()
}

fn param_bool(params: &IndexMap<String, Value>, key: &str) -> bool {
    params.get(key).and_then(|v| v.as_bool()).unwrap_or(false)
}

fn point3(v: Option<&Value>) -> Option<[f64; 3]> {
    let v = v?;
    match v {
        Value::Vector(xs) if xs.len() >= 3 => Some([xs[0], xs[1], xs[2]]),
        Value::Vector(xs) if xs.len() == 2 => Some([xs[0], xs[1], 0.0]),
        Value::String(s) => {
            let parsed = Value::parse_literal(s);
            point3(Some(&parsed))
        }
        _ => None,
    }
}

fn dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    len(sub(a, b))
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn len(v: [f64; 3]) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn angle_between(u: [f64; 3], v: [f64; 3]) -> f64 {
    let lu = len(u);
    let lv = len(v);
    let c = ((u[0] * v[0] + u[1] * v[1] + u[2] * v[2]) / (lu * lv)).clamp(-1.0, 1.0);
    c.acos()
}

fn default_offset(params: &mut IndexMap<String, Value>, warnings: &mut Vec<String>) {
    if !params.contains_key("offset") {
        params.insert("offset".into(), Value::Vector(vec![0.0, 0.0, 0.0]));
    } else if point3(params.get("offset")).is_none() {
        warnings.push("s3dx:dimension offset is not a vector — using 0 0 0".into());
        params.insert("offset".into(), Value::Vector(vec![0.0, 0.0, 0.0]));
    }
}

fn warn_if_not_diameter(
    params: &IndexMap<String, Value>,
    from: [f64; 3],
    to: [f64; 3],
    warnings: &mut Vec<String>,
) {
    let Some(center) = point3(params.get("center")) else {
        return;
    };
    let mid = [
        0.5 * (from[0] + to[0]),
        0.5 * (from[1] + to[1]),
        0.5 * (from[2] + to[2]),
    ];
    let span = dist(from, to).max(1.0);
    if dist(mid, center) > 1e-3 * span || (dist(from, center) - dist(to, center)).abs() > 1e-3 * span
    {
        warnings.push("s3dx:dimension diameter ends are not opposite about center".into());
    }
}

fn caption_precision(
    params: &IndexMap<String, Value>,
    warnings: &mut Vec<String>,
    default: u32,
) -> u32 {
    let Some(v) = params.get("precision") else {
        return default;
    };
    let n = v.as_number().or_else(|| v.expand_for_attr().parse().ok());
    match n {
        Some(p) if p.is_finite() && p >= 0.0 && p <= 6.0 && (p - p.round()).abs() < 1e-9 => {
            p.round() as u32
        }
        _ => {
            warnings.push("s3dx:dimension precision must be an integer 0–6 — using default".into());
            default
        }
    }
}

fn with_unit(caption: String, params: &IndexMap<String, Value>) -> String {
    let unit = param_string(params, "unit");
    if unit.trim().is_empty() {
        caption
    } else {
        format!("{caption} {}", unit.trim())
    }
}

fn fmt_num(n: f64, precision: u32) -> String {
    let p = precision.min(6);
    if p == 0 {
        return format!("{}", n.round() as i64);
    }
    let factor = 10f64.powi(p as i32);
    let r = (n * factor).round() / factor;
    let s = format!("{r:.prec$}", prec = p as usize);
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}
