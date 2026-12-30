# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

`0.2.x` tracks svg3dx draft 0.2. The last number is the patch.

## [Unreleased]

## [0.2.17] - 2026-12-30

### Added

- Draft 0.2 evaluation of `<s3dx:label>` (plain plate or leader with `from` / `via` / `terminator`) and `<s3dx:dimension>` forms `linear` / `diameter` / `radius` / `angle` / `arc`; empty bodies receive measured captions, and boolean operands skip annotations
- Label and dimension captions expand embedded `var(--*)` and CSS math functions
- `<s3dx:dimension>` accepts `text-plane`: `line` (default) keeps the caption in the dimension-line / arc plane; `local` puts it back on the annotation local XY plane. Unknown values warn and fall back to `line`

## [0.2.16] - 2026-12-24

### Added

- Draft 0.2 evaluation keeps SVG `<text>` inside `<s3dx:section>`, emits `<s3dx:text>` primitives, and collects `<s3dx:font>` descriptors with the same `href` boundary checks as other document assets
- `<s3dx:text>` evaluation keeps `dominant-baseline` with the other text attributes

## [0.2.15] - 2026-12-22

### Added

- Draft 0.2 `s3dx:gltf` accepts optional `clip` and passes it through evaluation params; core does not decode or play clips

## [0.2.14] - 2026-12-18

### Added

- Standalone `<s3dx:section>` evaluates as a planar face primitive (`PrimitiveKind::Section`)
- Section shapes preserve SVG `fill-rule` for downstream meshing / holes

## [0.2.13] - 2026-12-17

### Fixed

- `DocumentSession::reload` diffs against the previous evaluation instead of clearing `last` and forcing all-Added, so studio soft edits (transform / param text) can drive incremental scene updates without a full wipe

## [0.2.12] - 2026-12-16

### Added

- Nested `<s3dx:svg3dx>` recipe evaluation: `GeometryInstruction::Svg3dxRef`, `EvaluationResult::nested`, `NestCtx` / `eval_svg3dx_ref`, and progressive-eval lifecycle for root-owned nested documents
- `DocumentSession` nested document sources and nested animation sampling (external + group-scoped params)
- WASM FFI for nested documents and nested animation params

### Changed

- Diff comparison covers the new `Svg3dxRef` instruction variant

## [0.2.11] - 2026-12-12

### Changed

- Bump `roxmltree` to 0.21 and refresh transitive crates within semver

## [0.2.10] - 2026-12-11

### Added

- C ABI parity with WASM session/write helpers: `svg3dx_parse_with_options`, `svg3dx_session_open_with`, clear/retain/extra-defs/declared-params, progressive open/reload batch APIs, `svg3dx_optimize_xml` / `svg3dx_serialize_xml`
- Group-scoped custom-property overrides: `DocumentSession::replace_scoped_params` / `set_scoped_params`; WASM `replaceScopedParams` / `setScopedParams`
- `loft` known attr `path` (path child forwarded into construct params)
- `<s3dx:animate>` on `<g>` accepts class-rule direct literals (spec §10.2), not only inline `style`
- `Value::from_json` for shared FFI JSON → `Value` conversion

### Fixed

- C docs: `svg3dx_session_open` returns NULL on parse/UTF-8 failure (not only allocation); package `out_error` strings are Rust-allocated (`svg3dx_string_free`), not `malloc`
- Named-group world transform failures now warn instead of silently becoming identity
- CHANGELOG 0.2.0 incorrectly listed `<s3dx:point>` / live `ref(#id)` as added (draft 0.2 warns/skips both)
- `svg3dx_session_next_batch` returns an error result for a null session (NULL only means idle)
- C/WASM param JSON helpers trim whitespace-only input like empty
- `Value::from_json(null)` is an empty string, not the literal `"null"`

### Changed

- CI / release script also run `cargo test -p svg3dx-ffi-c`
- WASM `serializeXml` now returns JSON `{"xml":"..."}` to match C `svg3dx_serialize_xml`
- `sweep` drops non-normative `orient` (warns; use parallel transport or `refDir`)

## [0.2.9] - 2026-12-10

### Fixed

- `prism` known attrs in draft 0.2 are `sides` / `radius` / `height` (was incorrectly `points` / `height`)

## [0.2.8] - 2026-12-10

### Changed

- Sibling `s3dx:loop-*` elements keep distinct stable `node_id` prefixes (e.g. `loop-range:0` vs `loop-range:1`) so tree paths do not collide across peer loops
- `GeometryInstruction::Group` wraps `s3dx:loop-*` the same way as `s3dx:if` / `s3dx:if-not`, giving each loop one child slot for stable tree paths

## [0.2.7] - 2026-12-07

### Changed

- Expression-valued custom properties re-evaluate on `var()` (e.g. `--D: min(...)` then `calc(2 * var(--D))`); opaque strings stay strings
- Cyclic custom-property chains error as `cyclic custom property`

## [0.2.6] - 2026-12-06

### Changed

- Optimize pass strips inactive `line` attrs by explicit `form` (`length` drops `from`/`to`; `ends` drops `length`)
- Optimize pass expands inactive `arc` attr stripping for `angles` / `ends` / `three` forms (including `center` / `mid` / `major` / unused `radius`)

