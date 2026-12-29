mod annotation;
mod condition;
mod loop_eval;
mod nested;
mod path;

pub use nested::{NestCtx, parse_params_attr};
pub use path::PathCtx;

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::ops::ControlFlow;

use crate::error::{Error, Result};
use crate::geometry::primitives::{filter_params, is_meta_attr, known_attrs_for_draft};
use crate::parser::dom::S3DX_NS_0_2;
use crate::geometry::Mat4x3;
use crate::instruction::{
    BoolOpKind, EvaluationResult, GeometryInstruction, MaterialDesc, ModelDesc, ModelUse,
    FontDesc, TextureDesc,
    PrimitiveKind,
};
use crate::params::{resolve_attr, ParamScope, Value};
use annotation::{finalize_annotation, is_annotation_kind, strip_boolean_annotations};
use crate::parser::{Document, Element, Namespace, Node as DomNode};

pub struct EvalOptions {
    pub external: HashMap<String, Value>,
    /// Group-scoped custom-property overrides (`group_id` → bare name → value).
    /// Applied as inline style when evaluating the matching element `id`.
    pub scoped: HashMap<String, HashMap<String, Value>>,
    /// Override active model by id (external `model=...`).
    pub model: Option<String>,
    /// Keep skipped `if` / `if-not` groups marked `inactive` (default false).
    /// Live evaluation omits them; hosts that preview false branches opt in.
    pub retain_inactive: bool,
    /// Extra named defs `<g>` ids to evaluate/emit beyond the active model's
    /// reachable set (on-demand preview). Empty by default.
    pub extra_defs: Vec<String>,
    /// Root-relative path → nested recipe XML for `<s3dx:svg3dx>` (session asset map).
    pub nested_documents: HashMap<String, String>,
    /// Host animation samples for nested recipes (`url` → bare name → value).
    /// Instance `params` still win over these keys (§3.2.7).
    pub nested_external: HashMap<String, HashMap<String, Value>>,
    /// Group-scoped animation samples per nested recipe URL.
    pub nested_scoped: HashMap<String, HashMap<String, HashMap<String, Value>>>,
}

impl Default for EvalOptions {
    fn default() -> Self {
        Self {
            external: HashMap::new(),
            scoped: HashMap::new(),
            model: None,
            retain_inactive: false,
            extra_defs: Vec::new(),
            nested_documents: HashMap::new(),
            nested_external: HashMap::new(),
            nested_scoped: HashMap::new(),
        }
    }
}

/// Host-visible evaluation phase for progressive loading UI.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EvalPhase {
    Evaluating,
    Done,
}

/// One top-level instruction batch from progressive evaluation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EvalBatch {
    pub instructions: Vec<GeometryInstruction>,
    pub group_id: Option<String>,
    pub index: usize,
    pub total_hint: Option<usize>,
    pub phase: EvalPhase,
}

/// Evaluate the full document synchronously (same as draining progressive).
pub fn evaluate_document(doc: &Document, opts: EvalOptions) -> Result<EvaluationResult> {
    evaluate_document_progressive(doc, opts, |_| ControlFlow::Continue(()))
}

/// Evaluate top-level emit units one batch at a time via callback.
///
/// Prefer [`ProgressiveEvalState`] when the host must yield to the event loop
/// between batches (browser). Returning [`ControlFlow::Break`] stops further
/// emit; materials/animations are still finalized on the partial result.
pub fn evaluate_document_progressive(
    doc: &Document,
    opts: EvalOptions,
    mut on_batch: impl FnMut(EvalBatch) -> ControlFlow<()>,
) -> Result<EvaluationResult> {
    // Nest context is owned by ProgressiveEvalState (enter in begin, exit in
    // finalize/Drop) so session progressive opens also see `<s3dx:svg3dx>`.
    let mut state = ProgressiveEvalState::begin(doc, opts)?;
    loop {
        match state.next_batch(doc)? {
            None => break,
            Some(batch) => {
                let done = batch.phase == EvalPhase::Done;
                if matches!(on_batch(batch), ControlFlow::Break(())) || done {
                    if !done {
                        // Host cancelled mid-stream — finalize partial result.
                        let _ = state.finalize(doc)?;
                    }
                    break;
                }
            }
        }
    }
    state
        .take_result()
        .ok_or_else(|| Error::Internal("progressive eval produced no result".into()))
}

#[derive(Debug, Clone, Copy)]
enum EmitUnit {
    NamedDefs { id_index: usize },
    RootG { child_index: usize },
}

/// Steppable evaluation for progressive hosts (parse once, `next_batch` per frame).
pub struct ProgressiveEvalState {
    retain_inactive: bool,
    /// True when this state created the thread-local [`NestCtx`] (must exit on finish/drop).
    owns_nest: bool,
    /// Set after nest context is exited so Drop is idempotent.
    nest_exited: bool,
    scope: ParamScope,
    models: Vec<ModelDesc>,
    warnings: Vec<String>,
    materials: Vec<MaterialDesc>,
    textures: Vec<TextureDesc>,
    fonts: Vec<FontDesc>,
    animations: Vec<crate::animation::AnimationDesc>,
    group_cache: HashMap<String, Vec<GeometryInstruction>>,
    visiting: HashSet<String>,
    emit_ids: Vec<String>,
    extras_set: HashSet<String>,
    reachable: HashSet<String>,
    extra: HashSet<String>,
    units: Vec<EmitUnit>,
    unit_cursor: usize,
    batch_index: usize,
    instructions: Vec<GeometryInstruction>,
    root_scope_open: bool,
    root_path: PathCtx,
    finished: bool,
    result: Option<EvaluationResult>,
}

impl Drop for ProgressiveEvalState {
    fn drop(&mut self) {
        self.exit_nest_if_owned();
    }
}

impl ProgressiveEvalState {
    fn exit_nest_if_owned(&mut self) {
        if self.owns_nest && !self.nest_exited {
            nested::exit_nest_ctx();
            self.nest_exited = true;
        }
    }

    pub fn begin(doc: &Document, opts: EvalOptions) -> Result<Self> {
        if !doc.svg3d {
            return Err(Error::Svg3dDisabled);
        }

        // Root progressive sessions own NestCtx; nested evaluate_document reuses it.
        let owns_nest = nested::nest_ctx().is_none();
        if owns_nest {
            use std::cell::RefCell;
            use std::rc::Rc;
            let mut nest = nested::NestCtx::with_documents(opts.nested_documents.clone());
            nest.nested_external = opts.nested_external.clone();
            nest.nested_scoped = opts.nested_scoped.clone();
            nested::enter_nest_ctx(Rc::new(RefCell::new(nest)));
        }

        let mut warnings = Vec::new();
        let mut scope = ParamScope::new();
        let (external, rejected) = crate::params::filter_external_params(doc, opts.external);
        for key in rejected {
            warnings.push(format!(
                "external param '{key}' ignored: only direct :root literals may be passed externally"
            ));
        }
        scope.set_external(external);
        scope.set_scoped(opts.scoped);

        let mut class_map = HashMap::new();
        for (class, props) in &doc.class_rules {
            let mut parsed = IndexMap::new();
            for (k, v) in props {
                parsed.insert(k.clone(), Value::parse_literal(v));
            }
            class_map.insert(class.clone(), parsed);
        }
        scope.set_class_rules(class_map);

        let models = collect_models(doc, &mut scope, &mut warnings, opts.model.as_deref());
        let reachable = reachable_group_ids(models.iter().filter(|m| m.active));
        let extra: HashSet<String> = opts.extra_defs.iter().cloned().collect();

        push_root_scope(&mut scope, &doc.root);

        let mut emit_ids: Vec<String> = Vec::new();
        let mut emit_seen = HashSet::new();
        for model in models.iter().filter(|m| m.active) {
            for u in &model.uses {
                if emit_seen.insert(u.group_id.clone()) {
                    emit_ids.push(u.group_id.clone());
                }
            }
        }
        let mut extras: Vec<String> = extra
            .iter()
            .filter(|id| !emit_seen.contains(*id))
            .cloned()
            .collect();
        extras.sort();
        let extras_set: HashSet<String> = extras.iter().cloned().collect();
        for id in &extras {
            emit_seen.insert(id.clone());
            emit_ids.push(id.clone());
        }

        let mut units: Vec<EmitUnit> = (0..emit_ids.len())
            .map(|id_index| EmitUnit::NamedDefs { id_index })
            .collect();
        if models.is_empty() {
            for (child_index, node) in doc.root.children.iter().enumerate() {
                if let DomNode::Element(el) = node {
                    if el.is_svg("g") {
                        units.push(EmitUnit::RootG { child_index });
                    }
                }
            }
        }

        // Materials / textures / animations are DOM walks — available before geometry batches.
        let textures = collect_textures(doc, &mut warnings);
        let fonts = collect_fonts(doc, &mut warnings);
        let materials = collect_materials(doc, &textures, &mut warnings);
        let animations = crate::animation::collect_animations(doc, &mut warnings);

        Ok(Self {
            retain_inactive: opts.retain_inactive,
            owns_nest,
            nest_exited: false,
            scope,
            models,
            warnings,
            materials,
            textures,
            fonts,
            animations,
            group_cache: HashMap::new(),
            visiting: HashSet::new(),
            emit_ids,
            extras_set,
            reachable,
            extra,
            units,
            unit_cursor: 0,
            batch_index: 0,
            instructions: Vec::new(),
            root_scope_open: true,
            root_path: PathCtx::root(),
            finished: false,
            result: None,
        })
    }

