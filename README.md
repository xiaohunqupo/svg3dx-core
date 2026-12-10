<p align="center">
  <img src="assets/title.png" alt="svg 3dx core" width="360"/>
</p>

# svg3dx-core

[中文](README.zh-CN.md) | English

[![crates.io](https://img.shields.io/crates/v/svg3dx-core.svg)](https://crates.io/crates/svg3dx-core)
[![docs.rs](https://docs.rs/svg3dx-core/badge.svg)](https://docs.rs/svg3dx-core)
[![CI](https://github.com/xiaohunqupo/svg3dx-core/actions/workflows/ci.yml/badge.svg)](https://github.com/xiaohunqupo/svg3dx-core/actions/workflows/ci.yml)
[![License](https://img.shields.io/badge/license-MIT%20OR%20MulanPSL--2.0-blue.svg)](LICENSE-MIT)

Official **engine library** for svg3dx: parse and evaluate in Rust, then expose WASM / C ABI to viewer components, editors, and desktop hosts.

## Related libraries

| Repository | Role |
|------------|------|
| [svg3dx](https://github.com/xiaohunqupo/svg3dx) | Format specification and samples (`SVG3DX_ROOT`) |
| **svg3dx-core** (this repo) | Parse / evaluate + WASM + C ABI |
| [svg3dx-viewer](https://github.com/xiaohunqupo/svg3dx-viewer) | Embeddable **viewer component** |
| [svg3dx-studio](https://github.com/xiaohunqupo/svg3dx-studio) | **svg3dx editor** |
| [svg3dx-preview](https://github.com/xiaohunqupo/svg3dx-preview) | Headless **PNG preview** + CLI + WASM / C ABI |

## Architecture

```
svg3dx-core (Rust)  →  geometry instruction sequence (JSON)
        │               also: Builder / serialize / optimize → XML
   ┌────┴────┐
 WASM FFI   C ABI
```

No meshing, solid boolean kernels, or rendering — that belongs to the host (viewer / OCCT / etc.).

**Session API:** `DocumentSession` (WASM: `Svg3dxSession`, C: `svg3dx_session_*`) parses once, then re-evaluates after param patches, returning an `UpdateResult` with stable `node_id`s (full result + node-level diffs) so viewer / studio can update the scene locally.

**Write path:** `DocumentBuilder` (default draft 0.2), `serialize_xml`, and official `optimize_xml` / `optimize_document` (WASM: `optimizeXml`).

## Repository layout

```
svg3dx-core/
├── assets/                # Logo and title artwork
├── crates/
│   ├── svg3dx-core/       # Parse and evaluate
│   ├── svg3dx-ffi-wasm/   # wasm-bindgen
│   └── svg3dx-ffi-c/      # C ABI → svg3dx_core.dll (+ cbindgen.toml)
├── cpp/                   # Generated svg3dx.h + dump_json
├── pkg/                   # wasm-pack output (after build)
├── scripts/
│   ├── build-release.ps1
│   └── generate-c-header.ps1
└── docs/
```

## Build

```powershell
.\scripts\build-release.ps1
```

This runs tests → C DLL → **cbindgen → `cpp/include/svg3dx.h`** → CMake `dump_json` → wasm-pack → `pkg/`.

Or manually:

```bash
cargo test -p svg3dx-core
cargo build -p svg3dx-ffi-c --release
# Header: .\scripts\generate-c-header.ps1   or  ./scripts/generate-c-header.sh
wasm-pack build crates/svg3dx-ffi-wasm --target bundler --out-dir pkg --out-name svg3dx_ffi_wasm
cmake -S cpp -B cpp/build && cmake --build cpp/build
```

```powershell
.\cpp\build\Debug\dump_json.exe ..\svg3dx\samples\draft-0.2\draft-0.2-example.svg3dx `
  --dll .\target\release\svg3dx_core.dll
```

## CI

GitHub Actions (`.github/workflows/ci.yml`) on `main` / PR:

1. Checkout sibling `svg3dx` (samples for integration tests)
2. `cargo test -p svg3dx-core` and `cargo test -p svg3dx-ffi-c`
3. Release C ABI build + `./scripts/generate-c-header.sh --check` (header drift)
4. CMake `dump_json` smoke against the official sample
5. `wasm-pack` → `pkg/`
6. Upload `pkg/`, `svg3dx.h`, `.so`, `dump_json`

## Releases (native binaries)

Pushing a `v*` tag runs [`.github/workflows/release.yml`](.github/workflows/release.yml) on **GitHub Actions** (not your laptop) and attaches zips to the [GitHub Release](https://github.com/xiaohunqupo/svg3dx-core/releases).

Runners: **`windows-latest`** (current MSVC; C ABI so host VC version mostly irrelevant) and **`ubuntu-22.04`** (pinned for older glibc).

| Asset | Contents |
|-------|----------|
| `svg3dx-core-v*-windows-x64.zip` | `svg3dx_core.dll` + import lib + `dump_json.exe` + `svg3dx.h` |
| `svg3dx-core-v*-linux-x64.zip` | `libsvg3dx_core.so` + `dump_json` + `svg3dx.h` |

Publish order for a version: tag → wait for Release assets → `cargo publish -p svg3dx-core` → `wasm-pack` + `npm publish` (pkg). Re-run / backfill via Actions **workflow_dispatch** with the tag name.

## Multi-repo layout

See [docs/REPOS.md](docs/REPOS.md).

## License

MIT OR MulanPSL-2.0 (same as the format repo).
