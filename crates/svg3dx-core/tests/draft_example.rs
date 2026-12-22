use std::path::{Path, PathBuf};

use svg3dx_core::{
    open_svg3dxz, parse_and_evaluate, BoolOpKind, GeometryInstruction, PrimitiveKind,
};

/// Official format repo root (`svg3dx`), not vendored into this library.
fn svg3dx_root() -> PathBuf {
    if let Ok(p) = std::env::var("SVG3DX_ROOT") {
        return PathBuf::from(p);
    }
    // workspace: <parent>/svg3dx-core/crates/svg3dx-core → <parent>/svg3dx
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../svg3dx")
}

fn load_sample(name: &str) -> Option<String> {
    let path = svg3dx_root().join("samples/draft-0.2").join(name);
    if !path.is_file() {
        eprintln!("skip: sample not found at {}", path.display());
        return None;
    }
    Some(std::fs::read_to_string(path).expect("read sample"))
}

#[test]
fn evaluate_draft_0_2_example() {
    let Some(text) = load_sample("draft-0.2-example.svg3dx") else {
        return;
    };

    let result = parse_and_evaluate(&text).expect("evaluate");

    assert_eq!(result.active_model.as_deref(), Some("solid-view"));
    assert_eq!(result.models.len(), 2);

    let all: Vec<_> = result
        .instructions
        .iter()
        .flat_map(GeometryInstruction::walk)
        .collect();

    assert!(
        result.warnings.is_empty(),
        "unexpected warnings: {:?}",
        result.warnings
    );

    let boxes = all
        .iter()
        .filter(|i| {
            matches!(
                i,
                GeometryInstruction::Primitive {
                    kind: PrimitiveKind::Box,
                    ..
                }
            )
        })
        .count();
    assert!(boxes >= 4, "expected several boxes, got {boxes}");

    let has_subtract = all.iter().any(|i| {
        matches!(
            i,
            GeometryInstruction::BoolOp {
                op: BoolOpKind::Subtract,
                ..
            }
        )
    });
    assert!(has_subtract, "expected bool-subtract in tanks group");

    let has_extrude = all.iter().any(|i| {
        matches!(
            i,
            GeometryInstruction::Primitive {
                kind: PrimitiveKind::Extrude,
                ..
            }
        )
    });
    assert!(has_extrude, "expected extrude in group-3");

    let json = svg3dx_core::to_json(&result).unwrap();
    assert!(json.contains("solid-view"));
    assert!(json.contains("s3dx") || json.contains("\"m\"") || json.contains("length"));
}

#[test]
fn evaluate_curve_and_construct_samples() {
    let cases: &[(&str, &[PrimitiveKind])] = &[
        ("draft-0.2-line.svg3dx", &[PrimitiveKind::Line]),
        ("draft-0.2-arc.svg3dx", &[PrimitiveKind::Arc]),
        ("draft-0.2-path.svg3dx", &[PrimitiveKind::Path]),
        (
            "draft-0.2-curves.svg3dx",
            &[
                PrimitiveKind::Line,
                PrimitiveKind::Arc,
                PrimitiveKind::Path,
                PrimitiveKind::Pipe,
            ],
        ),
        ("draft-0.2-extrude.svg3dx", &[PrimitiveKind::Extrude]),
        ("draft-0.2-revolve.svg3dx", &[PrimitiveKind::Revolve]),
        ("draft-0.2-loft.svg3dx", &[PrimitiveKind::Loft]),
        ("draft-0.2-loft-path.svg3dx", &[PrimitiveKind::Loft]),
        ("draft-0.2-sweep.svg3dx", &[PrimitiveKind::Sweep]),
        ("draft-0.2-pipe.svg3dx", &[PrimitiveKind::Pipe]),
    ];

    let mut ran = 0;
    for (name, kinds) in cases {
        let Some(text) = load_sample(name) else {
            continue;
        };
        ran += 1;
        let result = parse_and_evaluate(&text).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(
            result.warnings.is_empty(),
            "{name} warnings: {:?}",
            result.warnings
        );
        let all: Vec<_> = result
            .instructions
            .iter()
            .flat_map(GeometryInstruction::walk)
            .collect();
        for kind in *kinds {
            let found = all.iter().any(|i| {
                matches!(
                    i,
                    GeometryInstruction::Primitive { kind: k, .. } if k == kind
                )
            });
            assert!(found, "{name}: expected primitive {kind:?}");
        }
        if matches!(
            name,
            &"draft-0.2-path.svg3dx"
                | &"draft-0.2-curves.svg3dx"
                |             &"draft-0.2-sweep.svg3dx"
                | &"draft-0.2-pipe.svg3dx"
                | &"draft-0.2-loft-path.svg3dx"
        ) {
            let json = svg3dx_core::to_json(&result).unwrap();
            assert!(
                json.contains("\"segments\"") || json.contains("\"points\""),
                "{name}: path should carry segments or points"
            );
        }
    }
    if ran == 0 {
        eprintln!("skip: no official samples found (set SVG3DX_ROOT)");
    }
}