    pub fn total_hint(&self) -> usize {
        self.units.len()
    }

    pub fn models(&self) -> &[ModelDesc] {
        &self.models
    }

    pub fn materials(&self) -> &[MaterialDesc] {
        &self.materials
    }

    pub fn textures(&self) -> &[TextureDesc] {
        &self.textures
    }

    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    pub fn is_finished(&self) -> bool {
        self.finished
    }

    pub fn take_result(&mut self) -> Option<EvaluationResult> {
        self.result.take()
    }

    pub fn result(&self) -> Option<&EvaluationResult> {
        self.result.as_ref()
    }

    /// Evaluate and return the next batch. Returns `None` only after a prior
    /// `Done` batch was already returned (or after [`Self::finalize`]).
    pub fn next_batch(&mut self, doc: &Document) -> Result<Option<EvalBatch>> {
        if self.finished {
            return Ok(None);
        }
        let total_hint = Some(self.units.len());

        while self.unit_cursor < self.units.len() {
            let unit = self.units[self.unit_cursor];
            self.unit_cursor += 1;
            let Some(batch) = self.emit_unit(doc, unit, total_hint)? else {
                continue;
            };
            return Ok(Some(batch));
        }

        self.finalize(doc)?;
        Ok(Some(EvalBatch {
            instructions: Vec::new(),
            group_id: None,
            index: self.batch_index,
            total_hint,
            phase: EvalPhase::Done,
        }))
    }

    fn emit_unit(
        &mut self,
        doc: &Document,
        unit: EmitUnit,
        total_hint: Option<usize>,
    ) -> Result<Option<EvalBatch>> {
        let (group_id, mut one) = match unit {
            EmitUnit::NamedDefs { id_index } => {
                let id = self.emit_ids[id_index].clone();
                let Some(inst) = ensure_named_group_instruction(
                    &id,
                    doc,
                    &mut self.scope,
                    &mut self.warnings,
                    &mut self.group_cache,
                    &mut self.visiting,
                    &self.reachable,
                    &self.extra,
                ) else {
                    if self.extras_set.contains(&id) {
                        self.warnings
                            .push(format!("extra defs group '{id}' not found"));
                    } else {
                        self.warnings
                            .push(format!("model references missing group '{id}'"));
                    }
                    return Ok(None);
                };
                (Some(id), inst)
            }
            EmitUnit::RootG { child_index } => {
                let DomNode::Element(el) = &doc.root.children[child_index] else {
                    return Ok(None);
                };
                let (node_id, mut path) = if let Some(id) = el.id() {
                    (id.to_string(), PathCtx::named(id))
                } else {
                    let id = self.root_path.next("g");
                    (id.clone(), PathCtx::named(&id))
                };
                let geom = eval_group(
                    el,
                    doc,
                    &mut self.scope,
                    Mat4x3::identity(),
                    Mat4x3::identity(),
                    &mut path,
                    &mut self.warnings,
                    &mut self.group_cache,
                    &mut self.visiting,
                );
                let (styles, local_xf) = {
                    push_element_scope(&mut self.scope, el);
                    let s = self.scope.resolved_styles();
                    let xf = parse_transform_attr(el, &self.scope, &mut self.warnings);
                    self.scope.pop_node();
                    (s, xf)
                };
                let group_id = el.id().map(|s| s.to_string());
                (
                    group_id.clone(),
                    GeometryInstruction::Group {
                        node_id,
                        id: group_id,
                        styles,
                        children: geom,
                        transform: local_xf,
                        inactive: false,
                    },
                )
            }
        };

        if !self.retain_inactive {
            strip_inactive_groups(&mut one);
        }
        self.instructions.push(one.clone());
        let batch = EvalBatch {
            instructions: vec![one],
            group_id,
            index: self.batch_index,
            total_hint,
            phase: EvalPhase::Evaluating,
        };
        self.batch_index += 1;
        Ok(Some(batch))
    }

    /// Force completion (materials/animations) even if units remain.
    pub fn finalize(&mut self, doc: &Document) -> Result<EvaluationResult> {
        if let Some(result) = &self.result {
            return Ok(result.clone());
        }
        if self.root_scope_open {
            self.scope.pop_node();
            self.root_scope_open = false;
        }
        let _ = doc;
        let active_model = self
            .models
            .iter()
            .find(|m| m.active)
            .map(|m| m.id.clone())
            .or_else(|| self.models.first().map(|m| m.id.clone()));
        let nested_map = nested::nest_ctx()
            .map(|ctx| {
                let mut c = ctx.borrow_mut();
                if c.depth == 0 {
                    std::mem::take(&mut c.nested_results)
                } else {
                    IndexMap::new()
                }
            })
            .unwrap_or_default();
        let result = EvaluationResult {
            instructions: self.instructions.clone(),
            models: self.models.clone(),
            materials: self.materials.clone(),
            textures: self.textures.clone(),
            fonts: self.fonts.clone(),
            active_model,
            warnings: self.warnings.clone(),
            animations: self.animations.clone(),
            nested: nested_map,
        };
        self.finished = true;
        self.result = Some(result.clone());
        // Release NestCtx after nested results are harvested (Drop is idempotent).
        self.exit_nest_if_owned();
        Ok(result)
    }
}

/// Eval (or reuse cache for) a named defs `<g>`, under `<defs>` parent scope.
fn ensure_named_group_instruction(
    id: &str,
    doc: &Document,
    scope: &mut ParamScope,
    warnings: &mut Vec<String>,
    group_cache: &mut HashMap<String, Vec<GeometryInstruction>>,
    visiting: &mut HashSet<String>,
    reachable: &HashSet<String>,
    extra: &HashSet<String>,
) -> Option<GeometryInstruction> {
    if let Some(geom) = group_cache.get(id) {
        let styles = group_styles(doc, id, scope);
        let local_xf = named_group_local_xf(doc, id, scope, warnings);
        return Some(GeometryInstruction::Group {
            node_id: id.to_string(),
            id: Some(id.to_string()),
            styles,
            children: geom.clone(),
            transform: local_xf,
            inactive: false,
        });
    }

    for el in doc.root.child_elements() {
        if !el.is_svg("defs") {
            continue;
        }
        push_element_scope(scope, el);
        for child in el.child_elements() {
            if !child.is_svg("g") {
                continue;
            }
            let Some(child_id) = child.id() else {
                continue;
            };
            if child_id != id {
                continue;
            }
            if !(reachable.is_empty() || reachable.contains(child_id) || extra.contains(child_id)) {
                scope.pop_node();
                return None;
            }
            let mut path = PathCtx::named(child_id);
            let geom = eval_group(
                child,
                doc,
                scope,
                Mat4x3::identity(),
                Mat4x3::identity(),
                &mut path,
                warnings,
                group_cache,
                visiting,
            );
            group_cache.insert(child_id.to_string(), geom.clone());
            let styles = {
                push_element_scope(scope, child);
                let s = scope.resolved_styles();
                scope.pop_node();
                s
            };
            let local_xf = named_group_local_xf(doc, child_id, scope, warnings);
            scope.pop_node();
            return Some(GeometryInstruction::Group {
                node_id: child_id.to_string(),
                id: Some(child_id.to_string()),
                styles,
                children: geom,
                transform: local_xf,
                inactive: false,
            });
        }
        scope.pop_node();
    }

    let el = doc.find_by_id(id)?;
    let mut path = PathCtx::named(id);
    let geom = eval_group(
        el,
        doc,
        scope,
        Mat4x3::identity(),
        Mat4x3::identity(),
        &mut path,
        warnings,
        group_cache,
        visiting,
    );
    group_cache.insert(id.to_string(), geom.clone());
    let styles = {
        push_element_scope(scope, el);
        let s = scope.resolved_styles();
        scope.pop_node();
        s
    };
    let local_xf = named_group_local_xf(doc, id, scope, warnings);
    Some(GeometryInstruction::Group {
        node_id: id.to_string(),
        id: Some(id.to_string()),
        styles,
        children: geom,
        transform: local_xf,
        inactive: false,
    })
}

