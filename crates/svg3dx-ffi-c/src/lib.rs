//! C ABI for svg3dx-core.
//!
//! Memory: Rust allocates, caller frees via `svg3dx_free_result` /
//! `svg3dx_session_free`.

use std::collections::HashMap;
use std::ffi::{CStr, CString};
use std::os::raw::c_char;
use std::ptr;
use std::slice;

use svg3dx_core::{
    open_document_bytes, open_svg3dxz, optimize_xml_with, parse_and_evaluate_with, parse_xml,
    serialize_xml, to_json, update_to_json, write_svg3dxz, DocumentSession, EvalOptions,
    OptimizeOptions, Svg3dxPackage, UpdateResult, Value,
};

pub struct Svg3dxResult {
    json: CString,
    warnings_len: usize,
    ok: bool,
}

pub struct Svg3dxSession {
    inner: DocumentSession,
}

/// Parse + evaluate an svg3dx UTF-8 document.
///
/// Returns an opaque pointer; NULL on allocation failure only.
/// Check `svg3dx_result_ok` for evaluation success.
#[no_mangle]
pub extern "C" fn svg3dx_parse(input: *const u8, input_len: usize) -> *mut Svg3dxResult {
    svg3dx_parse_with_params(input, input_len, ptr::null(), ptr::null())
}

/// `params_json`: JSON object of external params; may be null.
/// `model`: optional active model id; may be null.
#[no_mangle]
pub extern "C" fn svg3dx_parse_with_params(
    input: *const u8,
    input_len: usize,
    params_json: *const c_char,
    model: *const c_char,
) -> *mut Svg3dxResult {
    svg3dx_parse_with_options(
        input,
        input_len,
        params_json,
        model,
        false,
        ptr::null(),
    )
}

/// Like [`svg3dx_parse_with_params`] with `retain_inactive` and optional `extra_defs_json`
/// (JSON string array of extra named defs group ids).
#[no_mangle]
pub extern "C" fn svg3dx_parse_with_options(
    input: *const u8,
    input_len: usize,
    params_json: *const c_char,
    model: *const c_char,
    retain_inactive: bool,
    extra_defs_json: *const c_char,
) -> *mut Svg3dxResult {
    let text = match read_utf8(input, input_len) {
        Ok(s) => s,
        Err(e) => return box_err(e),
    };
    let opts = match build_eval_options(params_json, model, retain_inactive, extra_defs_json) {
        Ok(o) => o,
        Err(e) => return box_err(e),
    };
    match parse_and_evaluate_with(&text, opts) {
        Ok(result) => box_ok(result),
        Err(e) => box_err(e.to_string()),
    }
}

/// Optimize an svg3dx document. `options_json` is optional camelCase JSON matching
/// [`OptimizeOptions`]. Returns JSON `{ "xml", "stats", "changed" }` (same shape as WASM).
#[no_mangle]
pub extern "C" fn svg3dx_optimize_xml(
    input: *const u8,
    input_len: usize,
    options_json: *const c_char,
) -> *mut Svg3dxResult {
    let text = match read_utf8(input, input_len) {
        Ok(s) => s,
        Err(e) => return box_err(e),
    };
    let opts = match parse_optimize_options_cstr(options_json) {
        Ok(o) => o,
        Err(e) => return box_err(e),
    };
    match optimize_xml_with(&text, &opts) {
        Ok((xml, stats)) => {
            let changed = stats.changed();
            box_json_ok(serde_json::json!({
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
            }))
        }
        Err(e) => box_err(e.to_string()),
    }
}

/// Parse then serialize (DOM round-trip) without optimize. Returns JSON `{"xml":"..."}`.
#[no_mangle]
pub extern "C" fn svg3dx_serialize_xml(input: *const u8, input_len: usize) -> *mut Svg3dxResult {
    let text = match read_utf8(input, input_len) {
        Ok(s) => s,
        Err(e) => return box_err(e),
    };
    match parse_xml(&text) {
        Ok(doc) => box_json_ok(serde_json::json!({ "xml": serialize_xml(&doc) })),
        Err(e) => box_err(e.to_string()),
    }
}

fn box_ok(result: svg3dx_core::EvaluationResult) -> *mut Svg3dxResult {
    let warnings_len = result.warnings.len();
    match to_json(&result) {
        Ok(json) => match CString::new(json) {
            Ok(c) => Box::into_raw(Box::new(Svg3dxResult {
                json: c,
                warnings_len,
                ok: true,
            })),
            Err(_) => box_err("JSON contained NUL byte".into()),
        },
        Err(e) => box_err(e.to_string()),
    }
}

fn box_update_ok(update: UpdateResult) -> *mut Svg3dxResult {
    let warnings_len = update.result.warnings.len();
    match update_to_json(&update) {
        Ok(json) => match CString::new(json) {
            Ok(c) => Box::into_raw(Box::new(Svg3dxResult {
                json: c,
                warnings_len,
                ok: true,
            })),
            Err(_) => box_err("JSON contained NUL byte".into()),
        },
        Err(e) => box_err(e.to_string()),
    }
}

fn box_err(msg: String) -> *mut Svg3dxResult {
    let json = CString::new(format!(
        r#"{{"error":{}}}"#,
        serde_json::to_string(&msg).unwrap()
    ))
    .unwrap_or_default();
    Box::into_raw(Box::new(Svg3dxResult {
        json,
        warnings_len: 0,
        ok: false,
    }))
}

fn box_json_ok(payload: serde_json::Value) -> *mut Svg3dxResult {
    match serde_json::to_string(&payload) {
        Ok(json) => match CString::new(json) {
            Ok(c) => Box::into_raw(Box::new(Svg3dxResult {
                json: c,
                warnings_len: 0,
                ok: true,
            })),
            Err(_) => box_err("JSON contained NUL byte".into()),
        },
        Err(e) => box_err(e.to_string()),
    }
}

