use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use crate::animation::AnimationDesc;
use crate::geometry::transform::Mat4x3;
use crate::params::types::Value;

/// Top-level evaluation output consumed by host renderers / kernels.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EvaluationResult {
    pub instructions: Vec<GeometryInstruction>,
    pub models: Vec<ModelDesc>,
    /// Document-defined materials from `<s3dx:materials>` (built-ins are host-side).
    #[serde(default)]
    pub materials: Vec<MaterialDesc>,
    /// Document-defined textures from `<s3dx:textures>` (procedural + external image).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub textures: Vec<TextureDesc>,
    /// Document-defined fonts from `<s3dx:fonts>` (external OTF/TTF).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fonts: Vec<FontDesc>,
    pub active_model: Option<String>,
    pub warnings: Vec<String>,
    /// SMIL-shaped animation descriptors (draft 0.2 §10). Host clock samples these.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub animations: Vec<AnimationDesc>,
    /// Nested `<s3dx:svg3dx>` evaluation results keyed by fingerprint (`href|model|params`).
    /// Parent instruction tree holds opaque [`GeometryInstruction::Svg3dxRef`] leaves only.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub nested: IndexMap<String, EvaluationResult>,
}

/// Custom material from `<s3dx:material>` (metallic-roughness + physical scalars, draft 0.2 §8).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MaterialDesc {
    pub id: String,
    /// RGBA in sRGB, components typically ∈ [0,1].
    pub color: [f64; 4],
    pub metalness: f64,
    pub roughness: f64,
    #[serde(default = "default_emissive")]
    pub emissive: [f64; 3],
    #[serde(default = "default_one")]
    pub emissive_intensity: f64,
    #[serde(default = "default_ior")]
    pub ior: f64,
    #[serde(default)]
    pub transmission: f64,
    #[serde(default)]
    pub thickness: f64,
    #[serde(default)]
    pub clearcoat: f64,
    #[serde(default)]
    pub clearcoat_roughness: f64,
    #[serde(default = "default_one")]
    pub occlusion: f64,
    #[serde(default = "default_normal_scale")]
    pub normal_scale: [f64; 2],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_map: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metalness_map: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roughness_map: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emissive_map: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normal_map: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occlusion_map: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orm_map: Option<String>,
}

fn default_emissive() -> [f64; 3] {
    [0.0, 0.0, 0.0]
}
fn default_one() -> f64 {
    1.0
}
fn default_ior() -> f64 {
    1.5
}
fn default_normal_scale() -> [f64; 2] {
    [1.0, 1.0]
}

/// Document texture from `<s3dx:texture>` (draft 0.2 §8.6).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TextureDesc {
    pub id: String,
    /// Function name: noise, checker, stripes, gradient, dots, normal-from-height, constant, image.
    pub fn_name: String,
    /// External image href when `fn_name == "image"` (never a data: URI).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
    #[serde(default = "default_resolution")]
    pub resolution: u32,
    #[serde(default = "default_wrap")]
    pub wrap: String,
    #[serde(default = "default_uv2")]
    pub offset: [f64; 2],
    #[serde(default = "default_repeat")]
    pub repeat: [f64; 2],
    #[serde(default)]
    pub rotation: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_space: Option<String>,
    /// Function-specific parameters (scale, octaves, colorA, …) as raw strings.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub params: IndexMap<String, String>,
    /// False when the descriptor is invalid (e.g. image without href / data: URI).
    #[serde(default = "default_true")]
    pub valid: bool,
}

fn default_resolution() -> u32 {
    256
}
fn default_wrap() -> String {
    "repeat".into()
}
fn default_uv2() -> [f64; 2] {
    [0.0, 0.0]
}
fn default_repeat() -> [f64; 2] {
    [1.0, 1.0]
}
fn default_true() -> bool {
    true
}