/// Drop skipped condition wrappers from a live evaluation tree.
fn strip_inactive_groups(inst: &mut GeometryInstruction) {
    match inst {
        GeometryInstruction::Group { children, .. } => {
            children.retain(|c| !c.is_inactive());
            for child in children.iter_mut() {
                strip_inactive_groups(child);
            }
        }
        GeometryInstruction::BoolOp { operands, .. } => {
            for child in operands.iter_mut() {
                strip_inactive_groups(child);
            }
        }
        GeometryInstruction::Primitive { .. }
        | GeometryInstruction::Instance { .. }
        | GeometryInstruction::Svg3dxRef { .. } => {}
    }
}

fn collect_materials(
    doc: &Document,
    textures: &[TextureDesc],
    warnings: &mut Vec<String>,
) -> Vec<MaterialDesc> {
    let texture_ids: HashSet<&str> = textures.iter().map(|t| t.id.as_str()).collect();
    let mut by_id: IndexMap<String, MaterialDesc> = IndexMap::new();
    for el in doc.root.child_elements() {
        if !el.is_s3dx("materials") {
            continue;
        }
        for child in el.child_elements() {
            if !child.is_s3dx("material") {
                warnings.push(format!(
                    "s3dx:materials ignores unexpected child <{}>",
                    child.name
                ));
                continue;
            }
            let Some(id) = child.id().map(|s| s.to_string()) else {
                warnings.push("s3dx:material missing id — skipped".into());
                continue;
            };
            if by_id.contains_key(&id) {
                warnings.push(format!(
                    "duplicate s3dx:material id '{id}' — later definition wins"
                ));
            }
            let color = parse_material_color(child.attr("color"));
            let metalness = parse_material_scalar(child.attr("metalness"), 0.0);
            let roughness = parse_material_scalar(child.attr("roughness"), 0.5);
            let emissive = parse_material_rgb(child.attr("emissive"), [0.0, 0.0, 0.0]);
            let emissive_intensity =
                parse_material_scalar(child.attr("emissiveIntensity"), 1.0);
            let ior = parse_material_scalar(child.attr("ior"), 1.5);
            let transmission = parse_material_scalar(child.attr("transmission"), 0.0);
            let thickness = parse_material_scalar(child.attr("thickness"), 0.0);
            let clearcoat = parse_material_scalar(child.attr("clearcoat"), 0.0);
            let clearcoat_roughness =
                parse_material_scalar(child.attr("clearcoatRoughness"), 0.0);
            let occlusion = parse_material_scalar(child.attr("occlusion"), 1.0);
            let normal_scale = parse_normal_scale(child.attr("normalScale"));
            by_id.insert(
                id.clone(),
                MaterialDesc {
                    id,
                    color,
                    metalness,
                    roughness,
                    emissive,
                    emissive_intensity,
                    ior,
                    transmission,
                    thickness,
                    clearcoat,
                    clearcoat_roughness,
                    occlusion,
                    normal_scale,
                    color_map: parse_map_ref(
                        child.attr("colorMap"),
                        "colorMap",
                        &texture_ids,
                        warnings,
                    ),
                    metalness_map: parse_map_ref(
                        child.attr("metalnessMap"),
                        "metalnessMap",
                        &texture_ids,
                        warnings,
                    ),
                    roughness_map: parse_map_ref(
                        child.attr("roughnessMap"),
                        "roughnessMap",
                        &texture_ids,
                        warnings,
                    ),
                    emissive_map: parse_map_ref(
                        child.attr("emissiveMap"),
                        "emissiveMap",
                        &texture_ids,
                        warnings,
                    ),
                    normal_map: parse_map_ref(
                        child.attr("normalMap"),
                        "normalMap",
                        &texture_ids,
                        warnings,
                    ),
                    occlusion_map: parse_map_ref(
                        child.attr("occlusionMap"),
                        "occlusionMap",
                        &texture_ids,
                        warnings,
                    ),
                    orm_map: parse_map_ref(
                        child.attr("ormMap"),
                        "ormMap",
                        &texture_ids,
                        warnings,
                    ),
                },
            );
        }
    }
    by_id.into_values().collect()
}

const TEXTURE_FNS: &[&str] = &[
    "noise",
    "checker",
    "stripes",
    "gradient",
    "dots",
    "normal-from-height",
    "constant",
    "image",
];

const TEXTURE_PARAM_KEYS: &[&str] = &[
    "scale",
    "octaves",
    "persistence",
    "lacunarity",
    "seed",
    "contrast",
    "colorA",
    "colorB",
    "axis",
    "duty",
    "ease",
    "radius",
    "source",
    "strength",
    "color",
];

fn collect_textures(doc: &Document, warnings: &mut Vec<String>) -> Vec<TextureDesc> {
    let mut by_id: IndexMap<String, TextureDesc> = IndexMap::new();
    for el in doc.root.child_elements() {
        if !el.is_s3dx("textures") {
            continue;
        }
        for child in el.child_elements() {
            if !child.is_s3dx("texture") {
                warnings.push(format!(
                    "s3dx:textures ignores unexpected child <{}>",
                    child.name
                ));
                continue;
            }
            let Some(id) = child.id().map(|s| s.to_string()) else {
                warnings.push("s3dx:texture missing id — skipped".into());
                continue;
            };
            if by_id.contains_key(&id) {
                warnings.push(format!(
                    "duplicate s3dx:texture id '{id}' — later definition wins"
                ));
            }
            let fn_raw = child.attr("fn").unwrap_or("").trim().to_ascii_lowercase();
            let fn_name = if TEXTURE_FNS.contains(&fn_raw.as_str()) {
                fn_raw
            } else {
                warnings.push(format!(
                    "s3dx:texture id '{id}' has unknown fn '{}' — host should fall back to white",
                    child.attr("fn").unwrap_or("")
                ));
                fn_raw
            };
            let mut valid = true;
            let mut href = child.attr("href").map(|s| s.trim().to_string());
            if fn_name == "image" {
                match href.as_deref() {
                    None | Some("") => {
                        warnings.push(format!(
                            "s3dx:texture id '{id}' fn=image missing href — invalid"
                        ));
                        href = None;
                        valid = false;
                    }
                    Some(h) if h.to_ascii_lowercase().starts_with("data:") => {
                        warnings.push(format!(
                            "s3dx:texture id '{id}' fn=image data: URI forbidden — invalid"
                        ));
                        href = None;
                        valid = false;
                    }
                    Some(_) => {}
                }
            } else if href.is_some() {
                warnings.push(format!(
                    "s3dx:texture id '{id}' href ignored unless fn=image"
                ));
                href = None;
            }

            let resolution = parse_material_scalar(child.attr("resolution"), 256.0)
                .round()
                .clamp(16.0, 2048.0) as u32;
            let wrap_raw = child.attr("wrap").unwrap_or("repeat").trim();
            let wrap = match wrap_raw {
                "clamp" => "clamp".into(),
                "mirror" => "mirror".into(),
                "repeat" => "repeat".into(),
                other => {
                    if child.attr("wrap").is_some() {
                        warnings.push(format!(
                            "s3dx:texture id '{id}' unknown wrap '{other}' — using repeat"
                        ));
                    }
                    "repeat".into()
                }
            };
            let offset = parse_uv2(child.attr("offset"), [0.0, 0.0]);
            let repeat = parse_uv2(child.attr("repeat"), [1.0, 1.0]);
            let rotation = parse_material_scalar(child.attr("rotation"), 0.0);
            let color_space = child.attr("colorSpace").and_then(|s| {
                let t = s.trim().to_ascii_lowercase();
                match t.as_str() {
                    "srgb" | "linear" => Some(t),
                    _ => {
                        warnings.push(format!(
                            "s3dx:texture id '{id}' unknown colorSpace '{s}' — ignored"
                        ));
                        None
                    }
                }
            });

            let mut params = IndexMap::new();
            if fn_name != "image" {
                for key in TEXTURE_PARAM_KEYS {
                    if let Some(v) = child.attr(key) {
                        params.insert((*key).to_string(), v.to_string());
                    }
                }
            }

            by_id.insert(
                id.clone(),
                TextureDesc {
                    id,
                    fn_name,
                    href,
                    resolution,
                    wrap,
                    offset,
                    repeat,
                    rotation,
                    color_space,
                    params,
                    valid,
                },
            );
        }
    }
    let textures: Vec<TextureDesc> = by_id.into_values().collect();
    let texture_ids: HashSet<&str> = textures.iter().map(|t| t.id.as_str()).collect();
    for tex in &textures {
        if tex.fn_name != "normal-from-height" {
            continue;
        }
        let Some(source) = tex.params.get("source").map(|s| s.trim()).filter(|s| !s.is_empty())
        else {
            continue;
        };
        match parse_paint_url_hash(source) {
            Some(src_id) if texture_ids.contains(src_id.as_str()) && src_id != tex.id => {}
            Some(src_id) if src_id == tex.id => {
                warnings.push(format!(
                    "s3dx:texture id '{}' source cannot reference itself — ignored at bake",
                    tex.id
                ));
            }
            Some(src_id) => {
                warnings.push(format!(
                    "s3dx:texture id '{}' source url(#{src_id}) not found in textures",
                    tex.id
                ));
            }
            None => {
                warnings.push(format!(
                    "s3dx:texture id '{}' source='{source}' must be url(#id)",
                    tex.id
                ));
            }
        }
    }
    textures
}

