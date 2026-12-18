# Otoha Studio Design System

> Scope: `apps/studio/` (Vue 3 + TypeScript + Tailwind CSS v4 + Tauri 2).
> Independent from Fcitx5 candidate themes (`packaging/fcitx5-themes/otoha-{dark,light}`), which maintain their own styling.

## 1. Aesthetic Direction: Quiet Mica × Clean Control Plane

Otoha Studio combines two complementary desktop-utility sensibilities into a single coherent visual language:

1. **Magpie (WinUI 3 / Fluent 2) Track** — Used for the application shell, navigation rail, and configuration views (**偏好设置** / **词库与短语** / **检查更新**):
   - Layered neutral Mica-style surfaces (`bg-shell` outer chrome wrapping an inset `rounded-tl-[12px]` `bg-page` workspace).
   - Seamless left `NavigationView` rail with a floating `3px × 16px` vertical left accent indicator pill on the active item (rendered as a positioned `<span>`, never a CSS `border-left`).
   - Structured `SettingsGroup` headings, `SettingsCard` rows with quiet left icons and right-aligned controls, Fluent 2 pill `ToggleSwitch`, elevated pill `SegmentedControl`, and collapsible `DisclosureSection` (`SettingsExpander`).
2. **CLI Proxy API Management Center Track** — Used for operational and analytical views (**推理引擎** / **数据统计** / **输入方案** / **系统诊断**):
   - Top horizontal status/summary strips with clear key figures (`mono-num`) and scannable hierarchy.
   - Clean elevated resource cards (`.panel-surface` / `.panel-interactive`) with semantic pill `StatusBadge` indicators (`primary`, `signal`, `warning`, `error`, `info`, `neutral`).
   - Recessed `bg-bg-sunken` sub-wells for nested panels (such as per-model SAE patch lists and keybinding wells) instead of stacking full cards inside cards.

## 2. Color & Surface Architecture

All colors are defined in `apps/studio/src/styles/tokens.css` and bridged into Tailwind v4 via `@theme inline` in `apps/studio/src/styles/main.css`. **Never hardcode hex colors inside `.vue` components**; the only permitted files with literal hex definitions are `src/styles/tokens.css` and `src/utils/shareCardSvg.ts` (for standalone PNG/SVG export rendering).

### Surface Layering Hierarchy

| Role | Token | Dark (`#18191c` Graphite) | Light (`#f2f4f7` Cool Alabaster) | Usage |
| :--- | :--- | :---: | :---: | :--- |
| Outer Shell | `--c-bg-shell` | `#1c1d21` (+ `--mica-sheen`) | `#f1f3f6` (+ `--mica-sheen`) | App window backdrop (`.mica-shell`), sidebar rail, top frameless bar |
| Page Canvas | `--c-bg-page` | `#23252a` | `#f8f9fb` | Inset `rounded-tl-[10px]` workspace content area |
| Card / Panel | `--c-bg-panel` | `#2b2e34` | `#ffffff` | `SettingsCard`, resource cards, modals, widgets |
| Elevated Surface | `--c-bg-elevated` | `#343841` | `#ffffff` | Hovered secondary buttons, active segmented thumb, dropdown items |
| Sunken Well | `--c-bg-sunken` | `#1d1f24` | `#eef1f5` | Input fields, segmented tracks, recessed sub-panels (SAE well, code snippets) |

### Borders & Subtle Specular Highlight

| Token | Dark | Light | Usage |
| :--- | :---: | :---: | :--- |
| `--c-border-subtle` | `rgba(255, 255, 255, 0.05)` | `rgba(15, 23, 42, 0.055)` | Internal dividers, shell seam, table hairlines |
| `--c-border` | `rgba(255, 255, 255, 0.085)` | `rgba(15, 23, 42, 0.085)` | Default card & container borders |
| `--c-border-strong` | `rgba(255, 255, 255, 0.145)` | `rgba(15, 23, 42, 0.15)` | Interactive inputs, secondary buttons, hover emphasis, modal frames |
| `--c-card-highlight` | `rgba(255, 255, 255, 0.045)` | `rgba(255, 255, 255, 0.92)` | Top 1px inset highlight on `.panel-surface` |

### Typography & Semantic Accents (WCAG AA ≥ 4.5:1)

