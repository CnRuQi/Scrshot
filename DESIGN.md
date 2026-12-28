# Scrshot Design System (Apple HIG-aligned Desktop)

> Cross-platform HIG audit reference: `dickwu/apple-design-skill` (Accessibility, Layout, Typography, Color, Dark Mode, Buttons, Settings, Toolbars, Segmented Controls, Toggles, Materials / Liquid Glass).

## Direction & Mode
- **Mode**: **Operate** (Windows desktop screenshot, OCR, formula & pinning utility; Rust + Win32/Direct2D + Slint 1.19.1 `fluent` software renderer).
- **Aesthetic**: Calm macOS-inspired desktop utility — restrained neutral surfaces, single semantic accent blue, tonal elevation (`Sidebar` / `Canvas` -> `Toolbar` -> `Card` -> `Control`) with crisp `1px` hairline dividers and minimal ambient shadows reserved strictly for floating overlays and capsules.
- **Layer Discipline**: Content surfaces stay opaque (`canvas`, `card`, `surface-track`). Translucent glass-inspired chrome (alpha `0.94`, `1px` top inner specular highlight, `1px` `card_border` hairline, 3-step ambient shadow) is reserved solely for floating native overlays (snipping toolbar, palette bar, tooltip pill, char-edit bar, magnifier, scroll/GIF capsules) and automatically falls back to solid `1.0` opacity when Windows `EnableTransparency == 0`.

## Typography
- **Slint UI Font**: `"Microsoft YaHei UI"` (system CJK-safe stack; single font name for Slint software renderer).
- **Monospace Stack** (LaTeX / hotkeys / magnifier coordinates / hex): `"Consolas"`.
- **Weights**: `400` (body/descriptions), `500` (inactive segmented tabs), `600` (labels, buttons, section headers, active tabs), `700` (dialog/pane titles). No `200`/`800`, no italic headings.
- **Scale**:
  - About / dialog title: `17–19px` Bold
  - Settings pane title: `16px` Bold
  - Toolbar window title: `14.5px` Bold
  - Section header: `12px` Semibold
  - Body / row title: `13px` Semibold (row desc `11.5px`)
  - Control / button: `12–12.5px` Semibold
  - Status pill / metadata: `11–11.5px`

## Contrast-Verified Semantic Tokens (WCAG 2.1 AA)

Every text foreground pair achieves **>= 4.5:1** and every interactive non-text border pair achieves **>= 3.0:1** in both Light and Dark modes (enforced by `core::theme::tests::test_palettes_meet_wcag_aa_contrast`).

| Token | Light | Dark | Role / Verified Contrast |
|---|---|---|---|
| `bg.canvas` | `#F5F5F7` | `#161618` | Window background & DWM caption |
| `bg.sidebar` | `#ECECF0` | `#1C1C20` | Settings navigation sidebar |
| `bg.toolbar` | `#FAFAFC` | `#1E1E22` | Unified top toolbars & footer action bars |
| `bg.card` | `#FFFFFF` | `#222226` | Inset grouped cards, floating capsules |
| `border.card` | `#E2E2E8` | `#323239` | Card & floating hairline (`1px`) |
| `bg.surfaceTrack` | `#E8E8EE` | `#1A1A1E` | Recessed segmented track, keycaps, proxy well |
| `bg.segmentSelected` | `#FFFFFF` | `#3A3A42` | Elevated active segment thumb |
| `bg.switchOff` | `#D4D4DC` | `#3A3A42` | Unchecked switch track |
| `bg.control` | `#F2F2F7` | `#2C2C32` | Secondary buttons & soft fills |
| `bg.controlHover` | `#E5E5EA` | `#36363D` | Hover state for controls |
| `bg.controlPressed` | `#D8D8DF` | `#41414A` | Pressed state for controls |
| `border.control` | `#86868F` | `#7A7A85` | Hover/focusable border (`>= 3.23:1` / `3.27:1` on control) |
| `border.button` | `#C9C9D2` | `#44444D` | Calm resting hairline on neutral buttons |
| `border.divider` | `#E5E5EA` | `#303037` | Inset row separator (`1px`) |
| `text.primary` | `#1D1D1F` | `#F5F5F7` | Primary labels (`16.83:1` / `14.56:1` on card) |
| `text.secondary` | `#55555C` | `#AEAEB6` | Subtitles, descriptions (`7.39:1` / `7.19:1` on card) |
| `text.tertiary` | `#65656D` | `#9797A0` | Metadata, hints (`4.73:1` / `5.99:1` on track) |
| `accent.primary` | `#0071EB` | `#0A74E6` | Prominent CTA, focus ring (white text `4.60:1` / `4.51:1`) |
| `accent.hover` | `#0062CC` | `#0864C8` | Primary hover (white text `5.80:1` / `5.73:1`) |
| `accent.pressed` | `#0051A8` | `#0754AA` | Primary pressed |
| `accent.soft` | `#E8F2FF` | `#1A2D4A` | Tinted action & selected sidebar fill |
| `accent.softText` | `#005EC4` | `#64B2FF` | Text/icon on `accent.soft` (`5.47:1` / `6.16:1`) |
| `status.success` | `#188038` | `#198240` | Filled confirm/hover (white text `5.02:1` / `4.87:1`) |
| `status.successText` | `#0F733B` | `#52DE8A` | Text/icon on `success.soft` (`5.31:1` / `7.95:1`) |
| `status.warning` | `#B86200` | `#E5951A` | Warning border/accent |
| `status.warningText` | `#944D00` | `#FFB94D` | Text/icon on `warning.soft` (`5.77:1` / `8.31:1`) |
| `status.danger` | `#D92D26` | `#D4352E` | Filled destructive/record (white text `4.82:1` / `4.83:1`) |
| `status.dangerText` | `#B71C1C` | `#FF857F` | Text/icon on `danger.soft` (`5.75:1` / `6.45:1`) |