fn build_eval_options(
    params_json: *const c_char,
    model: *const c_char,
    retain_inactive: bool,
    extra_defs_json: *const c_char,
) -> std::result::Result<EvalOptions, String> {
    let external = parse_params_cstr(params_json)?;
    let model_id = optional_cstr(model)?;
    let extra_defs = parse_string_array_json(extra_defs_json)?;
    Ok(EvalOptions {
        external,
        model: model_id,
        retain_inactive,
        extra_defs,
        ..EvalOptions::default()
    })
}

fn parse_string_array_json(json: *const c_char) -> std::result::Result<Vec<String>, String> {
    if json.is_null() {
        return Ok(Vec::new());
    }
    match optional_cstr(json)? {
        None => Ok(Vec::new()),
        Some(raw) => {
            serde_json::from_str(&raw).map_err(|e| format!("extra_defs JSON: {e}"))
        }
    }
}

fn parse_optimize_options_cstr(
    options_json: *const c_char,
) -> std::result::Result<OptimizeOptions, String> {
    if options_json.is_null() {
        return Ok(OptimizeOptions::default());
    }
    match optional_cstr(options_json)? {
        None => Ok(OptimizeOptions::default()),
        Some(raw) => serde_json::from_str(&raw)
            .map_err(|e| format!("invalid optimize options: {e}")),
    }
}

fn progressive_slice_json<T: serde::Serialize>(slice: Option<&[T]>) -> *mut Svg3dxResult {
    let arr = slice.unwrap_or(&[]);
    match serde_json::to_value(arr) {
        Ok(v) => box_json_ok(v),
        Err(e) => box_err(e.to_string()),
    }
}

fn read_utf8(input: *const u8, input_len: usize) -> std::result::Result<String, String> {
    if input.is_null() && input_len != 0 {
        return Err("null input with non-zero length".into());
    }
    let bytes = if input_len == 0 {
        &[][..]
    } else {
        unsafe { slice::from_raw_parts(input, input_len) }
    };
    std::str::from_utf8(bytes)
        .map(|s| s.to_string())
        .map_err(|e| format!("invalid UTF-8: {e}"))
}

fn parse_params_cstr(params_json: *const c_char) -> std::result::Result<HashMap<String, Value>, String> {
    let mut external = HashMap::new();
    if params_json.is_null() {
        return Ok(external);
    }
    let raw = unsafe { CStr::from_ptr(params_json) };
    match raw.to_str() {
        Ok(s) if s.trim().is_empty() => Ok(external),
        Ok(s) => match serde_json::from_str::<serde_json::Value>(s.trim()) {
            Ok(serde_json::Value::Object(map)) => {
                for (k, v) in map {
                    external.insert(k, Value::from_json(v));
                }
                Ok(external)
            }
            Ok(_) => Err("params_json must be a JSON object".into()),
            Err(e) => Err(format!("params_json: {e}")),
        },
        Err(e) => Err(format!("params_json UTF-8: {e}")),
    }
}

fn optional_cstr(p: *const c_char) -> std::result::Result<Option<String>, String> {
    if p.is_null() {
        return Ok(None);
    }
    match unsafe { CStr::from_ptr(p) }.to_str() {
        Ok(s) if s.trim().is_empty() => Ok(None),
        Ok(s) => Ok(Some(s.trim().to_string())),
        Err(e) => Err(format!("UTF-8: {e}")),
    }
}

/// Open a document session with default params/model options.
///
/// Returns NULL on UTF-8/parse/open failure as well as allocation failure. On failure
/// `*out_update` may still receive an error [`Svg3dxResult`] that the caller must free
/// with [`svg3dx_free_result`] if non-NULL. On success, `*out_update` receives the first
/// UpdateResult JSON (also freed with [`svg3dx_free_result`]).
#[no_mangle]
pub extern "C" fn svg3dx_session_open(
    input: *const u8,
    input_len: usize,
    out_update: *mut *mut Svg3dxResult,
) -> *mut Svg3dxSession {
    if !out_update.is_null() {
        unsafe { *out_update = ptr::null_mut() };
    }
    let text = match read_utf8(input, input_len) {
        Ok(s) => s,
        Err(e) => {
            if !out_update.is_null() {
                unsafe { *out_update = box_err(e) };
            }
            return ptr::null_mut();
        }
    };
    match DocumentSession::open(&text) {
        Ok((inner, update)) => {
            if !out_update.is_null() {
                unsafe { *out_update = box_update_ok(update) };
            }
            Box::into_raw(Box::new(Svg3dxSession { inner }))
        }
        Err(e) => {
            if !out_update.is_null() {
                unsafe { *out_update = box_err(e.to_string()) };
            }
            ptr::null_mut()
        }
    }
}

/// Open a session with external params and optional active model (same as WASM `openWith`).
#[no_mangle]
pub extern "C" fn svg3dx_session_open_with(
    input: *const u8,
    input_len: usize,
    params_json: *const c_char,
    model: *const c_char,
    out_update: *mut *mut Svg3dxResult,
) -> *mut Svg3dxSession {
    if !out_update.is_null() {
        unsafe { *out_update = ptr::null_mut() };
    }
    let text = match read_utf8(input, input_len) {
        Ok(s) => s,
        Err(e) => {
            if !out_update.is_null() {
                unsafe { *out_update = box_err(e) };
            }
            return ptr::null_mut();
        }
    };
    let params = match parse_params_cstr(params_json) {
        Ok(p) => p,
        Err(e) => {
            if !out_update.is_null() {
                unsafe { *out_update = box_err(e) };
            }
            return ptr::null_mut();
        }
    };
    let model_id = match optional_cstr(model) {
        Ok(m) => m,
        Err(e) => {
            if !out_update.is_null() {
                unsafe { *out_update = box_err(e) };
            }
            return ptr::null_mut();
        }
    };
    match DocumentSession::open_with(&text, params, model_id) {
        Ok((inner, update)) => {
            if !out_update.is_null() {
                unsafe { *out_update = box_update_ok(update) };
            }
            Box::into_raw(Box::new(Svg3dxSession { inner }))
        }
        Err(e) => {
            if !out_update.is_null() {
                unsafe { *out_update = box_err(e.to_string()) };
            }
            ptr::null_mut()
        }
    }
}

