use indexmap::IndexMap;

use crate::instruction::PrimitiveKind;
use crate::parser::dom::{S3DX_NS_0_1, S3DX_NS_0_2};
use crate::params::types::Value;

/// Known attribute names for each primitive (spec §3.2 — lowerCamelCase, case-sensitive).
pub fn known_attrs_for_draft(draft_ns: &str, kind: PrimitiveKind) -> &'static [&'static str] {
    if draft_ns == S3DX_NS_0_1 {
        known_attrs_0_1(kind)
    } else {
        known_attrs_0_2(kind)
    }
}

/// Default known attrs for the current draft (0.2).
pub fn known_attrs(kind: PrimitiveKind) -> &'static [&'static str] {
    known_attrs_for_draft(S3DX_NS_0_2, kind)
}

fn known_attrs_0_2(kind: PrimitiveKind) -> &'static [&'static str] {
    match kind {
        PrimitiveKind::Box => &["length", "width", "height"],
        PrimitiveKind::Cylinder => &["diameter", "height"],
        PrimitiveKind::Sphere => &["radius"],
        PrimitiveKind::Torus => &["diameter1", "diameter2", "angle"],
        PrimitiveKind::Cone => &["bottomDiameter", "topDiameter", "height"],
        PrimitiveKind::Wedge => &["length", "width", "height", "topLength"],
        PrimitiveKind::Pyramid => &["length", "width", "height", "topLength", "topWidth"],
        PrimitiveKind::Prism => &["sides", "radius", "height"],
        PrimitiveKind::SectorCylinder => &["diameter", "height", "angle"],
        PrimitiveKind::Line => &["form", "length", "from", "to"],
        PrimitiveKind::Arc => &[
            "form",
            "radius",
            "startAngle",
            "angle",
            "center",
            "from",
            "mid",
            "to",
            "major",
        ],
        PrimitiveKind::Path => &["form", "points", "segments"],
        PrimitiveKind::Extrude => &["dir", "length", "section"],
        PrimitiveKind::Revolve => &["angle", "solid", "section"],
        PrimitiveKind::Loft => &["solid", "blend", "sections", "path"],
        PrimitiveKind::Sweep => &[
            "refDir",
            "solid",
            "outerCorner",
            "innerCorner",
            "outerCornerRadius",
            "innerCornerRadius",
            "miterLimit",
            "section",
            "path",
        ],
        PrimitiveKind::Pipe => &[
            "form",
            "radius",
            "innerRadius",
            "outerCorner",
            "innerCorner",
            "outerCornerRadius",
            "innerCornerRadius",
            "miterLimit",
            "path",
        ],
        PrimitiveKind::Gltf => &["href", "clip"],
        PrimitiveKind::Section => &["shapes"],
        PrimitiveKind::Text => &[
            "x",
            "y",
            "font-size",
            "font-family",
            "text-anchor",
            "dominant-baseline",
            "text",
        ],
        PrimitiveKind::Label => &["tag", "from", "via", "terminator", "text"],
        PrimitiveKind::Dimension => &[
            "tag",
            "form",
            "from",
            "to",
            "center",
            "offset",
            "radius",
            "major",
            "spherical",
            "precision",
            "unit",
            "text-plane",
            "text",
        ],
        PrimitiveKind::Other => &[],
    }
}

/// Draft 0.1 geometry attribute names (positioning-point era).
fn known_attrs_0_1(kind: PrimitiveKind) -> &'static [&'static str] {
    match kind {
        PrimitiveKind::Box => &["length", "width", "height", "lengthVec", "widthVec"],
        PrimitiveKind::Cylinder => &["diameter", "bottomCenterPt", "topCenterPt"],
        PrimitiveKind::Sphere => &["radius", "center"],
        PrimitiveKind::Torus => &[
            "diameter1",
            "diameter2",
            "angle",
            "torusCenterPt",
            "normal",
        ],
        PrimitiveKind::Cone => &[
            "bottomDiameter",
            "topDiameter",
            "bottomCenterPt",
            "topCenterPt",
        ],
        PrimitiveKind::Wedge => &[
            "length",
            "width",
            "height",
            "lengthVec",
            "widthVec",
            "topLength",
        ],
        PrimitiveKind::Pyramid => &[
            "length",
            "width",
            "height",
            "lengthVec",
            "widthVec",
            "topLength",
            "topWidth",
        ],
        PrimitiveKind::Prism => &["points", "height", "normal"],
        PrimitiveKind::SectorCylinder => &["diameter", "bottomCenterPt", "topCenterPt", "angle"],
        PrimitiveKind::Line => &["from", "to"],
        PrimitiveKind::Arc => &[
            "form",
            "center",
            "normal",
            "radius",
            "xDir",
            "startAngle",
            "angle",
            "from",
            "to",
        ],
        PrimitiveKind::Path => &["form", "points", "segments"],
        PrimitiveKind::Extrude => &["origin", "xDir", "normal", "dir", "length", "section"],
        PrimitiveKind::Revolve => &["angle", "solid", "section"],
        PrimitiveKind::Loft => &["solid", "blend", "sections"],
        PrimitiveKind::Sweep => &[
            "orient",
            "refDir",
            "solid",
            "outerCorner",
            "innerCorner",
            "outerCornerRadius",
            "innerCornerRadius",
            "miterLimit",
            "section",
            "path",
        ],
        PrimitiveKind::Pipe => &[
            "form",
            "radius",
            "innerRadius",
            "outerCorner",
            "innerCorner",
            "outerCornerRadius",
            "innerCornerRadius",
            "miterLimit",
            "path",
        ],
        PrimitiveKind::Gltf => &["href"],
        PrimitiveKind::Section => &["shapes"],
        PrimitiveKind::Text => &[],
        PrimitiveKind::Label => &[],
        PrimitiveKind::Dimension => &[],
        PrimitiveKind::Other => &[],
    }
}

/// Attributes that are never geometry params (SVG / host / 3D transform / appearance).
/// Note: `fill-rule` is intentionally not meta so SVG path shapes keep it for holes.
pub fn is_meta_attr(name: &str) -> bool {
    matches!(
        name,
        "transform"
            | "s3dx:transform"
            | "id"
            | "class"
            | "style"
            | "href"
            | "fill"
            | "material"
            | "opacity"
    ) || name.starts_with("s3dx:")
        || (name.starts_with('{') && name.contains('}'))
}

pub fn filter_params(
    draft_ns: &str,
    kind: PrimitiveKind,
    attrs: IndexMap<String, Value>,
    warnings: &mut Vec<String>,
) -> IndexMap<String, Value> {
    if kind == PrimitiveKind::Other {
        return attrs;
    }
    let known = known_attrs_for_draft(draft_ns, kind);
    let mut out = IndexMap::new();
    for (k, v) in attrs {
        let listed = known.iter().any(|n| *n == k);
        // Meta attrs are skipped unless this kind lists them (e.g. gltf/@href).
        if is_meta_attr(&k) && !listed {
            continue;
        }
        if !(listed || k == "kind_name") {
            // Keep unknown attrs so newer documents still work with older
            // known_attrs lists (viewer may understand them); only warn.
            warnings.push(format!(
                "unknown attribute '{k}' on s3dx:{} — kept",
                kind.as_str()
            ));
        }
        out.insert(k, v);
    }
    out
}