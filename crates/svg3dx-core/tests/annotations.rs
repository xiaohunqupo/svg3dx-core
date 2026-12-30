use std::collections::HashMap;

use svg3dx_core::{parse_and_evaluate, parse_and_evaluate_with_params, GeometryInstruction, PrimitiveKind};

fn eval(svg: &str) -> svg3dx_core::EvaluationResult {
    parse_and_evaluate(svg).expect("evaluate")
}

fn primitives(
    result: &svg3dx_core::EvaluationResult,
) -> Vec<(PrimitiveKind, std::collections::HashMap<String, String>)> {
    result
        .instructions
        .iter()
        .flat_map(GeometryInstruction::walk)
        .filter_map(|inst| match inst {
            GeometryInstruction::Primitive { kind, params, .. } => Some((
                *kind,
                params
                    .iter()
                    .map(|(k, v)| (k.clone(), v.expand_for_attr()))
                    .collect(),
            )),
            _ => None,
        })
        .collect()
}

fn wrap(body: &str) -> String {
    format!(
        r##"
        <svg xmlns="http://www.w3.org/2000/svg" xmlns:s3dx="urn:s3dx:draft:0.2">
          <style>:root {{ --D: 80; --L: 120; --R: 36; --sweep: 90; }}</style>
          <defs><g id="main">{body}</g></defs>
          <s3dx:model id="m" mode="solid" active="true"><s3dx:use href="#main"/></s3dx:model>
        </svg>"##
    )
}

fn text_of(params: &std::collections::HashMap<String, String>) -> String {
    params.get("text").cloned().unwrap_or_default()
}

fn sample_path() -> std::path::PathBuf {
    let root = std::env::var("SVG3DX_ROOT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../svg3dx")
        });
    root.join("samples/draft-0.2/draft-0.2-label-dimension.svg3dx")
}

#[test]
fn linear_and_diameter_captions_follow_params() {
    let result = eval(&wrap(
        r#"
        <s3dx:dimension tag="L" form="linear" from="0 0 0" to="0 0 var(--L)" offset="20 0 0"/>
        <s3dx:dimension form="diameter" from="calc(var(--D) / -2) 0 0" to="calc(var(--D) / 2) 0 0"/>
        <s3dx:dimension form="diameter" spherical="true" from="-24 0 0" to="24 0 0"/>
        "#,
    ));
    let prims = primitives(&result);
    let dims: Vec<_> = prims
        .iter()
        .filter(|(k, _)| *k == PrimitiveKind::Dimension)
        .collect();
    assert_eq!(dims.len(), 3, "{:?}", result.warnings);
    assert_eq!(text_of(&dims[0].1), "120");
    assert_eq!(dims[0].1.get("tag").map(String::as_str), Some("L"));
    assert_eq!(text_of(&dims[1].1), "Ø 80");
    assert_eq!(text_of(&dims[2].1), "SØ 48");
}

#[test]
fn radius_angle_and_arc_captions() {
    let result = eval(&wrap(
        r#"
        <s3dx:dimension form="radius" center="0 0 0" to="var(--R) 0 0"/>
        <s3dx:dimension form="radius" spherical="true" center="0 0 0" to="10 0 0"/>
        <s3dx:dimension form="angle" center="0 0 0" from="100 0 0" to="0 100 0" radius="60"/>
        <s3dx:dimension form="arc" center="0 0 0" from="var(--R) 0 0" to="0 var(--R) 0"/>
        "#,
    ));
    let dims: Vec<_> = primitives(&result)
        .into_iter()
        .filter(|(k, _)| *k == PrimitiveKind::Dimension)
        .collect();
    assert_eq!(dims.len(), 4, "{:?}", result.warnings);
    assert_eq!(text_of(&dims[0].1), "R 36");
    assert_eq!(text_of(&dims[1].1), "SR 10");
    assert_eq!(text_of(&dims[2].1), "90°");
    let arc = text_of(&dims[3].1);
    assert_eq!(arc, "⌒ 56.55");
}

#[test]
fn authored_caption_expands_vars() {
    let result = eval(&wrap(
        r#"<s3dx:dimension form="linear" from="0 0 0" to="0 0 var(--L)">L var(--L)</s3dx:dimension>"#,
    ));
    let dims: Vec<_> = primitives(&result)
        .into_iter()
        .filter(|(k, _)| *k == PrimitiveKind::Dimension)
        .collect();
    assert_eq!(text_of(&dims[0].1), "L 120");
}