fn collect_fonts(doc: &Document, warnings: &mut Vec<String>) -> Vec<FontDesc> {
    let mut by_family: IndexMap<String, FontDesc> = IndexMap::new();
    let mut libs: Vec<&Element> = Vec::new();
    for el in doc.root.child_elements() {
        if el.is_s3dx("fonts") {
            libs.push(el);
        } else if el.is_svg("defs") {
            for child in el.child_elements() {
                if child.is_s3dx("fonts") {
                    libs.push(child);
                }
            }
        }
    }
    for lib in libs {
        for child in lib.child_elements() {
            if !child.is_s3dx("font") {
                warnings.push(format!(
                    "s3dx:fonts ignores unexpected child <{}>",
                    child.name
                ));
                continue;
            }
            let family = child.attr("family").unwrap_or("").trim().to_string();
            if family.is_empty() {
                warnings.push("s3dx:font missing family — skipped".into());
                continue;
            }
            if by_family.contains_key(&family) {
                warnings.push(format!(
                    "duplicate s3dx:font family '{family}' — later definition wins"
                ));
            }
            let mut valid = true;
            let mut href = child.attr("href").map(|s| s.trim().to_string());
            match href.as_deref() {
                None | Some("") => {
                    warnings.push(format!(
                        "s3dx:font family '{family}' missing href — invalid"
                    ));
                    href = None;
                    valid = false;
                }
                Some(h) => match crate::asset_href::classify_asset_href(h) {
                    crate::asset_href::AssetHrefKind::DataUri => {
                        warnings.push(format!(
                            "s3dx:font family '{family}' data: URI forbidden — invalid"
                        ));
                        href = None;
                        valid = false;
                    }
                    crate::asset_href::AssetHrefKind::EscapesDocumentDir => {
                        warnings.push(format!(
                            "s3dx:font family '{family}' href '{h}' escapes the document directory (unsupported relative path); host must not load it"
                        ));
                        valid = false;
                    }
                    crate::asset_href::AssetHrefKind::Empty => {
                        warnings.push(format!(
                            "s3dx:font family '{family}' missing href — invalid"
                        ));
                        href = None;
                        valid = false;
                    }
                    _ => {}
                },
            }
            by_family.insert(
                family.clone(),
                FontDesc {
                    family,
                    href,
                    valid,
                },
            );
        }
    }
    by_family.into_values().collect()
}

fn fill_text_params(
    el: &Element,
    params: &mut IndexMap<String, Value>,
    warnings: &mut Vec<String>,
) {
    for child in el.child_elements() {
        warnings.push(format!(
            "{} ignores <{}> (single-line text only)",
            if el.ns == Namespace::S3dx {
                format!("s3dx:{}", el.name)
            } else {
                el.name.clone()
            },
            child.name
        ));
    }
    let preserve = el
        .attr("xml:space")
        .or_else(|| el.attr("{http://www.w3.org/XML/1998/namespace}space"))
        == Some("preserve");
    let raw = el.text_content();
    let text = if preserve {
        raw
    } else {
        raw.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    if text.is_empty() {
        warnings.push(format!(
            "{} has empty text — skipped by hosts",
            if el.ns == Namespace::S3dx {
                format!("s3dx:{}", el.name)
            } else {
                el.name.clone()
            }
        ));
    }
    params.insert("text".into(), Value::String(text));
}

fn parse_map_ref(
    raw: Option<&str>,
    attr: &str,
    texture_ids: &HashSet<&str>,
    warnings: &mut Vec<String>,
) -> Option<String> {
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return None;
    };
    if let Some(id) = parse_paint_url_hash(raw) {
        if !texture_ids.contains(id.as_str()) {
            warnings.push(format!(
                "s3dx:material {attr}=url(#{id}) — texture id not found"
            ));
        }
        return Some(id);
    }
    warnings.push(format!(
        "s3dx:material {attr}='{raw}' must be url(#id) — ignored"
    ));
    None
}

fn parse_paint_url_hash(raw: &str) -> Option<String> {
    let s = raw.trim();
    let rest = s.strip_prefix("url(")?.trim();
    let inner = rest.strip_suffix(')')?.trim();
    let hash = inner.strip_prefix('#')?;
    if hash.is_empty() || hash.contains(|c: char| c.is_whitespace()) {
        return None;
    }
    Some(hash.to_string())
}

fn parse_material_color(raw: Option<&str>) -> [f64; 4] {
    let Some(raw) = raw else {
        return [1.0, 1.0, 1.0, 1.0];
    };
    match Value::parse_literal(raw) {
        Value::Vector(v) if v.len() >= 4 => [v[0], v[1], v[2], v[3]],
        Value::Vector(v) if v.len() == 3 => [v[0], v[1], v[2], 1.0],
        Value::Number(n) => [n, n, n, 1.0],
        _ => [1.0, 1.0, 1.0, 1.0],
    }
}

fn parse_material_rgb(raw: Option<&str>, default: [f64; 3]) -> [f64; 3] {
    let Some(raw) = raw else {
        return default;
    };
    match Value::parse_literal(raw) {
        Value::Vector(v) if v.len() >= 3 => [v[0], v[1], v[2]],
        Value::Number(n) => [n, n, n],
        _ => default,
    }
}

fn parse_normal_scale(raw: Option<&str>) -> [f64; 2] {
    let Some(raw) = raw else {
        return [1.0, 1.0];
    };
    match Value::parse_literal(raw) {
        Value::Vector(v) if v.len() >= 2 => [v[0], v[1]],
        Value::Number(n) => [n, n],
        _ => [1.0, 1.0],
    }
}

fn parse_uv2(raw: Option<&str>, default: [f64; 2]) -> [f64; 2] {
    let Some(raw) = raw else {
        return default;
    };
    match Value::parse_literal(raw) {
        Value::Vector(v) if v.len() >= 2 => [v[0], v[1]],
        Value::Number(n) => [n, n],
        _ => default,
    }
}

fn parse_material_scalar(raw: Option<&str>, default: f64) -> f64 {
    let Some(raw) = raw else {
        return default;
    };
    match Value::parse_literal(raw) {
        Value::Number(n) => n,
        _ => default,
    }
}

fn reachable_group_ids<'a>(
    models: impl IntoIterator<Item = &'a ModelDesc>,
) -> HashSet<String> {
    let mut set = HashSet::new();
    for m in models {
        for u in &m.uses {
            set.insert(u.group_id.clone());
        }
    }
    set
}

fn collect_models(
    doc: &Document,
    scope: &mut ParamScope,
    warnings: &mut Vec<String>,
    external_model: Option<&str>,
) -> Vec<ModelDesc> {
    let mut models = Vec::new();
    for el in doc.root.child_elements() {
        if el.is_s3dx("model") {
            let id = match el.attr("id") {
                Some(id) => id.to_string(),
                None => {
                    warnings.push("s3dx:model missing id — skipped".into());
                    continue;
                }
            };
            let mode = el.attr("mode").unwrap_or("solid").to_string();
            let active_attr = el
                .attr("active")
                .map(|v| v.eq_ignore_ascii_case("true"))
                .unwrap_or(false);
            let transform = parse_transform_attr(el, scope, warnings);
            let mut uses = Vec::new();
            for child in el.child_elements() {
                if child.is_s3dx("use") {
                    if let Some(href) = child.attr("href") {
                        let gid = href.trim_start_matches('#').trim();
                        // Empty href (href="" / href="#") is an unset reference —
                        // do not treat it as a reachable group id (would be "").
                        if gid.is_empty() {
                            continue;
                        }
                        let t = parse_transform_attr(child, scope, warnings);
                        uses.push(ModelUse {
                            group_id: gid.to_string(),
                            transform: t,
                        });
                    }
                }
            }
            models.push(ModelDesc {
                id,
                mode,
                active: active_attr,
                transform,
                uses,
            });
        }
    }

    if let Some(want) = external_model {
        for m in &mut models {
            m.active = m.id == want;
        }
    } else if !models.iter().any(|m| m.active) {
        if let Some(first) = models.first_mut() {
            first.active = true;
        }
    }
    models
}

