use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

use crate::diff::{all_added, diff_instructions, NodeChange};
use crate::error::{Error, Result};
use crate::error::Warning;
use crate::eval::{
    evaluate_document, resolve_host_attr, EvalBatch, EvalOptions, EvalPhase, ProgressiveEvalState,
};
use crate::instruction::EvaluationResult;
use crate::params::{filter_external_params, is_direct_param_value, Value};
use crate::parser::{parse_xml, Document};

/// Declared custom property discovered in the document (class rules / inline).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ParamDesc {
    pub name: String,
    pub default: Option<Value>,
    /// Class names / `:root` that declare this property (if any).
    pub sources: Vec<String>,
    /// True only for direct `:root` literals — the only keys hosts may pass externally.
    #[serde(default)]
    pub external: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct UpdateResult {
    pub revision: u64,
    pub result: EvaluationResult,
    pub changes: Vec<NodeChange>,
    pub changed_params: Vec<String>,
    /// Current external parameter snapshot (normalized keys without `--`).
    pub params: IndexMap<String, Value>,
}

/// Parsed document session: mutate external params / model and re-evaluate with diffs.
pub struct DocumentSession {
    source: String,
    doc: Document,
    external: HashMap<String, Value>,
    /// Group-scoped custom-property overrides (`id` → bare name → value).
    scoped: HashMap<String, HashMap<String, Value>>,
    model: Option<String>,
    retain_inactive: bool,
    extra_defs: Vec<String>,
    /// Root-relative nested recipe XML map for `<s3dx:svg3dx>`.
    nested_documents: HashMap<String, String>,
    /// Host animation samples for nested recipes (`url` → bare name → value).
    nested_external: HashMap<String, HashMap<String, Value>>,
    /// Group-scoped animation samples per nested recipe URL.
    nested_scoped: HashMap<String, HashMap<String, HashMap<String, Value>>>,
    last: Option<EvaluationResult>,
    revision: u64,
    /// In-flight progressive evaluate after parse/reload (None when idle).
    progressive: Option<ProgressiveEvalState>,
}

impl DocumentSession {
    fn new_parsed(
        input: &str,
        doc: Document,
        params: HashMap<String, Value>,
        model: Option<String>,
    ) -> Self {
        Self {
            source: input.to_string(),
            doc,
            external: normalize_param_map(params),
            scoped: HashMap::new(),
            model,
            retain_inactive: false,
            extra_defs: Vec::new(),
            nested_documents: HashMap::new(),
            nested_external: HashMap::new(),
            nested_scoped: HashMap::new(),
            last: None,
            revision: 0,
            progressive: None,
        }
    }

    /// Provide nested recipe sources (root-relative path → XML text).
    pub fn set_nested_documents(&mut self, docs: HashMap<String, String>) {
        self.nested_documents = docs;
    }

    /// Store nested-recipe animation samples without re-evaluating.
    /// Call `set_params` / `evaluate` afterward. Instance `params` still win.
    pub fn replace_nested_anim_params(
        &mut self,
        external: HashMap<String, HashMap<String, Value>>,
        scoped: HashMap<String, HashMap<String, HashMap<String, Value>>>,
    ) {
        self.nested_external = normalize_nested_external(external);
        self.nested_scoped = normalize_nested_scoped(scoped);
    }

    /// Parse and evaluate. First update lists every node as Added.
    pub fn open(input: &str) -> Result<(Self, UpdateResult)> {
        let doc = parse_xml(input)?;
        let mut session = Self::new_parsed(input, doc, HashMap::new(), None);
        let update = session.evaluate_internal(Vec::new(), true)?;
        Ok((session, update))
    }

    pub fn open_with(
        input: &str,
        params: HashMap<String, Value>,
        model: Option<String>,
    ) -> Result<(Self, UpdateResult)> {
        let doc = parse_xml(input)?;
        let mut session = Self::new_parsed(input, doc, params, model);
        let update = session.evaluate_internal(Vec::new(), true)?;
        Ok((session, update))
    }

    /// Parse the document and start progressive evaluation (no batches yet).
    /// Call [`Self::next_eval_batch`] until a `Done` phase, then
    /// [`Self::finish_progressive`].
    pub fn begin_open_progressive(
        input: &str,
        params: HashMap<String, Value>,
        model: Option<String>,
    ) -> Result<Self> {
        Self::begin_open_progressive_with(input, params, model, false, Vec::new())
    }

    pub fn begin_open_progressive_with(
        input: &str,
        params: HashMap<String, Value>,
        model: Option<String>,
        retain_inactive: bool,
        extra_defs: Vec<String>,
    ) -> Result<Self> {
        Self::begin_open_progressive_full(
            input,
            params,
            model,
            retain_inactive,
            extra_defs,
            HashMap::new(),
        )
    }

