//! wasm-bindgen exports for browser / three.js hosts.

use std::collections::HashMap;

use svg3dx_core::{
    open_document_bytes, open_svg3dxz, optimize_xml_with, parse_and_evaluate_with, serialize_xml,
    to_json, update_to_json, write_svg3dxz, DocumentSession, EvalOptions, OptimizeOptions,
    Svg3dxPackage, UpdateResult, Value,
};
use wasm_bindgen::prelude::*;

fn parse_optimize_options(options_json: Option<&str>) -> Result<OptimizeOptions, JsValue> {
    match options_json.map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(OptimizeOptions::default()),
        Some(raw) => serde_json::from_str(raw)
            .map_err(|e| JsValue::from_str(&format!("invalid optimize options: {e}"))),
    }
}

/// Optimize an svg3dx document (parse → official optimize → serialize).
/// `options_json` is optional camelCase JSON matching `OptimizeOptions`
/// (missing fields default to true). Returns JSON: `{ xml, stats, changed }`.
#[wasm_bindgen(js_name = optimizeXml)]
pub fn optimize_xml_js(
    input: &str,
    options_json: Option<String>,
) -> Result<String, JsValue> {
    let opts = parse_optimize_options(options_json.as_deref())?;
    let (xml, stats) =
        optimize_xml_with(input, &opts).map_err(|e| JsValue::from_str(&e.to_string()))?;
    let changed = stats.changed();
    let payload = serde_json::json!({
        "xml": xml,
        "stats": {
            "removedUses": stats.removed_uses,
            "removedGroups": stats.removed_groups,
            "removedContainers": stats.removed_containers,
            "removedMaterials": stats.removed_materials,
            "removedTextures": stats.removed_textures,
            "removedParams": stats.removed_params,
            "removedStyles": stats.removed_styles,
            "removedClassAttrs": stats.removed_class_attrs,
            "removedFormAttrs": stats.removed_form_attrs,
        },
        "changed": changed,
    });
    serde_json::to_string(&payload).map_err(|e| JsValue::from_str(&e.to_string()))
}

/// Parse then serialize (pretty DOM round-trip) without optimize.
/// Returns JSON `{"xml":"..."}` (same shape as the C ABI `svg3dx_serialize_xml`).
#[wasm_bindgen(js_name = serializeXml)]
pub fn serialize_xml_js(input: &str) -> Result<String, JsValue> {
    let doc = svg3dx_core::parse_xml(input).map_err(|e| JsValue::from_str(&e.to_string()))?;
    let payload = serde_json::json!({ "xml": serialize_xml(&doc) });
    serde_json::to_string(&payload).map_err(|e| JsValue::from_str(&e.to_string()))
}

#[wasm_bindgen]
pub fn parse_svg3dx(input: &str) -> Result<JsValue, JsValue> {
    let result = parse_and_evaluate_with(input, EvalOptions::default())
        .map_err(|e| JsValue::from_str(&e.to_string()))?;
    serde_wasm_bindgen::to_value(&result).map_err(|e| JsValue::from_str(&e.to_string()))
}

#[wasm_bindgen]
pub fn parse_svg3dx_json(input: &str) -> Result<String, JsValue> {
    let result = parse_and_evaluate_with(input, EvalOptions::default())
        .map_err(|e| JsValue::from_str(&e.to_string()))?;
    to_json(&result).map_err(|e| JsValue::from_str(&e.to_string()))
}

/// `params` is a JSON object of string → string/number/bool.
/// `model` optionally selects `<s3dx:model id="...">`.
/// `retain_inactive` keeps skipped if/if-not branches (default false).
/// `extra_defs_json` is a JSON string array of extra named defs group ids.
/// `nested_documents_json` is a JSON object of root-relative path → recipe XML
/// for `<s3dx:svg3dx>` evaluation.
#[wasm_bindgen]
pub fn parse_svg3dx_with_params(
    input: &str,
    params_json: &str,
    model: Option<String>,
    retain_inactive: Option<bool>,
    extra_defs_json: Option<String>,
    nested_documents_json: Option<String>,
) -> Result<JsValue, JsValue> {
    let external = parse_params_json(params_json)?;
    let extra_defs = parse_string_array_json(extra_defs_json.as_deref())?;
    let nested_documents = parse_string_map_json(nested_documents_json.as_deref())?;
    let result = parse_and_evaluate_with(
        input,
        EvalOptions {
            external,
            model,
            retain_inactive: retain_inactive.unwrap_or(false),
            extra_defs,
            nested_documents,
            ..EvalOptions::default()
        },
    )
    .map_err(|e| JsValue::from_str(&e.to_string()))?;
    serde_wasm_bindgen::to_value(&result).map_err(|e| JsValue::from_str(&e.to_string()))
}