/// Merge external params JSON object and re-evaluate. Returns UpdateResult JSON.
#[no_mangle]
pub extern "C" fn svg3dx_session_patch_params(
    session: *mut Svg3dxSession,
    params_json: *const c_char,
) -> *mut Svg3dxResult {
    if session.is_null() {
        return box_err("null session".into());
    }
    let params = match parse_params_cstr(params_json) {
        Ok(p) => p,
        Err(e) => return box_err(e),
    };
    match unsafe { &mut *session }.inner.patch_params(params) {
        Ok(u) => box_update_ok(u),
        Err(e) => box_err(e.to_string()),
    }
}

/// Replace external params JSON object and re-evaluate. Returns UpdateResult JSON.
#[no_mangle]
pub extern "C" fn svg3dx_session_set_params(
    session: *mut Svg3dxSession,
    params_json: *const c_char,
) -> *mut Svg3dxResult {
    if session.is_null() {
        return box_err("null session".into());
    }
    let params = match parse_params_cstr(params_json) {
        Ok(p) => p,
        Err(e) => return box_err(e),
    };
    match unsafe { &mut *session }.inner.set_params(params) {
        Ok(u) => box_update_ok(u),
        Err(e) => box_err(e.to_string()),
    }
}

/// Select active s3dx:model by id (NULL clears override). Returns UpdateResult JSON.
#[no_mangle]
pub extern "C" fn svg3dx_session_set_model(
    session: *mut Svg3dxSession,
    model: *const c_char,
) -> *mut Svg3dxResult {
    if session.is_null() {
        return box_err("null session".into());
    }
    let model = match optional_cstr(model) {
        Ok(m) => m,
        Err(e) => return box_err(e),
    };
    match unsafe { &mut *session }.inner.set_model(model) {
        Ok(u) => box_update_ok(u),
        Err(e) => box_err(e.to_string()),
    }
}

/// Re-parse document text and re-evaluate. Returns UpdateResult JSON.
#[no_mangle]
pub extern "C" fn svg3dx_session_reload(
    session: *mut Svg3dxSession,
    input: *const u8,
    input_len: usize,
) -> *mut Svg3dxResult {
    if session.is_null() {
        return box_err("null session".into());
    }
    let text = match read_utf8(input, input_len) {
        Ok(s) => s,
        Err(e) => return box_err(e),
    };
    match unsafe { &mut *session }.inner.reload(&text) {
        Ok(u) => box_update_ok(u),
        Err(e) => box_err(e.to_string()),
    }
}

/// Force re-evaluate with current params/model. Returns UpdateResult JSON.
#[no_mangle]
pub extern "C" fn svg3dx_session_evaluate(session: *mut Svg3dxSession) -> *mut Svg3dxResult {
    if session.is_null() {
        return box_err("null session".into());
    }
    match unsafe { &mut *session }.inner.evaluate() {
        Ok(u) => box_update_ok(u),
        Err(e) => box_err(e.to_string()),
    }
}

/// Remove one external param override and re-evaluate. Returns UpdateResult JSON.
#[no_mangle]
pub extern "C" fn svg3dx_session_clear_param(
    session: *mut Svg3dxSession,
    name: *const c_char,
) -> *mut Svg3dxResult {
    if session.is_null() {
        return box_err("null session".into());
    }
    let name = match optional_cstr(name) {
        Ok(Some(n)) => n,
        Ok(None) => return box_err("null or empty param name".into()),
        Err(e) => return box_err(e),
    };
    match unsafe { &mut *session }.inner.clear_param(&name) {
        Ok(u) => box_update_ok(u),
        Err(e) => box_err(e.to_string()),
    }
}

/// Keep skipped if/if-not branches as inactive groups and re-evaluate.
#[no_mangle]
pub extern "C" fn svg3dx_session_set_retain_inactive(
    session: *mut Svg3dxSession,
    retain: bool,
) -> *mut Svg3dxResult {
    if session.is_null() {
        return box_err("null session".into());
    }
    match unsafe { &mut *session }.inner.set_retain_inactive(retain) {
        Ok(u) => box_update_ok(u),
        Err(e) => box_err(e.to_string()),
    }
}

/// Set on-demand extra named defs group ids (`extra_defs_json` JSON string array).
#[no_mangle]
pub extern "C" fn svg3dx_session_set_extra_defs(
    session: *mut Svg3dxSession,
    extra_defs_json: *const c_char,
) -> *mut Svg3dxResult {
    if session.is_null() {
        return box_err("null session".into());
    }
    let ids = match parse_string_array_json(extra_defs_json) {
        Ok(v) => v,
        Err(e) => return box_err(e),
    };
    match unsafe { &mut *session }.inner.set_extra_defs(ids) {
        Ok(u) => box_update_ok(u),
        Err(e) => box_err(e.to_string()),
    }
}

/// Declared `--*` params from class rules / root style (JSON array).
#[no_mangle]
pub extern "C" fn svg3dx_session_declared_params(session: *const Svg3dxSession) -> *mut Svg3dxResult {
    if session.is_null() {
        return box_err("null session".into());
    }
    let params = unsafe { &*session }.inner.declared_params();
    match serde_json::to_value(&params) {
        Ok(v) => box_json_ok(v),
        Err(e) => box_err(e.to_string()),
    }
}