/// Document font from `<s3dx:font>` (draft 0.2 §8.7).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FontDesc {
    /// Author-facing family name matched by `font-family`.
    pub family: String,
    /// External OTF/TTF href (never a data: URI).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
    /// False when the descriptor is invalid (missing family/href, data:, escape).
    #[serde(default = "default_true")]
    pub valid: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModelDesc {
    pub id: String,
    pub mode: String,
    pub active: bool,
    pub transform: Mat4x3,
    /// Group ids referenced by this model's `<s3dx:use>` children (after transform).
    pub uses: Vec<ModelUse>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModelUse {
    pub group_id: String,
    pub transform: Mat4x3,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum GeometryInstruction {
    Primitive {
        node_id: String,
        /// XML `id` when present (animateTransform / pick targets).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        kind: PrimitiveKind,
        params: IndexMap<String, Value>,
        /// Resolved CSS at this node (`--D`, `fill`, …).
        styles: IndexMap<String, Value>,
        transform: Mat4x3,
    },
    BoolOp {
        node_id: String,
        op: BoolOpKind,
        styles: IndexMap<String, Value>,
        operands: Vec<GeometryInstruction>,
        /// Bool-local × ancestors. Operands stay in the bool's local frame so
        /// the editor gizmo can edit this wrapper without snap-back.
        transform: Mat4x3,
    },
    Instance {
        node_id: String,
        group_id: String,
        styles: IndexMap<String, Value>,
        transform: Mat4x3,
    },
    /// Nested recipe reference (`<s3dx:svg3dx>`). Opaque in the parent tree (no children).
    /// Geometry lives in [`EvaluationResult::nested`] under `nested_key`.
    Svg3dxRef {
        node_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        href: String,
        model: String,
        nested_key: String,
        styles: IndexMap<String, Value>,
        transform: Mat4x3,
    },
    /// A named group expanded in-place (used when emitting defs content).
    /// Also wraps `s3dx:if` / `s3dx:if-not` and `s3dx:loop-*` so each element
    /// keeps one child slot (stable treePath). Skipped branches set `inactive`
    /// when `EvalOptions::retain_inactive` is set.
    Group {
        node_id: String,
        id: Option<String>,
        styles: IndexMap<String, Value>,
        children: Vec<GeometryInstruction>,
        transform: Mat4x3,
        /// Skipped condition branch (`EvalOptions::retain_inactive` only).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        inactive: bool,
    },
}

impl GeometryInstruction {
    pub fn node_id(&self) -> &str {
        match self {
            Self::Primitive { node_id, .. }
            | Self::BoolOp { node_id, .. }
            | Self::Instance { node_id, .. }
            | Self::Svg3dxRef { node_id, .. }
            | Self::Group { node_id, .. } => node_id,
        }
    }

    /// True when this node is a skipped `if` / `if-not` branch.
    pub fn is_inactive(&self) -> bool {
        matches!(self, Self::Group { inactive: true, .. })
    }

    pub fn styles(&self) -> &IndexMap<String, Value> {
        match self {
            Self::Primitive { styles, .. }
            | Self::BoolOp { styles, .. }
            | Self::Instance { styles, .. }
            | Self::Svg3dxRef { styles, .. }
            | Self::Group { styles, .. } => styles,
        }
    }

    pub fn transform(&self) -> Option<&Mat4x3> {
        match self {
            Self::Primitive { transform, .. }
            | Self::BoolOp { transform, .. }
            | Self::Instance { transform, .. }
            | Self::Svg3dxRef { transform, .. }
            | Self::Group { transform, .. } => Some(transform),
        }
    }

    pub fn children(&self) -> &[GeometryInstruction] {
        match self {
            Self::Group { children, .. } | Self::BoolOp { operands: children, .. } => children,
            _ => &[],
        }
    }

    /// Prefix every `node_id` in this subtree (used when instantiating via `<s3dx:use>`).
    pub fn prefix_node_ids(&mut self, prefix: &str) {
        match self {
            Self::Primitive { node_id, .. }
            | Self::Instance { node_id, .. }
            | Self::Svg3dxRef { node_id, .. } => {
                *node_id = format!("{prefix}/{node_id}");
            }
            Self::BoolOp {
                node_id, operands, ..
            } => {
                *node_id = format!("{prefix}/{node_id}");
                for c in operands {
                    c.prefix_node_ids(prefix);
                }
            }
            Self::Group {
                node_id, children, ..
            } => {
                *node_id = format!("{prefix}/{node_id}");
                for c in children {
                    c.prefix_node_ids(prefix);
                }
            }
        }
    }

    /// Depth-first flatten including self.
    pub fn walk<'a>(&'a self) -> Box<dyn Iterator<Item = &'a GeometryInstruction> + 'a> {
        Box::new(std::iter::once(self).chain(self.children().iter().flat_map(|c| c.walk())))
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum PrimitiveKind {
    Box,
    Cylinder,
    Sphere,
    Torus,
    Cone,
    Wedge,
    Pyramid,
    Prism,
    #[serde(rename = "sector-cylinder")]
    SectorCylinder,
    Line,
    Arc,
    Path,
    Extrude,
    Revolve,
    Loft,
    Sweep,
    Pipe,
    Gltf,
    /// Standalone planar face from `<s3dx:section>` under assembly.
    Section,
    /// Positioned 3D text from `<s3dx:text>`.
    Text,
    /// Camera-facing label / leader from `<s3dx:label>`.
    Label,
    /// Dimension annotation from `<s3dx:dimension>`.
    Dimension,
    /// Unknown / future primitive; params preserved as-is.
    Other,
}

impl PrimitiveKind {
    pub fn from_local_name(name: &str) -> Self {
        match name {
            "box" => Self::Box,
            "cylinder" => Self::Cylinder,
            "sphere" => Self::Sphere,
            "torus" => Self::Torus,
            "cone" => Self::Cone,
            "wedge" => Self::Wedge,
            "pyramid" => Self::Pyramid,
            "prism" => Self::Prism,
            // Spec name is sector-cylinder; cutcylinder kept as a read alias.
            "sector-cylinder" | "cutcylinder" => Self::SectorCylinder,
            "point" => Self::Other,
            "line" => Self::Line,
            "arc" => Self::Arc,
            "path" => Self::Path,
            // Spec: polylinestretch is a compatibility alias for extrude.
            "extrude" | "polylinestretch" => Self::Extrude,
            "revolve" => Self::Revolve,
            "loft" => Self::Loft,
            "sweep" => Self::Sweep,
            "pipe" => Self::Pipe,
            "gltf" => Self::Gltf,
            "section" => Self::Section,
            "text" => Self::Text,
            "label" => Self::Label,
            "dimension" => Self::Dimension,
            _ => Self::Other,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Box => "box",
            Self::Cylinder => "cylinder",
            Self::Sphere => "sphere",
            Self::Torus => "torus",
            Self::Cone => "cone",
            Self::Wedge => "wedge",
            Self::Pyramid => "pyramid",
            Self::Prism => "prism",
            Self::SectorCylinder => "sector-cylinder",
            Self::Line => "line",
            Self::Arc => "arc",
            Self::Path => "path",
            Self::Extrude => "extrude",
            Self::Revolve => "revolve",
            Self::Loft => "loft",
            Self::Sweep => "sweep",
            Self::Pipe => "pipe",
            Self::Gltf => "gltf",
            Self::Section => "section",
            Self::Text => "text",
            Self::Label => "label",
            Self::Dimension => "dimension",
            Self::Other => "other",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum BoolOpKind {
    Union,
    Subtract,
    Intersect,
}

impl BoolOpKind {
    pub fn from_local_name(name: &str) -> Option<Self> {
        match name {
            "bool-union" => Some(Self::Union),
            "bool-subtract" => Some(Self::Subtract),
            "bool-intersect" => Some(Self::Intersect),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Union => "bool-union",
            Self::Subtract => "bool-subtract",
            Self::Intersect => "bool-intersect",
        }
    }
}