#[test]
fn evaluate_draft_0_2_ported_samples() {
    // Keep samples not already asserted by the dedicated tests above.
    let names = [
        "draft-0.2-box.svg3dx",
        "draft-0.2-bool.svg3dx",
    ];
    let mut ran = 0;
    for name in names {
        let Some(text) = load_sample(name) else {
            continue;
        };
        ran += 1;
        let result = parse_and_evaluate(&text).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(
            result.warnings.is_empty(),
            "{name} warnings: {:?}",
            result.warnings
        );
        assert!(
            !result.instructions.is_empty(),
            "{name}: expected geometry instructions"
        );
    }
    if ran == 0 {
        eprintln!("skip: no draft-0.2 samples found (set SVG3DX_ROOT)");
    }
}

#[test]
fn evaluate_draft_0_2_materials_and_textures() {
    let cases: &[(&str, usize, usize)] = &[
        ("draft-0.2-materials.svg3dx", 0, 0),
        ("draft-0.2-materials-custom.svg3dx", 5, 0),
        ("draft-0.2-materials-pbr.svg3dx", 3, 0),
        ("draft-0.2-function-textures.svg3dx", 3, 3),
        ("draft-0.2-texture-channels.svg3dx", 5, 6),
        // materials-maps covered by evaluate_draft_0_2_materials_maps*
    ];
    let mut ran = 0;
    for (name, material_count, texture_count) in cases {
        let Some(text) = load_sample(name) else {
            continue;
        };
        ran += 1;
        let result = parse_and_evaluate(&text).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(
            result.warnings.is_empty(),
            "{name} warnings: {:?}",
            result.warnings
        );
        assert_eq!(
            result.materials.len(),
            *material_count,
            "{name}: materials"
        );
        assert_eq!(
            result.textures.len(),
            *texture_count,
            "{name}: textures"
        );
        if *texture_count > 0 {
            assert!(
                result.textures.iter().all(|t| t.valid),
                "{name}: expected all textures valid"
            );
        }
        assert!(
            !result.instructions.is_empty(),
            "{name}: expected geometry"
        );
    }
    if ran == 0 {
        eprintln!("skip: no materials/texture samples found (set SVG3DX_ROOT)");
    }
}

#[test]
fn evaluate_draft_0_2_materials_maps() {
    let Some(text) = load_sample("draft-0.2-materials-maps.svg3dx") else {
        return;
    };
    let result = parse_and_evaluate(&text).expect("evaluate materials-maps");
    assert!(
        result.warnings.is_empty(),
        "materials-maps warnings: {:?}",
        result.warnings
    );
    assert_eq!(result.materials.len(), 1);
    assert_eq!(result.textures.len(), 3);
    let mat = &result.materials[0];
    assert_eq!(mat.id, "plate-metal");
    assert_eq!(mat.color_map.as_deref(), Some("albedo-tex"));
    assert_eq!(mat.normal_map.as_deref(), Some("normal-tex"));
    assert_eq!(mat.orm_map.as_deref(), Some("orm-tex"));
    assert!(result.textures.iter().all(|t| t.valid && t.fn_name == "image"));
    assert!(!result.instructions.is_empty());
}

#[test]
fn evaluate_draft_0_2_materials_maps_package() {
    let path = svg3dx_root().join("samples/draft-0.2/draft-0.2-materials-maps.svg3dxz");
    if !path.is_file() {
        eprintln!("skip: sample not found at {}", path.display());
        return;
    }
    let bytes = std::fs::read(&path).expect("read materials-maps package");
    let package = open_svg3dxz(&bytes).expect("open materials-maps");
    assert!(
        package.assets.contains_key("assets/metal-plates-color.jpg"),
        "missing color asset"
    );
    assert!(
        package.assets.contains_key("assets/metal-plates-normal.jpg"),
        "missing normal asset"
    );
    assert!(
        package.assets.contains_key("assets/metal-plates-orm.jpg"),
        "missing orm asset"
    );
    assert!(
        !package.main_xml.contains("lengthVec"),
        "0.1-era lengthVec must not appear in 0.2 maps sample"
    );
    assert!(
        !package.main_xml.contains("widthVec"),
        "0.1-era widthVec must not appear in 0.2 maps sample"
    );

    let result = parse_and_evaluate(&package.main_xml).expect("evaluate maps main");
    assert!(
        result.warnings.is_empty(),
        "materials-maps warnings: {:?}",
        result.warnings
    );
    assert_eq!(result.materials.len(), 1);
    assert_eq!(result.textures.len(), 3);
    let mat = &result.materials[0];
    assert_eq!(mat.id, "plate-metal");
    assert_eq!(mat.color_map.as_deref(), Some("albedo-tex"));
    assert_eq!(mat.normal_map.as_deref(), Some("normal-tex"));
    assert_eq!(mat.orm_map.as_deref(), Some("orm-tex"));
    assert!(result.textures.iter().all(|t| t.valid && t.fn_name == "image"));
    assert!(!result.instructions.is_empty());
}

