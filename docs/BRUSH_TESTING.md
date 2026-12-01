# Brush controls and verification

The v0.2.0 brush update was implemented on 1 December 2026. This document records the local verification baseline before the release commit. Versioned Windows Setup.exe, Ubuntu .deb and universal macOS .dmg packages are built by release CI. The earlier standalone preview was not an installer and carried the previous 0.1.9 package version.

## Controls

The Paintbrush toolbar follows **Tool → Brush size → Hardness → Spacing → Fill → AA → Smoothing → Blend → Clipping**. Size accepts fractional values from 1 to 2000 pixels. Hardness runs from 0 to 100%; spacing is 1 to 1000% of brush width. Numeric entries and +/- buttons are immediately accessible. Small dropdown arrows open size presets and hardness/spacing sliders. A visible horizontal scrollbar exposes the remaining controls in narrow windows.

Hardness controls edge softness and is ignored with AA off. Smoothing filters mouse movement in image space and flushes its tail on release. Arrow-key motion remains exact and unsmoothed. Tool blending provides all 21 Ferrum layer blend modes plus Overwrite without changing the active layer's own blend mode. Clipping: AA/Sharp independently controls selection-edge coverage.

Fill provides Solid Color and nine original procedural patterns, using both colours in document coordinates. Right-click reverses the colour roles. Eraser shares size, hardness, spacing, AA, smoothing and clipping, but has no fill/blend dropdown. Preferences are saved on normal shutdown and restored at startup, including the ordinary updater restart path.

## Verified on Windows

- `cargo test --offline --locked --release`: **79 passed, 0 failed, 9 ignored**. The ignored tests are opt-in fixtures, timing/gallery tests and the live updater network test; the brush timing test was run separately below.
- Tests cover edge hardness, AA-off behavior, spacing phase, event/preview batching, smoothing and final release positions, all blend modes, unchanged pixels outside coverage, selection clipping, pattern colour reversal, preference serialization, arrow-key painting/erasing and undo/redo.
- Headless egui tests use the actual application's compact theme and native fonts. They verify toolbar order at 1600 px, direct fractional size entry, clickable AA/blend/smoothing controls, the Eraser's supported controls, and access to the last control at both 1280 and 820 px (including a longer fill name). Wider native fonts may legitimately require the horizontal scrollbar at default width. Ubuntu release CI exposed incorrect default-style and fixed-width assumptions; the corrected tests retain the full reachability assertions.
- A release Windows executable was built and launched. App-only captures at 1800, 1280 and 820 px confirmed the toolbar layout. The preview's isolated settings file confirmed saving on clean exit. The installed app's preferences and the user's original images were not changed during this verification.
- The preview executable's SHA-256 matches the successful build, and its Windows executable header was checked. `git diff --check` passed. The non-test build reports one dead-code warning for the `blend_clone` wrapper; the normal Clone/Smart Clone regressions pass.

## Incremental brush benchmark

`cargo test --offline --locked --release long_stroke_timing -- --ignored --nocapture` passed. A 7000 × 1000 image and a roughly 6300-pixel wavy stroke were updated in 700 input batches, with smoothing enabled and 15% spacing:

| Brush | Total engine time | Slowest update | Coverage tiles |
|---|---:|---:|---:|
| 4 px, Normal | 104.7 ms | 0.61 ms | 72 |
| 100 px, Normal | 157.4 ms | 0.62 ms | 119 |
| 100 px, Multiply | 236.6 ms | 1.23 ms | 119 |

These are development-machine measurements of the brush engine only, not end-to-end UI latency. They exclude document loading, undo snapshots, GPU uploads and file I/O. Sparse 128 × 128 coverage tiles replace a canvas-sized scratch mask; brush/eraser mouse motion does not clone the whole selection mask.

## Scope and remaining validation

The engine and UI use shared Rust code across Windows, Ubuntu and macOS. Windows was verified locally before the release commit; Ubuntu/macOS builds, automated tests and clean Ubuntu 26.04/24.04 package checks are tracked in [GitHub Actions](https://github.com/tlorne96/FerrumPaintDotNet/actions). The release remains a draft until those checks pass and its three download assets are verified. Previous release checks alone do not validate these new changes. The hardness falloff, smoothing filter, procedural patterns and icon assets are Ferrum's original implementations, not pixel-identical copies of Paint.NET. Public behavior references are recorded in [REFERENCE_NOTES.md](REFERENCE_NOTES.md).
