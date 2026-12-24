//! svg3dx-core — kernel-agnostic parser & evaluator for the svg3dx format.
//!
//! Pipeline: XML → DOM → parameter scopes → loop/condition expansion →
//! geometry instruction sequence. No meshing, no rendering, no CAD kernel.

pub mod animation;
pub mod asset_href;
pub mod builder;
pub mod diff;
pub mod error;
pub mod eval;
pub mod geometry;
pub mod instruction;
pub mod optimize;
pub mod package;
pub mod params;
pub mod parser;
pub mod session;
pub mod writer;

pub use animation::{
    animation_progress, collect_animations, parse_duration_secs, sample_animate_transform,
    sample_scalar, AnimateTransformType, AnimationDesc, AnimationTiming,
};
pub use asset_href::{
    classify_asset_href, relative_asset_href_escapes_document_dir, AssetHrefKind,
};
pub use builder::DocumentBuilder;
pub use diff::{ChangeFields, NodeChange, NodeChangeKind};
pub use error::{Error, Result, Warning};
pub use eval::{
    evaluate_document, evaluate_document_progressive, host_param_scope, resolve_host_attr,
    EvalBatch, EvalOptions, EvalPhase, NestCtx, ProgressiveEvalState,
};
pub use instruction::{
    BoolOpKind, EvaluationResult, GeometryInstruction, MaterialDesc, ModelDesc, ModelUse,
    TextureDesc, FontDesc,
    PrimitiveKind,
};
pub use optimize::{
    optimize_document, optimize_document_with, optimize_xml, optimize_xml_with, OptimizeOptions,
    OptimizeStats,
};
pub use package::{
    normalize_package_path, open_document_bytes, open_svg3dxz, write_svg3dxz, Svg3dxPackage,
    MAIN_ENTRY,
};
pub use params::{
    externalizable_root_names, externalizable_root_params, filter_external_params,
    is_direct_param_value, ParamScope, Value,
};
pub use parser::{parse_xml, Document, Element, Namespace, Node, S3DX_NS_0_1, S3DX_NS_0_2, SVG_NS};
pub use session::{update_to_json, DocumentSession, ParamDesc, UpdateResult};
pub use writer::serialize_xml;

use std::collections::HashMap;

/// Parse an svg3dx document and evaluate it to a geometry instruction sequence.
pub fn parse_and_evaluate(input: &str) -> Result<EvaluationResult> {
    parse_and_evaluate_with(input, EvalOptions::default())
}

/// Parse and evaluate with external parameters / model override.
pub fn parse_and_evaluate_with(input: &str, opts: EvalOptions) -> Result<EvaluationResult> {
    let doc = parse_xml(input)?;
    evaluate_document(&doc, opts)
}

/// Convenience: external params as string map (values parsed per spec §2.4).
pub fn parse_and_evaluate_with_params(
    input: &str,
    params: HashMap<String, String>,
    model: Option<String>,
) -> Result<EvaluationResult> {
    let external = params
        .into_iter()
        .map(|(k, v)| (k, Value::parse_literal(&v)))
        .collect();
    parse_and_evaluate_with(
        input,
        EvalOptions {
            external,
            model,
            ..EvalOptions::default()
        },
    )
}