## [0.2.5] - 2026-12-05

### Added

- Animation timing `ease` (`in` / `out` / `inOut`, default `in`) applied around `calcMode` approach laws

### Changed

- `calcMode="sine"` weight is now \(1-\cos(\pi t/2)\) (true ease-in from a flat start)

## [0.2.4] - 2026-12-03

### Added

- Texture library evaluation: `TextureDesc` and `EvaluationResult.textures` from `<s3dx:textures>` / `<s3dx:texture>` (procedural + external image)
- Draft 0.2 material scalars and maps on `MaterialDesc` (emissive / transmission / ior / thickness / clearcoat / occlusion / normalScale and `*Map` / `ormMap` refs)
- Optimize pass drops unused `<s3dx:texture>` entries

### Changed

- `DocumentBuilder` cylinder API uses `diameter` + `height` (removed deprecated bottom/top center point attrs); removed unused `Element::point` helper

## [0.2.3] - 2026-12-02

### Added

- Host attribute resolve API: `resolve_host_attr` / `DocumentSession::resolve_attr_value` (document-root param scope; does not mutate metadata); WASM `Svg3dxSession.resolveAttr`; C `svg3dx_session_resolve_attr`

## [0.2.2] - 2026-12-01

### Added

- Progressive evaluation: `evaluate_document_progressive`, `EvalBatch` / `EvalPhase` / `EvalOptions`; session `begin_open_progressive` / `begin_reload_progressive` / `next_eval_batch` / `finish_progressive`
- `OptimizeOptions` / `optimize_xml_with` / `optimize_document_with` so hosts can enable individual cleanup passes; WASM `optimizeXml` accepts optional camelCase options JSON
- WASM progressive session APIs (`beginOpenProgressive`, `nextBatch`, `finishProgressive`, `progressiveModels` / `progressiveMaterials` / …)

## [0.2.1] - 2026-11-30

### Fixed

- Expression evaluator rejects non-finite results from `min` / `max` / `clamp` / arithmetic (and NaN args that Rust `f64::min`/`max` would otherwise ignore); `NaN` comparisons are always false; `infinity = infinity` holds

### Added

- CSS Values Level 4 math functions in the expression evaluator (`min` / `max` / `clamp` / `round` / `mod` / `rem` / trig / `pow` / `sqrt` / `hypot` / `log` / `exp` / `abs` / `sign`, plus `e` / `pi` / angle units); unitless trig arguments are degrees
- Document write path: `serialize_xml`, `DocumentBuilder` (default `urn:s3dx:draft:0.2`), and DOM helpers on `Element`
- Official `optimize_document` / `optimize_xml` (structural cleanup + explicit-`form` exclusivity; no reverse form inference; preserves metadata, foreign namespaces, animations, and `ref(#id)`)
- Parser retains foreign namespace URI/prefix and root `xmlns` map for faithful round-trips
- WASM: `optimizeXml`, `serializeXml`

## [0.2.0] - 2026-11-27

Aligned with svg3dx draft 0.2. Draft 0.1 was never released; a 0.1 document is still accepted.

### Added

- SMIL-shaped animation descriptors on `EvaluationResult.animations` (`<s3dx:animate>`, `<s3dx:animateTransform>`), including an optional element `id`

### Changed

- Draft 0.2 read path: leftover `<s3dx:point>` and `ref(#id)` warn and are skipped (not supported; see format spec §14)

### Removed

- `<s3dx:exp>` parameter overrides. Expressions are written on primitive attributes (`var(--*)`, `calc(...)`). A leftover `<s3dx:exp>` node is ignored like any other unrecognized node.

[0.2.12]: https://github.com/xiaohunqupo/svg3dx-core/compare/v0.2.11...v0.2.12
[0.2.11]: https://github.com/xiaohunqupo/svg3dx-core/compare/v0.2.10...v0.2.11
[0.2.10]: https://github.com/xiaohunqupo/svg3dx-core/compare/v0.2.9...v0.2.10
[0.2.9]: https://github.com/xiaohunqupo/svg3dx-core/compare/v0.2.8...v0.2.9
[0.2.8]: https://github.com/xiaohunqupo/svg3dx-core/compare/v0.2.7...v0.2.8
[0.2.7]: https://github.com/xiaohunqupo/svg3dx-core/compare/v0.2.6...v0.2.7
[0.2.6]: https://github.com/xiaohunqupo/svg3dx-core/compare/v0.2.5...v0.2.6
[0.2.5]: https://github.com/xiaohunqupo/svg3dx-core/compare/v0.2.4...v0.2.5
[0.2.4]: https://github.com/xiaohunqupo/svg3dx-core/compare/v0.2.3...v0.2.4
[0.2.3]: https://github.com/xiaohunqupo/svg3dx-core/compare/v0.2.2...v0.2.3
[0.2.2]: https://github.com/xiaohunqupo/svg3dx-core/compare/v0.2.1...v0.2.2
[0.2.1]: https://github.com/xiaohunqupo/svg3dx-core/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/xiaohunqupo/svg3dx-core/compare/v0.1.2...v0.2.0
