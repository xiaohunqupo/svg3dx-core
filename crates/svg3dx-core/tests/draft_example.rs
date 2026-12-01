use std::path::{Path, PathBuf};

use svg3dx_core::{parse_and_evaluate, BoolOpKind, GeometryInstruction, PrimitiveKind};

fn flatten<'a>(
    inst: &'a GeometryInstruction,
) -> Box<dyn Iterator<Item = &'a GeometryInstruction> + 'a> {
    match inst {
        GeometryInstruction::Group { children, .. }
        | GeometryInstruction::BoolOp {
            operands: children, ..
        } => Box::new(std::iter::once(inst).chain(children.iter().flat_map(|c| flatten(c)))),
        _ => Box::new(std::iter::once(inst)),
    }
}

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

    let all: Vec<_> = result.instructions.iter().flat_map(|i| flatten(i)).collect();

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
        let all: Vec<_> = result.instructions.iter().flat_map(|i| flatten(i)).collect();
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
                | &"draft-0.2-sweep.svg3dx"
                | &"draft-0.2-pipe.svg3dx"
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
    let names = [
        "draft-0.2-arc.svg3dx",
        "draft-0.2-box.svg3dx",
        "draft-0.2-example.svg3dx",
        "draft-0.2-line.svg3dx",
        "draft-0.2-bool.svg3dx",
        "draft-0.2-extrude.svg3dx",
        "draft-0.2-materials.svg3dx",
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
    let all: Vec<_> = result.instructions.iter().flat_map(|i| flatten(i)).collect();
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
