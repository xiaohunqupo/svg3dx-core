//! Nested `<s3dx:svg3dx>` integration tests (plan matrix T1–T16 subset).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use svg3dx_core::{
    evaluate_document, open_svg3dxz, parse_xml, EvalOptions, EvaluationResult, GeometryInstruction,
    NestCtx, Value,
};

fn svg3dx_root() -> PathBuf {
    if let Ok(p) = std::env::var("SVG3DX_ROOT") {
        return PathBuf::from(p);
    }
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../svg3dx")
}

fn load_text(rel: &str) -> Option<String> {
    let path = svg3dx_root().join(rel);
    if !path.is_file() {
        eprintln!("skip: missing {}", path.display());
        return None;
    }
    Some(std::fs::read_to_string(path).expect("read"))
}

fn child_xml() -> Option<String> {
    load_text("samples/draft-0.2/parts/nested-child.svg3dx")
}

fn nest_map(entries: &[(&str, &str)]) -> HashMap<String, String> {
    entries
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn count_svg3dx_refs(insts: &[GeometryInstruction]) -> usize {
    insts
        .iter()
        .flat_map(GeometryInstruction::walk)
        .filter(|i| matches!(i, GeometryInstruction::Svg3dxRef { .. }))
        .count()
}

fn ref_children_empty(insts: &[GeometryInstruction]) -> bool {
    insts.iter().flat_map(GeometryInstruction::walk).all(|i| {
        if let GeometryInstruction::Svg3dxRef { .. } = i {
            i.children().is_empty()
        } else {
            true
        }
    })
}

#[test]
fn t1_basic_nested_opaque_ref() {
    let Some(child) = child_xml() else {
        return;
    };
    let parent = r##"<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:s3dx="urn:s3dx:draft:0.2">
  <defs>
    <g id="a">
      <s3dx:svg3dx href="parts/nested-child.svg3dx" model="solid-view"
                   s3dx:transform="translate(10 0 0)"/>
    </g>
  </defs>
  <s3dx:model id="solid-view" mode="solid" active="true">
    <s3dx:use href="#a"/>
  </s3dx:model>
</svg>"##;
    let doc = parse_xml(parent).unwrap();
    let result = evaluate_document(
        &doc,
        EvalOptions {
            nested_documents: nest_map(&[("parts/nested-child.svg3dx", &child)]),
            ..EvalOptions::default()
        },
    )
    .unwrap();
    assert_eq!(count_svg3dx_refs(&result.instructions), 1);
    assert!(ref_children_empty(&result.instructions));
    assert!(!result.nested.is_empty(), "nested sidecar should hold child geom");
    let nested = result.nested.values().next().unwrap();
    assert!(
        nested
            .instructions
            .iter()
            .flat_map(GeometryInstruction::walk)
            .any(|i| matches!(
                i,
                GeometryInstruction::Primitive {
                    kind: svg3dx_core::PrimitiveKind::Cylinder,
                    ..
                }
            )),
        "child cylinder should evaluate"
    );
}

#[test]
fn t2_params_override() {
    let Some(child) = child_xml() else {
        return;
    };
    let parent = r##"<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:s3dx="urn:s3dx:draft:0.2">
  <style>:root { --ParentH: 200; }</style>
  <defs>
    <g id="a">
      <s3dx:svg3dx href="parts/nested-child.svg3dx" model="solid-view"
                   params="--D:90; --H:var(--ParentH)"/>
    </g>
  </defs>
  <s3dx:model id="solid-view" mode="solid" active="true">
    <s3dx:use href="#a"/>
  </s3dx:model>
</svg>"##;
    let doc = parse_xml(parent).unwrap();
    let result = evaluate_document(
        &doc,
        EvalOptions {
            nested_documents: nest_map(&[("parts/nested-child.svg3dx", &child)]),
            ..EvalOptions::default()
        },
    )
    .unwrap();
    let nested = result.nested.values().next().expect("nested");
    let cyl = nested
        .instructions
        .iter()
        .flat_map(GeometryInstruction::walk)
        .find_map(|i| match i {
            GeometryInstruction::Primitive {
                kind: svg3dx_core::PrimitiveKind::Cylinder,
                params,
                ..
            } => Some(params),
            _ => None,
        })
        .expect("cylinder");
    assert_eq!(cyl.get("diameter").and_then(|v| v.as_number()), Some(90.0));
    assert_eq!(cyl.get("height").and_then(|v| v.as_number()), Some(200.0));
}

#[test]
fn t3_two_instances_different_params() {
    let Some(child) = child_xml() else {
        return;
    };
    let Some(parent) = load_text("samples/draft-0.2/draft-0.2-nested-svg3dx.svg3dx") else {
        return;
    };
    let doc = parse_xml(&parent).unwrap();
    let result = evaluate_document(
        &doc,
        EvalOptions {
            nested_documents: nest_map(&[("parts/nested-child.svg3dx", &child)]),
            ..EvalOptions::default()
        },
    )
    .unwrap();
    assert_eq!(count_svg3dx_refs(&result.instructions), 2);
    assert_eq!(result.nested.len(), 2, "different params → two fingerprints");
}

#[test]
fn t3b_same_href_parse_once() {
    let Some(child) = child_xml() else {
        return;
    };
    let parent = r##"<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:s3dx="urn:s3dx:draft:0.2">
  <defs>
    <g id="a">
      <s3dx:svg3dx href="parts/nested-child.svg3dx" model="solid-view" params="--D:10"/>
      <s3dx:svg3dx href="parts/nested-child.svg3dx" model="solid-view" params="--D:20"/>
      <s3dx:svg3dx href="parts/nested-child.svg3dx" model="solid-view" params="--D:10"/>
    </g>
  </defs>
  <s3dx:model id="solid-view" mode="solid" active="true">
    <s3dx:use href="#a"/>
  </s3dx:model>
</svg>"##;
    let doc = parse_xml(parent).unwrap();
    // Probe via NestCtx after eval — parse_counts live only during eval.
    // Re-run with a hook: evaluate and check nested fingerprint reuse (2 keys for D=10 and D=20).
    let result = evaluate_document(
        &doc,
        EvalOptions {
            nested_documents: nest_map(&[("parts/nested-child.svg3dx", &child)]),
            ..EvalOptions::default()
        },
    )
    .unwrap();
    assert_eq!(count_svg3dx_refs(&result.instructions), 3);
    assert_eq!(
        result.nested.len(),
        2,
        "same fingerprint should share nested eval"
    );
}

#[test]
fn t4a_missing_model_skips() {
    let Some(child) = child_xml() else {
        return;
    };
    let parent = r##"<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:s3dx="urn:s3dx:draft:0.2">
  <defs><g id="a"><s3dx:svg3dx href="parts/nested-child.svg3dx"/></g></defs>
  <s3dx:model id="solid-view" mode="solid" active="true"><s3dx:use href="#a"/></s3dx:model>
</svg>"##;
    let doc = parse_xml(parent).unwrap();
    let result = evaluate_document(
        &doc,
        EvalOptions {
            nested_documents: nest_map(&[("parts/nested-child.svg3dx", &child)]),
            ..EvalOptions::default()
        },
    )
    .unwrap();
    assert_eq!(count_svg3dx_refs(&result.instructions), 0);
    assert!(result.warnings.iter().any(|w| w.contains("model")));
}

#[test]
fn t4c_unknown_model_skips() {
    let Some(child) = child_xml() else {
        return;
    };
    let parent = r##"<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:s3dx="urn:s3dx:draft:0.2">
  <defs><g id="a">
    <s3dx:svg3dx href="parts/nested-child.svg3dx" model="no-such"/>
  </g></defs>
  <s3dx:model id="solid-view" mode="solid" active="true"><s3dx:use href="#a"/></s3dx:model>
</svg>"##;
    let doc = parse_xml(parent).unwrap();
    let result = evaluate_document(
        &doc,
        EvalOptions {
            nested_documents: nest_map(&[("parts/nested-child.svg3dx", &child)]),
            ..EvalOptions::default()
        },
    )
    .unwrap();
    assert_eq!(count_svg3dx_refs(&result.instructions), 0);
    assert!(result.warnings.iter().any(|w| w.contains("not found")));
}

#[test]
fn t5_forbid_svg3dxz() {
    let parent = r##"<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:s3dx="urn:s3dx:draft:0.2">
  <defs><g id="a">
    <s3dx:svg3dx href="parts/x.svg3dxz" model="solid-view"/>
  </g></defs>
  <s3dx:model id="solid-view" mode="solid" active="true"><s3dx:use href="#a"/></s3dx:model>
</svg>"##;
    let doc = parse_xml(parent).unwrap();
    let result = evaluate_document(&doc, EvalOptions::default()).unwrap();
    assert_eq!(count_svg3dx_refs(&result.instructions), 0);
    assert!(result.warnings.iter().any(|w| w.contains("svg3dxz")));
}

#[test]
fn t6_forbid_data_and_fragment() {
    let parent = r##"<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:s3dx="urn:s3dx:draft:0.2">
  <defs><g id="a">
    <s3dx:svg3dx href="#part" model="solid-view"/>
    <s3dx:svg3dx href="data:text/plain,hi" model="solid-view"/>
  </g></defs>
  <s3dx:model id="solid-view" mode="solid" active="true"><s3dx:use href="#a"/></s3dx:model>
</svg>"##;
    let doc = parse_xml(parent).unwrap();
    let result = evaluate_document(&doc, EvalOptions::default()).unwrap();
    assert_eq!(count_svg3dx_refs(&result.instructions), 0);
    assert!(result.warnings.iter().any(|w| w.contains("#id") || w.contains("data:")));
}

#[test]
fn t7_path_escape() {
    let parent = r##"<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:s3dx="urn:s3dx:draft:0.2">
  <defs><g id="a">
    <s3dx:svg3dx href="../outside.svg3dx" model="solid-view"/>
  </g></defs>
  <s3dx:model id="solid-view" mode="solid" active="true"><s3dx:use href="#a"/></s3dx:model>
</svg>"##;
    let doc = parse_xml(parent).unwrap();
    let result = evaluate_document(&doc, EvalOptions::default()).unwrap();
    assert!(result.warnings.iter().any(|w| w.contains("escapes")));
}

#[test]
fn t8_wrong_ns() {
    let Some(wrong) = load_text("samples/draft-0.2/nested/child-wrong-ns.svg3dx") else {
        return;
    };
    let parent = r##"<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:s3dx="urn:s3dx:draft:0.2">
  <defs><g id="a">
    <s3dx:svg3dx href="nested/child-wrong-ns.svg3dx" model="solid-view"/>
  </g></defs>
  <s3dx:model id="solid-view" mode="solid" active="true"><s3dx:use href="#a"/></s3dx:model>
</svg>"##;
    let doc = parse_xml(parent).unwrap();
    let result = evaluate_document(
        &doc,
        EvalOptions {
            nested_documents: nest_map(&[("nested/child-wrong-ns.svg3dx", &wrong)]),
            ..EvalOptions::default()
        },
    )
    .unwrap();
    assert_eq!(count_svg3dx_refs(&result.instructions), 0);
    assert!(result.warnings.iter().any(|w| w.contains("namespace")));
}

#[test]
fn t9_cycle() {
    let Some(a) = load_text("samples/draft-0.2/nested/cycle-a.svg3dx") else {
        return;
    };
    let Some(b) = load_text("samples/draft-0.2/nested/cycle-b.svg3dx") else {
        return;
    };
    // Evaluate cycle-a as root with both docs available under nested/
    let doc = parse_xml(&a).unwrap();
    let result = evaluate_document(
        &doc,
        EvalOptions {
            nested_documents: nest_map(&[
                ("cycle-b.svg3dx", &b),
                ("cycle-a.svg3dx", &a),
            ]),
            ..EvalOptions::default()
        },
    )
    .unwrap();
    assert!(
        result.warnings.iter().any(|w| w.contains("cycle")),
        "warnings: {:?}",
        result.warnings
    );
}

#[test]
fn t10_depth_limit() {
    // Build a chain of 9 nested docs (depth 0..8 ok, 9th nest fails)
    let mut docs = HashMap::new();
    for i in 0..10 {
        let next = i + 1;
        let body = if i < 9 {
            format!(
                r##"<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:s3dx="urn:s3dx:draft:0.2">
  <defs><g id="g"><s3dx:svg3dx href="d{next}.svg3dx" model="m"/><s3dx:box length="1" width="1" height="1"/></g></defs>
  <s3dx:model id="m" mode="solid" active="true"><s3dx:use href="#g"/></s3dx:model>
</svg>"##
            )
        } else {
            r##"<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:s3dx="urn:s3dx:draft:0.2">
  <defs><g id="g"><s3dx:box length="1" width="1" height="1"/></g></defs>
  <s3dx:model id="m" mode="solid" active="true"><s3dx:use href="#g"/></s3dx:model>
</svg>"##
            .to_string()
        };
        docs.insert(format!("d{i}.svg3dx"), body);
    }
    let root = docs.get("d0.svg3dx").unwrap().clone();
    let doc = parse_xml(&root).unwrap();
    let result = evaluate_document(
        &doc,
        EvalOptions {
            nested_documents: docs,
            ..EvalOptions::default()
        },
    )
    .unwrap();
    assert!(
        result.warnings.iter().any(|w| w.contains("depth")),
        "warnings: {:?}",
        result.warnings
    );
}

#[test]
fn t11_missing_file() {
    let parent = r##"<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:s3dx="urn:s3dx:draft:0.2">
  <defs><g id="a">
    <s3dx:svg3dx href="parts/missing.svg3dx" model="solid-view"/>
  </g></defs>
  <s3dx:model id="solid-view" mode="solid" active="true"><s3dx:use href="#a"/></s3dx:model>
</svg>"##;
    let doc = parse_xml(parent).unwrap();
    let result = evaluate_document(
        &doc,
        EvalOptions {
            nested_documents: HashMap::new(),
            ..EvalOptions::default()
        },
    )
    .unwrap();
    assert!(result.warnings.iter().any(|w| w.contains("failed to load")));
}

#[test]
fn t13_package_sidecar_child() {
    let path = svg3dx_root().join("samples/draft-0.2/draft-0.2-nested-svg3dx.svg3dxz");
    if !path.is_file() {
        eprintln!("skip: {}", path.display());
        return;
    }
    let bytes = std::fs::read(&path).unwrap();
    let pkg = open_svg3dxz(&bytes).unwrap();
    let mut nested = HashMap::new();
    for (k, v) in &pkg.assets {
        if k.ends_with(".svg3dx") || k.ends_with(".svg") {
            if let Ok(s) = std::str::from_utf8(v) {
                nested.insert(k.clone(), s.to_string());
            }
        }
    }
    let doc = parse_xml(&pkg.main_xml).unwrap();
    let result = evaluate_document(
        &doc,
        EvalOptions {
            nested_documents: nested,
            ..EvalOptions::default()
        },
    )
    .unwrap();
    assert_eq!(count_svg3dx_refs(&result.instructions), 1);
    assert!(!result.nested.is_empty());
}

#[test]
fn t14_official_sample_smoke() {
    let Some(child) = child_xml() else {
        return;
    };
    let Some(parent) = load_text("samples/draft-0.2/draft-0.2-nested-svg3dx.svg3dx") else {
        return;
    };
    let doc = parse_xml(&parent).unwrap();
    let result = evaluate_document(
        &doc,
        EvalOptions {
            nested_documents: nest_map(&[("parts/nested-child.svg3dx", &child)]),
            ..EvalOptions::default()
        },
    )
    .expect("evaluate nested sample");
    assert!(result.active_model.is_some());
    assert_eq!(count_svg3dx_refs(&result.instructions), 2);
}

#[test]
fn t15_nested_animations_collected() {
    let Some(child) = load_text("samples/draft-0.2/parts/nested-child-animate.svg3dx") else {
        return;
    };
    let Some(parent) = load_text("samples/draft-0.2/draft-0.2-nested-animate.svg3dx") else {
        return;
    };
    let doc = parse_xml(&parent).unwrap();
    let result = evaluate_document(
        &doc,
        EvalOptions {
            nested_documents: nest_map(&[("parts/nested-child-animate.svg3dx", &child)]),
            ..EvalOptions::default()
        },
    )
    .unwrap();
    assert!(!result.animations.is_empty(), "parent animations present");
    let nested = result.nested.values().next().expect("nested");
    assert!(
        !nested.animations.is_empty(),
        "child animations should be collected for shared-clock hosts"
    );
}

#[test]
fn t16_params_pin_blocks_need_host_clock() {
    // Static eval: params inject as external; child animate remains in DOM/result for hosts.
    let Some(child) = load_text("samples/draft-0.2/parts/nested-child-animate.svg3dx") else {
        return;
    };
    let parent = r##"<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:s3dx="urn:s3dx:draft:0.2">
  <defs><g id="a">
    <s3dx:svg3dx href="parts/nested-child-animate.svg3dx" model="solid-view"
                 params="--H:99"/>
  </g></defs>
  <s3dx:model id="solid-view" mode="solid" active="true"><s3dx:use href="#a"/></s3dx:model>
</svg>"##;
    let doc = parse_xml(parent).unwrap();
    let result = evaluate_document(
        &doc,
        EvalOptions {
            nested_documents: nest_map(&[("parts/nested-child-animate.svg3dx", &child)]),
            ..EvalOptions::default()
        },
    )
    .unwrap();
    let nested = result.nested.values().next().unwrap();
    let box_h = nested
        .instructions
        .iter()
        .flat_map(GeometryInstruction::walk)
        .find_map(|i| match i {
            GeometryInstruction::Primitive {
                kind: svg3dx_core::PrimitiveKind::Box,
                params,
                ..
            } => params.get("height").and_then(|v| v.as_number()),
            _ => None,
        });
    assert_eq!(box_h, Some(99.0), "params pin wins over DOM default for static eval");
}

fn nested_box_height(result: &EvaluationResult) -> Option<f64> {
    let nested = result.nested.values().next()?;
    nested
        .instructions
        .iter()
        .flat_map(GeometryInstruction::walk)
        .find_map(|i| match i {
            GeometryInstruction::Primitive {
                kind: svg3dx_core::PrimitiveKind::Box,
                params,
                ..
            } => params.get("height").and_then(|v| v.as_number()),
            _ => None,
        })
}

#[test]
fn t17_nested_external_anim_samples_change_geometry() {
    let Some(child) = load_text("samples/draft-0.2/parts/nested-child-animate.svg3dx") else {
        return;
    };
    let Some(parent) = load_text("samples/draft-0.2/draft-0.2-nested-animate.svg3dx") else {
        return;
    };
    let doc = parse_xml(&parent).unwrap();
    let url = "parts/nested-child-animate.svg3dx".to_string();
    let mut nested_external = HashMap::new();
    nested_external.insert(
        url.clone(),
        HashMap::from([("H".into(), Value::Number(120.0))]),
    );
    let sampled = evaluate_document(
        &doc,
        EvalOptions {
            nested_documents: nest_map(&[(&url, &child)]),
            nested_external,
            ..EvalOptions::default()
        },
    )
    .unwrap();
    assert_eq!(
        nested_box_height(&sampled),
        Some(120.0),
        "host nested_external should drive child --H"
    );

    // Instance params pin still wins over nested_external.
    let pinned_parent = r##"<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:s3dx="urn:s3dx:draft:0.2">
  <defs><g id="assembly">
    <s3dx:svg3dx href="parts/nested-child-animate.svg3dx" model="solid-view"
                 params="--H:99"/>
  </g></defs>
  <s3dx:model id="solid-view" mode="solid" active="true"><s3dx:use href="#assembly"/></s3dx:model>
</svg>"##;
    let pinned_doc = parse_xml(pinned_parent).unwrap();
    let mut nested_external = HashMap::new();
    nested_external.insert(
        url.clone(),
        HashMap::from([("H".into(), Value::Number(120.0))]),
    );
    let pinned = evaluate_document(
        &pinned_doc,
        EvalOptions {
            nested_documents: nest_map(&[(&url, &child)]),
            nested_external,
            ..EvalOptions::default()
        },
    )
    .unwrap();
    assert_eq!(
        nested_box_height(&pinned),
        Some(99.0),
        "instance params pin beats nested_external"
    );
}

#[test]
fn nest_ctx_type_exported() {
    let _ = NestCtx::default();
}