fn push_root_scope(scope: &mut ParamScope, el: &Element) {
    // `:root { ... }` applies to the document root (same cascade level as root class rules;
    // root inline `style` still wins via lookup order: inline → classes → presentation).
    let mut classes = vec![":root".to_string()];
    classes.extend(el.classes());
    let inline = parse_inline_styles(el.attr("style").unwrap_or(""));
    let presentation = presentation_styles(el);
    scope.push_node(classes, inline, presentation);
}

/// Document-root parameter scope for host-side attribute resolution
/// (metadata panels, BOM, etc.): class rules + filtered external overrides + root cascade.
///
/// Does not inject loop frames. Returns rejection warnings for non-whitelisted external keys.
pub fn host_param_scope(
    doc: &Document,
    external: HashMap<String, Value>,
) -> (ParamScope, Vec<String>) {
    let mut warnings = Vec::new();
    let mut scope = ParamScope::new();
    let (kept, rejected) = crate::params::filter_external_params(doc, external);
    for key in rejected {
        warnings.push(format!(
            "external param '{key}' ignored: only direct :root literals may be passed externally"
        ));
    }
    scope.set_external(kept);

    let mut class_map = HashMap::new();
    for (class, props) in &doc.class_rules {
        let mut parsed = IndexMap::new();
        for (k, v) in props {
            parsed.insert(k.clone(), Value::parse_literal(v));
        }
        class_map.insert(class.clone(), parsed);
    }
    scope.set_class_rules(class_map);
    push_root_scope(&mut scope, &doc.root);
    (scope, warnings)
}

/// Resolve an arbitrary attribute string in the document-root param scope
/// (same expression language as geometry attrs). Does not walk or mutate metadata.
///
pub fn resolve_host_attr(
    doc: &Document,
    external: HashMap<String, Value>,
    raw: &str,
) -> std::result::Result<Value, crate::error::Warning> {
    let (scope, _) = host_param_scope(doc, external);
    resolve_attr(raw, &scope)
}

pub(crate) fn push_element_scope(scope: &mut ParamScope, el: &Element) {
    let classes = el.classes();
    let mut inline = parse_inline_styles(el.attr("style").unwrap_or(""));
    if let Some(id) = el.id() {
        if let Some(over) = scope.scoped_for(id) {
            for (k, v) in over {
                inline.insert(format!("--{k}"), v.clone());
            }
        }
    }
    let presentation = presentation_styles(el);
    scope.push_node(classes, inline, presentation);
}

/// Presentation attrs for appearance (`fill`, `opacity`, `material` → `--material`).
fn presentation_styles(el: &Element) -> IndexMap<String, Value> {
    let mut out = IndexMap::new();
    if let Some(fill) = el.attr("fill") {
        out.insert("fill".to_string(), Value::parse_literal(fill));
    }
    if let Some(opacity) = el.attr("opacity") {
        out.insert("opacity".to_string(), Value::parse_literal(opacity));
    }
    if let Some(material) = el.attr("material") {
        out.insert("--material".to_string(), Value::parse_literal(material));
    }
    out
}

/// Parse element `style="..."` declarations (custom props + presentation).
fn parse_inline_styles(style: &str) -> IndexMap<String, Value> {
    let mut out = IndexMap::new();
    for decl in style.split(';') {
        let decl = decl.trim();
        if let Some((name, value)) = decl.split_once(':') {
            let name = name.trim();
            if name.is_empty() {
                continue;
            }
            out.insert(name.to_string(), Value::parse_literal(value.trim()));
        }
    }
    out
}

pub(crate) fn parse_transform_attr(el: &Element, scope: &ParamScope, warnings: &mut Vec<String>) -> Mat4x3 {
    let Some(raw) = el.s3dx_attr("transform") else {
        return Mat4x3::identity();
    };
    match resolve_attr(raw, scope) {
        Ok(v) => match Mat4x3::from_value(&v) {
            Ok(m) => m,
            Err(w) => match Mat4x3::parse(&v.expand_for_attr()) {
                Ok(m) => m,
                Err(_) => {
                    warnings.push(w.message);
                    Mat4x3::identity()
                }
            },
        },
        Err(w) => match expand_then_parse_matrix(raw, scope) {
            Ok(m) => m,
            Err(msg) => {
                warnings.push(format!("s3dx:transform: {} ({msg})", w.message));
                Mat4x3::identity()
            }
        },
    }
}

fn expand_then_parse_matrix(raw: &str, scope: &ParamScope) -> std::result::Result<Mat4x3, String> {
    use crate::params::expr::resolve_attr as ra;
    match ra(raw, scope) {
        Ok(v) => Mat4x3::parse(&v.expand_for_attr()).map_err(|w| w.message),
        Err(w) => Err(w.message),
    }
}

/// Local `s3dx:transform` of a named `<g id>` (for library wrappers).
fn named_group_local_xf(
    doc: &Document,
    group_id: &str,
    scope: &mut ParamScope,
    warnings: &mut Vec<String>,
) -> Mat4x3 {
    let Some(el) = doc.find_by_id(group_id) else {
        return Mat4x3::identity();
    };
    push_element_scope(scope, el);
    let xf = parse_transform_attr(el, scope, warnings);
    scope.pop_node();
    xf
}

#[allow(clippy::too_many_arguments)]
fn eval_group(
    el: &Element,
    doc: &Document,
    scope: &mut ParamScope,
    _parent_xf: Mat4x3,
    world_xf: Mat4x3,
    path: &mut PathCtx,
    warnings: &mut Vec<String>,
    group_cache: &mut HashMap<String, Vec<GeometryInstruction>>,
    visiting: &mut HashSet<String>,
) -> Vec<GeometryInstruction> {
    push_element_scope(scope, el);

    // Named groups include their own `s3dx:transform` (and ancestors) in world_xf.
    // Instruction transforms still stay on the wrapper Group (gizmo-friendly).
    let world_xf = if let Some(id) = el.id() {
        element_world_xf(doc, id, scope, warnings).unwrap_or(world_xf)
    } else {
        world_xf
    };

    // Children stay in this group's local frame. The library / nested wrapper
    // Group carries `s3dx:transform` so the editor gizmo can edit it without
    // snap-back (baking into children left the wrapper at identity).
    let mut out = Vec::new();
    for child in el.child_elements() {
        out.extend(eval_node(
            child,
            doc,
            scope,
            Mat4x3::identity(),
            world_xf,
            path,
            warnings,
            group_cache,
            visiting,
        ));
    }

    scope.pop_node();
    out
}

#[allow(clippy::too_many_arguments)]
fn eval_node(
    el: &Element,
    doc: &Document,
    scope: &mut ParamScope,
    parent_xf: Mat4x3,
    world_xf: Mat4x3,
    path: &mut PathCtx,
    warnings: &mut Vec<String>,
    group_cache: &mut HashMap<String, Vec<GeometryInstruction>>,
    visiting: &mut HashSet<String>,
) -> Vec<GeometryInstruction> {
    match el.ns {
        Namespace::Svg if el.name == "g" => {
            // Nested <g>: emit a Group so `s3dx:transform` stays on the wrapper
            // (same as if / named library groups) for editor gizmos.
            push_element_scope(scope, el);
            let local_xf = parse_transform_attr(el, scope, warnings);
            let child_world = local_xf.then(world_xf);
            // Named nested groups keep a full path id (`parent/child`), matching
            // anonymous `g:n` and documentChain's `root/…` walk. Bare `id` alone
            // cannot be resolved under a model use whose href root is the parent.
            let (node_id, mut child_path) = if let Some(id) = el.id() {
                let node_id = if path.prefix().is_empty() {
                    id.to_string()
                } else {
                    format!("{}/{}", path.prefix(), id)
                };
                (node_id, path.child_prefix(id))
            } else {
                let id = path.next("g");
                (id.clone(), path.under(&id))
            };
            let mut children = Vec::new();
            for child in el.child_elements() {
                children.extend(eval_node(
                    child,
                    doc,
                    scope,
                    Mat4x3::identity(),
                    child_world,
                    &mut child_path,
                    warnings,
                    group_cache,
                    visiting,
                ));
            }
            let styles = scope.resolved_styles();
            scope.pop_node();
            vec![GeometryInstruction::Group {
                node_id,
                id: el.id().map(|s| s.to_string()),
                styles,
                children,
                transform: local_xf.then(parent_xf),
                inactive: false,
            }]
        }
        Namespace::S3dx => {
            eval_s3dx(el, doc, scope, parent_xf, world_xf, path, warnings, group_cache, visiting)
        }
        _ => Vec::new(),
    }
}