    /// Progressive open with an optional nested recipe map for `<s3dx:svg3dx>`.
    pub fn begin_open_progressive_full(
        input: &str,
        params: HashMap<String, Value>,
        model: Option<String>,
        retain_inactive: bool,
        extra_defs: Vec<String>,
        nested_documents: HashMap<String, String>,
    ) -> Result<Self> {
        let doc = parse_xml(input)?;
        let mut session = Self::new_parsed(input, doc, params, model);
        session.retain_inactive = retain_inactive;
        session.extra_defs = extra_defs;
        session.nested_documents = nested_documents;
        session.start_progressive()?;
        Ok(session)
    }

    /// Re-parse and start progressive evaluation (text reload).
    pub fn begin_reload_progressive(&mut self, input: &str) -> Result<()> {
        self.doc = parse_xml(input)?;
        self.source = input.to_string();
        let (kept, _) = filter_external_params(&self.doc, std::mem::take(&mut self.external));
        self.external = kept;
        self.last = None;
        self.start_progressive()
    }

    fn start_progressive(&mut self) -> Result<()> {
        let state = ProgressiveEvalState::begin(
            &self.doc,
            EvalOptions {
                external: self.external.clone(),
                scoped: self.scoped.clone(),
                model: self.model.clone(),
                retain_inactive: self.retain_inactive,
                extra_defs: self.extra_defs.clone(),
                nested_documents: self.nested_documents.clone(),
                nested_external: self.nested_external.clone(),
                nested_scoped: self.nested_scoped.clone(),
            },
        )?;
        self.progressive = Some(state);
        Ok(())
    }

    /// Active progressive evaluation models (available after begin_*_progressive).
    pub fn progressive_models(&self) -> Option<&[crate::instruction::ModelDesc]> {
        self.progressive.as_ref().map(|s| s.models())
    }

    pub fn progressive_materials(&self) -> Option<&[crate::instruction::MaterialDesc]> {
        self.progressive.as_ref().map(|s| s.materials())
    }

    pub fn progressive_textures(&self) -> Option<&[crate::instruction::TextureDesc]> {
        self.progressive.as_ref().map(|s| s.textures())
    }

    pub fn progressive_warnings(&self) -> Option<&[String]> {
        self.progressive.as_ref().map(|s| s.warnings())
    }

    /// Planned batch count for the in-flight progressive evaluation.
    pub fn progressive_total_hint(&self) -> Option<usize> {
        self.progressive.as_ref().map(|s| s.total_hint())
    }

    /// Next progressive batch, or `None` if idle / already finished.
    pub fn next_eval_batch(&mut self) -> Result<Option<EvalBatch>> {
        let Some(state) = self.progressive.as_mut() else {
            return Ok(None);
        };
        let batch = state.next_batch(&self.doc)?;
        if matches!(
            batch.as_ref().map(|b| b.phase),
            Some(EvalPhase::Done)
        ) {
            // Keep state until finish_progressive consumes the result.
        }
        Ok(batch)
    }

    /// Complete progressive open/reload into an [`UpdateResult`] (all-Added on first).
    pub fn finish_progressive(&mut self) -> Result<UpdateResult> {
        let mut state = self
            .progressive
            .take()
            .ok_or_else(|| Error::Internal("no progressive evaluation in progress".into()))?;
        if !state.is_finished() {
            state.finalize(&self.doc)?;
        }
        let result = state
            .take_result()
            .ok_or_else(|| Error::Internal("progressive eval missing result".into()))?;
        self.commit_result(result, Vec::new(), true)
    }

    /// Progressive evaluate helper: run `on_batch` for each unit then finish.
    pub fn open_progressive(
        input: &str,
        params: HashMap<String, Value>,
        model: Option<String>,
        on_batch: impl FnMut(&EvalBatch) -> bool,
    ) -> Result<(Self, UpdateResult)> {
        Self::open_progressive_with(input, params, model, false, Vec::new(), on_batch)
    }

    pub fn open_progressive_with(
        input: &str,
        params: HashMap<String, Value>,
        model: Option<String>,
        retain_inactive: bool,
        extra_defs: Vec<String>,
        mut on_batch: impl FnMut(&EvalBatch) -> bool,
    ) -> Result<(Self, UpdateResult)> {
        let mut session = Self::begin_open_progressive_with(
            input,
            params,
            model,
            retain_inactive,
            extra_defs,
        )?;
        while let Some(batch) = session.next_eval_batch()? {
            let stop = on_batch(&batch);
            if batch.phase == EvalPhase::Done || stop {
                break;
            }
        }
        let update = session.finish_progressive()?;
        Ok((session, update))
    }