#[test]
fn label_leader_defaults_and_kink() {
    let result = eval(&wrap(
        r#"
        <s3dx:label tag="N1" from="0 0 30" terminator="arrow" s3dx:transform="translate(20 0 40)">进气口</s3dx:label>
        <s3dx:label from="10 0 0" via="20 10 0" terminator="dot" s3dx:transform="translate(40 20 0)">筒体</s3dx:label>
        <s3dx:label tag="V1">设备</s3dx:label>
        "#,
    ));
    let labels: Vec<_> = primitives(&result)
        .into_iter()
        .filter(|(k, _)| *k == PrimitiveKind::Label)
        .collect();
    assert_eq!(labels.len(), 3, "{:?}", result.warnings);
    assert_eq!(labels[0].1.get("terminator").map(String::as_str), Some("arrow"));
    assert_eq!(text_of(&labels[0].1), "进气口");
    assert_eq!(labels[1].1.get("terminator").map(String::as_str), Some("dot"));
    assert!(labels[1].1.get("via").is_some());
    assert_eq!(labels[2].1.get("tag").map(String::as_str), Some("V1"));
    assert!(labels[2].1.get("from").is_none());
}

#[test]
fn label_from_stays_in_parent_space_when_plate_moves() {
    let kept = eval(&wrap(
        r#"<s3dx:label tag="N1" from="0 0 0" terminator="arrow" s3dx:transform="translate(40 0 40)">标签</s3dx:label>"#,
    ));
    let labels: Vec<_> = primitives(&kept)
        .into_iter()
        .filter(|(k, _)| *k == PrimitiveKind::Label)
        .collect();
    assert_eq!(labels.len(), 1, "{:?}", kept.warnings);
    assert_eq!(labels[0].1.get("from").map(String::as_str), Some("0 0 0"));

    let omitted = eval(&wrap(
        r#"<s3dx:label tag="N1" from="40 0 40" terminator="arrow" s3dx:transform="translate(40 0 40)">标签</s3dx:label>"#,
    ));
    let labels: Vec<_> = primitives(&omitted)
        .into_iter()
        .filter(|(k, _)| *k == PrimitiveKind::Label)
        .collect();
    assert_eq!(labels.len(), 1, "{:?}", omitted.warnings);
    assert!(labels[0].1.get("from").is_none(), "{:?}", labels[0].1);
    assert!(
        omitted.warnings.iter().any(|w| w.contains("coincide")),
        "{:?}",
        omitted.warnings
    );
}

#[test]
fn degenerate_dimension_and_empty_label_are_skipped() {
    let result = eval(&wrap(
        r#"
        <s3dx:dimension form="linear" from="0 0 0" to="0 0 0"/>
        <s3dx:label/>
        <s3dx:box length="10" width="10" height="10"/>
        "#,
    ));
    let kinds: Vec<_> = primitives(&result).into_iter().map(|(k, _)| k).collect();
    assert!(kinds.contains(&PrimitiveKind::Box));
    assert!(!kinds.contains(&PrimitiveKind::Dimension));
    assert!(!kinds.contains(&PrimitiveKind::Label));
    assert!(
        result.warnings.iter().any(|w| w.contains("coincide")),
        "{:?}",
        result.warnings
    );
}

#[test]
fn boolean_operand_annotation_is_skipped() {
    let result = eval(&wrap(
        r#"
        <s3dx:bool-union>
          <s3dx:box length="10" width="10" height="10"/>
          <s3dx:label tag="N1">skip</s3dx:label>
          <s3dx:dimension form="linear" from="0 0 0" to="10 0 0"/>
        </s3dx:bool-union>
        "#,
    ));
    let kinds: Vec<_> = primitives(&result).into_iter().map(|(k, _)| k).collect();
    assert!(kinds.contains(&PrimitiveKind::Box), "{kinds:?}");
    assert!(!kinds.iter().any(|k| matches!(k, PrimitiveKind::Label | PrimitiveKind::Dimension)));
    assert!(
        result
            .warnings
            .iter()
            .any(|w| w.contains("cannot be a boolean operand")),
        "{:?}",
        result.warnings
    );
}

#[test]
fn draft_0_1_document_is_not_evaluated() {
    let svg = r##"
        <svg xmlns="http://www.w3.org/2000/svg" xmlns:s3dx="urn:s3dx:draft:0.1" svg3d="true">
          <defs><g id="main">
            <s3dx:label tag="N1">进气口</s3dx:label>
            <s3dx:box length="10" width="10" height="10" lengthVec="1 0 0" widthVec="0 1 0"/>
          </g></defs>
          <s3dx:model id="m" mode="solid" active="true"><s3dx:use href="#main"/></s3dx:model>
        </svg>"##;
    let err = parse_and_evaluate(svg).unwrap_err();
    assert!(
        matches!(err, svg3dx_core::Error::Svg3dDisabled),
        "0.1 documents stay on the stable track and are not evaluated by this crate: {err:?}"
    );
}