/// Parse and begin progressive evaluation (no update yet). On failure returns NULL and
/// optionally sets `*out_error` to a Rust-allocated C string (free with [`svg3dx_string_free`]).
#[no_mangle]
pub extern "C" fn svg3dx_session_begin_open_progressive(
    input: *const u8,
    input_len: usize,
    params_json: *const c_char,
    model: *const c_char,
    retain_inactive: bool,
    extra_defs_json: *const c_char,
    out_error: *mut *mut c_char,
) -> *mut Svg3dxSession {
    set_out_error(out_error, None);
    let text = match read_utf8(input, input_len) {
        Ok(s) => s,
        Err(e) => {
            set_out_error(out_error, Some(e));
            return ptr::null_mut();
        }
    };
    let opts = match build_eval_options(params_json, model, retain_inactive, extra_defs_json) {
        Ok(o) => o,
        Err(e) => {
            set_out_error(out_error, Some(e));
            return ptr::null_mut();
        }
    };
    match DocumentSession::begin_open_progressive_with(
        &text,
        opts.external,
        opts.model,
        opts.retain_inactive,
        opts.extra_defs,
    ) {
        Ok(inner) => Box::into_raw(Box::new(Svg3dxSession { inner })),
        Err(e) => {
            set_out_error(out_error, Some(e.to_string()));
            ptr::null_mut()
        }
    }
}

/// Re-parse and start progressive evaluation. Returns empty JSON object on success.
#[no_mangle]
pub extern "C" fn svg3dx_session_begin_reload_progressive(
    session: *mut Svg3dxSession,
    input: *const u8,
    input_len: usize,
) -> *mut Svg3dxResult {
    if session.is_null() {
        return box_err("null session".into());
    }
    let text = match read_utf8(input, input_len) {
        Ok(s) => s,
        Err(e) => return box_err(e),
    };
    match unsafe { &mut *session }.inner.begin_reload_progressive(&text) {
        Ok(()) => box_json_ok(serde_json::json!({})),
        Err(e) => box_err(e.to_string()),
    }
}

/// Next progressive evaluation batch as EvalBatch JSON, or NULL when idle
/// (no progressive evaluation in progress / already drained).
/// A null `session` returns an error result (not NULL), so callers can tell
/// idle apart from invalid session.
#[no_mangle]
pub extern "C" fn svg3dx_session_next_batch(session: *mut Svg3dxSession) -> *mut Svg3dxResult {
    if session.is_null() {
        return box_err("null session".into());
    }
    match unsafe { &mut *session }.inner.next_eval_batch() {
        Ok(Some(batch)) => match serde_json::to_value(&batch) {
            Ok(v) => box_json_ok(v),
            Err(e) => box_err(e.to_string()),
        },
        Ok(None) => ptr::null_mut(),
        Err(e) => box_err(e.to_string()),
    }
}

/// Finish progressive open/reload into UpdateResult JSON.
#[no_mangle]
pub extern "C" fn svg3dx_session_finish_progressive(
    session: *mut Svg3dxSession,
) -> *mut Svg3dxResult {
    if session.is_null() {
        return box_err("null session".into());
    }
    match unsafe { &mut *session }.inner.finish_progressive() {
        Ok(u) => box_update_ok(u),
        Err(e) => box_err(e.to_string()),
    }
}

/// Models for the in-flight progressive evaluation (empty JSON array if idle).
#[no_mangle]
pub extern "C" fn svg3dx_session_progressive_models_json(
    session: *const Svg3dxSession,
) -> *mut Svg3dxResult {
    if session.is_null() {
        return box_err("null session".into());
    }
    progressive_slice_json(unsafe { &*session }.inner.progressive_models())
}

#[no_mangle]
pub extern "C" fn svg3dx_session_progressive_materials_json(
    session: *const Svg3dxSession,
) -> *mut Svg3dxResult {
    if session.is_null() {
        return box_err("null session".into());
    }
    progressive_slice_json(unsafe { &*session }.inner.progressive_materials())
}

#[no_mangle]
pub extern "C" fn svg3dx_session_progressive_textures_json(
    session: *const Svg3dxSession,
) -> *mut Svg3dxResult {
    if session.is_null() {
        return box_err("null session".into());
    }
    progressive_slice_json(unsafe { &*session }.inner.progressive_textures())
}

#[no_mangle]
pub extern "C" fn svg3dx_session_progressive_warnings_json(
    session: *const Svg3dxSession,
) -> *mut Svg3dxResult {
    if session.is_null() {
        return box_err("null session".into());
    }
    progressive_slice_json(unsafe { &*session }.inner.progressive_warnings())
}

/// Planned batch count for progressive evaluation, or -1 when idle.
#[no_mangle]
pub extern "C" fn svg3dx_session_progressive_total_hint(session: *const Svg3dxSession) -> i64 {
    if session.is_null() {
        return -1;
    }
    match unsafe { &*session }.inner.progressive_total_hint() {
        Some(n) => n as i64,
        None => -1,
    }
}

/// Resolve an attribute expression in the session document-root param scope.
///
/// `raw` is a NUL-terminated UTF-8 C string. Returns JSON
/// `{ "ok": true, "value": ... }` or `{ "ok": false, "warning": "..." }`.
/// [`svg3dx_result_ok`] is true when this JSON payload was encoded; expression
/// success vs failure is the inner JSON `ok` field.
#[no_mangle]
pub extern "C" fn svg3dx_session_resolve_attr(
    session: *const Svg3dxSession,
    raw: *const c_char,
) -> *mut Svg3dxResult {
    if session.is_null() {
        return box_err("null session".into());
    }
    let text = match optional_cstr(raw) {
        Ok(Some(s)) => s,
        Ok(None) => String::new(),
        Err(e) => return box_err(e),
    };
    let payload = match unsafe { &*session }.inner.resolve_attr_value(&text) {
        Ok(value) => serde_json::json!({ "ok": true, "value": value }),
        Err(w) => serde_json::json!({ "ok": false, "warning": w.message }),
    };
    match serde_json::to_string(&payload) {
        Ok(json) => match CString::new(json) {
            Ok(c) => Box::into_raw(Box::new(Svg3dxResult {
                json: c,
                warnings_len: 0,
                ok: true,
            })),
            Err(_) => box_err("JSON contained NUL byte".into()),
        },
        Err(e) => box_err(e.to_string()),
    }
}