| Role | Token | Dark | Light |
| :--- | :--- | :---: | :---: |
| Primary Text | `--c-text` | `#f2f4f8` | `#111827` |
| Secondary Text | `--c-text-secondary` | `#b5bdc9` | `#4b5563` |
| Muted Text | `--c-text-muted` | `#848e9d` | `#647082` |
| Text on Primary Fill | `--c-text-on-color` | `#061c1b` | `#ffffff` |
| Primary Accent (Otoha Teal) | `--c-primary` | `#24c4b6` | `#0d8a80` |
| Primary Hover / Pressed | `--c-primary-light` / `--c-primary-dark` | `#3cd8ca` / `#169e93` | `#0f9d92` / `#0a6d65` |
| Primary Tint | `--c-primary-bg` | `rgba(36, 196, 182, 0.13)` | `rgba(13, 138, 128, 0.09)` |
| Signal (Online / OK) | `--c-signal` / `--c-signal-bg` | `#34d399` / `13%` | `#059669` / `10%` |
| Warning | `--c-warning` / `--c-warning-bg` | `#f5b942` / `13%` | `#b45309` / `10%` |
| Error / Destructive | `--c-error` / `--c-error-bg` | `#f46b7a` / `13%` | `#dc2626` / `9%` |
| Info | `--c-info` / `--c-info-bg` | `#60a5fa` / `13%` | `#2563eb` / `9%` |

## 3. Typography & Numeric Discipline

- **Sans stack (`--font-sans`)**: `"Geist Variable", "PingFang SC", "Noto Sans CJK SC", "Source Han Sans SC", "Microsoft YaHei", -apple-system, BlinkMacSystemFont, sans-serif`.
- **Mono stack (`--font-mono`)**: `"Geist Mono Variable", "JetBrains Mono", ui-monospace, SFMono-Regular, "Noto Sans CJK SC", monospace`.
- **Body baseline**: `13.5px`, `line-height: 1.55`, `font-variant-numeric: tabular-nums` globally on `body`.
- **Hierarchy**:
  - `PageHeader` title: `text-[20px] font-semibold tracking-tight text-text`
  - `SettingsGroup` / section label: `text-[12px] font-semibold text-text-secondary`
  - `SettingsCard` / resource card title: `text-[13px] font-medium` or `font-semibold text-text`
  - Helper / metadata copy: `text-[11.5px]`–`text-[12px] text-text-muted`
  - Metrics, versions, latency, SHA-256 fingerprints, keyboard shortcuts: `.mono-num` (`font-mono` + `tabular-nums`).

## 4. Radii, Elevation & Spacing

- **Border radii & Directional Elevation**:
  - `--radius-xs: 5px`, `--radius-sm: 6px`, `--radius-md: 8px`, `--radius-lg: 12px` (aligned with WinUI 3 `ControlCornerRadius` / `OverlayCornerRadius`).
  - `.panel-surface`, `.panel-interactive`, and `.otoha-btn-secondary` apply WinUI 3 directional `ControlElevationBorder` (`--c-border-elevation-top` specular highlight in Dark mode, `--c-border-elevation-bottom` grounding weight in Light mode).
  - Global `svg.lucide { stroke-width: 1.7; }` keeps icon weight crisp and aligned with Segoe Fluent proportions.
- **WinUI 3 / Fluent 2 Motion Choreography**:
  - Easing tokens: `--ease-fluent: cubic-bezier(0.1, 0.9, 0.2, 1)` (fast-out decelerate) and `--ease-spring: cubic-bezier(0.16, 1, 0.3, 1)`.
  - View switches use `.fluent-page-*` (`EntranceNavigationTransition`: `translateY(10px) -> 0` + opacity over `200–220ms`, `75ms` exit).
  - `AppSidebar` renders a single GPU-composited gliding `3px × 16px` left accent pill; `SegmentedControl` renders a single gliding elevated thumb pill; `ToggleSwitch` stretches horizontally on `:active` press; `DisclosureSection` unfolds via CSS Grid `0fr -> 1fr`; modals and toasts use `.fluent-modal-*` and `.fluent-toast-*`.
- **Shadows**:
  - Always directional with soft vertical offset (`--shadow-card`, `--shadow-card-hover`, `--shadow-segment`, `--shadow-dropdown`, `--shadow-modal`). Never use zero-offset neon glow (`0 0 Npx accent`).
