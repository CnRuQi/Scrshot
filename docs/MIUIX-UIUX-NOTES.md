# Scrshot UI/UX · Miuix / HyperOS 调研与落地记录（v2.0.0）

> 更新日期：2026-12-25。将小米 Miuix（HyperOS 设计体系）与 WCAG 2.2 AA `Operate` 表面模式完整落实到 Scrshot v2.0.0 的 **Rust + Win32/Direct2D + Slint** 桌面界面。

## 1. 参考资料

- Miuix 开源组件库：<https://github.com/compose-miuix-ui/miuix>
- Miuix 官方组件文档：<https://compose-miuix-ui.github.io/miuix/zh_CN/components>
- Miuix 主题规范：<https://compose-miuix-ui.github.io/miuix/zh_CN/guide/theme>
- 小米 HyperOS 设计文档：<https://dev.mi.com/xiaomihyperos/documentation/detail?pId=2041>

## 2. 架构与设计原则

- **双渲染层协同**：
  - **热路径（低延迟原生层）**：Win32 + Direct2D/DirectWrite 实现截屏覆盖层、浮动工具栏、贴图、滚动截图与 GIF 录制胶囊；常驻零 Slint/Qt 堆内存占用。
  - **弹窗层（按需进程隔离）**：Slint 1.x（`fluent` + `software` 渲染器）承载设置、插件中心、OCR 与翻译、公式识别、更新与关于 6 个独立窗口；关闭即销毁进程释放内存。
- **Miuix `Operate` 模式**：克制留白、色调分层（tonal elevation）代替重阴影；同心圆角（card 16、dialog 20、pill 18/15、control 10、badge 10）；字重严格使用 `400/600/700`（禁用 `200`/`800` 及斜体标题）；零系统 Emoji，全部使用 `resources/icons/` 单色矢量 SVG 按主题着彩。

## 3. 语义 Token（`ui/theme.slint` 与 `src/core/theme.rs` 对齐）

| Token | 浅色模式 (Light) | 深色模式 (Dark) | 用途 |
|---|---|---|---|
| `canvas` | `#F7F7F7` | `#0D0D0F` | 窗口背景画布 |
| `card` / `card-border` | `#FFFFFF` / `#EAEAEF` | `#1C1C1E` / `#2C2C30` | 分组卡片与描边 |
| `surface-track` | `#ECECF0` | `#17171A` | 分段胶囊轨道、进度条底轨、代理子面板 |
| `control` / `hover` / `pressed` | `#F0F0F3` / `#E5E5EA` / `#DCDCE2` | `#262629` / `#323236` / `#3B3B40` | 次级按钮与交互三态 |
| `control-border` | `#85858E` | `#70707A` | 交互控件边框（WCAG AA `>=3:1`） |
| `divider` | `#EBEBEF` | `#2C2C30` | 卡片内缩进分割线 |
| `primary` / `hover` / `pressed` | `#246FE6` / `#1C5ECC` / `#164EB0` | `#256CE0` / `#1E5CC4` / `#184DA8` | 主行动色与按压态（白字 `>=4.7:1`） |
| `text` / `text-sub` / `text-meta` | `#1A1A1A` / `#5F5F66` / `#6A6A72` | `#F2F2F5` / `#A0A0A8` / `#8E8E98` | 正文与辅助层级（`>=4.5:1`） |
| `success-text` / `warning-text` / `danger-text` | `#0F7A4D` / `#9C5300` / `#B91C1C` | `#4CD995` / `#F5B84B` / `#FF8582` | 浅底/深底胶囊高对比语义文字 |

## 4. Slint 组件与页面落地（v2.0.0）

| 模块 | 落地改动 |
|---|---|
| `ui/theme.slint` | 补齐 `surface-track` / `control-pressed` / `primary-pressed` / `control-border` 及语义文字 Token（`primary`/`control-border` 强化达 WCAG AA 对比度）；新增 `MSwitch`（44×24 胶囊开关、20×20 圆钮、浅色关闭态 `#D8D8E0` 轨底+`control-border` 描边、180ms `ease-out`）、`MSwitchRow`（整行点击+单一焦点环）、`MSegmentedTabs`（按段等宽绝对定位与滑块动画+左右键/Home/End）、`MSectionHeader`、`MInsetDivider`、`MStatusPill`；升级 `MButton` 与 `MCheckBox` 支持按压态、2px `Theme.primary` 焦点环、`Space`/`Enter` 激活与 120ms 背景过渡。 |
| `ui/settings.slint` | 顶部切换为 `MSegmentedTabs`（常规设置 / 快捷键设置）；常规页 8 项收拢为 3 张分组卡片（「常规与外观」「识别与保存」「网络与更新」），组内使用 `MInsetDivider` 与 `MSwitchRow`；自定义代理展开为 `surface-track` 子面板并附 `MStatusPill` 连接状态；快捷键页增加录制中顶部横幅及高亮提示「按下新快捷键，Esc 取消」，支持 `Esc` 关闭窗口。 |
| `ui/plugins.slint` | 分类筛选改为 `MSegmentedTabs` 胶囊轨道；完善五态（搜索空态+重置筛选按钮、下载/解压动画进度条、失败态 `danger-text` + 重试、可关闭错误/提示条）；`Esc` 关闭窗口。 |
| `ui/ocr.slint` | 接入 `MStatusPill` 可点击通道提示；拆出独立 `is-ocr-loading`、`ocr-error`（带重试）、空识别提示及 `trans-error` 内联报错，避免错误文案混入可编辑文本框；`Esc` 关闭窗口。 |
| `ui/formula.slint` | 增加未配置 SimpleTeX Token 顶部内联引导条（含「配置 Token」「插件中心」CTA）、`is-loading` 状态与 `error-kind` 四态预览框（含重试）；Token 弹窗放入 `FocusScope` 内确保 `Esc` 优先关闭子弹窗，`Enter` 提交。 |
| `ui/update.slint` | 新增 `can-update` 布尔绑定，无新版本或缺少下载直链时自动禁用「立即更新」并切换状态胶囊（已是最新/无直链包/有新版本/下载中/已下载就绪/更新出错）；保留 `→` 箭头符号；确认弹窗放入 `FocusScope` 内支持 `Esc` 优先关闭。 |
| `ui/about.slint` | 统一 `MStatusPill` 版本徽标、`MCard` 与分割线，支持 `Esc`/`Enter` 确认关闭。 |
| `src/slint_ui/*.rs` | 新增 RAII `TempFileGuard` 保证 `--delete-image` 与 `--info` 临时交接文件在任意提前返回路径均被清理；`rgba_to_slint_image` 防护 0 尺寸图像；`open_url_in_browser` 改用 `ShellExecuteW` 并校验 `http(s)://`，目录打开改用 `explorer.exe`；全量防护负索引与空 `language_pairs()`；自定义代理端口/主机保存与测连前显式校验。 |

## 5. 验证 hooks 与可观测约定

- 全部 Slint 弹窗保留 `--theme light|dark`、`--tab 0|1`、`--screenshot <path>`、`--smoke-test` CLI 参数，支持自动化无头截图与回归验收。
- 保留 `ui_check.svg` 矢量勾选图标与 `→` 箭头字符，无系统 Emoji，无 `white-box-on-dark` 伪影。