#[test]
fn official_label_dimension_sample() {
    let path = sample_path();
    if !path.is_file() {
        eprintln!("skip: sample not found at {}", path.display());
        return;
    }
    let text = std::fs::read_to_string(&path).unwrap();
    let result = parse_and_evaluate(&text).expect("sample");
    let prims = primitives(&result);
    let labels = prims.iter().filter(|(k, _)| *k == PrimitiveKind::Label).count();
    let dims = prims
        .iter()
        .filter(|(k, _)| *k == PrimitiveKind::Dimension)
        .count();
    assert_eq!(labels, 3, "{:?}", result.warnings);
    assert_eq!(dims, 6, "{:?}", result.warnings);
    let captions: Vec<String> = prims
        .iter()
        .filter(|(k, _)| *k == PrimitiveKind::Dimension)
        .map(|(_, p)| text_of(p))
        .collect();
    assert!(captions.iter().any(|c| c == "120"), "{captions:?}");
    assert!(captions.iter().any(|c| c.starts_with("Ø ")), "{captions:?}");
    assert!(captions.iter().any(|c| c.starts_with("SØ ")), "{captions:?}");
    assert!(captions.iter().any(|c| c.starts_with("R ")), "{captions:?}");
    assert!(captions.iter().any(|c| c.ends_with('°')), "{captions:?}");
    assert!(captions.iter().any(|c| c.starts_with("⌒ ")), "{captions:?}");
    let tags: Vec<String> = prims
        .iter()
        .filter(|(k, _)| *k == PrimitiveKind::Dimension)
        .filter_map(|(_, p)| p.get("tag").cloned())
        .collect();
    assert!(tags.iter().any(|t| t == "L"), "{tags:?}");
    assert!(tags.iter().any(|t| t == "D"), "{tags:?}");
}

#[test]
fn official_sample_captions_follow_external_params() {
    let path = sample_path();
    if !path.is_file() {
        return;
    }
    let text = std::fs::read_to_string(&path).unwrap();
    let mut params = HashMap::new();
    params.insert("D".into(), "120".into());
    params.insert("L".into(), "180".into());
    params.insert("R".into(), "50".into());
    params.insert("Ds".into(), "70".into());
    params.insert("sweep".into(), "60".into());
    let result = parse_and_evaluate_with_params(&text, params, None).expect("params");
    let captions: Vec<String> = primitives(&result)
        .into_iter()
        .filter(|(k, _)| *k == PrimitiveKind::Dimension)
        .map(|(_, p)| text_of(&p))
        .collect();
    assert!(captions.iter().any(|c| c == "180"), "{captions:?}");
    assert!(captions.iter().any(|c| c == "Ø 120"), "{captions:?}");
    assert!(captions.iter().any(|c| c == "SØ 70"), "{captions:?}");
    assert!(captions.iter().any(|c| c == "R 50"), "{captions:?}");
    assert!(captions.iter().any(|c| c == "60°"), "{captions:?}");
    assert!(
        captions.iter().any(|c| c == "⌒ 52.36"),
        "{captions:?}"
    );
}

#[test]
fn precision_unit_and_diameter_center_warning() {
    let result = eval(&wrap(
        r#"
        <s3dx:dimension form="linear" from="0 0 0" to="0 0 10.126" precision="1" unit="mm"/>
        <s3dx:dimension form="angle" center="0 0 0" from="100 0 0" to="0 100 0" precision="1"/>
        <s3dx:dimension form="diameter" center="0 0 0" from="-10 0 0" to="40 0 0"/>
        <s3dx:dimension form="radius" center="0 0 0" to="20 0 0" offset="0 12 0"/>
        "#,
    ));
    let dims: Vec<_> = primitives(&result)
        .into_iter()
        .filter(|(k, _)| *k == PrimitiveKind::Dimension)
        .collect();
    assert_eq!(dims.len(), 4, "{:?}", result.warnings);
    assert_eq!(text_of(&dims[0].1), "10.1 mm");
    assert_eq!(text_of(&dims[1].1), "90°");
    assert!(
        result
            .warnings
            .iter()
            .any(|w| w.contains("not opposite")),
        "{:?}",
        result.warnings
    );
    assert_eq!(dims[3].1.get("offset").map(String::as_str), Some("0 12 0"));
}

#[test]
fn text_plane_keeps_only_local() {
    let result = eval(&wrap(
        r#"
        <s3dx:dimension form="linear" from="0 0 0" to="0 0 10" text-plane="line"/>
        <s3dx:dimension form="linear" from="0 0 0" to="0 0 10" text-plane="local"/>
        <s3dx:dimension form="linear" from="0 0 0" to="0 0 10" text-plane="diagonal"/>
        "#,
    ));
    let dims: Vec<_> = primitives(&result)
        .into_iter()
        .filter(|(k, _)| *k == PrimitiveKind::Dimension)
        .collect();
    assert_eq!(dims.len(), 3, "{:?}", result.warnings);
    assert!(dims[0].1.get("text-plane").is_none());
    assert_eq!(dims[1].1.get("text-plane").map(String::as_str), Some("local"));
    assert!(dims[2].1.get("text-plane").is_none());
    assert!(
        result
            .warnings
            .iter()
            .any(|w| w.contains("text-plane 'diagonal'")),
        "{:?}",
        result.warnings
    );
}