    /// When true, skipped if/if-not branches stay in the result as `inactive` groups.
    pub fn set_retain_inactive(&mut self, retain: bool) -> Result<UpdateResult> {
        self.retain_inactive = retain;
        self.evaluate_internal(Vec::new(), true)
    }

    /// Replace on-demand extra defs group ids (beyond the active model's uses).
    pub fn set_extra_defs(&mut self, ids: Vec<String>) -> Result<UpdateResult> {
        self.extra_defs = ids;
        self.evaluate_internal(Vec::new(), true)
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn result(&self) -> Option<&EvaluationResult> {
        self.last.as_ref()
    }

    pub fn params(&self) -> &HashMap<String, Value> {
        &self.external
    }

    pub fn model(&self) -> Option<&str> {
        self.model.as_deref()
    }

    /// Replace the entire external parameter map and re-evaluate.
    /// Keys outside the `:root` direct-literal whitelist are ignored (evaluation warnings).
    pub fn set_params(&mut self, params: HashMap<String, Value>) -> Result<UpdateResult> {
        let next = normalize_param_map(params);
        let changed = param_keys_changed(&self.external, &next);
        self.external = next;
        self.evaluate_internal(changed, false)
    }

    /// Replace group-scoped custom-property overrides (no re-eval).
    /// Call `set_params` / `evaluate` afterward to apply.
    pub fn replace_scoped_params(&mut self, scoped: HashMap<String, HashMap<String, Value>>) {
        self.scoped = normalize_scoped_map(scoped);
    }

    /// Nested animation sample maps currently stored on the session.
    pub fn nested_anim_external(&self) -> &HashMap<String, HashMap<String, Value>> {
        &self.nested_external
    }

    /// Replace group-scoped overrides and re-evaluate.
    pub fn set_scoped_params(
        &mut self,
        scoped: HashMap<String, HashMap<String, Value>>,
    ) -> Result<UpdateResult> {
        self.scoped = normalize_scoped_map(scoped);
        self.evaluate_internal(Vec::new(), false)
    }

    /// Merge external parameters (overwrite keys) and re-evaluate.
    /// Keys outside the `:root` direct-literal whitelist are ignored (evaluation warnings).
    pub fn patch_params(&mut self, patch: HashMap<String, Value>) -> Result<UpdateResult> {
        let patch = normalize_param_map(patch);
        let mut changed: Vec<String> = patch.keys().cloned().collect();
        changed.sort();
        for (k, v) in patch {
            self.external.insert(k, v);
        }
        self.evaluate_internal(changed, false)
    }

    pub fn clear_param(&mut self, name: &str) -> Result<UpdateResult> {
        let key = normalize_param_key(name);
        let changed = if self.external.remove(&key).is_some() {
            vec![key]
        } else {
            Vec::new()
        };
        self.evaluate_internal(changed, false)
    }

    pub fn set_model(&mut self, model: Option<String>) -> Result<UpdateResult> {
        self.model = model;
        self.evaluate_internal(Vec::new(), false)
    }

    /// Re-parse document text (studio edits) and diff against the previous
    /// evaluation when one exists. Keeps `last` so transform / param patches
    /// can emit `Updated` instead of wiping the scene as all-Added.
    pub fn reload(&mut self, input: &str) -> Result<UpdateResult> {
        self.progressive = None;
        self.doc = parse_xml(input)?;
        self.source = input.to_string();
        let (kept, _) = filter_external_params(&self.doc, std::mem::take(&mut self.external));
        self.external = kept;
        self.evaluate_internal(Vec::new(), false)
    }

    /// Force re-evaluation with current params/model.
    pub fn evaluate(&mut self) -> Result<UpdateResult> {
        self.evaluate_internal(Vec::new(), false)
    }

    /// Resolve an attribute string in this session's document-root param scope
    /// (external overrides included). Does not read or modify metadata nodes.
    ///
    /// Intended for hosts evaluating expression-capable vendor metadata fields.
    pub fn resolve_attr_value(&self, raw: &str) -> std::result::Result<Value, Warning> {
        resolve_host_attr(&self.doc, self.external.clone(), raw)
    }

    /// Custom properties declared in `:root` / class rules (and root inline style if present).
    /// `external == true` only for direct `:root` literals (the host-overridable set).
    pub fn declared_params(&self) -> Vec<ParamDesc> {
        let mut map: IndexMap<String, ParamDesc> = IndexMap::new();
        for (class, props) in &self.doc.class_rules {
            for (css_name, raw) in props {
                let Some(name) = css_name.strip_prefix("--") else {
                    continue;
                };
                let external = class == ":root" && is_direct_param_value(raw);
                let entry = map.entry(name.to_string()).or_insert_with(|| ParamDesc {
                    name: name.to_string(),
                    default: Some(Value::parse_literal(raw)),
                    sources: Vec::new(),
                    external: false,
                });
                if !entry.sources.iter().any(|s| s == class) {
                    entry.sources.push(class.clone());
                }
                if external {
                    entry.external = true;
                    entry.default = Some(Value::parse_literal(raw));
                }
            }
        }
        if let Some(style) = self.doc.root.attr("style") {
            for decl in style.split(';') {
                let decl = decl.trim();
                if let Some((name, value)) = decl.split_once(':') {
                    let name = name.trim();
                    if let Some(prop) = name.strip_prefix("--") {
                        let raw = value.trim();
                        map.entry(prop.to_string()).or_insert_with(|| ParamDesc {
                            name: prop.to_string(),
                            default: Some(Value::parse_literal(raw)),
                            sources: vec!["svg".into()],
                            external: false,
                        });
                    }
                }
            }
        }
        map.into_values().collect()
    }

    fn evaluate_internal(
        &mut self,
        changed_params: Vec<String>,
        force_all_added: bool,
    ) -> Result<UpdateResult> {
        self.progressive = None;
        let result = evaluate_document(
            &self.doc,
            EvalOptions {
                external: self.external.clone(),
                scoped: self.scoped.clone(),
                model: self.model.clone(),
                retain_inactive: self.retain_inactive,
                extra_defs: self.extra_defs.clone(),
                nested_documents: self.nested_documents.clone(),
                nested_external: self.nested_external.clone(),
                nested_scoped: self.nested_scoped.clone(),
            },
        )?;
        self.commit_result(result, changed_params, force_all_added)
    }

    fn commit_result(
        &mut self,
        result: EvaluationResult,
        changed_params: Vec<String>,
        force_all_added: bool,
    ) -> Result<UpdateResult> {
        // Keep only whitelist keys in the session snapshot (rejected keys already warned).
        let (kept, _) = filter_external_params(&self.doc, std::mem::take(&mut self.external));
        self.external = kept;

        let changes = if force_all_added || self.last.is_none() {
            all_added(&result.instructions)
        } else {
            diff_instructions(
                &self.last.as_ref().unwrap().instructions,
                &result.instructions,
            )
        };

        self.revision = self.revision.saturating_add(1);
        self.last = Some(result.clone());

        let mut params = IndexMap::new();
        let mut keys: Vec<_> = self.external.keys().cloned().collect();
        keys.sort();
        for k in keys {
            if let Some(v) = self.external.get(&k) {
                params.insert(k, v.clone());
            }
        }

        Ok(UpdateResult {
            revision: self.revision,
            result,
            changes,
            changed_params,
            params,
        })
    }
}

fn normalize_param_key(name: &str) -> String {
    name.trim()
        .trim_start_matches('-')
        .trim_start_matches('-')
        .to_string()
}

fn normalize_param_map(params: HashMap<String, Value>) -> HashMap<String, Value> {
    params
        .into_iter()
        .map(|(k, v)| (normalize_param_key(&k), v))
        .collect()
}

fn normalize_nested_external(
    nested: HashMap<String, HashMap<String, Value>>,
) -> HashMap<String, HashMap<String, Value>> {
    nested
        .into_iter()
        .filter(|(url, _)| !url.trim().is_empty())
        .map(|(url, params)| (url, normalize_param_map(params)))
        .collect()
}

fn normalize_nested_scoped(
    nested: HashMap<String, HashMap<String, HashMap<String, Value>>>,
) -> HashMap<String, HashMap<String, HashMap<String, Value>>> {
    nested
        .into_iter()
        .filter(|(url, _)| !url.trim().is_empty())
        .map(|(url, scoped)| (url, normalize_scoped_map(scoped)))
        .collect()
}

fn normalize_scoped_map(
    scoped: HashMap<String, HashMap<String, Value>>,
) -> HashMap<String, HashMap<String, Value>> {
    scoped
        .into_iter()
        .filter(|(id, _)| !id.is_empty())
        .map(|(id, props)| (id, normalize_param_map(props)))
        .collect()
}

fn param_keys_changed(
    prev: &HashMap<String, Value>,
    next: &HashMap<String, Value>,
) -> Vec<String> {
    let mut keys: Vec<String> = prev.keys().chain(next.keys()).cloned().collect();
    keys.sort();
    keys.dedup();
    keys.into_iter()
        .filter(|k| prev.get(k) != next.get(k))
        .collect()
}

/// Serialize an [`UpdateResult`] to JSON.
pub fn update_to_json(update: &UpdateResult) -> Result<String> {
    serde_json::to_string_pretty(update).map_err(|e| Error::Internal(e.to_string()))
}