/// Current session revision (increments on successful re-evaluate).
#[no_mangle]
pub extern "C" fn svg3dx_session_revision(session: *const Svg3dxSession) -> u64 {
    if session.is_null() {
        return 0;
    }
    unsafe { (*session).inner.revision() }
}

/// Free a session from `svg3dx_session_open`, `svg3dx_session_open_with`, or
/// `svg3dx_session_begin_open_progressive`.
#[no_mangle]
pub extern "C" fn svg3dx_session_free(session: *mut Svg3dxSession) {
    if session.is_null() {
        return;
    }
    unsafe {
        drop(Box::from_raw(session));
    }
}

/// True if the result JSON is a successful EvaluationResult / UpdateResult.
#[no_mangle]
pub extern "C" fn svg3dx_result_ok(result: *const Svg3dxResult) -> bool {
    if result.is_null() {
        return false;
    }
    unsafe { (*result).ok }
}

/// NUL-terminated JSON bytes (EvaluationResult, UpdateResult, or `{"error":"..."}`).
#[no_mangle]
pub extern "C" fn svg3dx_result_json(result: *const Svg3dxResult) -> *const c_char {
    if result.is_null() {
        return ptr::null();
    }
    unsafe { (*result).json.as_ptr() }
}

/// Byte length of JSON without trailing NUL.
#[no_mangle]
pub extern "C" fn svg3dx_result_len(result: *const Svg3dxResult) -> usize {
    if result.is_null() {
        return 0;
    }
    unsafe { (*result).json.as_bytes().len() }
}

/// Number of evaluation warnings associated with a successful result.
#[no_mangle]
pub extern "C" fn svg3dx_result_warning_count(result: *const Svg3dxResult) -> usize {
    if result.is_null() {
        return 0;
    }
    unsafe { (*result).warnings_len }
}

/// Free a result returned by parse / session APIs.
#[no_mangle]
pub extern "C" fn svg3dx_free_result(result: *mut Svg3dxResult) {
    if result.is_null() {
        return;
    }
    unsafe {
        drop(Box::from_raw(result));
    }
}

pub struct Svg3dxPackageHandle {
    inner: Svg3dxPackage,
}

pub struct Svg3dxBuffer {
    data: Vec<u8>,
}

/// Open a `.svg3dxz` ZIP. On failure returns NULL and optionally fills `*out_error`
/// with a Rust-allocated C string (caller frees via [`svg3dx_string_free`]).
#[no_mangle]
pub extern "C" fn svg3dx_package_open(
    data: *const u8,
    data_len: usize,
    out_error: *mut *mut c_char,
) -> *mut Svg3dxPackageHandle {
    set_out_error(out_error, None);
    let bytes = match raw_bytes(data, data_len) {
        Ok(b) => b,
        Err(e) => {
            set_out_error(out_error, Some(e));
            return ptr::null_mut();
        }
    };
    match open_svg3dxz(bytes) {
        Ok(inner) => Box::into_raw(Box::new(Svg3dxPackageHandle { inner })),
        Err(e) => {
            set_out_error(out_error, Some(e.to_string()));
            ptr::null_mut()
        }
    }
}

/// Open standalone UTF-8 `.svg3dx` or `.svg3dxz` ZIP.
/// `hint` may be NULL; typically a file name like `model.svg3dxz`.
/// On failure, `*out_error` is a Rust-allocated C string (free with [`svg3dx_string_free`]).
#[no_mangle]
pub extern "C" fn svg3dx_package_open_document(
    data: *const u8,
    data_len: usize,
    hint: *const c_char,
    out_error: *mut *mut c_char,
) -> *mut Svg3dxPackageHandle {
    set_out_error(out_error, None);
    let bytes = match raw_bytes(data, data_len) {
        Ok(b) => b,
        Err(e) => {
            set_out_error(out_error, Some(e));
            return ptr::null_mut();
        }
    };
    let hint = match optional_cstr(hint) {
        Ok(h) => h,
        Err(e) => {
            set_out_error(out_error, Some(e));
            return ptr::null_mut();
        }
    };
    match open_document_bytes(bytes, hint.as_deref()) {
        Ok(inner) => Box::into_raw(Box::new(Svg3dxPackageHandle { inner })),
        Err(e) => {
            set_out_error(out_error, Some(e.to_string()));
            ptr::null_mut()
        }
    }
}

/// Create an empty package with the given UTF-8 `main.svg3dx` text.
#[no_mangle]
pub extern "C" fn svg3dx_package_create(
    main_xml: *const u8,
    main_xml_len: usize,
    out_error: *mut *mut c_char,
) -> *mut Svg3dxPackageHandle {
    set_out_error(out_error, None);
    let text = match read_utf8(main_xml, main_xml_len) {
        Ok(s) => s,
        Err(e) => {
            set_out_error(out_error, Some(e));
            return ptr::null_mut();
        }
    };
    Box::into_raw(Box::new(Svg3dxPackageHandle {
        inner: Svg3dxPackage::new(text),
    }))
}

/// Add or replace a sidecar asset. `path` is a relative package path (NUL-terminated).
/// Returns false on error. `*out_error` is Rust-allocated (free with [`svg3dx_string_free`]).
#[no_mangle]
pub extern "C" fn svg3dx_package_set_asset(
    package: *mut Svg3dxPackageHandle,
    path: *const c_char,
    data: *const u8,
    data_len: usize,
    out_error: *mut *mut c_char,
) -> bool {
    set_out_error(out_error, None);
    if package.is_null() {
        set_out_error(out_error, Some("null package".into()));
        return false;
    }
    let path = match optional_cstr(path) {
        Ok(Some(p)) => p,
        Ok(None) => {
            set_out_error(out_error, Some("null path".into()));
            return false;
        }
        Err(e) => {
            set_out_error(out_error, Some(e));
            return false;
        }
    };
    let bytes = match raw_bytes(data, data_len) {
        Ok(b) => b.to_vec(),
        Err(e) => {
            set_out_error(out_error, Some(e));
            return false;
        }
    };
    match unsafe { &mut *package }.inner.set_asset(path, bytes) {
        Ok(()) => true,
        Err(e) => {
            set_out_error(out_error, Some(e.to_string()));
            false
        }
    }
}