- **Workspace rhythm**:
  - Main page container padding: `px-6 py-5 sm:px-8 sm:py-6`, inner vertical stack `space-y-6` (`max-w-[1080px]` on settings/engine pages).
  - Inside `SettingsGroup`: `space-y-2` between `SettingsCard` rows (each card `px-4 py-3`).

## 5. Dual-Track View Architecture

| Route | View | Track | Key Pattern |
| :--- | :--- | :--- | :--- |
| `models` | `ModelsView.vue` | Control Plane | Summary strip + OMP / OLP / ORP resource cards + recessed `SaePatchManager` well + collapsible retired catalog |
| `dashboard` | `DashboardView.vue` | Control Plane | Live engine KPI header + customizable drag-and-drop `WidgetShell` bento grid + `ShareCardModal` |
| `schemes` | `InputSchemesView.vue` | Control Plane | Scheme selector cards + interactive `DoublePinyinKeyboard` (`.keycap-surface`) + `CustomKeymapModal` |
| `diagnostics` | `DiagnosticsView.vue` | Control Plane | 3-card status summary strip + `StatusBadge` issue cards + `DisclosureSection` passing checks |
| `preferences` | `PreferencesView.vue` | Magpie Settings | `SettingsGroup` + `SettingsCard` + `ToggleSwitch` + `SegmentedControl` + `DisclosureSection` for advanced sections |
| `lexicon` | `LexiconView.vue` | Magpie Settings | Segmented tab bar (自定义短语 / 内置工具 / 自学习短语) + `SettingsCard` rows + clean phrase table |
| `updates` | `UpdatesView.vue` | Magpie Settings | Version hero status card + `SettingsGroup` update channel/mirror controls + collapsible changelog |

## 6. Core UI Primitives (`apps/studio/src/components/ui/`)

- **`PageHeader.vue`**: Unified top-of-view header (`title`, optional `description`, `#meta` badges slot, `#actions` right-aligned controls).
- **`SettingsGroup.vue`**: Magpie-style section heading with optional description, `#header-right` slot, and `space-y-2` stack of setting rows.
- **`SettingsCard.vue`**: Single setting row (`panel-surface`, optional `icon` prop in a subtle `bg-bg-sunken` 32×32 icon tile, `title`, `description`, `#default` right-aligned control slot, optional `#footer` recessed divider block).
- **`DisclosureSection.vue`**: Magpie `SettingsExpander` with optional icon, summary badge, and smooth `180deg` chevron rotation (`aria-expanded`).
- **`ToggleSwitch.vue`**: Fluent 2 pill switch (`w-10 h-[22px]`, `role="switch"`, crisp thumb translate, AA-compliant border when off).
- **`SegmentedControl.vue`**: `bg-bg-sunken` track with elevated `bg-bg-elevated` active pill (`shadow-[var(--shadow-segment)]`, `role="tablist"` / `role="tab"`).
- **`StatusBadge.vue`**: Semantic pill (`primary`, `signal`, `warning`, `error`, `info`, `neutral`) with optional status dot.
- **Utility classes (`main.css`)**: `.panel-surface`, `.panel-interactive`, `.otoha-btn-primary`, `.otoha-btn-secondary`, `.otoha-btn-ghost`, `.otoha-input`, `.otoha-range`, `.keycap-surface`, `.mono-num`.

## 7. Accessibility, Motion & Engineering Guardrails

- **Keyboard & ARIA**: Global `:focus-visible` `2px solid var(--c-primary)` outline with `2px` offset; `Ctrl+K` opens `CommandPalette`, `Ctrl+B` toggles sidebar collapse; interactive controls expose `role="switch"`, `role="tab"`, `aria-expanded`, `aria-modal`, and descriptive `aria-label`s.
- **Reduced Motion**: Global `@media (prefers-reduced-motion: reduce)` collapses transitions and animations to `0.01ms`.
- **Forbidden Patterns**:
  - Do not use thick colored `border-left` / `border-right` stripes (> 1px) on cards or callouts.
  - Do not stack full elevated `.panel-surface` cards inside another `.panel-surface` card — use `bg-bg-sunken` recessed wells or horizontal dividers.
  - Do not alter Rust/Tauri IPC contracts, zero-network crate boundaries, or offline fallback version strings required by `tools/check-release-consistency.sh`.
