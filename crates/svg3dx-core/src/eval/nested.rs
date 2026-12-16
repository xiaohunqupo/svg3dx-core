//! Nested `<s3dx:svg3dx>` loading, caching, and instance evaluation.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use indexmap::IndexMap;

use crate::asset_href::{classify_asset_href, AssetHrefKind};
use crate::eval::{evaluate_document, parse_transform_attr, push_element_scope, EvalOptions, PathCtx};
use crate::geometry::Mat4x3;
use crate::instruction::{EvaluationResult, GeometryInstruction};
use crate::params::{resolve_attr, ParamScope, Value};
use crate::parser::dom::is_s3dx_namespace;
use crate::parser::{parse_xml, Document, Element, Namespace, Node};

thread_local! {
    static NEST_CTX: RefCell<Option<Rc<RefCell<NestCtx>>>> = const { RefCell::new(None) };
}

const MAX_NEST_DEPTH: u32 = 8;

/// Per-evaluation-session nested document registry (shared across recursive eval).
#[derive(Default)]
pub struct NestCtx {
    /// Root-relative path → recipe XML text.
    pub documents: HashMap<String, String>,
    parse_cache: HashMap<String, Document>,
    /// How many times each URL was parsed (tests / probes).
    pub parse_counts: HashMap<String, u32>,
    eval_cache: HashMap<String, EvaluationResult>,
    pub nested_results: IndexMap<String, EvaluationResult>,
    stack: Vec<String>,
    pub current_doc_path: String,
    pub depth: u32,
    /// Host-sampled animation overrides for nested recipes (`url` → params).
    pub nested_external: HashMap<String, HashMap<String, Value>>,
    /// Group-scoped animation overrides per nested recipe URL.
    pub nested_scoped: HashMap<String, HashMap<String, HashMap<String, Value>>>,
}

impl NestCtx {
    pub fn with_documents(documents: HashMap<String, String>) -> Self {
        Self {
            documents,
            ..Default::default()
        }
    }

    pub fn parse_count(&self, url: &str) -> u32 {
        self.parse_counts.get(url).copied().unwrap_or(0)
    }
}

pub fn enter_nest_ctx(ctx: Rc<RefCell<NestCtx>>) {
    NEST_CTX.with(|slot| {
        *slot.borrow_mut() = Some(ctx);
    });
}

pub fn exit_nest_ctx() {
    NEST_CTX.with(|slot| {
        *slot.borrow_mut() = None;
    });
}

pub fn nest_ctx() -> Option<Rc<RefCell<NestCtx>>> {
    NEST_CTX.with(|slot| slot.borrow().clone())
}

/// Parse `params="--D:80; --H:var(--X)"` in the parent scope.
pub fn parse_params_attr(
    raw: &str,
    scope: &ParamScope,
    warnings: &mut Vec<String>,
) -> HashMap<String, Value> {
    let mut out = HashMap::new();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return out;
    }
    for part in trimmed.split(';') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let Some((name, value)) = part.split_once(':') else {
            warnings.push(format!(
                "s3dx:svg3dx params: ignoring malformed item '{part}'"
            ));
            continue;
        };
        let name = name.trim();
        let value = value.trim();
        if !name.starts_with("--") || name.len() < 3 {
            warnings.push(format!(
                "s3dx:svg3dx params: ignoring item with invalid name '{name}'"
            ));
            continue;
        }
        match resolve_attr(value, scope) {
            Ok(v) => {
                let bare = &name[2..];
                out.insert(bare.to_string(), v);
            }
            Err(w) => {
                warnings.push(format!(
                    "s3dx:svg3dx params {name}: {} — item ignored",
                    w.message
                ));
            }
        }
    }
    out
}

fn join_doc_relative(base_doc: &str, rel: &str) -> String {
    if base_doc.is_empty() {
        return rel.to_string();
    }
    let parent = match base_doc.rfind('/') {
        Some(i) => &base_doc[..i],
        None => "",
    };
    if parent.is_empty() {
        rel.to_string()
    } else {
        format!("{parent}/{rel}")
    }
}