#[allow(clippy::too_many_arguments)]
fn eval_s3dx(
    el: &Element,
    doc: &Document,
    scope: &mut ParamScope,
    parent_xf: Mat4x3,
    world_xf: Mat4x3,
    path: &mut PathCtx,
    warnings: &mut Vec<String>,
    group_cache: &mut HashMap<String, Vec<GeometryInstruction>>,
    visiting: &mut HashSet<String>,
) -> Vec<GeometryInstruction> {
    if matches!(el.name.as_str(), "if" | "if-not") {
        return eval_condition(el, doc, scope, parent_xf, world_xf, path, warnings, group_cache, visiting);
    }
    if el.name.starts_with("loop-") {
        return eval_loop(el, doc, scope, parent_xf, world_xf, path, warnings, group_cache, visiting);
    }
    if let Some(op) = BoolOpKind::from_local_name(&el.name) {
        return eval_bool(op, el, doc, scope, parent_xf, world_xf, path, warnings, group_cache, visiting);
    }
    if el.name == "use" {
        return eval_use(el, doc, scope, parent_xf, world_xf, path, warnings, group_cache, visiting);
    }
    if el.name == "svg3dx" {
        return nested::eval_svg3dx_ref(
            el,
            doc.s3dx_ns.as_str(),
            scope,
            parent_xf,
            path,
            warnings,
        );
    }
    if el.name == "section" {
        return eval_standalone_section(el, doc, scope, parent_xf, path, warnings);
    }
    if matches!(
        el.name.as_str(),
        "model" | "materials" | "material" | "textures" | "texture"
            | "fonts" | "font" | "animate" | "animateTransform"
    ) {
        return Vec::new();
    }
    eval_primitive(el, doc, scope, parent_xf, world_xf, path, warnings)
}

/// World transform of the element with `id` (ancestors · self).
fn element_world_xf(
    doc: &Document,
    id: &str,
    base_scope: &ParamScope,
    warnings: &mut Vec<String>,
) -> std::result::Result<Mat4x3, crate::error::Warning> {
    use crate::error::Warning;
    let path = doc
        .id_index
        .get(id)
        .ok_or_else(|| Warning::new(format!("id '{id}' not found")))?;

    let mut scope = base_scope.clone_params_only();
    push_root_scope(&mut scope, &doc.root);

    let mut world_xf = Mat4x3::identity();
    let mut cur = &doc.root;

    for &idx in path.iter() {
        let child = cur
            .children
            .get(idx)
            .ok_or_else(|| Warning::new(format!("broken id path for '{id}'")))?;
        let DomNode::Element(el) = child else {
            return Err(Warning::new(format!("broken id path for '{id}'")));
        };
        push_element_scope(&mut scope, el);
        let local_xf = match el.s3dx_attr("transform") {
            Some(raw) => match resolve_attr(raw, &scope) {
                Ok(v) => match Mat4x3::from_value(&v) {
                    Ok(m) => m,
                    Err(w) => match Mat4x3::parse(&v.expand_for_attr()) {
                        Ok(m) => m,
                        Err(_) => {
                            warnings.push(format!(
                                "s3dx:transform on #{id}: {} — using identity",
                                w.message
                            ));
                            Mat4x3::identity()
                        }
                    },
                },
                Err(w) => {
                    warnings.push(format!(
                        "s3dx:transform on #{id}: {} — using identity",
                        w.message
                    ));
                    Mat4x3::identity()
                }
            },
            None => Mat4x3::identity(),
        };
        world_xf = local_xf.then(world_xf);
        cur = el;
    }
    Ok(world_xf)
}

#[allow(clippy::too_many_arguments)]
fn eval_condition(
    el: &Element,
    doc: &Document,
    scope: &mut ParamScope,
    parent_xf: Mat4x3,
    world_xf: Mat4x3,
    path: &mut PathCtx,
    warnings: &mut Vec<String>,
    group_cache: &mut HashMap<String, Vec<GeometryInstruction>>,
    visiting: &mut HashSet<String>,
) -> Vec<GeometryInstruction> {
    push_element_scope(scope, el);

    let include = condition::should_include_branch(el, scope, warnings);
    let local_xf = parse_transform_attr(el, scope, warnings);
    // Always consume a path slot so sibling if:N indices match markup order,
    // even when the branch is skipped.
    let node_id = path.next(el.name.as_str());
    let mut child_path = path.under(&node_id);

    // Keep `s3dx:transform` on the wrapper Group (editor gizmo target). Children
    // are evaluated in the if-local frame so the Three.js hierarchy matches
    // world = parent * local_if * child — otherwise the gizmo snaps back after
    // commit while only the baked children move.
    //
    // `local_xf` only: parent transform lives on ancestor Groups (named / nested
    // g, loop). `then(parent_xf)` folds a still-flat ancestor into this wrapper.
    let child_world = local_xf.then(world_xf);
    let mut children = Vec::new();
    for child in el.child_elements() {
        children.extend(eval_node(
            child,
            doc,
            scope,
            Mat4x3::identity(),
            child_world,
            &mut child_path,
            warnings,
            group_cache,
            visiting,
        ));
    }
    let styles = scope.resolved_styles();
    scope.pop_node();

    // Wrap so each if occupies one child index under the parent group (stable
    // treePath). Inactive wrappers are hidden in the live view and ghosted when
    // the editor selects that branch.
    vec![GeometryInstruction::Group {
        node_id,
        id: None,
        styles,
        children,
        transform: local_xf.then(parent_xf),
        inactive: !include,
    }]
}

fn inject_loop_vars(scope: &mut ParamScope, index: usize, value: Value) {
    scope.set_local("loop-index", Value::Number(index as f64));
    if let Some(v) = value.as_vector() {
        if v.len() >= 3 {
            scope.set_local("loop-value-x", Value::Number(v[0]));
            scope.set_local("loop-value-y", Value::Number(v[1]));
            scope.set_local("loop-value-z", Value::Number(v[2]));
        }
    }
    scope.set_local("loop-value", value);
}

#[allow(clippy::too_many_arguments)]
fn eval_loop(
    el: &Element,
    doc: &Document,
    scope: &mut ParamScope,
    parent_xf: Mat4x3,
    world_xf: Mat4x3,
    path: &mut PathCtx,
    warnings: &mut Vec<String>,
    group_cache: &mut HashMap<String, Vec<GeometryInstruction>>,
    visiting: &mut HashSet<String>,
) -> Vec<GeometryInstruction> {
    push_element_scope(scope, el);
    let loop_kind = el.name.as_str(); // loop-range / loop-points
    // Always consume a path slot so sibling loop:N indices match markup order,
    // even when the loop fails to prepare.
    let node_id = path.next(loop_kind);
    let local_xf = parse_transform_attr(el, scope, warnings);

    let mut out = Vec::new();
    if let Some(iter) = loop_eval::prepare_loop(el, scope, warnings) {
        // Keep `s3dx:transform` on the wrapper Group (same contract as `if`).
        // Children stay in the loop-local frame so sibling loops do not share
        // node ids and treePath indices stay aligned with the document.
        let child_world = local_xf.then(world_xf);
        let steps: Vec<(usize, Value)> = match iter {
            loop_eval::LoopIter::Points(points) => points.into_iter().enumerate().collect(),
            loop_eval::LoopIter::Range { values } => values
                .into_iter()
                .enumerate()
                .map(|(index, value)| (index, Value::Number(value)))
                .collect(),
        };
        for (index, value) in steps {
            scope.push_frame();
            inject_loop_vars(scope, index, value);
            let mut iter_path = path
                .under(&node_id)
                .child_prefix(&format!("{loop_kind}:{index}"));
            for child in el.child_elements() {
                out.extend(eval_node(
                    child,
                    doc,
                    scope,
                    Mat4x3::identity(),
                    child_world,
                    &mut iter_path,
                    warnings,
                    group_cache,
                    visiting,
                ));
            }
            scope.pop_frame();
        }
    }

    let styles = scope.resolved_styles();
    scope.pop_node();

    vec![GeometryInstruction::Group {
        node_id,
        id: None,
        styles,
        children: out,
        transform: local_xf.then(parent_xf),
        inactive: false,
    }]
}