/// UTF-8 pointer to `main.svg3dx` text (not NUL-terminated; use `svg3dx_package_main_xml_len`).
#[no_mangle]
pub extern "C" fn svg3dx_package_main_xml(package: *const Svg3dxPackageHandle) -> *const u8 {
    if package.is_null() {
        return ptr::null();
    }
    unsafe { (&(*package).inner.main_xml).as_ptr() }
}

#[no_mangle]
pub extern "C" fn svg3dx_package_main_xml_len(package: *const Svg3dxPackageHandle) -> usize {
    if package.is_null() {
        return 0;
    }
    unsafe { (&(*package).inner.main_xml).len() }
}

#[no_mangle]
pub extern "C" fn svg3dx_package_asset_count(package: *const Svg3dxPackageHandle) -> usize {
    if package.is_null() {
        return 0;
    }
    unsafe { (&(*package).inner.assets).len() }
}

/// Relative path bytes at `index` (UTF-8, not NUL-terminated). Length via
/// `svg3dx_package_asset_path_len`.
#[no_mangle]
pub extern "C" fn svg3dx_package_asset_path(
    package: *const Svg3dxPackageHandle,
    index: usize,
) -> *const u8 {
    if package.is_null() {
        return ptr::null();
    }
    let assets = unsafe { &(*package).inner.assets };
    match assets.get_index(index) {
        Some((path, _)) => path.as_ptr(),
        None => ptr::null(),
    }
}

#[no_mangle]
pub extern "C" fn svg3dx_package_asset_path_len(
    package: *const Svg3dxPackageHandle,
    index: usize,
) -> usize {
    if package.is_null() {
        return 0;
    }
    let assets = unsafe { &(*package).inner.assets };
    match assets.get_index(index) {
        Some((path, _)) => path.len(),
        None => 0,
    }
}

/// Asset bytes at `index` (not owned; valid until package is freed). Length via
/// `svg3dx_package_asset_len`.
#[no_mangle]
pub extern "C" fn svg3dx_package_asset_data(
    package: *const Svg3dxPackageHandle,
    index: usize,
) -> *const u8 {
    if package.is_null() {
        return ptr::null();
    }
    let assets = unsafe { &(*package).inner.assets };
    match assets.get_index(index) {
        Some((_, data)) => data.as_ptr(),
        None => ptr::null(),
    }
}

#[no_mangle]
pub extern "C" fn svg3dx_package_asset_len(
    package: *const Svg3dxPackageHandle,
    index: usize,
) -> usize {
    if package.is_null() {
        return 0;
    }
    let assets = unsafe { &(*package).inner.assets };
    match assets.get_index(index) {
        Some((_, data)) => data.len(),
        None => 0,
    }
}

/// Write package to `.svg3dxz` bytes. Caller frees with `svg3dx_buffer_free`.
/// On failure `*out_error` is Rust-allocated (free with [`svg3dx_string_free`]).
#[no_mangle]
pub extern "C" fn svg3dx_package_write(
    package: *const Svg3dxPackageHandle,
    out_error: *mut *mut c_char,
) -> *mut Svg3dxBuffer {
    set_out_error(out_error, None);
    if package.is_null() {
        set_out_error(out_error, Some("null package".into()));
        return ptr::null_mut();
    }
    match write_svg3dxz(unsafe { &(*package).inner }) {
        Ok(data) => Box::into_raw(Box::new(Svg3dxBuffer { data })),
        Err(e) => {
            set_out_error(out_error, Some(e.to_string()));
            ptr::null_mut()
        }
    }
}

#[no_mangle]
pub extern "C" fn svg3dx_buffer_data(buf: *const Svg3dxBuffer) -> *const u8 {
    if buf.is_null() {
        return ptr::null();
    }
    unsafe { (&(*buf).data).as_ptr() }
}

#[no_mangle]
pub extern "C" fn svg3dx_buffer_len(buf: *const Svg3dxBuffer) -> usize {
    if buf.is_null() {
        return 0;
    }
    unsafe { (&(*buf).data).len() }
}

#[no_mangle]
pub extern "C" fn svg3dx_buffer_free(buf: *mut Svg3dxBuffer) {
    if buf.is_null() {
        return;
    }
    unsafe {
        drop(Box::from_raw(buf));
    }
}

#[no_mangle]
pub extern "C" fn svg3dx_package_free(package: *mut Svg3dxPackageHandle) {
    if package.is_null() {
        return;
    }
    unsafe {
        drop(Box::from_raw(package));
    }
}

/// Free a C string allocated by package APIs (`out_error`).
#[no_mangle]
pub extern "C" fn svg3dx_string_free(s: *mut c_char) {
    if s.is_null() {
        return;
    }
    unsafe {
        drop(CString::from_raw(s));
    }
}

fn raw_bytes<'a>(data: *const u8, data_len: usize) -> std::result::Result<&'a [u8], String> {
    if data.is_null() && data_len != 0 {
        return Err("null data with non-zero length".into());
    }
    if data_len == 0 {
        return Ok(&[]);
    }
    Ok(unsafe { slice::from_raw_parts(data, data_len) })
}

