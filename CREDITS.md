# Credits & Attribution

AppArea is a native, cross-platform Rust + `wgpu` + `winit` reimplementation of the PlayStation Vita LiveArea 3D desktop launcher.

## Primary Reference

- **VitaBoard** by **strawberryOJam** (`https://github.com/strawberryOJam/VitaBoard`)
  - Licensed under the MIT License (Copyright (c) 2026 strawberryOJam).
  - Visual shaders (`Shaders.metal`), 3D beveled lenticular glass coin geometry (`BubbleMesh.swift`), honeycomb layout metrics (`VitaGridLayout.swift`), 2-axis 3D pendulum spring physics and 5-stage seamless launch state machine (`VitaPhysicsEngine.swift`), procedural droplet/chime synthesizer (`VitaSoundEngine.swift`), settings presets (`VitaSettings.swift`), and localization strings (`Localization.swift`) are faithfully ported with 1:1 visual and physical parity.

## Secondary Reference

- **psp2wpp** by **Princess-of-Sleeping** (`https://github.com/Princess-of-Sleeping/psp2wpp`)
  - Classic PlayStation Vita `waveparam` hardware color palette inspiration for the 5 classic Vita hardware silk wave themes (`Onyx Black`, `Pearl White`, `Sapphire Deep`, `Cosmic Gold`, `Lime Citrus`).

## Open-Source Rust Ecosystem

- `wgpu`, `winit`, `glam`, `bytemuck`, `glyphon`, `cosmic-text`, `egui`, `egui-wgpu`, `egui-winit`, `image`, `resvg`, `zstd`, `memmap2`, `blake3`, `rayon`, `crossbeam-channel`, `rodio`, `tray-icon`, `muda`, `global-hotkey`, `objc2`, `x11rb`, `ashpd`, `windows`.
