# Scrshot Design System (Miuix / HyperOS)

> Implementation notes: [docs/MIUIX-UIUX-NOTES.md](docs/MIUIX-UIUX-NOTES.md).

## Direction & Mode
- **Mode**: **Operate** (Windows desktop screenshot, OCR, formula & pinning utility; v2.0.0 Rust rewrite).
- **Stack**: **Rust + Win32 / Direct2D / DirectWrite** (tray, overlay, magnifier, pin, scroll, GIF, toast) + **Slint** software renderer (settings, plugins, OCR, formula, update, about dialogs).
- **Aesthetic**: Inspired by Xiaomi **Miuix (HyperOS)** — crisp rounded geometry, calm neutral surfaces, restrained brand blue, zero visual clutter.
- **Elevation Strategy**: **Tonal Elevation** — hierarchy via luminance steps (`Canvas` -> `Card` -> `Control`) plus `1px` hairline borders; light shadow reserved strictly for floating overlays, capsules, and menus.

## Typography
- **UI Stack**: `"MiSans", "Segoe UI Variable", "Segoe UI", "Microsoft YaHei UI", sans-serif`
- **Monospace Stack** (LaTeX / coordinates / hex): `"Cascadia Code", "Consolas", "Segoe UI", monospace`
- **Weights**: Strictly `400` (body/meta), `600` (labels/buttons/tabs/section titles), `700` (dialog titles). No `200`/`800`, no italic headings.
- **Scale**: Dialog title `17–18px`, Section/Tab `12–14px`, Body/Row title `13px`, Control/Button `12–13px`, Hint/Caption `11–12px`.

## 3-Layer Semantic Tokens

| Token | Light | Dark | Role |
|---|---|---|---|
| `bg.canvas` | `#F7F7F7` | `#0D0D0F` | Dialog background & DWM caption |
| `bg.card` | `#FFFFFF` | `#1C1C1E` | Elevated cards, menus, floating bars, capsules |
| `bg.control` | `#F0F0F3` | `#262629` | Soft-filled inputs, combos, secondary buttons |
| `bg.controlHover` | `#E5E5EA` | `#323236` | Hover state for soft-filled controls |
| `bg.controlPressed` | `#DCDCE2` | `#3B3B40` | Pressed state for soft-filled controls |
| `bg.surfaceTrack` | `#ECECF0` | `#17171A` | Recessed track for segmented tabs & switches |
| `border.card` | `#EAEAEF` | `#2C2C30` | Card hairline / inset row divider (`1px`) |
| `border.control` | `#85858E` | `#70707A` | Interactive/floating borders (`>=3:1` WCAG AA) |
| `text.primary` | `#1A1A1A` | `#F2F2F5` | Headings, primary labels, active content |
| `text.secondary` | `#666666` | `#A0A0A8` | Subtitles, descriptions, inactive tabs |
| `text.tertiary` | `#737373` | `#8E8E98` | Hints, metadata, disabled hints (`>=4.5:1`) |
| `accent.primary` | `#246FE6` | `#256CE0` | Primary actions, focus ring (white text `>=4.7:1`) |
| `accent.hover` | `#1C5ECC` | `#1E5CC4` | Primary button hover |
| `accent.pressed` | `#164EB0` | `#184DA8` | Primary button pressed |
| `accent.soft` | `#EBF3FF` | `#1A2B48` | Selected item, active chip tint |
| `accent.softText` | `#1D66DB` | `#7DB4FF` | Text/icon on `accent.soft` |
| `status.success` | `#1AAD6E` | `#34C782` | Confirm, installed, ready (soft `#E8F8F0` / `#133325`) |
| `status.warning` | `#E88B00` | `#F5A623` | Pending, caution, offline (soft `#FFF4E5` / `#362812`) |
| `status.danger` | `#E53935` | `#F25C58` | Quit, cancel, delete, error (soft `#FDECEC` / `#3A1B1C`) |

Rust source of truth: `src/core/theme.rs` (`MiuixPalette`). Slint source of truth: `ui/theme.slint`.

## Concentric Radii & Spacing
- **Card**: `16px` radius, `1px` `border.card` hairline, `1px` inset row dividers.
- **Menu** (Tray / Pin): native Win32 popup themed via `uxtheme` light/dark mode.
- **Button / Input / ComboBox**: `10px` radius, compact `32–34px` height, `2px` `accent.primary` keyboard focus ring.
- **Switch / Segmented Tab**: `44×24px` pill toggle (`20px` knob); capsule `surfaceTrack` with elevated `card` active pill.
- **Floating Toolbar**: `12px` panel radius, `4px` padding, concentric `8px` button radius (`outer = inner + padding`).
- **Floating Capsules / Toast / Magnifier**: `18px` capsule radius (`11px` inner buttons) for scroll/GIF/toast; `12px` card radius for magnifier.

## Iconography
- Unified `20×20` stroke-based SVG (`viewBox="0 0 20 20"`, `stroke="currentColor"`, `stroke-width="1.8"`, round caps/joins).
- Zero `<style>`, `<text>`, `<filter>`, `<mask>`, or `var()`.
- Native Win32 overlay rasterizes embedded SVGs via `resvg` + `tiny-skia` (`src/native_ui/svg_render.rs`) and caches Direct2D bitmaps; Slint dialogs tint embedded SVGs via `colorize`.
- Icon colors: Light `#333338` / active `#1D66DB`; Dark `#E4E4EA` / active `#7DB4FF`.

## Explicit Anti-Pattern Rejections
1. **No System Emojis in UI**: Never use emoji glyphs in menus, badges, section titles, dialogs, or buttons; always render crisp vector SVGs.
2. **No Heavy Drop Shadows or Harsh Borders**: Rely on tonal elevation and `1px` hairlines (`border.card` / `border.control`); keep shadows subtle and strictly on floating overlays/capsules.
3. **No Pure `#000000` Canvas or Low-Contrast Controls**: Use `#0D0D0F` dark canvas, `#85858E` / `#70707A` control borders (`>=3:1`), `#246FE6` / `#256CE0` primary fill (`>=4.7:1` with white text), and `#737373` / `#8E8E98` tertiary text (`>=4.5:1`).
4. **No Redundant Cursor Flashes**: Keep ordinary `IDC_ARROW` over floating toolbars and capsules via `WM_SETCURSOR`.