/// Persistent document session for param edits + local update diffs.
#[wasm_bindgen]
pub struct Svg3dxSession {
    inner: DocumentSession,
    last_update: Option<UpdateResult>,
}

#[wasm_bindgen]
impl Svg3dxSession {
    #[wasm_bindgen(constructor)]
    pub fn new(input: &str) -> Result<Svg3dxSession, JsValue> {
        let (inner, update) =
            DocumentSession::open(input).map_err(|e| JsValue::from_str(&e.to_string()))?;
        Ok(Self {
            inner,
            last_update: Some(update),
        })
    }

    #[wasm_bindgen(js_name = openWith)]
    pub fn open_with(
        input: &str,
        params_json: &str,
        model: Option<String>,
    ) -> Result<Svg3dxSession, JsValue> {
        let params = parse_params_json(params_json)?;
        let (inner, update) = DocumentSession::open_with(input, params, model)
            .map_err(|e| JsValue::from_str(&e.to_string()))?;
        Ok(Self {
            inner,
            last_update: Some(update),
        })
    }

    /// Parse and begin progressive evaluation. Call `nextBatch` until `phase === "done"`,
    /// then `finishProgressive`.
    /// `nested_documents_json` is optional `{ "parts/child.svg3dx": "<svg…>" }` for
    /// `<s3dx:svg3dx>` hosts.
    #[wasm_bindgen(js_name = beginOpenProgressive)]
    pub fn begin_open_progressive(
        input: &str,
        params_json: &str,
        model: Option<String>,
        retain_inactive: Option<bool>,
        extra_defs_json: Option<String>,
        nested_documents_json: Option<String>,
    ) -> Result<Svg3dxSession, JsValue> {
        let params = parse_params_json(params_json)?;
        let extra_defs = parse_string_array_json(extra_defs_json.as_deref())?;
        let nested_documents = parse_string_map_json(nested_documents_json.as_deref())?;
        let inner = DocumentSession::begin_open_progressive_full(
            input,
            params,
            model,
            retain_inactive.unwrap_or(false),
            extra_defs,
            nested_documents,
        )
        .map_err(|e| JsValue::from_str(&e.to_string()))?;
        Ok(Self {
            inner,
            last_update: None,
        })
    }

    /// Replace the nested recipe map (`path → XML`). Does not re-evaluate;
    /// call `beginReloadProgressive` / `evaluate` afterward when geometry must refresh.
    #[wasm_bindgen(js_name = setNestedDocuments)]
    pub fn set_nested_documents(&mut self, docs_json: &str) -> Result<(), JsValue> {
        let docs = parse_string_map_json(Some(docs_json))?;
        self.inner.set_nested_documents(docs);
        Ok(())
    }