#[allow(clippy::too_many_arguments)]
fn eval_bool(
    op: BoolOpKind,
    el: &Element,
    doc: &Document,
    scope: &mut ParamScope,
    parent_xf: Mat4x3,
    world_xf: Mat4x3,
    path: &mut PathCtx,
    warnings: &mut Vec<String>,
    group_cache: &mut HashMap<String, Vec<GeometryInstruction>>,
    visiting: &mut HashSet<String>,
) -> Vec<GeometryInstruction> {
    let local_xf = parse_transform_attr(el, scope, warnings);
    let node_id = path.next(op.as_str());
    let mut child_path = path.under(&node_id);

    push_element_scope(scope, el);

    // Keep `s3dx:transform` on the BoolOp wrapper (editor gizmo target).
    // Operands stay in the bool-local frame — baking into children left the
    // CSG mesh at identity while the attr still held the pose (fly-away on drag).
    let child_world = local_xf.then(world_xf);
    let mut operands = Vec::new();
    for child in el.child_elements() {
        operands.extend(eval_node(
            child,
            doc,
            scope,
            Mat4x3::identity(),
            child_world,
            &mut child_path,
            warnings,
            group_cache,
            visiting,
        ));
    }
    // Skipped if/if-not branches are preview-only — never boolean operands.
    operands.retain(|o| !o.is_inactive());
    operands = operands
        .into_iter()
        .filter_map(|o| strip_boolean_annotations(o, warnings))
        .collect();
    let styles = scope.resolved_styles();
    scope.pop_node();

    if operands.is_empty() {
        return Vec::new();
    }
    vec![GeometryInstruction::BoolOp {
        node_id,
        op,
        styles,
        operands,
        transform: local_xf.then(parent_xf),
    }]
}

#[allow(clippy::too_many_arguments)]
fn eval_use(
    el: &Element,
    doc: &Document,
    scope: &mut ParamScope,
    parent_xf: Mat4x3,
    _world_xf: Mat4x3,
    path: &mut PathCtx,
    warnings: &mut Vec<String>,
    group_cache: &mut HashMap<String, Vec<GeometryInstruction>>,
    visiting: &mut HashSet<String>,
) -> Vec<GeometryInstruction> {
    let Some(href) = el.attr("href") else {
        warnings.push("s3dx:use missing href".into());
        return Vec::new();
    };
    let gid = href.trim_start_matches('#');
    let use_xf = parse_transform_attr(el, scope, warnings);
    let use_id = path.next("use");

    if !visiting.insert(gid.to_string()) {
        warnings.push(format!("cyclic s3dx:use reference to '{gid}'"));
        return Vec::new();
    }

    push_element_scope(scope, el);
    let use_styles = scope.resolved_styles();
    // Cache stores group-local children; fold the target group's own
    // `s3dx:transform` into this use wrapper (model view applies it on the
    // library Group separately via `named_group_local_xf` at emit time).
    let named_xf = named_group_local_xf(doc, gid, scope, warnings);
    let xf = named_xf.then(use_xf).then(parent_xf);

    let result = if let Some(cached) = group_cache.get(gid) {
        let mut children = cached.clone();
        for c in &mut children {
            c.prefix_node_ids(&use_id);
        }
        vec![GeometryInstruction::Group {
            node_id: use_id,
            id: Some(gid.to_string()),
            styles: use_styles,
            children,
            transform: xf,
            inactive: false,
        }]
    } else if let Some(target) = doc.find_by_id(gid) {
        if !group_has_3d(target) {
            warnings.push(format!(
                "s3dx:use '#{gid}' references a group without 3D content — skipped"
            ));
            scope.pop_node();
            visiting.remove(gid);
            return Vec::new();
        }
        let mut target_path = PathCtx::named(gid);
        let geom = eval_group(
            target,
            doc,
            scope,
            Mat4x3::identity(),
            Mat4x3::identity(),
            &mut target_path,
            warnings,
            group_cache,
            visiting,
        );
        group_cache.insert(gid.to_string(), geom.clone());
        let mut children = geom;
        for c in &mut children {
            c.prefix_node_ids(&use_id);
        }
        vec![GeometryInstruction::Group {
            node_id: use_id,
            id: Some(gid.to_string()),
            styles: use_styles,
            children,
            transform: xf,
            inactive: false,
        }]
    } else {
        warnings.push(format!("s3dx:use references unknown id '{gid}'"));
        Vec::new()
    };
    scope.pop_node();

    visiting.remove(gid);
    result
}

fn group_has_3d(el: &Element) -> bool {
    for child in el.child_elements() {
        if child.ns == Namespace::S3dx {
            // Animation-only children do not count as geometry content.
            if matches!(child.name.as_str(), "animate" | "animateTransform") {
                continue;
            }
            return true;
        }
        if child.is_svg("g") && group_has_3d(child) {
            return true;
        }
    }
    false
}

fn eval_primitive(
    el: &Element,
    doc: &Document,
    scope: &mut ParamScope,
    parent_xf: Mat4x3,
    _world_xf: Mat4x3,
    path: &mut PathCtx,
    warnings: &mut Vec<String>,
) -> Vec<GeometryInstruction> {
    if el.name == "point" {
        warnings.push("s3dx:point is not supported in draft 0.2 — skipped".into());
        return Vec::new();
    }

    let kind = PrimitiveKind::from_local_name(&el.name);
    if kind == PrimitiveKind::Other {
        warnings.push(format!("unknown s3dx:{} — skipped", el.name));
        return Vec::new();
    }

    let node_id = path.next(kind.as_str());
    let draft_ns = doc.s3dx_ns.as_str();

    push_element_scope(scope, el);

    let local_xf = parse_transform_attr(el, scope, warnings);
    let xf = local_xf.then(parent_xf);
    let styles = scope.resolved_styles();

    let known = known_attrs_for_draft(draft_ns, kind);
    let mut params = IndexMap::new();
    for (name, raw) in &el.attrs {
        let listed = known.iter().any(|n| *n == name.as_str());
        if is_meta_attr(name) && !listed {
            continue;
        }
        match resolve_attr(raw, scope) {
            Ok(v) => {
                params.insert(name.clone(), v);
            }
            Err(w) => {
                warnings.push(format!("s3dx:{} @{name}: {}", el.name, w.message));
            }
        }
    }

    collect_construct_children(kind, el, scope, draft_ns, &mut params, warnings);

    if kind == PrimitiveKind::Text {
        fill_text_params(el, &mut params, warnings);
    }
    if is_annotation_kind(kind)
        && !finalize_annotation(el, kind, &mut params, scope, warnings, local_xf)
    {
        scope.pop_node();
        return Vec::new();
    }

    let params = filter_params(draft_ns, kind, params, warnings);

    if kind == PrimitiveKind::Gltf {
        if let Some(Value::String(href)) = params.get("href") {
            match crate::asset_href::classify_asset_href(href) {
                crate::asset_href::AssetHrefKind::EscapesDocumentDir => {
                    warnings.push(format!(
                        "s3dx:gltf href '{href}' escapes the document directory (unsupported relative path); host must not load it"
                    ));
                }
                crate::asset_href::AssetHrefKind::DataUri => {
                    warnings.push(
                        "s3dx:gltf data: URIs are not allowed in this draft; skipped by hosts"
                            .into(),
                    );
                }
                crate::asset_href::AssetHrefKind::Empty => {
                    warnings.push("s3dx:gltf missing href".into());
                }
                _ => {}
            }
        } else if !params.contains_key("href") {
            warnings.push("s3dx:gltf missing href".into());
        }
    }

    scope.pop_node();

    vec![GeometryInstruction::Primitive {
        node_id,
        id: el.id().map(|s| s.to_string()),
        kind,
        params,
        styles,
        transform: xf,
    }]
}

fn group_styles(doc: &Document, group_id: &str, scope: &ParamScope) -> IndexMap<String, Value> {
    let Some(el) = doc.find_by_id(group_id) else {
        return IndexMap::new();
    };
    // Approximate: merge class rules for the group's classes + inline style onto a temp scope.
    let mut tmp = scope.clone();
    push_element_scope(&mut tmp, el);
    let styles = tmp.resolved_styles();
    tmp.pop_node();
    styles
}

fn eval_child_attrs(
    child: &Element,
    scope: &ParamScope,
    warnings: &mut Vec<String>,
    skip_attrs: &[&str],
) -> IndexMap<String, Value> {
    let mut map = IndexMap::new();
    for (name, raw) in &child.attrs {
        if is_meta_attr(name) {
            continue;
        }
        if skip_attrs.iter().any(|s| *s == name.as_str()) {
            continue;
        }
        match resolve_attr(raw, scope) {
            Ok(v) => {
                map.insert(name.clone(), v);
            }
            Err(w) => {
                warnings.push(format!("{} @{name}: {}", child.name, w.message));
            }
        }
    }
    map
}

const SECTION_POSE_ATTRS: &[&str] = &["origin", "normal", "xDir"];

/// Default revolve section orientation: section XY → body XOZ (`s3dx:revolve`).
const REVOLVE_DEFAULT_SECTION_M: [f64; 12] = [1., 0., 0., 0., 0., 1., 0., -1., 0., 0., 0., 0.];