fn fingerprint(url: &str, model: &str, params: &HashMap<String, Value>) -> String {
    let mut keys: Vec<_> = params.keys().cloned().collect();
    keys.sort();
    let mut parts = vec![url.to_string(), model.to_string()];
    for k in keys {
        let v = params.get(&k).map(|v| format!("{v:?}")).unwrap_or_default();
        parts.push(format!("{k}={v}"));
    }
    parts.join("|")
}

/// Eval-cache key: stable nested_key plus host animation samples (not identity).
fn eval_cache_key(
    nested_key: &str,
    external: &HashMap<String, Value>,
    scoped: &HashMap<String, HashMap<String, Value>>,
) -> String {
    if external.is_empty() && scoped.is_empty() {
        return nested_key.to_string();
    }
    let mut keys: Vec<_> = external.keys().cloned().collect();
    keys.sort();
    let mut parts = vec![nested_key.to_string(), "@anim".into()];
    for k in keys {
        let v = external
            .get(&k)
            .map(|v| format!("{v:?}"))
            .unwrap_or_default();
        parts.push(format!("{k}={v}"));
    }
    let mut gids: Vec<_> = scoped.keys().cloned().collect();
    gids.sort();
    for gid in gids {
        let Some(map) = scoped.get(&gid) else {
            continue;
        };
        let mut pk: Vec<_> = map.keys().cloned().collect();
        pk.sort();
        for k in pk {
            let v = map.get(&k).map(|v| format!("{v:?}")).unwrap_or_default();
            parts.push(format!("{gid}.{k}={v}"));
        }
    }
    parts.join("|")
}

fn model_exists(doc: &Document, model_id: &str) -> bool {
    fn walk(el: &Element, model_id: &str) -> bool {
        if el.ns == Namespace::S3dx && el.name == "model" && el.id() == Some(model_id) {
            return true;
        }
        for c in &el.children {
            if let Node::Element(ch) = c {
                if walk(ch, model_id) {
                    return true;
                }
            }
        }
        false
    }
    walk(&doc.root, model_id)
}

fn is_bare_fragment(href: &str) -> bool {
    href.starts_with('#') && !href.contains(':') && href.matches('/').count() == 0
}