fn set_out_error(out_error: *mut *mut c_char, msg: Option<String>) {
    if out_error.is_null() {
        return;
    }
    unsafe {
        *out_error = match msg {
            Some(m) => CString::new(m)
                .unwrap_or_else(|_| CString::new("error").unwrap())
                .into_raw(),
            None => ptr::null_mut(),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CStr;

    #[test]
    fn parse_minimal() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.2">
          <defs><g id="g1"><s3dx:sphere radius="10" center="0 0 0"/></g></defs>
          <s3dx:model id="m" mode="solid" active="true"><s3dx:use href="#g1"/></s3dx:model>
        </svg>"##;
        let result = svg3dx_parse(svg.as_ptr(), svg.len());
        assert!(!result.is_null());
        unsafe {
            assert!(svg3dx_result_ok(result));
            let json = CStr::from_ptr(svg3dx_result_json(result))
                .to_str()
                .unwrap();
            assert!(json.contains("sphere") || json.contains("radius"));
            svg3dx_free_result(result);
        }
    }

    #[test]
    fn parse_with_model_override() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.2">
          <defs><g id="g1"><s3dx:box length="1" width="1" height="1"
/></g></defs>
          <s3dx:model id="solid-view" mode="solid" active="true">
            <s3dx:use href="#g1"/>
          </s3dx:model>
          <s3dx:model id="wireframe-view" mode="wireframe">
            <s3dx:use href="#g1"/>
          </s3dx:model>
        </svg>"##;
        let model = CString::new("wireframe-view").unwrap();
        let params = CString::new("{}").unwrap();
        let result = svg3dx_parse_with_params(
            svg.as_ptr(),
            svg.len(),
            params.as_ptr(),
            model.as_ptr(),
        );
        assert!(!result.is_null());
        unsafe {
            assert!(svg3dx_result_ok(result));
            let json = CStr::from_ptr(svg3dx_result_json(result))
                .to_str()
                .unwrap();
            assert!(json.contains("wireframe-view"));
            svg3dx_free_result(result);
        }
    }

    #[test]
    fn session_patch_params() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.2">
          <style>.t { --D: 100; }</style>
          <defs>
            <g id="g" class="t">
              <s3dx:cylinder diameter="var(--D)" height="100"/>
            </g>
          </defs>
          <s3dx:model id="m" mode="solid" active="true"><s3dx:use href="#g"/></s3dx:model>
        </svg>"##;
        let mut update_ptr: *mut Svg3dxResult = ptr::null_mut();
        let session = svg3dx_session_open(svg.as_ptr(), svg.len(), &mut update_ptr);
        assert!(!session.is_null());
        assert!(!update_ptr.is_null());
        assert!(svg3dx_result_ok(update_ptr));
        svg3dx_free_result(update_ptr);
        let patch = CString::new(r#"{"D":180}"#).unwrap();
        let update = svg3dx_session_patch_params(session, patch.as_ptr());
        assert!(!update.is_null());
        assert!(svg3dx_result_ok(update));
        let json = unsafe { CStr::from_ptr(svg3dx_result_json(update)) }
            .to_str()
            .unwrap();
        assert!(json.contains("\"changes\""));
        assert!(json.contains("180") || json.contains("\"D\""));
        assert!(svg3dx_session_revision(session) >= 2);
        svg3dx_free_result(update);
        svg3dx_session_free(session);
    }

    fn sample_multi_model_svg() -> &'static [u8] {
        br##"<svg xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.2">
          <defs>
            <g id="group-tanks"><s3dx:sphere radius="10" center="0 0 0"/></g>
            <g id="group-pillars"><s3dx:box length="1" width="1" height="5"/></g>
          </defs>
          <s3dx:model id="m" mode="solid" active="true">
            <s3dx:use href="#group-tanks"/>
            <s3dx:use href="#group-pillars"/>
          </s3dx:model>
        </svg>"##
    }

    #[test]
    fn parse_with_options_retain_smoke() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.2">
          <defs><g id="g1"><s3dx:sphere radius="10" center="0 0 0"/></g></defs>
          <s3dx:model id="m" mode="solid" active="true"><s3dx:use href="#g1"/></s3dx:model>
        </svg>"##;
        let params = CString::new("{}").unwrap();
        let result = svg3dx_parse_with_options(
            svg.as_ptr(),
            svg.len(),
            params.as_ptr(),
            ptr::null(),
            true,
            ptr::null(),
        );
        assert!(!result.is_null());
        assert!(svg3dx_result_ok(result));
        svg3dx_free_result(result);
    }

    #[test]
    fn session_open_with_params() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.2">
          <style>.t { --D: 100; }</style>
          <defs>
            <g id="g" class="t">
              <s3dx:cylinder diameter="var(--D)" height="100"/>
            </g>
          </defs>
          <s3dx:model id="m" mode="solid" active="true"><s3dx:use href="#g"/></s3dx:model>
        </svg>"##;
        let params = CString::new(r#"{"D":150}"#).unwrap();
        let mut update_ptr: *mut Svg3dxResult = ptr::null_mut();
        let session = svg3dx_session_open_with(
            svg.as_ptr(),
            svg.len(),
            params.as_ptr(),
            ptr::null(),
            &mut update_ptr,
        );
        assert!(!session.is_null());
        assert!(!update_ptr.is_null());
        assert!(svg3dx_result_ok(update_ptr));
        assert!(svg3dx_result_len(update_ptr) > 2);
        svg3dx_free_result(update_ptr);
        assert!(svg3dx_session_revision(session) >= 1);
        svg3dx_session_free(session);
    }

    #[test]
    fn optimize_xml_round_trip() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.2">
          <defs><g id="g1"><s3dx:sphere radius="10" center="0 0 0"/></g></defs>
          <s3dx:model id="m" mode="solid" active="true"><s3dx:use href="#g1"/></s3dx:model>
        </svg>"##;
        let result = svg3dx_optimize_xml(svg.as_ptr(), svg.len(), ptr::null());
        assert!(!result.is_null());
        unsafe {
            assert!(svg3dx_result_ok(result));
            let json = CStr::from_ptr(svg3dx_result_json(result))
                .to_str()
                .unwrap();
            assert!(json.contains("\"xml\""));
            assert!(json.contains("\"stats\""));
            assert!(json.contains("\"changed\""));
            svg3dx_free_result(result);
        }
    }

    #[test]
    fn session_declared_params_lists_d() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.2">
          <style>.t { --D: 100; }</style>
          <defs>
            <g id="g" class="t">
              <s3dx:cylinder diameter="var(--D)" height="100"/>
            </g>
          </defs>
          <s3dx:model id="m" mode="solid" active="true"><s3dx:use href="#g"/></s3dx:model>
        </svg>"##;
        let mut update_ptr: *mut Svg3dxResult = ptr::null_mut();
        let session = svg3dx_session_open(svg.as_ptr(), svg.len(), &mut update_ptr);
        assert!(!session.is_null());
        svg3dx_free_result(update_ptr);
        let declared = svg3dx_session_declared_params(session);
        assert!(!declared.is_null());
        unsafe {
            assert!(svg3dx_result_ok(declared));
            let json = CStr::from_ptr(svg3dx_result_json(declared))
                .to_str()
                .unwrap();
            assert!(json.contains("\"D\"") || json.contains("D"));
            svg3dx_free_result(declared);
        }
        svg3dx_session_free(session);
    }

    #[test]
    fn progressive_open_matches_evaluate() {
        let svg = sample_multi_model_svg();
        let params = CString::new("{}").unwrap();
        let mut err: *mut c_char = ptr::null_mut();
        let session = svg3dx_session_begin_open_progressive(
            svg.as_ptr(),
            svg.len(),
            params.as_ptr(),
            ptr::null(),
            false,
            ptr::null(),
            &mut err,
        );
        assert!(err.is_null());
        assert!(!session.is_null());

        let mut batch_count = 0usize;
        loop {
            let batch = svg3dx_session_next_batch(session);
            if batch.is_null() {
                break;
            }
            unsafe {
                assert!(svg3dx_result_ok(batch));
                let json = CStr::from_ptr(svg3dx_result_json(batch))
                    .to_str()
                    .unwrap();
                if json.contains("\"done\"") || json.contains("Done") {
                    svg3dx_free_result(batch);
                    break;
                }
                batch_count += 1;
                svg3dx_free_result(batch);
            }
        }
        assert!(batch_count > 0);

        let progressive_update = svg3dx_session_finish_progressive(session);
        assert!(!progressive_update.is_null());
        assert!(svg3dx_result_ok(progressive_update));
        let progressive_json = unsafe {
            CStr::from_ptr(svg3dx_result_json(progressive_update))
                .to_str()
                .unwrap()
                .to_string()
        };
        svg3dx_free_result(progressive_update);

        let direct = svg3dx_session_evaluate(session);
        assert!(!direct.is_null());
        assert!(svg3dx_result_ok(direct));
        let direct_json = unsafe {
            CStr::from_ptr(svg3dx_result_json(direct))
                .to_str()
                .unwrap()
                .to_string()
        };
        svg3dx_free_result(direct);

        let progressive: serde_json::Value =
            serde_json::from_str(&progressive_json).expect("progressive json");
        let direct: serde_json::Value = serde_json::from_str(&direct_json).expect("direct json");
        assert_eq!(
            progressive.get("result"),
            direct.get("result"),
            "progressive finish result should match evaluate"
        );

        let null_batch = svg3dx_session_next_batch(ptr::null_mut());
        assert!(!null_batch.is_null());
        assert!(!svg3dx_result_ok(null_batch));
        svg3dx_free_result(null_batch);

        svg3dx_session_free(session);
    }

    #[test]
    fn serialize_xml_and_clear_param_and_resolve_attr() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.2">
          <style>:root { --D: 100; }</style>
          <defs>
            <g id="g">
              <s3dx:cylinder diameter="var(--D)" height="100"/>
            </g>
          </defs>
          <s3dx:model id="m" mode="solid" active="true"><s3dx:use href="#g"/></s3dx:model>
        </svg>"##;

        let serialized = svg3dx_serialize_xml(svg.as_ptr(), svg.len());
        assert!(!serialized.is_null());
        assert!(svg3dx_result_ok(serialized));
        let ser_json = unsafe {
            CStr::from_ptr(svg3dx_result_json(serialized))
                .to_str()
                .unwrap()
                .to_string()
        };
        svg3dx_free_result(serialized);
        let ser: serde_json::Value = serde_json::from_str(&ser_json).unwrap();
        assert!(ser.get("xml").and_then(|v| v.as_str()).unwrap().contains("s3dx:cylinder"));

        let params = CString::new(r#"{"D":180}"#).unwrap();
        let mut update_ptr: *mut Svg3dxResult = ptr::null_mut();
        let session = svg3dx_session_open_with(
            svg.as_ptr(),
            svg.len(),
            params.as_ptr(),
            ptr::null(),
            &mut update_ptr,
        );
        assert!(!session.is_null());
        svg3dx_free_result(update_ptr);

        let expr = CString::new("calc(var(--D) + 20)").unwrap();
        let resolved = svg3dx_session_resolve_attr(session, expr.as_ptr());
        assert!(!resolved.is_null());
        assert!(svg3dx_result_ok(resolved));
        let resolved_json = unsafe {
            CStr::from_ptr(svg3dx_result_json(resolved))
                .to_str()
                .unwrap()
                .to_string()
        };
        svg3dx_free_result(resolved);
        let payload: serde_json::Value = serde_json::from_str(&resolved_json).unwrap();
        assert_eq!(payload.get("ok"), Some(&serde_json::json!(true)));
        assert_eq!(payload.get("value"), Some(&serde_json::json!(200.0)));

        let name = CString::new("D").unwrap();
        let cleared = svg3dx_session_clear_param(session, name.as_ptr());
        assert!(!cleared.is_null());
        assert!(svg3dx_result_ok(cleared));
        svg3dx_free_result(cleared);

        let whitespace_params = CString::new("   ").unwrap();
        let patched = svg3dx_session_patch_params(session, whitespace_params.as_ptr());
        assert!(!patched.is_null());
        assert!(svg3dx_result_ok(patched));
        svg3dx_free_result(patched);

        svg3dx_session_free(session);
    }
}
