# AGENTS.md — AppArea Engineering Standards

## Architecture & Module Boundaries
- **Pure deterministic core (`src/engine/`, `src/input/`):** Zero dependencies on `wgpu`, `winit`, or `src/platform/`. All simulation, spring physics, honeycomb layout math, and unified Mouse/Trackpad/Keyboard/Multi-Touch gesture routing operate exclusively in **logical points (`pt`)** so behavior is identical at 1x, 1.5x, 2x, and 3x HiDPI scaling.
- **Strict platform isolation (`src/platform/`):** Zero OS-specific crates (`objc2*`, `core-*`, `windows`, `x11rb`, `ashpd`, `freedesktop-*`) may be imported outside `src/platform/`. Always maintain `src/platform/mock.rs` for headless CI and `--mock-apps`.
- **Single-RenderPass TBDR GPU Pipeline (`src/renderer/`):** All launcher draw passes execute inside one `wgpu::RenderPass` (`4x MSAA` color + `4x MSAA Depth32Float` with `StoreOp::Discard`). Every pipeline inside that pass MUST declare `count: 4` and `depth_stencil: Some(DepthStencilState { format: Depth32Float, .. })`.
- **Non-blocking main thread:** Never run filesystem scans, icon rasterization, Zstd encode/decode, atomic disk writes, audio decoding, or child process spawning on the `winit` event/render thread.
- **Zero-idle wakeup:** External triggers (global hotkeys, tray menu, single-instance IPC, background scans, icon arrivals) wake `ControlFlow::Wait` exclusively through `EventLoopProxy<UserEvent>`.

## Rust Safety & Quality Gates
- `#![deny(unsafe_op_in_unsafe_fn)]` and `#![warn(clippy::all, clippy::pedantic)]`.
- Zero `.unwrap()`, `.expect()`, or `panic!()` in runtime paths (allowed in unit tests only).
- Every `unsafe` block must include a `// SAFETY:` comment documenting invariants and lifetimes.
- All persistent JSON/index files include `schema_version: u32` and write atomically via `<file>.tmp` -> `sync_all()` -> `rename`.

## Reference Parity
- Reference audit notes live in `docs/PORT_NOTES.md`.
- `.ref/` is strictly gitignored and never committed.