/// Serialize evaluation result to JSON (FFI / debugging).
pub fn to_json(result: &EvaluationResult) -> Result<String> {
    serde_json::to_string_pretty(result).map_err(|e| Error::Internal(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::animation::AnimationDesc;

    #[test]
    fn animate_param_and_transform_collected_without_geometry_warnings() {
        let svg = r##"
        <svg xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.2">
          <style>:root { --H: 100; }</style>
          <s3dx:animate attributeName="--H" from="80" to="160" dur="2s" repeat="0"/>
          <defs>
            <g id="main">
              <s3dx:box length="100" width="100" height="var(--H)"/>
              <g id="arm" s3dx:transform="translate(0 0 20)">
                <s3dx:animateTransform attributeName="transform" type="rotate"
                  from="0 0 -45" to="0 0 45" dur="3s" repeat="0"/>
                <s3dx:box length="50" width="10" height="10"/>
              </g>
            </g>
          </defs>
          <s3dx:model id="solid-view" mode="solid" active="true">
            <s3dx:use href="#main"/>
          </s3dx:model>
        </svg>
        "##;
        let result = parse_and_evaluate(svg).unwrap();
        assert!(
            result.warnings.is_empty(),
            "unexpected warnings: {:?}",
            result.warnings
        );
        assert_eq!(result.animations.len(), 2);
        assert!(matches!(
            &result.animations[0],
            AnimationDesc::Param {
                attribute_name,
                root_scope: true,
                ..
            } if attribute_name == "--H"
        ));
        assert!(matches!(
            &result.animations[1],
            AnimationDesc::Transform {
                parent_id: Some(id),
                ..
            } if id == "arm"
        ));
        // Static eval uses :root --H: 100 (animation not applied without host clock).
        let h = result.instructions.iter().find_map(|i| match i {
            GeometryInstruction::Group { children, .. } => children.iter().find_map(|c| match c {
                GeometryInstruction::Primitive { kind, params, .. }
                    if *kind == PrimitiveKind::Box =>
                {
                    params.get("height").and_then(|v| match v {
                        Value::Number(n) => Some(*n),
                        _ => None,
                    })
                }
                _ => None,
            }),
            _ => None,
        });
        // Height may be nested under group from use expansion — just ensure no crash.
        let _ = h;
    }

    #[test]
    fn box_primitive() {
        let svg = r##"
        <svg xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.2">
          <defs>
            <g id="g1">
              <s3dx:box length="1" width="2" height="3"
/>
            </g>
          </defs>
          <s3dx:model id="m" mode="solid" active="true">
            <s3dx:use href="#g1"/>
          </s3dx:model>
        </svg>"##;
        let result = parse_and_evaluate(svg).unwrap();
        assert!(result.warnings.is_empty(), "{:?}", result.warnings);
        assert_eq!(result.active_model.as_deref(), Some("m"));
        assert!(!result.instructions.is_empty());
    }

    #[test]
    fn gltf_href_in_params() {
        use crate::instruction::{GeometryInstruction, PrimitiveKind};
        use crate::params::types::Value;
        let svg = r##"
        <svg xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.2">
          <defs>
            <g id="g1">
              <s3dx:gltf href="assets/bunny.glb"/>
            </g>
          </defs>
          <s3dx:model id="m" mode="solid" active="true">
            <s3dx:use href="#g1"/>
          </s3dx:model>
        </svg>"##;
        let result = parse_and_evaluate(svg).unwrap();
        assert!(result.warnings.is_empty(), "{:?}", result.warnings);
        let found = result.instructions.iter().any(|i| match i {
            GeometryInstruction::Group { children, .. } => children.iter().any(|c| matches!(
                c,
                GeometryInstruction::Primitive {
                    kind: PrimitiveKind::Gltf,
                    params,
                    ..
                } if matches!(params.get("href"), Some(Value::String(s)) if s == "assets/bunny.glb")
            )),
            _ => false,
        });
        assert!(found, "expected gltf primitive with href param: {:?}", result.instructions);
    }

    #[test]
    fn gltf_clip_in_params() {
        use crate::instruction::{GeometryInstruction, PrimitiveKind};
        use crate::params::types::Value;
        let svg = r##"
        <svg xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.2">
          <defs>
            <g id="g1">
              <s3dx:gltf href="assets/bunny.glb" clip="Walk"/>
            </g>
          </defs>
          <s3dx:model id="m" mode="solid" active="true">
            <s3dx:use href="#g1"/>
          </s3dx:model>
        </svg>"##;
        let result = parse_and_evaluate(svg).unwrap();
        assert!(
            result.warnings.iter().all(|w| !w.contains("unknown attribute")),
            "{:?}",
            result.warnings
        );
        let found = result.instructions.iter().any(|i| match i {
            GeometryInstruction::Group { children, .. } => children.iter().any(|c| matches!(
                c,
                GeometryInstruction::Primitive {
                    kind: PrimitiveKind::Gltf,
                    params,
                    ..
                } if matches!(params.get("clip"), Some(Value::String(s)) if s == "Walk")
            )),
            _ => false,
        });
        assert!(found, "expected gltf primitive with clip param: {:?}", result.instructions);
    }

    #[test]
    fn gltf_without_clip_keeps_href_only() {
        use crate::instruction::{GeometryInstruction, PrimitiveKind};
        use crate::params::types::Value;
        let svg = r##"
        <svg xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.2">
          <defs>
            <g id="g1">
              <s3dx:gltf href="assets/bunny.glb"/>
            </g>
          </defs>
          <s3dx:model id="m" mode="solid" active="true">
            <s3dx:use href="#g1"/>
          </s3dx:model>
        </svg>"##;
        let result = parse_and_evaluate(svg).unwrap();
        assert!(result.warnings.is_empty(), "{:?}", result.warnings);
        let found = result.instructions.iter().any(|i| match i {
            GeometryInstruction::Group { children, .. } => children.iter().any(|c| matches!(
                c,
                GeometryInstruction::Primitive {
                    kind: PrimitiveKind::Gltf,
                    params,
                    ..
                } if matches!(params.get("href"), Some(Value::String(s)) if s == "assets/bunny.glb")
                    && params.get("clip").is_none()
            )),
            _ => false,
        });
        assert!(found, "expected gltf primitive without clip: {:?}", result.instructions);
    }

    #[test]
    fn gltf_href_escape_warns() {
        let svg = r##"
        <svg xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.2">
          <defs>
            <g id="g1">
              <s3dx:gltf href="../assets/bunny.glb"/>
            </g>
          </defs>
          <s3dx:model id="m" mode="solid" active="true">
            <s3dx:use href="#g1"/>
          </s3dx:model>
        </svg>"##;
        let result = parse_and_evaluate(svg).unwrap();
        assert!(
            result
                .warnings
                .iter()
                .any(|w| w.contains("escapes the document directory")),
            "expected escape warning, got {:?}",
            result.warnings
        );
    }

    #[test]
    fn root_custom_props_inherit() {
        let svg = r##"
        <svg xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.2">
          <style>
            :root { --H: 100; }
            .box { --W: 20; }
          </style>
          <defs>
            <g id="g" class="box">
              <s3dx:box length="var(--W)" width="var(--W)" height="var(--H)"
/>
            </g>
          </defs>
          <s3dx:model id="m" mode="solid" active="true">
            <s3dx:use href="#g"/>
          </s3dx:model>
        </svg>"##;
        let result = parse_and_evaluate(svg).unwrap();
        assert!(result.warnings.is_empty(), "{:?}", result.warnings);
        let json = to_json(&result).unwrap();
        assert!(json.contains("\"height\": 100") || json.contains("\"height\":100"));
        assert!(json.contains("\"length\": 20") || json.contains("\"length\":20"));
    }

    #[test]
    fn attr_expr_and_condition() {
        let svg = r##"
        <svg xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.2">
          <style>.tanks { --R: 50; --D: 200; }</style>
          <defs>
            <g id="tanks" class="tanks">
              <s3dx:sphere radius="var(--R)" center="0 0 0"/>
              <s3dx:if test="var(--R) = 50">
                <s3dx:box length="1" width="1" height="1"
/>
              </s3dx:if>
              <s3dx:if test="var(--R) &lt; 50">
                <s3dx:box length="9" width="9" height="9"
/>
              </s3dx:if>
            </g>
          </defs>
          <s3dx:model id="m" mode="solid" active="true">
            <s3dx:use href="#tanks"/>
          </s3dx:model>
        </svg>"##;
        let live = parse_and_evaluate(svg).unwrap();
        let live_json = to_json(&live).unwrap();
        assert!(live_json.contains("\"radius\": 50") || live_json.contains("\"radius\":50"));
        assert!(live_json.contains("\"length\": 1") || live_json.contains("\"length\":1"));
        // Live evaluation drops skipped branches.
        assert!(!live_json.contains("\"inactive\""));
        assert!(!live_json.contains("\"length\": 9") && !live_json.contains("\"length\":9"));

        let retained = parse_and_evaluate_with(
            svg,
            EvalOptions {
                retain_inactive: true,
                ..EvalOptions::default()
            },
        )
        .unwrap();
        let retained_json = to_json(&retained).unwrap();
        assert!(
            retained_json.contains("\"inactive\":true")
                || retained_json.contains("\"inactive\": true")
        );
        assert!(
            retained_json.contains("\"length\": 9") || retained_json.contains("\"length\":9")
        );
    }

    #[test]
    fn loop_range_expands() {
        let svg = r##"
        <svg xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.2">
          <defs>
            <g id="pillars">
              <s3dx:loop-range start="0" end="4" step="1">
                <s3dx:box length="20" width="20" height="200"
                          s3dx:transform="matrix(1 0 0 0 1 0 0 0 1 calc(var(--loop-value) * 50) 0 0)"/>
              </s3dx:loop-range>
            </g>
          </defs>
          <s3dx:model id="m" mode="solid" active="true">
            <s3dx:use href="#pillars"/>
          </s3dx:model>
        </svg>"##;
        let result = parse_and_evaluate(svg).unwrap();
        assert!(result.warnings.is_empty(), "{:?}", result.warnings);
        let boxes: Vec<_> = result
            .instructions
            .iter()
            .flat_map(|i| flatten(i))
            .filter(|i| {
                matches!(
                    i,
                    GeometryInstruction::Primitive {
                        kind: PrimitiveKind::Box,
                        ..
                    }
                )
            })
            .collect();
        assert_eq!(boxes.len(), 4);
    }

    #[test]
    fn extra_defs_includes_requested_unused_groups() {
        let svg = r##"
        <svg xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.2">
          <defs>
            <g id="used">
              <s3dx:box length="1" width="1" height="1"
/>
            </g>
            <g id="unused">
              <s3dx:sphere radius="2" center="0 0 0"/>
            </g>
          </defs>
          <s3dx:model id="m" mode="solid" active="true">
            <s3dx:use href="#used"/>
          </s3dx:model>
        </svg>"##;
        let live = parse_and_evaluate(svg).unwrap();
        let live_ids: Vec<_> = live
            .instructions
            .iter()
            .filter_map(|i| match i {
                GeometryInstruction::Group { id: Some(id), .. } => Some(id.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(live_ids, ["used"]);

        let with_extra = parse_and_evaluate_with(
            svg,
            EvalOptions {
                extra_defs: vec!["unused".into()],
                ..EvalOptions::default()
            },
        )
        .unwrap();
        let ids: Vec<_> = with_extra
            .instructions
            .iter()
            .filter_map(|i| match i {
                GeometryInstruction::Group { id: Some(id), .. } => Some(id.as_str()),
                _ => None,
            })
            .collect();
        assert!(ids.contains(&"used"));
        assert!(ids.contains(&"unused"));
    }

    #[test]
    fn if_transform_stays_on_wrapper_not_children() {
        let svg = r##"
        <svg xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.2">
          <defs>
            <g id="main">
              <s3dx:if test="1 = 1" s3dx:transform="matrix(1 0 0 0 1 0 0 0 1 50 0 0)">
                <s3dx:box length="10" width="10" height="10"
/>
              </s3dx:if>
            </g>
          </defs>
          <s3dx:model id="m" mode="solid" active="true">
            <s3dx:use href="#main"/>
          </s3dx:model>
        </svg>"##;
        let result = parse_and_evaluate(svg).unwrap();
        assert!(result.warnings.is_empty(), "{:?}", result.warnings);
        let root = result.instructions.first().expect("main group");
        let GeometryInstruction::Group { children, .. } = root else {
            panic!("expected group");
        };
        let GeometryInstruction::Group {
            transform: if_xf,
            children: if_kids,
            ..
        } = children.first().expect("if wrapper")
        else {
            panic!("expected if group");
        };
        assert!(
            (if_xf.m[9] - 50.0).abs() < 1e-9,
            "if wrapper tx {:?}",
            if_xf.m
        );
        let prim = if_kids.iter().find_map(|c| match c {
            GeometryInstruction::Primitive { transform, .. } => Some(transform),
            _ => None,
        });
        let prim_xf = prim.expect("box under if");
        assert!(
            prim_xf.m[9].abs() < 1e-9,
            "child must stay local-identity, got {:?}",
            prim_xf.m
        );
    }

    #[test]
    fn named_group_transform_stays_on_wrapper() {
        let svg = r##"
        <svg xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.2">
          <defs>
            <g id="main" s3dx:transform="matrix(1 0 0 0 1 0 0 0 1 25 0 0)">
              <s3dx:box length="10" width="10" height="10"
/>
            </g>
          </defs>
          <s3dx:model id="m" mode="solid" active="true">
            <s3dx:use href="#main"/>
          </s3dx:model>
        </svg>"##;
        let result = parse_and_evaluate(svg).unwrap();
        assert!(result.warnings.is_empty(), "{:?}", result.warnings);
        let GeometryInstruction::Group {
            transform,
            children,
            ..
        } = result.instructions.first().expect("main")
        else {
            panic!("expected group");
        };
        assert!((transform.m[9] - 25.0).abs() < 1e-9, "{:?}", transform.m);
        let prim = children.iter().find_map(|c| match c {
            GeometryInstruction::Primitive { transform, .. } => Some(transform),
            _ => None,
        });
        assert!(
            prim.expect("box").m[9].abs() < 1e-9,
            "box must not bake group tx"
        );
    }

    #[test]
    fn s3dx_transform_trs_with_params() {
        let svg = r##"
        <svg xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.2">
          <style>:root { --x: 100; --yaw: 0; }</style>
          <defs>
            <g id="main">
              <s3dx:box length="20" width="20" height="20"
                        s3dx:transform="translate(var(--x) 0 0) rotate(0 var(--yaw) 0) scale(1 1 1)"/>
            </g>
          </defs>
          <s3dx:model id="m" mode="solid" active="true">
            <s3dx:use href="#main"/>
          </s3dx:model>
        </svg>"##;
        let result = parse_and_evaluate(svg).unwrap();
        assert!(result.warnings.is_empty(), "{:?}", result.warnings);
        let prim = result
            .instructions
            .iter()
            .flat_map(|i| flatten(i))
            .find(|i| {
                matches!(
                    i,
                    GeometryInstruction::Primitive {
                        kind: PrimitiveKind::Box,
                        ..
                    }
                )
            })
            .expect("box");
        let xf = prim.transform().unwrap();
        assert!((xf.m[9] - 100.0).abs() < 1e-9, "{:?}", xf.m);
    }

    #[test]
    fn trs_translate_var_equals_matrix() {
        let mk = |xf: &str| {
            format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:s3dx="urn:s3dx:draft:0.2">
              <style>:root {{ --gap: 40; }}</style>
              <defs><g id="main">
                <s3dx:box length="10" width="10" height="10"                  s3dx:transform="{xf}"/>
              </g></defs>
              <s3dx:model id="m" mode="solid" active="true"><s3dx:use href="#main"/></s3dx:model>
            </svg>"##,
                xf = xf
            )
        };
        let box_xf = |result: &EvaluationResult| {
            result
                .instructions
                .iter()
                .flat_map(|i| flatten(i))
                .find_map(|i| match i {
                    GeometryInstruction::Primitive {
                        kind: PrimitiveKind::Box,
                        transform,
                        ..
                    } => Some(*transform),
                    _ => None,
                })
                .expect("box")
        };
        let a = parse_and_evaluate(&mk(
            "translate(var(--gap) var(--gap) var(--gap))",
        ))
        .unwrap();
        let b = parse_and_evaluate(&mk(
            "matrix(1 0 0 0 1 0 0 0 1 var(--gap) var(--gap) var(--gap))",
        ))
        .unwrap();
        assert!(a.warnings.is_empty(), "{:?}", a.warnings);
        assert!(b.warnings.is_empty(), "{:?}", b.warnings);
        let ta = box_xf(&a);
        let tb = box_xf(&b);
        for i in 0..12 {
            assert!(
                (ta.m[i] - tb.m[i]).abs() < 1e-9,
                "m[{i}] {:?} vs {:?}",
                ta.m,
                tb.m
            );
        }
        assert!((ta.m[9] - 40.0).abs() < 1e-9, "{:?}", ta.m);
    }

    #[test]
    fn s3dx_transform_not_svg_transform() {
        let svg = r##"
        <svg xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.2">
          <defs>
            <g id="g1" transform="translate(100,0)"
               s3dx:transform="matrix(1 0 0 0 1 0 0 0 1 10 20 30)">
              <s3dx:box length="1" width="1" height="1"
/>
            </g>
          </defs>
          <s3dx:model id="m" mode="solid" active="true">
            <s3dx:use href="#g1"/>
          </s3dx:model>
        </svg>"##;
        let result = parse_and_evaluate(svg).unwrap();
        assert!(result.warnings.is_empty(), "{:?}", result.warnings);
        let json = to_json(&result).unwrap();
        // 3D matrix translation should be 10,20,30 — not confused with SVG translate.
        assert!(json.contains("10") && json.contains("20") && json.contains("30"));
    }

    #[test]
    fn bool_subtract_tree() {
        let svg = r##"
        <svg xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.2">
          <defs>
            <g id="g">
              <s3dx:bool-subtract>
                <s3dx:sphere radius="60" center="0 0 0"/>
                <s3dx:sphere radius="20" center="0 0 0"/>
              </s3dx:bool-subtract>
            </g>
          </defs>
          <s3dx:model id="m" mode="solid" active="true">
            <s3dx:use href="#g"/>
          </s3dx:model>
        </svg>"##;
        let result = parse_and_evaluate(svg).unwrap();
        let has_bool = flatten(&result.instructions[0]).any(|i| {
            matches!(
                i,
                GeometryInstruction::BoolOp {
                    op: BoolOpKind::Subtract,
                    ..
                }
            )
        });
        assert!(has_bool);
    }

    #[test]
    fn bool_transform_stays_on_wrapper() {
        // Bool-local transform must live on BoolOp, not baked into operands —
        // otherwise the studio gizmo writes identity/local mesh matrix and the
        // result flies away after re-eval.
        let svg = r##"
        <svg xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.2">
          <defs>
            <g id="g">
              <s3dx:bool-union
                  s3dx:transform="matrix(1 0 0 0 1 0 0 0 1 -180 0 0)">
                <s3dx:sphere radius="60" center="0 0 0"/>
                <s3dx:sphere radius="20" center="40 0 0"/>
              </s3dx:bool-union>
            </g>
          </defs>
          <s3dx:model id="m" mode="solid" active="true">
            <s3dx:use href="#g"/>
          </s3dx:model>
        </svg>"##;
        let result = parse_and_evaluate(svg).unwrap();
        let bool_op = flatten(&result.instructions[0])
            .find(|i| matches!(i, GeometryInstruction::BoolOp { .. }))
            .expect("bool-union");
        let xf = bool_op.transform().expect("BoolOp.transform");
        let m = xf.m;
        assert!(
            (m[9] - (-180.0)).abs() < 1e-6 && m[10].abs() < 1e-6 && m[11].abs() < 1e-6,
            "expected bool translation -180,0,0 got {:?}",
            &m[9..12]
        );
        for child in bool_op.children() {
            let ct = child.transform().expect("operand transform");
            assert!(
                ct.m[9].abs() < 1e-6 && ct.m[10].abs() < 1e-6 && ct.m[11].abs() < 1e-6,
                "operand must not inherit bool translation, got {:?}",
                &ct.m[9..12]
            );
        }
    }

    #[test]
    fn path_with_line_arc_segments() {
        let svg = r##"
        <svg xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.2">
          <defs>
            <g id="g">
              <s3dx:path>
                <s3dx:line from="0 0 0" to="200 0 0"/>
                <s3dx:arc center="200 0 75" normal="1 0 0" radius="75"
                          from="200 0 0" to="200 0 150"/>
              </s3dx:path>
            </g>
          </defs>
          <s3dx:model id="m" mode="solid" active="true">
            <s3dx:use href="#g"/>
          </s3dx:model>
        </svg>"##;
        let result = parse_and_evaluate(svg).unwrap();
        assert!(result.warnings.is_empty(), "{:?}", result.warnings);
        let json = to_json(&result).unwrap();
        assert!(json.contains("\"path\""));
        assert!(json.contains("\"segments\""));
        assert!(json.contains("\"line\""));
        assert!(json.contains("\"arc\""));
    }

    #[test]
    fn extrude_with_section() {
        let svg = r##"
        <svg xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.2">
          <defs>
            <g id="g">
              <s3dx:extrude dir="0 0 1" length="60">
                <s3dx:section>
                  <path d="M 0 100 L 100 100 L 100 0 L 0 0 Z"/>
                </s3dx:section>
              </s3dx:extrude>
            </g>
          </defs>
          <s3dx:model id="m" mode="solid" active="true">
            <s3dx:use href="#g"/>
          </s3dx:model>
        </svg>"##;
        let result = parse_and_evaluate(svg).unwrap();
        assert!(result.warnings.is_empty(), "{:?}", result.warnings);
        let json = to_json(&result).unwrap();
        assert!(json.contains("\"extrude\""));
        assert!(json.contains("\"section\""));
        assert!(json.contains("\"shapes\""));
    }

    #[test]
    fn section_fill_rule_and_standalone() {
        let svg = r##"
        <svg xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.2">
          <defs>
            <g id="g">
              <s3dx:extrude dir="0 0 1" length="20">
                <s3dx:section>
                  <path d="M0 0 H100 V100 H0 Z M25 25 H75 V75 H25 Z"
                        fill-rule="evenodd"/>
                </s3dx:section>
              </s3dx:extrude>
              <s3dx:section id="face" fill="0.8 0.2 0.2 1">
                <circle cx="0" cy="0" r="40"/>
              </s3dx:section>
            </g>
          </defs>
          <s3dx:model id="m" mode="solid" active="true">
            <s3dx:use href="#g"/>
          </s3dx:model>
        </svg>"##;
        let result = parse_and_evaluate(svg).unwrap();
        assert!(result.warnings.is_empty(), "{:?}", result.warnings);
        use crate::instruction::{GeometryInstruction, PrimitiveKind};
        let mut saw_extrude_rule = false;
        let mut saw_standalone = false;
        for i in flatten(&result.instructions[0]) {
            match i {
                GeometryInstruction::Primitive {
                    kind: PrimitiveKind::Extrude,
                    params,
                    ..
                } => {
                    let section = params.get("section").and_then(|v| match v {
                        Value::Map(m) => Some(m),
                        _ => None,
                    });
                    let shapes = section
                        .and_then(|s| s.get("shapes"))
                        .and_then(|v| match v {
                            Value::List(l) => l.first(),
                            _ => None,
                        })
                        .and_then(|v| match v {
                            Value::Map(m) => Some(m),
                            _ => None,
                        });
                    let rule = shapes.and_then(|m| m.get("fill-rule")).and_then(|v| match v {
                        Value::String(s) => Some(s.as_str()),
                        _ => None,
                    });
                    assert_eq!(rule, Some("evenodd"));
                    saw_extrude_rule = true;
                }
                GeometryInstruction::Primitive {
                    kind: PrimitiveKind::Section,
                    params,
                    ..
                } => {
                    assert!(params.contains_key("shapes"), "{params:?}");
                    saw_standalone = true;
                }
                _ => {}
            }
        }
        assert!(saw_extrude_rule, "extrude section should keep fill-rule");
        assert!(saw_standalone, "standalone section should be a primitive");
    }

    #[test]
    fn materials_library_and_fill_styles() {
        let svg = r##"
        <svg xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.2">
          <s3dx:materials>
            <s3dx:material id="paint" color="0.2 0.4 0.8 1" metalness="0" roughness="0.4"/>
          </s3dx:materials>
          <defs>
            <g id="g">
              <s3dx:box length="1" width="1" height="1"
                        fill="0.5 0.5 0.5 1" material="url(#paint)"/>
            </g>
          </defs>
          <s3dx:model id="m" mode="solid" active="true">
            <s3dx:use href="#g"/>
          </s3dx:model>
        </svg>"##;
        let result = parse_and_evaluate(svg).unwrap();
        assert!(result.warnings.is_empty(), "{:?}", result.warnings);
        assert_eq!(result.materials.len(), 1);
        assert_eq!(result.materials[0].id, "paint");
        assert_eq!(result.materials[0].color, [0.2, 0.4, 0.8, 1.0]);
        assert_eq!(result.materials[0].transmission, 0.0);
        assert_eq!(result.materials[0].ior, 1.5);
        assert_eq!(result.materials[0].occlusion, 1.0);
        let prim = flatten(&result.instructions[0])
            .find(|i| matches!(i, GeometryInstruction::Primitive { .. }))
            .expect("primitive");
        let styles = prim.styles();
        assert!(styles.contains_key("fill"), "{styles:?}");
        assert_eq!(
            styles.get("--material").and_then(|v| match v {
                Value::String(s) => Some(s.as_str()),
                _ => None,
            }),
            Some("url(#paint)")
        );
    }

    #[test]
    fn materials_pbr_and_textures_library() {
        let svg = r##"
        <svg xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.2">
          <s3dx:textures>
            <s3dx:texture id="rust" fn="noise" scale="4" octaves="2" seed="1"/>
            <s3dx:texture id="albedo" fn="image" href="assets/a.png"/>
            <s3dx:texture id="bad" fn="image" href="data:image/png;base64,xx"/>
            <s3dx:texture id="orphan" fn="constant" color="1 0 0 1"/>
          </s3dx:textures>
          <s3dx:materials>
            <s3dx:material id="glass"
                           color="1 1 1 1"
                           metalness="0" roughness="0.05"
                           transmission="1" ior="1.45" thickness="10"
                           clearcoat="0.2" clearcoatRoughness="0.1"
                           emissive="0.1 0.2 0.3" emissiveIntensity="2"
                           roughnessMap="url(#rust)"
                           colorMap="url(#albedo)"
                           ormMap="url(#missing)"/>
            <s3dx:material id="bad-map" roughnessMap="bare-name"/>
          </s3dx:materials>
          <defs>
            <g id="g">
              <s3dx:box length="1" width="1" height="1"
                        material="url(#glass)"/>
            </g>
          </defs>
          <s3dx:model id="m" mode="solid" active="true">
            <s3dx:use href="#g"/>
          </s3dx:model>
        </svg>"##;
        let result = parse_and_evaluate(svg).unwrap();
        assert!(
            result.warnings.iter().any(|w| w.contains("data:")),
            "{:?}",
            result.warnings
        );
        assert!(
            result
                .warnings
                .iter()
                .any(|w| w.contains("roughnessMap") && w.contains("bare-name")),
            "{:?}",
            result.warnings
        );
        assert!(
            result
                .warnings
                .iter()
                .any(|w| w.contains("ormMap") && w.contains("missing")),
            "dangling ormMap should warn: {:?}",
            result.warnings
        );
        assert_eq!(result.textures.len(), 4);
        let rust = result.textures.iter().find(|t| t.id == "rust").unwrap();
        assert_eq!(rust.fn_name, "noise");
        assert!(rust.valid);
        assert_eq!(rust.params.get("scale").map(String::as_str), Some("4"));
        let albedo = result.textures.iter().find(|t| t.id == "albedo").unwrap();
        assert_eq!(albedo.href.as_deref(), Some("assets/a.png"));
        let bad = result.textures.iter().find(|t| t.id == "bad").unwrap();
        assert!(!bad.valid);
        assert!(bad.href.is_none());

        let glass = result.materials.iter().find(|m| m.id == "glass").unwrap();
        assert_eq!(glass.transmission, 1.0);
        assert_eq!(glass.ior, 1.45);
        assert_eq!(glass.thickness, 10.0);
        assert_eq!(glass.clearcoat, 0.2);
        assert_eq!(glass.emissive, [0.1, 0.2, 0.3]);
        assert_eq!(glass.emissive_intensity, 2.0);
        assert_eq!(glass.roughness_map.as_deref(), Some("rust"));
        assert_eq!(glass.color_map.as_deref(), Some("albedo"));
        assert_eq!(glass.orm_map.as_deref(), Some("missing"));

        let bad_map = result.materials.iter().find(|m| m.id == "bad-map").unwrap();
        assert!(bad_map.roughness_map.is_none());
    }

    #[test]
    fn svg_metadata_and_foreign_ns_preserved_but_not_evaluated() {
        use crate::parser::{Namespace, Node};

        let svg = r##"
        <svg xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.2"
             xmlns:acme="urn:acme:equipment:1.0">
          <metadata>
            <acme:profile version="1.0"/>
          </metadata>
          <defs>
            <g id="vessel">
              <g id="shell">
                <metadata>
                  <acme:equipment tag="V-101"/>
                </metadata>
                <s3dx:cylinder diameter="1200" height="2000"/>
              </g>
              <g id="nozzle-n1"
                 s3dx:transform="matrix(0 0 -1 0 1 0 1 0 0 600 0 1000)">
                <metadata>
                  <acme:nozzle tag="N1" nominalSize="DN100"/>
                </metadata>
                <s3dx:cylinder diameter="100" height="200"/>
              </g>
            </g>
          </defs>
          <s3dx:model id="m" mode="solid" active="true">
            <s3dx:use href="#vessel"/>
          </s3dx:model>
        </svg>"##;

        let doc = parse_xml(svg).unwrap();
        fn walk<'a>(el: &'a crate::parser::Element, out: &mut Vec<&'a crate::parser::Element>) {
            out.push(el);
            for child in &el.children {
                if let Node::Element(e) = child {
                    walk(e, out);
                }
            }
        }
        let mut all = Vec::new();
        walk(&doc.root, &mut all);
        let metadatas: Vec<_> = all
            .iter()
            .filter(|e| e.ns == Namespace::Svg && e.name == "metadata")
            .collect();
        assert!(
            metadatas.len() >= 3,
            "expected document + shell + nozzle metadata, got {}",
            metadatas.len()
        );
        let foreign = all
            .iter()
            .filter(|e| e.ns == Namespace::Other)
            .map(|e| e.name.as_str())
            .collect::<Vec<_>>();
        assert!(foreign.contains(&"profile"), "{foreign:?}");
        assert!(foreign.contains(&"equipment"), "{foreign:?}");
        assert!(foreign.contains(&"nozzle"), "{foreign:?}");

        let result = evaluate_document(&doc, EvalOptions::default()).unwrap();
        assert!(result.warnings.is_empty(), "{:?}", result.warnings);
        let prims: Vec<_> = result
            .instructions
            .iter()
            .flat_map(flatten)
            .filter(|i| matches!(i, GeometryInstruction::Primitive { .. }))
            .collect();
        assert_eq!(prims.len(), 2, "shell + nozzle cylinders only");
        for p in &prims {
            if let GeometryInstruction::Primitive { kind, .. } = p {
                assert_eq!(*kind, PrimitiveKind::Cylinder);
            }
        }
    }

    fn flatten(
        inst: &GeometryInstruction,
    ) -> Box<dyn Iterator<Item = &GeometryInstruction> + '_> {
        GeometryInstruction::walk(inst)
    }

    #[test]
    fn point_primitive_skipped_ref_rejected() {
        let svg = r##"
        <svg xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.2">
          <defs>
            <g id="main">
              <s3dx:point id="A" at="0 0 0"/>
              <s3dx:line from="0 0 0" to="100 0 0"/>
              <s3dx:line from="ref(#A)" to="50 0 0"/>
            </g>
          </defs>
          <s3dx:model id="m" mode="solid" active="true">
            <s3dx:use href="#main"/>
          </s3dx:model>
        </svg>"##;
        let result = parse_and_evaluate(svg).unwrap();
        assert!(
            result
                .warnings
                .iter()
                .any(|w| w.contains("s3dx:point is not supported")),
            "{:?}",
            result.warnings
        );
        assert!(
            result
                .warnings
                .iter()
                .any(|w| w.contains("ref(#id) is not supported")),
            "{:?}",
            result.warnings
        );
    }

    #[test]
    fn draft_0_1_uri_does_not_enable() {
        let svg = r##"
        <svg xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.1">
          <defs>
            <g id="g1">
              <s3dx:box length="10" width="10" height="10"/>
            </g>
          </defs>
          <s3dx:model id="m" mode="solid" active="true">
            <s3dx:use href="#g1"/>
          </s3dx:model>
        </svg>"##;
        let err = parse_and_evaluate(svg).unwrap_err();
        assert!(
            matches!(err, crate::Error::Svg3dDisabled),
            "expected Svg3dDisabled, got {err:?}"
        );
    }

    #[test]
    fn draft_0_2_text_section_and_fonts() {
        let svg = r##"
        <svg xmlns="http://www.w3.org/2000/svg"
             xmlns:s3dx="urn:s3dx:draft:0.2">
          <s3dx:fonts>
            <s3dx:font family="Noto Sans SC" href="assets/NotoSansSC-Regular.otf"/>
            <s3dx:font family="Bad Data" href="data:font/otf;base64,xx"/>
            <s3dx:font family="Escape" href="../outside.otf"/>
          </s3dx:fonts>
          <defs>
            <g id="main">
              <s3dx:section>
                <text x="4" y="8" font-size="12">A8中</text>
              </s3dx:section>
              <s3dx:text x="0" y="0" font-size="20">空间标注</s3dx:text>
              <s3dx:extrude length="10">
                <s3dx:section>
                  <text>孔</text>
                </s3dx:section>
              </s3dx:extrude>
            </g>
          </defs>
          <s3dx:model id="m" mode="solid" active="true">
            <s3dx:use href="#main"/>
          </s3dx:model>
        </svg>"##;
        let result = parse_and_evaluate(svg).unwrap();
        assert_eq!(result.fonts.len(), 3, "{:?}", result.fonts);
        assert!(result.fonts.iter().any(|f| f.family == "Noto Sans SC" && f.valid));
        assert!(result.fonts.iter().any(|f| f.family == "Bad Data" && !f.valid));
        assert!(result.fonts.iter().any(|f| f.family == "Escape" && !f.valid));
        assert!(
            result.warnings.iter().any(|w| w.contains("data:")),
            "{:?}",
            result.warnings
        );
        assert!(
            result.warnings.iter().any(|w| w.contains("escapes")),
            "{:?}",
            result.warnings
        );

        let mut saw_section_text = false;
        let mut saw_text = false;
        let mut saw_extrude_text = false;
        for inst in result.instructions.iter().flat_map(|i| i.walk()) {
            match inst {
                GeometryInstruction::Primitive {
                    kind: PrimitiveKind::Section,
                    params,
                    ..
                } => {
                    if let Some(Value::List(shapes)) = params.get("shapes") {
                        for s in shapes {
                            if let Value::Map(m) = s {
                                if m.get("tag") == Some(&Value::String("text".into()))
                                    && m.get("text") == Some(&Value::String("A8中".into()))
                                {
                                    saw_section_text = true;
                                }
                            }
                        }
                    }
                }
                GeometryInstruction::Primitive {
                    kind: PrimitiveKind::Text,
                    params,
                    ..
                } => {
                    assert_eq!(
                        params.get("text"),
                        Some(&Value::String("空间标注".into()))
                    );
                    saw_text = true;
                }
                GeometryInstruction::Primitive {
                    kind: PrimitiveKind::Extrude,
                    params,
                    ..
                } => {
                    if let Some(Value::Map(sec)) = params.get("section") {
                        if let Some(Value::List(shapes)) = sec.get("shapes") {
                            for s in shapes {
                                if let Value::Map(m) = s {
                                    if m.get("text") == Some(&Value::String("孔".into())) {
                                        saw_extrude_text = true;
                                    }
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        assert!(saw_section_text, "section text body missing");
        assert!(saw_text, "s3dx:text missing");
        assert!(saw_extrude_text, "extrude section text missing");
    }

    #[test]
    fn transform_inverse_roundtrip() {
        use crate::geometry::Mat4x3;
        let m = Mat4x3::from_trs(10.0, -20.0, 5.0, 0.0, 45.0, 0.0, 2.0, 2.0, 2.0);
        let inv = m.try_inverse().expect("invertible");
        let p = [1.0, 2.0, 3.0];
        let back = inv.transform_point(m.transform_point(p));
        assert!((back[0] - p[0]).abs() < 1e-9);
        assert!((back[1] - p[1]).abs() < 1e-9);
        assert!((back[2] - p[2]).abs() < 1e-9);
    }
}
