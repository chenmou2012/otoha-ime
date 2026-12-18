# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Users

Linux desktop users (primarily Chinese Pinyin typists, developers, writers, and power users on Fcitx5) who use Otoha 音羽输入法 daily and open Otoha Studio to configure typing ergonomics, manage local neural models / OLP lexicon packs / ORP rule packs / per-model SAE feature patches, inspect offline typing telemetry, and check signed updates.

## Product Purpose

Otoha Studio is the desktop control center and settings companion for the Otoha local neural Pinyin IME. It lets users configure real-time typing behavior without restarting the input method, switch or import OMP v2.0 neural models and OLP/ORP extension packs, mount per-model sparse JumpReLU SAE customization patches, review strictly local zero-plaintext typing statistics, manage privacy / encrypted diagnostic capture, and run signed updates and diagnostics.

## Positioning

Unlike cloud-dependent IMEs that stream keystrokes to remote servers, Otoha executes neural context-aware Pinyin decoding 100% locally in a pure-Rust SIMD daemon (`otoha-runtime`) with zero ONNX Runtime dependency. Otoha Studio itself is compiled with a strict compile-time zero-network boundary (talking only to the local `otoha-runtime` daemon over Unix Domain Socket), while giving users full control over modular OMP v2.0 + OLP v1.0 + ORP v1.0 packages and CPU-compiled SAE feature patches.

## Operating Context

- Desktop Tauri 2 application (`apps/studio/`, Vue 3 + TypeScript + Tailwind CSS v4) running on Linux desktop environments (KDE Plasma / GNOME / Wayland / X11) alongside Fcitx5 (`fcitx5-otoha`), optionally minimized to the system tray.
- Typical window sizes: `1280×800` standard desktop down to `960×720` compact desktop window.
- Users switch between dark and light themes to match their desktop environment; frequent quick interactions via `Ctrl+K` command palette, sidebar navigation across 7 views (`dashboard`, `schemes`, `lexicon`, `models`, `preferences`, `updates`, `diagnostics`), and instant-apply controls.

## Capabilities and Constraints

- Zero changes to Rust/Tauri IPC contracts (`crates/otoha-protocol`, `apps/studio/src-tauri/`), `useRuntimeStore`, `useUpdaterStore`, or zero-network crate boundaries.
- Release consistency checker (`tools/check-release-consistency.sh`) enforces offline fallback version strings (`0.5.0-rc.1`) in `App.vue`, `ModelsView.vue`, and `ConsentDialog.vue`.
- Fcitx5 candidate window themes (`packaging/fcitx5-themes/otoha-{dark,light}`) are maintained independently and must remain untouched by Studio UI changes.
- All copy is Simplified Chinese; numeric metrics, latency readouts, SHA-256 hashes, and version tags require tabular monospace alignment.

## Brand Commitments

- Name: **Otoha 音羽** / **Otoha Studio**; primary model control view titled **「推理引擎」**.
- Visual references pinned by the user: **Magpie** (Fluent 2 / WinUI 3 calm desktop shell, left accent-bar NavigationView, tactile `SettingsCard` / `SettingsExpander`) paired with **CLI Proxy API Management Center** (scannable control-plane status summaries, clean resource cards, semantic pill `StatusBadge`).
- Palette commitment: neutral graphite (dark) / cool alabaster (light) layered surfaces paired with restrained Otoha cyan-teal primary accent, removing the legacy dark-teal terminal aesthetic.

## Product Principles

1. **Instant trust through desktop familiarity**: Controls behave predictably like a native utility; changes apply immediately with clear non-intrusive feedback.
2. **Privacy and engine state stay unambiguous**: Online/offline, model readiness, ZDR privacy mode, and encrypted trace capture are always legible at a glance without visual panic.
3. **Progressive disclosure over flat walls of toggles**: Daily ergonomics sit up front; advanced decoding, per-app overrides, retired models, and cryptographic trace controls expand cleanly on demand.
4. **Honest offline-first telemetry**: Local statistics and engine diagnostics present real measured numbers cleanly without fabricated claims or decorative clutter.

## Accessibility & Inclusion

- WCAG AA contrast (≥ 4.5:1 for normal text, ≥ 3:1 for UI controls/focus rings) across both Dark and Light themes.
- Full keyboard navigation (`Ctrl+K` palette, `Ctrl+B` sidebar toggle, `role="switch"` / `role="tab"` / `aria-expanded` / `aria-modal`, clear `:focus-visible` outlines) and `prefers-reduced-motion` support.