    /// Models for the in-flight progressive evaluation (empty array if idle).
    #[wasm_bindgen(js_name = progressiveModels)]
    pub fn progressive_models(&self) -> Result<JsValue, JsValue> {
        let models = self.inner.progressive_models().unwrap_or(&[]);
        serde_wasm_bindgen::to_value(models).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    #[wasm_bindgen(js_name = progressiveMaterials)]
    pub fn progressive_materials(&self) -> Result<JsValue, JsValue> {
        let materials = self.inner.progressive_materials().unwrap_or(&[]);
        serde_wasm_bindgen::to_value(materials).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    #[wasm_bindgen(js_name = progressiveTextures)]
    pub fn progressive_textures(&self) -> Result<JsValue, JsValue> {
        let textures = self.inner.progressive_textures().unwrap_or(&[]);
        serde_wasm_bindgen::to_value(textures).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    #[wasm_bindgen(js_name = progressiveWarnings)]
    pub fn progressive_warnings(&self) -> Result<JsValue, JsValue> {
        let warnings = self.inner.progressive_warnings().unwrap_or(&[]);
        serde_wasm_bindgen::to_value(warnings).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// Planned batch count, or `undefined` when idle.
    #[wasm_bindgen(js_name = progressiveTotalHint)]
    pub fn progressive_total_hint(&self) -> Option<f64> {
        self.inner
            .progressive_total_hint()
            .map(|n| n as f64)
    }

    /// Next evaluation batch as a JS object, or `null` when idle.
    #[wasm_bindgen(js_name = nextBatch)]
    pub fn next_batch(&mut self) -> Result<JsValue, JsValue> {
        match self
            .inner
            .next_eval_batch()
            .map_err(|e| JsValue::from_str(&e.to_string()))?
        {
            Some(batch) => serde_wasm_bindgen::to_value(&batch)
                .map_err(|e| JsValue::from_str(&e.to_string())),
            None => Ok(JsValue::NULL),
        }
    }

    /// Finish progressive open/reload and return the [`UpdateResult`].
    #[wasm_bindgen(js_name = finishProgressive)]
    pub fn finish_progressive(&mut self) -> Result<JsValue, JsValue> {
        let update = self
            .inner
            .finish_progressive()
            .map_err(|e| JsValue::from_str(&e.to_string()))?;
        self.store_update(update)
    }

    /// Re-parse and start progressive evaluation (document text changed).
    #[wasm_bindgen(js_name = beginReloadProgressive)]
    pub fn begin_reload_progressive(&mut self, input: &str) -> Result<(), JsValue> {
        self.inner
            .begin_reload_progressive(input)
            .map_err(|e| JsValue::from_str(&e.to_string()))?;
        self.last_update = None;
        Ok(())
    }

    /// Convenience: parse + progressive eval, invoking `on_batch(batch)` for each unit.
    /// Still runs synchronously on the calling thread (prefer `nextBatch` + rAF to yield).
    #[wasm_bindgen(js_name = openWithProgressive)]
    pub fn open_with_progressive(
        input: &str,
        params_json: &str,
        model: Option<String>,
        on_batch: &js_sys::Function,
    ) -> Result<Svg3dxSession, JsValue> {
        let params = parse_params_json(params_json)?;
        let (inner, update) = DocumentSession::open_progressive(
            input,
            params,
            model,
            |batch| {
                let Ok(js) = serde_wasm_bindgen::to_value(batch) else {
                    return true;
                };
                match on_batch.call1(&JsValue::NULL, &js) {
                    Ok(v) => v.is_truthy(),
                    Err(_) => true,
                }
            },
        )
        .map_err(|e| JsValue::from_str(&e.to_string()))?;
        Ok(Self {
            inner,
            last_update: Some(update),
        })
    }

    #[wasm_bindgen(js_name = setParams)]
    pub fn set_params(&mut self, params_json: &str) -> Result<JsValue, JsValue> {
        let params = parse_params_json(params_json)?;
        let update = self
            .inner
            .set_params(params)
            .map_err(|e| JsValue::from_str(&e.to_string()))?;
        self.store_update(update)
    }

    #[wasm_bindgen(js_name = patchParams)]
    pub fn patch_params(&mut self, params_json: &str) -> Result<JsValue, JsValue> {
        let params = parse_params_json(params_json)?;
        let update = self
            .inner
            .patch_params(params)
            .map_err(|e| JsValue::from_str(&e.to_string()))?;
        self.store_update(update)
    }

    /// Store group-scoped custom-property overrides without re-evaluating.
    /// Pass a JSON object: `{ "groupId": { "yaw": 45 } }`.
    #[wasm_bindgen(js_name = replaceScopedParams)]
    pub fn replace_scoped_params(&mut self, scoped_json: &str) -> Result<(), JsValue> {
        let scoped = parse_scoped_params_json(scoped_json)?;
        self.inner.replace_scoped_params(scoped);
        Ok(())
    }

    /// Store nested-recipe animation samples without re-evaluating.
    /// `external_json`: `{ "parts/child.svg3dx": { "H": 120 } }`
    /// `scoped_json`: `{ "parts/child.svg3dx": { "groupId": { "yaw": 45 } } }`
    #[wasm_bindgen(js_name = replaceNestedAnimParams)]
    pub fn replace_nested_anim_params(
        &mut self,
        external_json: &str,
        scoped_json: &str,
    ) -> Result<(), JsValue> {
        let external = parse_nested_external_json(external_json)?;
        let scoped = parse_nested_scoped_json(scoped_json)?;
        self.inner.replace_nested_anim_params(external, scoped);
        Ok(())
    }

    /// Replace group-scoped overrides and re-evaluate.
    #[wasm_bindgen(js_name = setScopedParams)]
    pub fn set_scoped_params(&mut self, scoped_json: &str) -> Result<JsValue, JsValue> {
        let scoped = parse_scoped_params_json(scoped_json)?;
        let update = self
            .inner
            .set_scoped_params(scoped)
            .map_err(|e| JsValue::from_str(&e.to_string()))?;
        self.store_update(update)
    }

    #[wasm_bindgen(js_name = clearParam)]
    pub fn clear_param(&mut self, name: &str) -> Result<JsValue, JsValue> {
        let update = self
            .inner
            .clear_param(name)
            .map_err(|e| JsValue::from_str(&e.to_string()))?;
        self.store_update(update)
    }

    #[wasm_bindgen(js_name = setModel)]
    pub fn set_model(&mut self, model: Option<String>) -> Result<JsValue, JsValue> {
        let update = self
            .inner
            .set_model(model)
            .map_err(|e| JsValue::from_str(&e.to_string()))?;
        self.store_update(update)
    }

    /// Keep skipped if/if-not branches as `inactive` groups (re-evaluates).
    #[wasm_bindgen(js_name = setRetainInactive)]
    pub fn set_retain_inactive(&mut self, retain: bool) -> Result<JsValue, JsValue> {
        let update = self
            .inner
            .set_retain_inactive(retain)
            .map_err(|e| JsValue::from_str(&e.to_string()))?;
        self.store_update(update)
    }

    /// On-demand extra named defs group ids (JSON string array).
    #[wasm_bindgen(js_name = setExtraDefs)]
    pub fn set_extra_defs(&mut self, extra_defs_json: &str) -> Result<JsValue, JsValue> {
        let ids = parse_string_array_json(Some(extra_defs_json))?;
        let update = self
            .inner
            .set_extra_defs(ids)
            .map_err(|e| JsValue::from_str(&e.to_string()))?;
        self.store_update(update)
    }

    pub fn reload(&mut self, input: &str) -> Result<JsValue, JsValue> {
        let update = self
            .inner
            .reload(input)
            .map_err(|e| JsValue::from_str(&e.to_string()))?;
        self.store_update(update)
    }

    pub fn evaluate(&mut self) -> Result<JsValue, JsValue> {
        let update = self
            .inner
            .evaluate()
            .map_err(|e| JsValue::from_str(&e.to_string()))?;
        self.store_update(update)
    }

    /// Resolve an attribute expression in the document-root param scope.
    /// Returns `{ ok: true, value }` or `{ ok: false, warning }` — never throws on
    /// expression failure (hosts may show the raw string instead).
    #[wasm_bindgen(js_name = resolveAttr)]
    pub fn resolve_attr(&self, raw: &str) -> Result<JsValue, JsValue> {
        let payload = match self.inner.resolve_attr_value(raw) {
            Ok(value) => serde_json::json!({ "ok": true, "value": value }),
            Err(w) => serde_json::json!({
                "ok": false,
                "warning": w.message,
            }),
        };
        serde_wasm_bindgen::to_value(&payload).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    #[wasm_bindgen(js_name = revision)]
    pub fn revision(&self) -> u64 {
        self.inner.revision()
    }

    /// Last [`UpdateResult`] as a JS object.
    #[wasm_bindgen(js_name = lastUpdate)]
    pub fn last_update(&self) -> Result<JsValue, JsValue> {
        match &self.last_update {
            Some(u) => serde_wasm_bindgen::to_value(u).map_err(|e| JsValue::from_str(&e.to_string())),
            None => Ok(JsValue::NULL),
        }
    }

    /// Last update as pretty JSON (convenient for hosts that prefer strings).
    #[wasm_bindgen(js_name = lastUpdateJson)]
    pub fn last_update_json(&self) -> Result<String, JsValue> {
        match &self.last_update {
            Some(u) => update_to_json(u).map_err(|e| JsValue::from_str(&e.to_string())),
            None => Ok("null".into()),
        }
    }

    /// Full evaluation result JSON from the last update.
    #[wasm_bindgen(js_name = resultJson)]
    pub fn result_json(&self) -> Result<String, JsValue> {
        match self.inner.result() {
            Some(r) => to_json(r).map_err(|e| JsValue::from_str(&e.to_string())),
            None => Ok("null".into()),
        }
    }

    /// Declared `--*` params from class rules / root style.
    #[wasm_bindgen(js_name = declaredParams)]
    pub fn declared_params(&self) -> Result<JsValue, JsValue> {
        serde_wasm_bindgen::to_value(&self.inner.declared_params())
            .map_err(|e| JsValue::from_str(&e.to_string()))
    }

    fn store_update(&mut self, update: UpdateResult) -> Result<JsValue, JsValue> {
        let js = serde_wasm_bindgen::to_value(&update)
            .map_err(|e| JsValue::from_str(&e.to_string()))?;
        self.last_update = Some(update);
        Ok(js)
    }
}

/// Opened `.svg3dxz` / document package for JS hosts.
#[wasm_bindgen]
pub struct Svg3dxPackageHandle {
    inner: Svg3dxPackage,
}

#[wasm_bindgen]
impl Svg3dxPackageHandle {
    #[wasm_bindgen(getter = mainXml)]
    pub fn main_xml(&self) -> String {
        self.inner.main_xml.clone()
    }

    /// Relative asset paths (excludes `main.svg3dx`).
    #[wasm_bindgen(js_name = assetPaths)]
    pub fn asset_paths(&self) -> Vec<String> {
        self.inner.assets.keys().cloned().collect()
    }

    /// Raw bytes for a relative asset path, or `undefined` if missing.
    #[wasm_bindgen(js_name = assetBytes)]
    pub fn asset_bytes(&self, path: &str) -> Option<Vec<u8>> {
        self.inner.assets.get(path).cloned()
    }

    /// Write this package back to `.svg3dxz` bytes.
    pub fn write(&self) -> Result<Vec<u8>, JsValue> {
        write_svg3dxz(&self.inner).map_err(|e| JsValue::from_str(&e.to_string()))
    }
}

/// Open a `.svg3dxz` ZIP (`Uint8Array` / bytes).
#[wasm_bindgen(js_name = openSvg3dxz)]
pub fn open_svg3dxz_js(data: &[u8]) -> Result<Svg3dxPackageHandle, JsValue> {
    let inner = open_svg3dxz(data).map_err(|e| JsValue::from_str(&e.to_string()))?;
    Ok(Svg3dxPackageHandle { inner })
}

/// Open standalone `.svg3dx` UTF-8 or `.svg3dxz` ZIP.
/// `hint` is typically the file name (e.g. `model.svg3dxz`).
#[wasm_bindgen(js_name = openDocumentBytes)]
pub fn open_document_bytes_js(
    data: &[u8],
    hint: Option<String>,
) -> Result<Svg3dxPackageHandle, JsValue> {
    let inner = open_document_bytes(data, hint.as_deref())
        .map_err(|e| JsValue::from_str(&e.to_string()))?;
    Ok(Svg3dxPackageHandle { inner })
}

/// Build and write a `.svg3dxz` package.
#[wasm_bindgen]
pub struct Svg3dxPackageBuilder {
    inner: Svg3dxPackage,
}

#[wasm_bindgen]
impl Svg3dxPackageBuilder {
    #[wasm_bindgen(constructor)]
    pub fn new(main_xml: &str) -> Svg3dxPackageBuilder {
        Self {
            inner: Svg3dxPackage::new(main_xml),
        }
    }

    #[wasm_bindgen(js_name = setAsset)]
    pub fn set_asset(&mut self, path: &str, data: &[u8]) -> Result<(), JsValue> {
        self.inner
            .set_asset(path, data.to_vec())
            .map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn write(&self) -> Result<Vec<u8>, JsValue> {
        write_svg3dxz(&self.inner).map_err(|e| JsValue::from_str(&e.to_string()))
    }
}

fn parse_params_json(params_json: &str) -> Result<HashMap<String, Value>, JsValue> {
    if params_json.trim().is_empty() {
        return Ok(HashMap::new());
    }
    let map: HashMap<String, serde_json::Value> = serde_json::from_str(params_json)
        .map_err(|e| JsValue::from_str(&format!("params JSON: {e}")))?;
    let mut external = HashMap::new();
    for (k, v) in map {
        external.insert(k, Value::from_json(v));
    }
    Ok(external)
}

fn parse_scoped_params_json(
    scoped_json: &str,
) -> Result<HashMap<String, HashMap<String, Value>>, JsValue> {
    if scoped_json.trim().is_empty() {
        return Ok(HashMap::new());
    }
    let map: HashMap<String, HashMap<String, serde_json::Value>> =
        serde_json::from_str(scoped_json)
            .map_err(|e| JsValue::from_str(&format!("scoped params JSON: {e}")))?;
    let mut out = HashMap::new();
    for (id, props) in map {
        let mut inner = HashMap::new();
        for (k, v) in props {
            inner.insert(k, Value::from_json(v));
        }
        out.insert(id, inner);
    }
    Ok(out)
}

fn parse_string_array_json(json: Option<&str>) -> Result<Vec<String>, JsValue> {
    let Some(raw) = json.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(Vec::new());
    };
    serde_json::from_str(raw).map_err(|e| JsValue::from_str(&format!("extra_defs JSON: {e}")))
}

fn parse_string_map_json(json: Option<&str>) -> Result<HashMap<String, String>, JsValue> {
    let Some(raw) = json.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(HashMap::new());
    };
    serde_json::from_str(raw)
        .map_err(|e| JsValue::from_str(&format!("nested_documents JSON: {e}")))
}

fn parse_nested_external_json(
    json: &str,
) -> Result<HashMap<String, HashMap<String, Value>>, JsValue> {
    let trimmed = json.trim();
    if trimmed.is_empty() || trimmed == "{}" {
        return Ok(HashMap::new());
    }
    let map: HashMap<String, HashMap<String, serde_json::Value>> = serde_json::from_str(trimmed)
        .map_err(|e| JsValue::from_str(&format!("nested anim external JSON: {e}")))?;
    let mut out = HashMap::new();
    for (url, props) in map {
        let mut inner = HashMap::new();
        for (k, v) in props {
            inner.insert(k, Value::from_json(v));
        }
        out.insert(url, inner);
    }
    Ok(out)
}

fn parse_nested_scoped_json(
    json: &str,
) -> Result<HashMap<String, HashMap<String, HashMap<String, Value>>>, JsValue> {
    let trimmed = json.trim();
    if trimmed.is_empty() || trimmed == "{}" {
        return Ok(HashMap::new());
    }
    let map: HashMap<String, HashMap<String, HashMap<String, serde_json::Value>>> =
        serde_json::from_str(trimmed)
            .map_err(|e| JsValue::from_str(&format!("nested anim scoped JSON: {e}")))?;
    let mut out = HashMap::new();
    for (url, groups) in map {
        let mut group_map = HashMap::new();
        for (gid, props) in groups {
            let mut inner = HashMap::new();
            for (k, v) in props {
                inner.insert(k, Value::from_json(v));
            }
            group_map.insert(gid, inner);
        }
        out.insert(url, group_map);
    }
    Ok(out)
}