/// Evaluate one `<s3dx:svg3dx>` element into a leaf reference instruction.
pub fn eval_svg3dx_ref(
    el: &Element,
    parent_ns: &str,
    scope: &mut ParamScope,
    parent_xf: Mat4x3,
    path: &mut PathCtx,
    warnings: &mut Vec<String>,
) -> Vec<GeometryInstruction> {
    push_element_scope(scope, el);
    let local_xf = parse_transform_attr(el, scope, warnings);
    let xf = local_xf.then(parent_xf);
    let styles = scope.resolved_styles();
    let node_id = path.next("svg3dx");
    let el_id = el.id().map(|s| s.to_string());

    let href_trim = el.attr("href").unwrap_or("").trim().to_string();
    let model_id = el.attr("model").unwrap_or("").trim().to_string();
    let params_raw = el.attr("params").map(|s| s.to_string());

    if href_trim.is_empty() {
        warnings.push("s3dx:svg3dx missing href — skipped".into());
        scope.pop_node();
        return Vec::new();
    }
    if model_id.is_empty() {
        warnings.push("s3dx:svg3dx missing required model — skipped".into());
        scope.pop_node();
        return Vec::new();
    }
    if model_id.starts_with('#') || model_id.starts_with("url(") {
        warnings.push(format!(
            "s3dx:svg3dx model must be a bare id, not '{model_id}' — skipped"
        ));
        scope.pop_node();
        return Vec::new();
    }
    if is_bare_fragment(&href_trim) {
        warnings.push("s3dx:svg3dx href must not be a bare #id (use s3dx:use) — skipped".into());
        scope.pop_node();
        return Vec::new();
    }
    if href_trim.to_ascii_lowercase().ends_with(".svg3dxz") {
        warnings.push("s3dx:svg3dx href must not target .svg3dxz — skipped".into());
        scope.pop_node();
        return Vec::new();
    }

    let resolved = match classify_asset_href(&href_trim) {
        AssetHrefKind::Relative(p) => p,
        AssetHrefKind::DataUri => {
            warnings.push("s3dx:svg3dx data: URIs are not allowed — skipped".into());
            scope.pop_node();
            return Vec::new();
        }
        AssetHrefKind::EscapesDocumentDir => {
            warnings.push(format!(
                "s3dx:svg3dx href '{href_trim}' escapes the document directory — skipped"
            ));
            scope.pop_node();
            return Vec::new();
        }
        AssetHrefKind::Empty => {
            warnings.push("s3dx:svg3dx missing href — skipped".into());
            scope.pop_node();
            return Vec::new();
        }
        AssetHrefKind::AbsoluteOrRemote => {
            warnings.push(format!(
                "s3dx:svg3dx absolute/remote href '{href_trim}' not loaded by core (host-only) — skipped"
            ));
            scope.pop_node();
            return Vec::new();
        }
    };

    let Some(ctx_rc) = nest_ctx() else {
        warnings.push(
            "s3dx:svg3dx: no nest context (provide EvalOptions.nested_documents) — skipped".into(),
        );
        scope.pop_node();
        return Vec::new();
    };

    let params_map = match params_raw.as_deref() {
        Some(raw) => parse_params_attr(raw, scope, warnings),
        None => HashMap::new(),
    };

    let child_url = {
        let ctx = ctx_rc.borrow();
        join_doc_relative(&ctx.current_doc_path, &resolved)
    };

    // nested_key identity = URL + model + instance params only (stable across clock).
    let fp = fingerprint(&child_url, &model_id, &params_map);

    // Host clock samples for this recipe; instance `params` pin over them.
    let (mut child_external, child_scoped) = {
        let ctx = ctx_rc.borrow();
        (
            ctx.nested_external
                .get(&child_url)
                .cloned()
                .unwrap_or_default(),
            ctx.nested_scoped
                .get(&child_url)
                .cloned()
                .unwrap_or_default(),
        )
    };
    for (k, v) in &params_map {
        child_external.insert(k.clone(), v.clone());
    }
    let cache_key = eval_cache_key(&fp, &child_external, &child_scoped);

    // Fast path: same identity + animation samples already evaluated
    {
        let ctx = ctx_rc.borrow();
        if ctx.eval_cache.contains_key(&cache_key) {
            drop(ctx);
            let mut ctx = ctx_rc.borrow_mut();
            if let Some(r) = ctx.eval_cache.get(&cache_key).cloned() {
                // Always refresh — a prior insert may be from a different sample.
                ctx.nested_results.insert(fp.clone(), r);
            }
            scope.pop_node();
            return vec![GeometryInstruction::Svg3dxRef {
                node_id,
                id: el_id,
                href: child_url,
                model: model_id,
                nested_key: fp,
                styles,
                transform: xf,
            }];
        }
    }

    // Depth / cycle / load / parse
    let prep = {
        let mut ctx = ctx_rc.borrow_mut();
        if ctx.depth >= MAX_NEST_DEPTH {
            Err(format!(
                "s3dx:svg3dx nesting depth exceeds {MAX_NEST_DEPTH} — skipped"
            ))
        } else if ctx.stack.iter().any(|u| u == &child_url) {
            Err(format!(
                "s3dx:svg3dx cycle detected at '{child_url}' — skipped"
            ))
        } else if !ctx.parse_cache.contains_key(&child_url) {
            let Some(xml) = ctx.documents.get(&child_url).cloned() else {
                return {
                    drop(ctx);
                    warnings.push(format!(
                        "s3dx:svg3dx failed to load '{child_url}' — skipped"
                    ));
                    scope.pop_node();
                    Vec::new()
                };
            };
            match parse_xml(&xml) {
                Ok(doc) => {
                    *ctx.parse_counts.entry(child_url.clone()).or_insert(0) += 1;
                    if !doc.svg3d || !is_s3dx_namespace(&doc.s3dx_ns) {
                        Err(format!(
                            "s3dx:svg3dx child '{child_url}' does not enable matching 3D namespace — skipped"
                        ))
                    } else if doc.s3dx_ns != parent_ns {
                        Err(format!(
                            "s3dx:svg3dx child '{child_url}' namespace '{}' does not match parent '{parent_ns}' — skipped",
                            doc.s3dx_ns
                        ))
                    } else {
                        ctx.parse_cache.insert(child_url.clone(), doc);
                        Ok(())
                    }
                }
                Err(e) => Err(format!(
                    "s3dx:svg3dx failed to parse '{child_url}': {e} — skipped"
                )),
            }
        } else if ctx
            .parse_cache
            .get(&child_url)
            .is_some_and(|d| d.s3dx_ns != parent_ns)
        {
            Err(format!(
                "s3dx:svg3dx child '{child_url}' namespace does not match parent '{parent_ns}' — skipped"
            ))
        } else {
            Ok(())
        }
    };

    if let Err(msg) = prep {
        warnings.push(msg);
        scope.pop_node();
        return Vec::new();
    }

    {
        let ctx = ctx_rc.borrow();
        if !ctx
            .parse_cache
            .get(&child_url)
            .is_some_and(|d| model_exists(d, &model_id))
        {
            drop(ctx);
            warnings.push(format!(
                "s3dx:svg3dx model '{model_id}' not found in '{child_url}' — skipped"
            ));
            scope.pop_node();
            return Vec::new();
        }
    }

    let (prev_path, prev_depth) = {
        let mut ctx = ctx_rc.borrow_mut();
        ctx.stack.push(child_url.clone());
        let prev_path = std::mem::replace(&mut ctx.current_doc_path, child_url.clone());
        let prev_depth = ctx.depth;
        ctx.depth = prev_depth + 1;
        (prev_path, prev_depth)
    };

    let child_doc = ctx_rc.borrow().parse_cache.get(&child_url).cloned();
    let child_result = if let Some(doc) = child_doc {
        let opts = EvalOptions {
            external: child_external,
            scoped: child_scoped,
            model: Some(model_id.clone()),
            ..EvalOptions::default()
        };
        match evaluate_document(&doc, opts) {
            Ok(mut r) => {
                for w in &r.warnings {
                    warnings.push(format!("s3dx:svg3dx '{child_url}': {w}"));
                }
                let mut ctx = ctx_rc.borrow_mut();
                for (k, v) in std::mem::take(&mut r.nested) {
                    ctx.nested_results.insert(k, v);
                }
                Some(r)
            }
            Err(e) => {
                warnings.push(format!(
                    "s3dx:svg3dx evaluate '{child_url}': {e} — skipped"
                ));
                None
            }
        }
    } else {
        None
    };

    {
        let mut ctx = ctx_rc.borrow_mut();
        ctx.stack.pop();
        ctx.current_doc_path = prev_path;
        ctx.depth = prev_depth;
    }

    let Some(result) = child_result else {
        scope.pop_node();
        return Vec::new();
    };

    {
        let mut ctx = ctx_rc.borrow_mut();
        ctx.eval_cache.insert(cache_key, result.clone());
        ctx.nested_results.insert(fp.clone(), result);
    }

    scope.pop_node();
    vec![GeometryInstruction::Svg3dxRef {
        node_id,
        id: el_id,
        href: child_url,
        model: model_id,
        nested_key: fp,
        styles,
        transform: xf,
    }]
}