#[test]
fn evaluate_draft_0_2_math_expr() {
    let Some(text) = load_sample("draft-0.2-math-expr.svg3dx") else {
        return;
    };
    let result = parse_and_evaluate(&text).expect("evaluate math-expr");
    assert!(
        result.warnings.is_empty(),
        "unexpected warnings: {:?}",
        result.warnings
    );
    let all: Vec<_> = result
        .instructions
        .iter()
        .flat_map(GeometryInstruction::walk)
        .collect();
    let cylinders = all
        .iter()
        .filter(|i| {
            matches!(
                i,
                GeometryInstruction::Primitive {
                    kind: PrimitiveKind::Cylinder,
                    ..
                }
            )
        })
        .count();
    // 1 hub + N posts (default --N: 6)
    assert_eq!(cylinders, 7, "expected hub + 6 posts, got {cylinders}");
}

#[test]
fn evaluate_remaining_draft_0_2_samples_smoke() {
    let names = [
        "draft-0.2-animate-param.svg3dx",
        "draft-0.2-animate-transform.svg3dx",
        "draft-0.2-color.svg3dx",
        "draft-0.2-cone.svg3dx",
        "draft-0.2-cylinder.svg3dx",
        "draft-0.2-sector-cylinder.svg3dx",
        "draft-0.2-sphere.svg3dx",
        "draft-0.2-torus.svg3dx",
        "draft-0.2-prism.svg3dx",
        "draft-0.2-pyramid.svg3dx",
        "draft-0.2-wedge.svg3dx",
        "draft-0.2-if.svg3dx",
        "draft-0.2-loop-range.svg3dx",
        "draft-0.2-loop-points.svg3dx",
        "draft-0.2-transform-trs.svg3dx",
        "draft-0.2-locator-groups.svg3dx",
        "draft-0.2-metadata-oem-nozzle.svg3dx",
        "draft-0.2-gltf.svg3dx",
        "draft-0.2-gltf-if.svg3dx",
        "draft-0.2-gltf-clip.svg3dx",
        "draft-0.2-gltf-draco.svg3dx",
        "draft-0.2-gltf-meshopt.svg3dx",
    ];
    let mut ran = 0;
    for name in names {
        let Some(text) = load_sample(name) else {
            continue;
        };
        ran += 1;
        let result = parse_and_evaluate(&text).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(
            result.warnings.is_empty(),
            "{name} warnings: {:?}",
            result.warnings
        );
        assert!(
            !result.instructions.is_empty() || name.contains("animate"),
            "{name}: expected geometry or animation-only document"
        );
        if name.contains("animate") {
            assert!(
                !result.animations.is_empty(),
                "{name}: expected animations"
            );
        }
    }
    if ran == 0 {
        eprintln!("skip: no remaining draft-0.2 samples found (set SVG3DX_ROOT)");
    }
}

#[test]
fn evaluate_gltf_packages() {
    let packages = [
        "draft-0.2-gltf.svg3dxz",
        "draft-0.2-gltf-if.svg3dxz",
        "draft-0.2-gltf-clip.svg3dxz",
        "draft-0.2-gltf-draco.svg3dxz",
        "draft-0.2-gltf-meshopt.svg3dxz",
    ];
    let mut ran = 0;
    for name in packages {
        let path = svg3dx_root().join("samples/draft-0.2").join(name);
        if !path.is_file() {
            eprintln!("skip: sample not found at {}", path.display());
            continue;
        }
        ran += 1;
        let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("read {name}: {e}"));
        let package = open_svg3dxz(&bytes).unwrap_or_else(|e| panic!("open {name}: {e}"));
        assert!(
            !package.assets.is_empty(),
            "{name}: expected glTF sidecar assets"
        );
        let result = parse_and_evaluate(&package.main_xml)
            .unwrap_or_else(|e| panic!("evaluate {name}: {e}"));
        assert!(
            result.warnings.is_empty(),
            "{name} warnings: {:?}",
            result.warnings
        );
        assert!(
            !result.instructions.is_empty(),
            "{name}: expected geometry"
        );
    }
    if ran == 0 {
        eprintln!("skip: no glTF packages found (set SVG3DX_ROOT)");
    }
}