Rust source of truth: `src/core/theme.rs` (`MiuixPalette`). Slint source of truth: `ui/theme.slint`.

## Layout Patterns & Button Hierarchy
- **Prominent Button Budget**: Strictly **1** `primary: true` button per window/view, positioned on the trailing edge of the footer bar (`保存并应用`, `复制原文`, `复制 Word 公式`, `立即更新`, `完成`). Secondary/in-card CTAs use `tinted: true` (`测试连接`, `检查更新`, `下载安装`, `翻译`, `配置 Token…`) or neutral outlined style.
- **SettingsWindow (`860×760`, min `720×560`)**: Two-column macOS System Settings layout — `204px` left sidebar (`通用`, `快捷键`, `插件中心`) + right detail pane with unified `54px` header, clean inset grouped lists (no repetitive row icon boxes), `MSegmentedTabs` for appearance & proxy protocol, reusable `MHotkeyRow` monospace keycaps, and `56px` footer bar.
- **OcrWindow (`1040×680`, min `840×560`)**: Unified `48px` top toolbar houses engine `ComboBox`, loading pill, and toggle buttons (`识别框`, `合并段落`, `清除空格`) so narrow `840px` windows never overflow. Translation card separates header row (`译文对照`, status pill, `在线`/`离线` segmented control) from full-width language-pair selector + `翻译` button.
- **FormulaWindow (`960×660`, min `780×540`)**: Unified `48px` top toolbar without decorative pills; warning banner uses tinted CTA; token sheet supports scrim click, `Return`, and `Escape`.
- **UpdateWindow (`560×500`, min `480×420`)**: Keyboard-accessible `MLinkButton` for GitHub link; confirm sheet supports scrim click, `Return`, and `Escape`.
- **AboutWindow (`440×360`, min `390×330`)**: Centered identity header, inset license/privacy card, single trailing `完成` button.
- **OS Window Title Invariant**: Singleton window titles (`"设置 - Scrshot"`, `"检查更新 - Scrshot"`, `"关于 Scrshot"`) are preserved verbatim for `focus_window_by_title` IPC lookup.

## Accessibility & Platform Adaptations
- **Minimum Hit Targets**: `28×28px` minimum on all Slint interactive buttons (`MButton`, clear buttons, toast dismiss).
- **Semantic Roles**: `AccessibleRole.button`, `switch`, `tab-list`, `tab`, and `text` wired across `MButton`, `MLinkButton`, `MSwitchRow`, `MSegmentedTabs`, `MSidebarItem`, `MStatusPill`, and `MHotkeyRow`. Icon-only buttons supply explicit Chinese `accessible-name` labels.
- **Keyboard Navigation**: Every custom control renders a `2px` `Theme.primary` concentric focus ring and responds to `Space`/`Return` (and `Left`/`Right`/`Home`/`End` on `MSegmentedTabs`). Dialogs handle `Escape` (dismissing nested modal sheets first).
- **Reduced Motion**: `detect_reduce_motion()` reads `SPI_GETCLIENTAREAANIMATION`; when enabled, `Theme.anim-fast` and `Theme.anim-std` collapse to `0ms`.
- **Reduced Transparency**: `detect_reduce_transparency()` reads `EnableTransparency`; when disabled, native Win32 floating overlays render at `1.0` opaque fill alpha.

## Concentric Radii & Spacing
- **Card / Sheet**: `12px` card radius, `16px` modal sheet radius, `1px` `border.card` hairline.
- **Button / Input / Sidebar Row**: `8px` radius (`pill: true` uses `height / 2` for App Store-style plugin buttons).
- **Segmented Control**: `9px` outer track, `2px` padding, `7px` inner active thumb.
- **Switch**: `40×22px` pill (`18×18px` knob).
- **Floating Toolbar / Magnifier**: `12px` panel radius, `4px` padding, concentric `8px` button radius.
- **Floating Capsules / Toast**: `18px` capsule radius (`11px` inner buttons).

## Iconography & Anti-Pattern Rules
- Unified `20×20` stroke-based SVGs (`resources/icons/`), zero system emojis in UI.
- Native Win32 overlay rasterizes embedded SVGs via `resvg` + `tiny-skia` (`src/native_ui/svg_render.rs`) and caches Direct2D bitmaps; Slint dialogs tint embedded SVGs via `colorize`.
- No hardcoded low-contrast hexes in views or overlays; all colors come from `Theme` / `MiuixPalette`.
- Slint remains on `"fluent"` widget style (not `"cupertino"`, which hardcodes `min-width: 160px` on `LineEdit`/`ComboBox` and breaks narrow inputs like proxy port).