fn inject_revolve_section_default(section: &mut IndexMap<String, Value>) {
    let has_pose = SECTION_POSE_ATTRS
        .iter()
        .any(|k| section.contains_key(*k));
    if section.contains_key("transform") || has_pose {
        return;
    }
    let mut xf_map = IndexMap::new();
    xf_map.insert("m".into(), Value::Vector(REVOLVE_DEFAULT_SECTION_M.to_vec()));
    section.insert("transform".into(), Value::Map(xf_map));
}

/// Standalone `<s3dx:section>` under assembly → planar-face primitive.
fn eval_standalone_section(
    el: &Element,
    doc: &Document,
    scope: &mut ParamScope,
    parent_xf: Mat4x3,
    path: &mut PathCtx,
    warnings: &mut Vec<String>,
) -> Vec<GeometryInstruction> {
    let draft_ns = doc.s3dx_ns.as_str();
    let node_id = path.next(PrimitiveKind::Section.as_str());
    push_element_scope(scope, el);
    let local_xf = parse_transform_attr(el, scope, warnings);
    let xf = local_xf.then(parent_xf);
    let styles = scope.resolved_styles();
    let mut section_map = eval_section(el, scope, warnings, draft_ns);
    // Pose lives on the instruction transform (like box); drop nested transform.
    section_map.shift_remove("transform");
    let params = filter_params(draft_ns, PrimitiveKind::Section, section_map, warnings);
    scope.pop_node();
    vec![GeometryInstruction::Primitive {
        node_id,
        id: el.id().map(|s| s.to_string()),
        kind: PrimitiveKind::Section,
        params,
        styles,
        transform: xf,
    }]
}

/// Evaluate `<s3dx:section>`: optional `s3dx:transform` + 2D SVG shapes (draft 0.2: pose via transform only).
fn eval_section(
    el: &Element,
    scope: &mut ParamScope,
    warnings: &mut Vec<String>,
    draft_ns: &str,
) -> IndexMap<String, Value> {
    let skip = if draft_ns == S3DX_NS_0_2 {
        SECTION_POSE_ATTRS
    } else {
        &[]
    };
    let mut map = eval_child_attrs(el, scope, warnings, skip);
    let xf = parse_transform_attr(el, scope, warnings);
    if xf != Mat4x3::identity() {
        let mut xf_map = IndexMap::new();
        xf_map.insert("m".into(), Value::Vector(xf.m.to_vec()));
        map.insert("transform".into(), Value::Map(xf_map));
    }
    let mut shapes = Vec::new();
    for child in el.child_elements() {
        let ok = child.ns == Namespace::Svg
            && matches!(
                child.name.as_str(),
                "path" | "circle" | "ellipse" | "polygon" | "polyline" | "rect" | "text"
            );
        if !ok {
            warnings.push(format!(
                "s3dx:section ignores unexpected <{}> (2D shapes only)",
                if child.ns == Namespace::S3dx {
                    format!("s3dx:{}", child.name)
                } else {
                    child.name.clone()
                }
            ));
            continue;
        }
        let mut shape = eval_child_attrs(child, scope, warnings, &[]);
        shape.insert("tag".into(), Value::String(child.name.clone()));
        if child.name == "text" {
            fill_text_params(child, &mut shape, warnings);
        }
        // fill-rule lives on the SVG path (SVG paint), not on s3dx:section.
        shapes.push(Value::Map(shape));
    }
    if shapes.is_empty() {
        warnings.push(
            "s3dx:section requires at least one SVG shape child (path/circle/polygon/rect/text/…)"
                .into(),
        );
    }
    map.insert("shapes".into(), Value::List(shapes));
    map
}

/// Evaluate `<s3dx:path>`: `points` and/or `line`/`arc` segment children.
fn eval_path(
    el: &Element,
    scope: &ParamScope,
    warnings: &mut Vec<String>,
) -> IndexMap<String, Value> {
    let mut map = eval_child_attrs(el, scope, warnings, &[]);
    let mut segments = Vec::new();
    for child in el.child_elements() {
        if child.is_s3dx("line") || child.is_s3dx("arc") {
            let mut seg = eval_child_attrs(child, scope, warnings, &[]);
            seg.insert("tag".into(), Value::String(child.name.clone()));
            segments.push(Value::Map(seg));
        } else {
            warnings.push(format!(
                "s3dx:path ignores unexpected <{}>",
                if child.ns == Namespace::S3dx {
                    format!("s3dx:{}", child.name)
                } else {
                    child.name.clone()
                }
            ));
        }
    }
    if !segments.is_empty() {
        if map.contains_key("points") {
            warnings.push(
                "s3dx:path has both points and line/arc children — using children".into(),
            );
            map.shift_remove("points");
        }
        map.insert("segments".into(), Value::List(segments));
    } else if !map.contains_key("points") {
        warnings.push(
            "s3dx:path requires points attribute or <s3dx:line>/<s3dx:arc> children".into(),
        );
    }
    map
}

fn collect_construct_children(
    kind: PrimitiveKind,
    el: &Element,
    scope: &mut ParamScope,
    draft_ns: &str,
    params: &mut IndexMap<String, Value>,
    warnings: &mut Vec<String>,
) {
    let mut sections = Vec::new();
    let mut path_from_child = None;

    for child in el.child_elements() {
        if child.is_s3dx("section") {
            sections.push(Value::Map(eval_section(child, scope, warnings, draft_ns)));
        } else if child.is_s3dx("path") {
            path_from_child = Some(Value::Map(eval_path(child, scope, warnings)));
        }
    }

    if kind == PrimitiveKind::Path {
        // Standalone path: fold segment children into params.
        let evaluated = eval_path(el, scope, warnings);
        if evaluated.contains_key("segments") {
            params.shift_remove("points");
        }
        for (k, v) in evaluated {
            params.insert(k, v);
        }
        return;
    }

    match kind {
        PrimitiveKind::Extrude | PrimitiveKind::Revolve => {
            if sections.len() == 1 {
                let mut sec = sections.remove(0);
                if kind == PrimitiveKind::Revolve {
                    if let Value::Map(ref mut m) = sec {
                        inject_revolve_section_default(m);
                    }
                }
                params.insert("section".into(), sec);
            } else if sections.is_empty() {
                warnings.push(format!(
                    "s3dx:{} requires exactly one <s3dx:section>",
                    kind.as_str()
                ));
            } else {
                warnings.push(format!(
                    "s3dx:{} expects exactly one <s3dx:section>, got {}",
                    kind.as_str(),
                    sections.len()
                ));
            }
        }
        PrimitiveKind::Loft => {
            if sections.len() >= 2 {
                params.insert("sections".into(), Value::List(sections));
            } else {
                warnings.push(format!(
                    "s3dx:loft requires at least two <s3dx:section>, got {}",
                    sections.len()
                ));
            }
            if let Some(path) = path_from_child {
                params.insert("path".into(), path);
            }
        }
        PrimitiveKind::Sweep => {
            if params.shift_remove("orient").is_some() {
                warnings.push(
                    "s3dx:sweep ignores non-normative orient — use parallel transport or refDir"
                        .into(),
                );
            }
            if sections.len() == 1 {
                params.insert("section".into(), sections.remove(0));
            } else if sections.is_empty() {
                warnings.push("s3dx:sweep requires exactly one <s3dx:section>".into());
            } else {
                warnings.push(format!(
                    "s3dx:sweep expects exactly one <s3dx:section>, got {}",
                    sections.len()
                ));
            }
            if let Some(path) = path_from_child {
                if params.contains_key("path") {
                    warnings.push(
                        "s3dx:sweep ignores path attribute — use child <s3dx:path> only".into(),
                    );
                    params.shift_remove("path");
                }
                params.insert("path".into(), path);
            } else if params.contains_key("path") {
                warnings.push(
                    "s3dx:sweep path attribute is non-normative — prefer child <s3dx:path>".into(),
                );
            } else {
                warnings.push("s3dx:sweep requires a child <s3dx:path>".into());
            }
        }
        PrimitiveKind::Pipe => {
            if let Some(path) = path_from_child {
                if params.contains_key("path") {
                    warnings.push(
                        "s3dx:pipe has both path attribute and <s3dx:path> — using child".into(),
                    );
                }
                params.insert("path".into(), path);
            } else if !params.contains_key("path") {
                warnings.push("s3dx:pipe requires path attribute or <s3dx:path> child".into());
            }
        }
        _ => {
            if !sections.is_empty() || path_from_child.is_some() {
                warnings.push(format!(
                    "s3dx:{} ignores unexpected section/path children",
                    kind.as_str()
                ));
            }
        }
    }
}
