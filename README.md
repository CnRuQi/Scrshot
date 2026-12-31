<div align="center">

<img src="resources/app_icon_256.png" width="96" height="96" alt="Scrshot Logo" />

# Scrshot

**面向 Windows 平台的轻量、低延迟截贴图、长截图、GIF 录屏、离线 OCR 与数学公式识别工具**

基于 **Rust + Win32 / Direct2D + Slint** 构建 · 零外部运行库依赖 · 单文件绿色便携

[![Release](https://img.shields.io/badge/Release-v2.1.12-brightgreen.svg)](https://github.com/CnRuQi/Scrshot/releases/latest)
[![License: GPL-3.0](https://img.shields.io/badge/License-GPL--3.0-blue.svg)](LICENSE)
[![Platform](https://img.shields.io/badge/Platform-Windows%2010%20%2F%2011%20x64-0078D6.svg)](https://www.microsoft.com/windows)
[![Rust](https://img.shields.io/badge/Rust-1.98-orange.svg)](https://www.rust-lang.org/)
[![UI](https://img.shields.io/badge/UI-Win32%2FDirect2D%20%2B%20Slint-41CD52.svg)](https://slint.dev/)

[核心特性](#-核心特性) ·
[下载安装](#-下载与安装) ·
[插件模型库](#-离线插件模型库) ·
[性能实测](#-轻量化与性能实测对比) ·
[架构与设计](#-架构与设计体系) ·
[使用指南](#-核心功能使用指南) ·
[快捷键](#-常用快捷键一览) ·
[本地构建](#-本地构建与测试) ·
[更新日志](#-版本更新日志)

</div>

---

## ✨ 核心特性

- 🚀 **极致轻量秒启**：基于 **Rust + Win32/Direct2D + Slint（软件渲染）** 构建，零 Qt/MinGW 外部运行库依赖。v2.1.12 安装包 **9.05 MiB**、便携包 **10.66 MiB**，解压目录仅 **23.12 MiB**（单文件 `scrshot.exe`）。
- 🖥️ **跨屏与混合缩放精准捕获**：完整支持多显示器、异构 DPI 与负坐标虚拟桌面拼接，按物理像素 1:1 合成画布，消除错位、黑缝与模糊。
- ⛶ **一键全屏截图**：按下 `F2` 无需选区即可直接捕获整个虚拟桌面（含所有显示器）并写入剪贴板。
- 📜 **滚轮穿透长截图**：全重叠 MSE 像素级自适应缝合，选区鼠标直接穿透滚动底层网页与文档，1:1 物理像素拼接。
- 🎬 **GIF 动态录屏**：内置原生 GIF89a 变长 LZW 录屏引擎，选区高亮边框、实时计时与自定义导出。
- 📌 **3D 立体落影置顶贴图**：一键将截图或剪贴板图像转为置顶窗口（`F3`），配备多层柔和落影与悬浮边框，支持滚轮缩放与透明度调节。
- ✏️ **矢量标注与单字符修图**：矩形、箭头、自由画笔、多行富文本、马赛克打码及单字符原位替换，支持 `Ctrl+Z` 撤销。
- 🔍 **双引擎 OCR 与同图 0ms 秒切**：内置 Windows 原生 WinRT OCR 与可扩展 RapidOCR 深度离线引擎，同图结果缓存，切换引擎无需重复识别。
- 🌐 **轻量极速翻译（0 MB 模型）**：默认在线直连（Google 神经网络优先、有道国内容灾，免 Key）并复用 HTTPS keep-alive 连接；内置**本地持久化缓存 + 按行增量缓存**（未修改的行直接命中缓存，二次翻译 0 网络请求），自动识别语言并跳过已是目标语言的文本；若本机运行 Ollama 也可自动调用本地大模型。无需下载任何离线翻译大模型插件。
- ∑ **数学公式识别与转换**：专属 `∑` 按钮，支持导出 LaTeX 源码、块级 Markdown 与 **MathML（Microsoft Word 中 `Ctrl+V` 直粘原生可编辑公式）**，支持云端高速通道与本地 `RapidLaTeXOCR` 离线插件。
- 🧩 **Apple HIG 风格设置与插件中心**：采用 macOS 系统设置式双栏侧边栏与内嵌分组卡片设计（WCAG AA 对比度校验、系统减弱动态/透明度自适应），在「设置 → 插件中心」内统一提供离线插件一键安装、本地 ZIP 导入与卸载，并在「设置 → 网络与更新」内集成无阻塞自动更新与代理配置。
- 🌗 **深浅色主题与绿色便携**：自动跟随 Windows 深浅色主题（含系统原生标题栏）；配置与日志内聚程序目录 `config/scrshot.ini`、`logs/scrshot.log`，支持自定义保存目录、自动保存与可点击定位提示条。

---

## 📥 下载与安装

以下为 **v2.1.12** 的 Windows x64 发行包。已发布版本可在 **[GitHub Releases](https://github.com/CnRuQi/Scrshot/releases/latest)** 下载。

| 发行包 | 大小 | 说明 |
| :--- | :---: | :--- |
| **`Scrshot-Setup-v2.1.12-windows-x64.exe`** | 9.05 MiB | **推荐**：Inno Setup 安装程序，默认当前用户安装、无需管理员权限，自动创建快捷方式，卸载时可选择清理数据 |
| **`scrshot-v2.1.12-windows-x64.zip`** | 10.66 MiB | **绿色便携版**：免安装，仅含单文件 `scrshot.exe`，解压即用；配置、日志与插件可随目录打包迁移 |
| **`SHA256SUMS.txt`** | <1 KB | 发行包 SHA-256 校验值 |
| **`version.json`** | <1 KB | 应用内自动更新元数据 |

### 快速上手

1. 下载并安装/解压后运行 `scrshot.exe`，程序会驻留系统托盘；
2. 按下 `F1` 开始区域截图，按下 `F2` 一键全屏截图，按下 `F3` 将选区或剪贴板图像贴图到桌面；
3. 右键系统托盘图标打开「设置」，在 **通用 / 快捷键 / 插件中心 / 网络与更新** 中完成配置。点击「恢复全部默认值」后可预览，选择「保存并应用」后生效。

> 主程序开箱自带 Windows 原生 OCR、在线翻译与基础 GIF 录制能力；如需高精度离线 AI 模型，请参阅下方「离线插件模型库」。

---

## 🧩 离线插件模型库

为保持主程序约 **10 MB** 级别的极致轻量化，重量级离线 AI 模型采用独立扩展包分发（GIF 录屏已完全内置于主程序 `scrshot.exe`，不再需要独立插件）。本仓库的 **[`plugins` Release](https://github.com/CnRuQi/Scrshot/releases/tag/plugins)** 提供 Scrshot 插件中心「一键安装」所需的 **3 个离线插件包**：

| 插件名称 | 扩展包文件 | 大小 | 部署目录 | 功能说明 |
| :--- | :--- | :---: | :--- | :--- |
| **RapidOCR 高精度离线文字识别引擎** | [`scrshot-plugin-rapidocr-engine.zip`](https://github.com/CnRuQi/Scrshot/releases/download/plugins/scrshot-plugin-rapidocr-engine.zip) | ~74 MB | `plugins/ocr/` | 基于 ONNX Runtime 与 PaddleOCR 的纯本地离线文字识别 |
| **RapidLaTeXOCR 离线数学公式识别引擎** | [`scrshot-plugin-latex-ocr.zip`](https://github.com/CnRuQi/Scrshot/releases/download/plugins/scrshot-plugin-latex-ocr.zip) | ~157 MB | `plugins/latex_ocr/` | 纯本地离线公式识别，输出 LaTeX / Markdown / MathML |

### 安装方式

1. **软件内一键安装（推荐）**：打开托盘「设置 → 插件中心」，点击目标插件右侧的 **`[ 一键安装 ]`**，自动下载并解压部署（支持全局 HTTP/SOCKS5 代理）。
2. **本地导入 ZIP**：从上方链接手动下载 `.zip` 后，在「设置 → 插件中心」点击 **`[ 本地导入 ZIP ]`**，即时解压生效，无需重启。
3. **手动解压部署**：将 `.zip` 解压到 Scrshot 根目录下的 `plugins/` 目录（支持标准命名目录如 `plugins/latex_ocr/` 或带包名目录），内置递归扫描器会自动识别并标记就绪。

已安装的插件可在同一界面点击卸载释放磁盘空间。

---

## 📊 轻量化与性能实测对比

从 `v2.0.0` 起全面由 C++/Qt6 重写为 **Rust + Win32/Direct2D + Slint**，与 `v1.3.2`（C++/Qt6）实测对比如下：

| 指标 | v1.3.2 (C++/Qt6) | v2.0.0 (Rust + Slint) | 变化 |
| :--- | :---: | :---: | :---: |
| 安装包体积 | 22.85 MB | **8.88 MB** | **-61.1%** |
| 便携 ZIP 体积 | 32.37 MB | **10.80 MB** | **-66.6%** |
| 解压目录体积 | 77.08 MB | **22.58 MB** (0 外部 DLL) | **-70.7%** |
| 常驻专用工作集 (`WorkingSetPrivate`) | 50.58 MB | **0.90 MiB** | **-98.2%** |
| 常驻提交内存 (`PrivateMemorySize64`) | 69.43 MB | **2.57 MiB** | **-96.3%** |
| 常驻工作集 (`WorkingSet64`) | 103.06 MB | **6.40 MiB** | **-93.8%** |
| 进程句柄数 | 1,128 | **194** | **-82.8%** |

> 注：上表为 v2.0.0 迁移验收时的基准；v2.1.5 实测：安装包 **8.96 MB**、便携包 **10.51 MB**（单文件 `scrshot.exe` **22.78 MB**，0 外部 DLL）、常驻 `WorkingSetPrivate` **0.88 MiB** / `PrivateMemorySize64` **2.32 MiB** / 句柄数 **164**（采样自 v2.1.0）。

---

## 🏗️ 架构与设计体系

### 单二进制双进程隔离架构

Scrshot 编译为单个 `scrshot.exe`，运行时按模式自动分工：

```text
scrshot.exe (常驻守护进程)
  └─ 纯 Win32 / Direct2D / DirectWrite（零 Slint / winit 堆开销）
       ├── 系统托盘（TaskbarCreated 自愈、新版本红点提示）
       ├── 全局热键（F1 / F2 / F3 等）与单实例 IPC
       └── 原生热路径：截屏遮罩 / 取色放大镜 / 矢量标注 / 置顶贴图 / 长截图 / GIF 录屏 / Toast

scrshot.exe --ui <settings|plugins|ocr|formula|update|about> (按需弹窗子进程)
  └─ Slint 1.x (Fluent + 软件渲染)
       └── 打开即创建、关闭即退出并 100% 归还 UI 内存，绝不阻塞热键与截屏
```

### 设计规范

界面遵循小米 **Miuix (HyperOS)** 风格与 **WCAG 2.2 AA** 对比度标准（色调分层、同心圆角、无系统 Emoji 全矢量 SVG 图标、浅深双色自适应）。详见：

- [DESIGN.md](DESIGN.md) — 色彩 Token、圆角、排版、图标与反模式约束
- [docs/MIUIX-UIUX-NOTES.md](docs/MIUIX-UIUX-NOTES.md) — Miuix 组件落地与验证记录

### 仓库目录结构

```text
Scrshot/
├── src/
│   ├── main.rs            # 单二进制入口与 --ui 子进程分发
│   ├── daemon.rs          # 托盘、热键、IPC 与更新协调守护进程
│   ├── core/              # 配置、截图、拼接、OCR、翻译、公式、插件、代理、更新等核心逻辑
│   ├── native_ui/         # Win32 + Direct2D 原生覆盖层、贴图、长截图、GIF 录屏与提示条
│   └── slint_ui/          # 各 Slint 弹窗子进程宿主与业务绑定
├── ui/                    # Slint 界面定义与 Miuix 主题组件
├── resources/             # 应用图标（SVG/PNG/ICO）、UI/工具栏 SVG 图标与 Windows 清单
├── installer/             # Inno Setup 6 安装脚本与简体中文语言包
├── plugins/               # 插件元数据、规范文档与推理脚本（大模型文件托管于 plugins Release）
├── scripts/               # 安装包、便携包、公式插件与发布脚本
└── openspec/              # 功能变更规格归档
```

> 旧版 v1.x（C++/Qt6）源码已于 v2.1.0 从工作树移除，完整历史仍保留在 Git 提交记录（commit `1df5cf7` 及更早版本）中。

### 隐私与本地优先

- 截图、矢量标注、贴图、长截图、GIF 录屏及 Windows/RapidOCR 离线识别**全程在本机完成**，不上传任何屏幕图像。
- 在线翻译、SimpleTeX 云端公式识别、插件下载与检查更新仅在用户主动触发或开启对应选项时发起请求，且统一受全局网络代理配置管理。
- 配置写入 `<程序目录>\config\scrshot.ini`，日志写入 `<程序目录>\logs\scrshot.log`（超过 2 MB 自动轮转），无广告、无遥测。

---

## 📖 核心功能使用指南

### 1. 区域截图、全屏截图与动态采集

- **区域截图 (`F1`)**：拖拽框选目标区域，支持四角手柄微调；完成后按 `Enter` 复制到剪贴板，或按 `Ctrl+S` 另存为 PNG/GIF/WebP/JPG/BMP。
- **一键全屏截图 (`F2`)**：无需框选，直接捕获整个虚拟桌面（含多显示器）并复制到剪贴板；也可在托盘菜单触发。
- **滚轮辅助长截图**：框选视口宽度后点击工具栏长截图按钮，遮罩隐去并在选区内自然向下滚动鼠标滚轮，控制胶囊实时显示拼接高度与帧数，点击 **`[ 保存 ]`** 即可导出并同步剪贴板。
- **GIF 动态录屏**：框选区域后点击工具栏 GIF 按钮，点击 **`[ 开始录制 ]`** 开始计时，完成后点击 **`[ 停止并保存 ]`** 导出 `.gif`。
- **独立置顶贴图 (`F3`)**：在截屏选区按 `F3` 或直接按 `F3` 贴出剪贴板图像；支持 **`滚轮`** 等比缩放、**`Ctrl + 滚轮`** 调节 10%~100% 透明度、右键呼出菜单（OCR / 复制 / 保存 / 关闭）及双击关闭。

### 2. 矢量标注与单字符修图

| 工具 | 快捷键 | 说明 |
| :--- | :---: | :--- |
| 矩形框 | `R` | 拖拽绘制矩形框，用于高亮或边框标注 |
| 箭头 | `A` | 拖拽绘制指示箭头 |
| 自由画笔 | `P` | 自由手绘涂鸦与圈画 |
| 文字 | `T` | 就地输入多行富文本，设置中可切换 `Enter 提交` 或 `Ctrl+Enter 提交` |
| 马赛克 | `M` | 拖拽涂抹敏感信息进行脱敏打码 |
| 单字修改 | `E` | 单字符涂抹原位替换，自动融合背景色 |
| 撤销 | `Ctrl+Z` | 撤销最近一次标注操作 |

### 3. OCR 文字识别与双轨翻译

1. 截取文字区域后按 **`Ctrl+O`**（或点击工具栏 OCR 按钮）打开文字识别工作台；
2. 左侧原图对照（可开关文字定位框），右侧提取结果，顶部下拉框支持在 **`Windows 原生`** 与 **`RapidOCR (离线)`** 之间 **0ms 秒切**；
3. 内嵌译文对照面板默认 **`在线直连`**（Google 神经网络优先、有道国内容灾 + 持久/增量缓存），也可切到本地模式（有本机 Ollama 时走 Ollama，否则自动在线兜底）；修改原文后只重新翻译变化的行，未变行直接命中本地缓存。

### 4. 数学公式识别 (`∑`)

1. 框选数学/物理公式区域后点击工具栏 **`∑`** 按钮；
2. 左侧原图与右侧 300 DPI 高清渲染图同屏对照，支持一键导出：
   - **`[ 复制 LaTeX ]`**：适用于 Overleaf 与 LaTeX 排版；
   - **`[ 复制 Markdown ]`**：自动包裹块级 `$$ ... $$`，适配 Obsidian / Notion / Typora；
   - **`[ 复制 Word (MathML) ]`**：写入标准 MathML XML，在 Microsoft Word 中直接 `Ctrl+V` 转为原生可编辑公式对象（OMML）。
3. 支持免安装云端通道（可在工作台或设置页配置 [simpletex.cn](https://simpletex.cn) 免费 Token）与本地 `RapidLaTeXOCR` 离线插件双轨切换。

### 5. 自定义保存路径与可点击提示条

- 在 **「设置 → 常规设置 → 自定义保存文件路径」** 中指定固定目录后，截图 / 长截图 / GIF / 贴图可一键自动落盘，同名文件自动避让不覆盖，目录不可写时自动回退至保存对话框；
- 右下角提示条在展示已保存文件路径时**支持点击直接用资源管理器高亮定位该文件**（文件已删除则回退到父目录），悬停自动暂停淡出。

### 6. 网络代理与软件更新

- **全局代理**：在 **「设置 → 网络与更新 → 网络代理」** 支持 **跟随系统代理 / 自定义代理（HTTP、SOCKS5，可粘贴 URL 自动解析）/ 直连**，并提供「测试连接」延迟探针，统一接管插件下载、检查更新与公式云端识别。
- **自动更新**：在 **「设置 → 网络与更新 → 软件更新」** 内联检查最新版本（优先防缓存重定向解析，规避 GitHub API 匿名限流），后台发现新版本时仅在托盘图标显示小红点与提示文字，绝不弹窗打扰；更新包强制 HTTPS + SHA-256 校验，全程普通用户权限（`asInvoker`，不弹 UAC），安装目录受保护时调用官方安装器在原安装目录覆盖升级（绝不自动更改安装位置），并保护 `plugins` / `config` / `logs` 目录。

---

## ⌨️ 常用快捷键一览

| 场景 | 功能操作 | 默认快捷键 | 说明 |
| :--- | :--- | :---: | :--- |
| **全局** | 开始截屏 | `F1` | 唤醒全景截屏遮罩与取色放大镜 |
| **全局** | 一键全屏截图 | `F2` | 直接捕获整个虚拟桌面并复制到剪贴板 |
| **全局** | 桌面贴图 | `F3` | 截屏时贴图选区 / 否则将剪贴板图像贴图 |
| **截屏** | 辅助滚动长截图 | 工具栏长截图按钮 | 视口内滚轮穿透滚动拼接长图 |
| **截屏** | GIF 动态录屏 | 工具栏 GIF 按钮 | 框选区域录制并导出动画 GIF |
| **截屏** | 提取文字 (OCR) | `Ctrl+O` | 识别选区文字并开启双轨翻译对照 |
| **截屏** | 数学公式识别 | 工具栏 `∑` 按钮 | 提取公式为 LaTeX / Markdown / MathML |
| **截屏** | 全屏选择 | `Ctrl+A` | 一键选中整个屏幕区域 |
| **截屏** | 撤销标注 | `Ctrl+Z` | 撤销最近一次标注图元 |
| **截屏** | 选区贴图 | `F3` | 将当前选区转为 3D 立体落影贴图 |
| **截屏** | 完成截屏 | `Enter` | 合成标注并复制到剪贴板后退出 |
| **截屏** | 保存到文件 | `Ctrl+S` | 另存为 PNG / GIF / WebP / JPG / BMP |
| **截屏** | 取消截屏 | `Esc` | 放弃当前截屏 |
| **标注** | 矩形 / 箭头 / 画笔 | `R` / `A` / `P` | 切换标注工具 |
| **标注** | 文字 / 马赛克 / 单字修改 | `T` / `M` / `E` | 切换标注工具 |
| **贴图** | 识别图中文字 | `Ctrl+O` | 对当前贴图进行 OCR 与翻译 |
| **贴图** | 调节透明度 | `Ctrl + 滚轮` | 10% ~ 100% 动态调节 |
| **贴图** | 等比缩放 | `滚轮` | 以鼠标为中心平滑缩放 |
| **贴图** | 关闭贴图 | `Esc` / 双击 | 销毁并关闭贴图窗口 |

> 所有全局快捷键均可在 **「设置 → 快捷键设置」** 中自由录制与自定义。

---

## 🛠️ 本地构建与测试

> 旧版 C++/Qt6 工程已自工作树移除并保留在 Git 历史记录（commit `1df5cf7` 及更早版本）中，仓库根目录为 Rust v2 工程。

### 环境依赖

- **操作系统**：Windows 10 1809 及以上 / Windows 11 (x64)
- **Rust 工具链**：`rustc` / `cargo`（`x86_64-pc-windows-gnu`，含 MinGW-W64 `gcc` 与 `windres`）
- **核心依赖**：`windows-rs` 0.61（Win32 / Direct2D / DirectWrite / WinRT OCR）、`Slint` 1.x（`renderer-software` + `backend-winit`）
- **打包工具（可选）**：Python 3、Inno Setup 6（`ISCC.exe`）

### 常用命令

```bash
# 运行全部单元测试
cargo test

# 静态检查（严格零告警）
cargo clippy --all-targets -- -D warnings

# 编译 Release 单文件（默认输出 target/release/scrshot.exe，遵循 Cargo target-dir 配置）
cargo build --release

# 准备 dist/scrshot 并编译 Inno Setup 安装包
python scripts/package_installer.py --skip-build
```

---

## 📝 版本更新日志

### v2.1.12 (2026-12-31)

- **撤销自动迁移安装目录行为**：更新器严格保持用户当前安装目录不变，绝不自行搬移文件到其他位置，也绝不改写快捷方式或开机自启的安装路径。
- **受保护安装目录原位升级**：若当前安装目录（如 `D:\Program Files\Scrshot`）普通用户不可直接写入，点击「重启并更新」会自动下载官方安装包并校验 SHA-256，随后调用官方安装程序在**原目录**执行覆盖升级（Windows 写入授权由安装器自身流程处理）。
- **更新器进程卫生**：原位升级辅助批处理不再携带目录迁移、自启项或快捷方式修改逻辑。

### v2.1.11 (2026-12-31)

- **修复非管理员安装目录自动更新被中止**：当程序安装在 `Program Files` 等普通用户只读目录时，不再报错中止，而是**自动迁移升级到当前用户可写目录**（`%LOCALAPPDATA%\Programs\Scrshot`），全程普通用户权限（`asInvoker`）不弹 UAC。
- **无缝迁移用户环境**：迁移时自动携带原有配置与插件目录，自动更新 HKCU 开机自启项路径及桌面/开始菜单中指向旧路径的用户快捷方式，更新完成后从新目录重启。
- **更新窗口错误重试体验**：重启更新失败后主按钮正确显示为「重试更新」，点击即可基于已下载包重新执行更新；确认弹窗文案同步说明自动目录迁移机制。

### v2.1.10 (2026-12-31)

- **架构转向「在线为主 + 持久/增量缓存」轻量模式**（参考 QQ 翻译本地薄调度层思路）：移除内置本地翻译大模型，默认在线直连（Google 神经网络优先、有道国内容灾，免 Key），HTTPS keep-alive 连接池复用，减少重复握手开销。
- **持久化 + 按行增量缓存**：本地 `cache/trans_cache.json` 持久保存译文（SHA-256 键、上限 2000 条、30 天自动过期清理）；修改原文后**只请求变化行**，未变行直接读缓存；整段未变时 0 网络请求秒回。语言自动检测细化到行级，已是目标语言的行直接保留。
- **抗限流与离线兜底**：Google 遇到 429/5xx/网络波动自动退避重试后回退有道；本地模式仅在本机运行 Ollama 时使用本地模型，否则自动在线兜底，不再强制安装翻译插件。
- **自动清理重插件**：插件中心移除离线翻译扩展包卡片与分类，启动时后台自动识别并删除旧版 Argos / CTranslate2 / llama.cpp 离线翻译插件目录（可释放约 180 MB～430 MB 磁盘），保留 OCR 与公式插件不受影响。
- **验证**：新增缓存持久化、增量命中 0 网络请求、已是目标语言跳过、旧重插件清理不误删 OCR 等回归测试；全量通过 `cargo test`、`cargo clippy -D warnings` 与 `cargo fmt --check`。

### v2.1.9 (2026-12-31)

- **离线翻译升级为本地大模型**：翻译扩展包内置 **Qwen3-0.6B（Q4_K_M GGUF）+ llama.cpp CPU 运行时**，支持中/英/日/韩/俄/法/德七语互译；专业 ChatML 提示词保留换行、URL、路径、版本号与排版，替换质量较弱的 Argos 1.9 小模型（新插件约 1.81 GB）。旧 Argos 在未升级前仍可兜底运行，升级安装后自动清理旧运行时。
- **修复混合语言乱码与重复幻觉**：新增脚本语言自动检测，自动模式下源文本已是目标语言时直接返回原文并提示无需翻译；在线翻译改为 **Google 神经网络优先、有道国内容灾**（均免 Key）。
- **升级与插件供应链加固**：自动更新强制 HTTPS 下载并在解压前校验 **SHA-256**，限制更新包解压总字节数，杜绝坏包/篡改包执行；官方插件下载同样强制 HTTPS + 目录内固定 SHA-256 校验（解压前比对、失败即删包），解压失败回滚新建文件。
- **插件目录升级识别修复**：插件中心对翻译扩展包改为校验新 llama-server + GGUF 布局，避免已装旧 Argos 时误显示「已安装」而不给升级入口；本地导入插件 ZIP 支持按包内文件结构兜底分类。
- **非管理员权限承诺**：应用清单保持 `asInvoker`、安装器保持 `PrivilegesRequired=lowest`，并移除自动更新在不可写目录下的 UAC `runas` 提权分支；安装目录普通用户不可写时引导使用免管理员的按用户安装版。
- **配置与工程质量**：INI 反斜杠转义支持 UTF-16 代理对（emoji 等）且不再产生内嵌 NUL；全仓统一 `cargo fmt` 基线；新增多项回归单测并适配更严格的 `clippy -D warnings`。

### v2.1.8 (2026-12-31)

- **侧栏选中态**：设置与插件中心侧栏改用 `primary-soft` 柔色胶囊 + 品牌蓝文字/图标，悬停与按压分层；浅色对比度 5.47:1、深色 6.16:1（WCAG AA）。
- **快捷键清除按钮**：行尾 X 改为无框幽灵图标按钮（`ghost`），静默无底色无描边，悬停/按压时浮现状态层，消除纵向重复方框噪音。
- **单层输入框**：OCR「提取文字」、公式「LaTeX 源码」与 OCR 展开译文输入区通过圆角裁切去掉 Fluent TextEdit 内层描边，统一为单层圆角边框；展开译文输入区为 10px 内嵌圆角框。
- **统一空状态/结果态**：新增 `MEmptyState`（44px 柔色圆角图标 + 13px 主提示 + 11.5px 引导语，支持 neutral/primary/success/warning/danger 五档语义色），应用于 OCR 选区原图、公式原图与公式预览、检查更新已是最新状态、插件中心筛选无结果。
- **公式授权提示条**：琥珀色描边降低至 40% 透明度，深色模式下不再刺眼。
- **主题预览卡片**：未选中描边与 `MCard` 统一为 `card-border`，悬停提亮，选中态保持 2px 品牌蓝环。

### v2.1.7 (2026-12-31)

- 设置、OCR 与公式识别窗口启动时按当前显示器工作区（排除任务栏）自适应收敛尺寸并居中，最大不超过工作区的 92%，适配高缩放、1080p/1366×768 及负坐标副屏场景。
- 放宽窗口最小尺寸（设置 660×500、OCR 720×480、公式 700×480），公式对比区域高度随窗口弹性缩放（152–216px），避免小屏下布局溢出。
- 完善 Slint 主布局尺寸绑定与原生窗口句柄延迟创建时的尺寸/深色标题栏重试机制，新增 5 个多分辨率居中计算单元测试。
- 修复打包脚本在自定义 Cargo `target-dir` 下误拷贝仓库内旧版 `target/release/scrshot.exe` 的问题。

### v2.1.6 (2026-12-29)

- 设置新增外观预览和独立的「网络与更新」页。恢复默认值后可预览，保存后生效。
- 快捷键可按场景筛选。截图工具栏显示当前快捷键，复制失败时保留选区和标注，方便重试。
- OCR译文可折叠，编辑原文时同步字数和行数。OCR与公式复制按钮按实际写入结果显示反馈。
- 首次打开插件中心时才扫描插件。减少选区内的重复重绘，识别与重试复用同一份截图数据。

### v2.1.5 (2026-12-28)
- **Apple HIG 风格语义色板与 WCAG AA 对比度校验**（`src/core/theme.rs`、`ui/theme.slint`）：统一浅色/深色 3 层语义 Token（新增 `sidebar`、`toolbar`、`segment-selected`、`switch-off`、`button-border`、`scrim` 及语义文字与按压色），修复白字配红底及悬浮栏图标低对比度问题；新增 `test_palettes_meet_wcag_aa_contrast` 单测强制锁定正文 `>= 4.5:1`、交互描边 `>= 3.0:1`。
- **系统无障碍偏好感知与语义角色**（`src/core/theme.rs`、`ui/theme.slint`、`src/slint_ui/*.rs`）：新增 `detect_reduce_motion()`（读取 `SPI_GETCLIENTAREAANIMATION`）与 `detect_reduce_transparency()`（读取 `EnableTransparency`）；补齐 `accessible-role`/`accessible-label`/`accessible-checked`/`accessible-item-selected`、`2px` 焦点环及最小 `28×28px` 点击热区。
- **双栏设置页与统一顶栏重构**（`ui/settings.slint`、`ui/plugins.slint`、`ui/ocr.slint`、`ui/formula.slint`、`ui/update.slint`、`ui/about.slint`、`src/core/plugin_manager.rs`）：设置页改为 macOS 系统设置式双栏布局（`通用`/`快捷键`/`插件中心` + 分组卡片 + 复用 `MHotkeyRow` 等宽键帽）；OCR 与公式窗口新增统一 `48px` 顶栏消除 `840px` 最小宽度溢出；每视图收敛为页脚右侧单一实心蓝主按钮；修复 `配置 Token…` 裁切、插件页底部水平滚动条伪影及关于/插件断行；更新页链接升级为可聚焦的 `MLinkButton`。
- **原生 Win32/Direct2D 悬浮层质感升级**（`src/native_ui/{snipping_overlay,scroll_capture,gif_recorder,save_toast,pin_window}.rs`）：悬浮工具栏、调色栏、提示胶囊、改字栏、放大镜及滚动/GIF 胶囊统一改用 `pal.card_border` `1px` 细描边、`1px` 顶部内高光与柔和环境阴影，消除硬编码低对比度色值。
- **文档与代码质量**：更新 `DESIGN.md` 对齐新规范，修复 `src/core/theme.rs` 2 处 `clippy::unnecessary_map_or` 告警。

### v2.1.4 (2026-12-26)
- **修复箭头标注直线超出箭头尖端**（`src/native_ui/annotations.rs`）：新增 `compute_arrow_geometry()`，将箭杆终点回缩至箭头底边内部（`base_depth * 0.85`）并改用平头终点（`D2D1_CAP_STYLE_FLAT`，保留圆头箭尾），消除粗线圆帽刺穿尖端的问题；极短箭头自动省略箭杆，同时覆盖实时覆盖层与导出/贴图。
- **修复选择识别文本（OCR）弹窗闪退崩溃（`0xC0000005`）**（`src/core/ocr.rs`）：移除在 `is_windows_ocr_ready()` 返回后销毁 MTA 并卸载 DLL 的 `ComGuard` / `CoUninitialize()`，改为进程级 `ensure_winrt_mta()`（`Once` + `CoIncrementMTAUsage()`）在不改变调用线程套间类型的前提下保活隐式 MTA，消除 `windows-core` 静态 `FactoryCache` 悬空虚表导致的崩溃。
- **补充回归测试**：新增箭头几何/Direct2D 像素越界测试及 Windows OCR 跨线程重复调用防崩溃回归测试。

### v2.1.3 (2026-12-26)
- **新增多线程分片断点续传下载引擎**（`src/core/downloader.rs`、`src/core/config.rs`、`src/core/proxy.rs`）：默认启用 **4 线程并发**（支持 `1 / 2 / 4 / 8 / 16` 线程切换，持久化至 `config/scrshot.ini` `[Download]` 段），基于 HTTP `Range` 动态分片调度与独立文件句柄写入，服务端不支持 `Range` 时自动回退至单流重试模式。
- **新增 Windows 原生网络与系统代理变化自动重连**：注册 `NotifyUnicastIpAddressChange` 与 `NotifyRouteChange2` 监听网卡及路由切换，并周期探测系统代理变化；在切换 Wi-Fi / VPN / 代理或遭遇 `unexpected-eof` / TLS 中断时自动重建连接、单飞刷新重定向地址并从断点续传，配合静默截断检测、指数退避与快速非阻塞取消。
- **插件中心、更新器与设置界面全面接入**（`src/core/plugin_manager.rs`、`src/core/updater.rs`、`src/slint_ui/plugins.rs`、`src/slint_ui/update.rs`、`src/slint_ui/settings.rs`、`ui/settings.slint`）：离线插件下载与软件更新实时展示并发线程数与重连状态，并将 TLS 中断/超时等错误转为可读中文提示；「设置 → 常规设置 → 网络与更新」新增并发线程数下拉框与「网络变化自动重连」开关，修改后在「插件中心」即时生效。

### v2.1.2 (2026-12-26)
- **RapidOCR 自动启用 PP-OCRv4 模型**（`src/core/ocr.rs`）：新增 `build_rapidocr_model_args()`，自动检测并向 `RapidOCR-json.exe` 传入已安装的 `ch_PP-OCRv4_det_infer.onnx`、`rec_ch_PP-OCRv4_infer.onnx`、可选 `ch_ppocr_mobile_v2.0_cls_infer.onnx` 与字典参数（`dict_chinese.txt` / `ppocr_keys_v1.txt`），消除默认回退 PP-OCRv3 导致的误识（实测图标旁文字置信度 `0.8083 → 0.9989`）。
- **替换为真实 CTranslate2 int8 离线中英翻译扩展包**（`plugins/translation/`、`scripts/package_translation_plugin.py`）：基于 `ctranslate2==4.9.5`、`sentencepiece==0.2.3` 与 Argos 1.9 双向 int8 模型打包独立 `scrshot-plugin-translation-en-zh.zip`（**181.20 MB**，120 文件，排除 `stanza/`），实现英文折行合并、中英标点与 SentencePiece `▁` 清理及 UTF-8 错误输出（中↔英互译实测 `701–959 ms`）。
- **拦截旧版 45 KB 假占位翻译组件**（`src/core/translation.rs`、`src/core/plugin_manager.rs`）：新增 `has_valid_translation_models()` 校验 `models/` 下存在至少 1 个 `≥ 1 MiB` 的 `.bin`/`.onnx`/`.gguf` 权重文件；未包含真实权重的旧版占位组件不再显示「已就绪」，运行时给出明确的重装引导，并将离线翻译超时上限提高至 `30s`。

### v2.1.1 (2026-12-26)
- **修复默认 OCR 引擎选择与旧配置兼容性**（`src/core/config.rs`）：默认首选 OCR 引擎恢复为 `RapidOCR`；读取 `[Ocr] PreferredEngine` 与 `[Translation] PreferredMode` 时兼容回退旧版 `[Ocr] Engine` 与 `[Translation] Engine` 键，保存时双写新旧键；新增单元测试覆盖。
- **修复未安装 Windows OCR 语言包时的报错与无回退问题**（`src/core/ocr.rs`、`src/slint_ui/ocr.rs`、`ui/ocr.slint`）：新增 `is_windows_ocr_ready()` 与 `select_ocr_engine()`，`recognize_auto` 改为双引擎互为回退并优化缺失语言包提示；OCR 窗口启动时按真实可用性选择引擎，在 `WindowsMedia` 不可用且 `RapidOCR` 就绪时自动切换并自愈写回 `scrshot.ini`；识别失败横幅新增一键 **`切换 RapidOCR` / `安装 RapidOCR`** 按钮。

### v2.1.0 (2026-12-26)
- **全仓库体检修复与精简**：系统修复核心、Win32/Direct2D 与 Slint UI 审计发现的全部问题，并大幅精简冗余资源、旧脚本与安装包载荷。
- **截图覆盖层与交互可靠性**：`snipping_overlay.rs` 移除 `OVERLAY` 借用期内创建子窗口/字体/发消息导致的 `RefCell` 重入崩溃与 `HFONT` UAF 风险；缓存多显示器列表并将工具栏与放大镜约束在当前显示器边界，修复屏幕边缘放大镜像素畸变；修正选区手柄缩放锚点、`WM_CAPTURECHANGED` 状态复位、`WM_OVERLAY_CHARS_READY` 先检后取与单字状态重置；笔迹采样 1.5px 去重；保存与取色对话框补全 `hwndOwner`。
- **异步与安全性加固**：长截图与 GIF 保存移至后台线程并支持真实 `Esc` 取消；`plugin_manager.rs` 移除 `tar.exe` 回退并校验 symlink/解压上限，修复嵌套目录卸载与真实错误回传，本地 ZIP 导入异步化；`formula.rs` 改为平衡花括号解析 `\text{...}` 保护内嵌公式并接入 Win32 Job Object（`KILL_ON_JOB_CLOSE`）回收子进程，渲染预览补齐请求代次与失败提示；`clipboard.rs` 支持 32bpp `BI_BITFIELDS` 通道掩码；`updater.rs` 非提权分支同步使用 `CommandExt::raw_arg` 修复带空格路径更新失败；`startup.rs` 防止覆盖其他位置的自启项。
- **Manifest、Slint UI 与仓库瘦身**：`resources/scrshot.manifest` 与 `build.rs`（`no_default_manifest.specs`）实现单一内嵌清单（`PerMonitorV2` + `Common-Controls 6.0` + `longPathAware` + `asInvoker`），彻底消除 `ld.exe: .rsrc merge failure` 告警；插件中心移除已内置的 GIF 独立扩展分类（精简为 4 分类 / 3 插件卡）；设置页增加 `HWND_MESSAGE` IPC 监听以支持跨进程切换「插件中心」标签并实时传递代理覆盖参数给更新窗口；OCR 异步探测 Ollama 并动态刷新 RapidOCR 可用状态；安装包与便携包剔除散落资源与插件源码，仅保留纯净单文件 `scrshot.exe`（便携 ZIP 降至 **10.43 MB** / 1 条目）；移除 `legacy-qt/`、`tools/` 旧工具、废弃脚本与 9 个零引用资源文件。

### v2.0.2 (2026-12-25)
- **修复检查更新假死（未响应）**：优先请求防缓存 `/releases/latest` 网页重定向解析最新 tag，再拉取绑定该 tag 的不可变 `version.json`（零 GitHub API 限流，避免 CDN 缓存返回旧版本）；守护进程增加 `UPDATE_CHECK_IN_FLIGHT` 防并发守卫并移除阻塞式 `MessageBoxW`，结果改为在设置页内联展示。
- **修复点击「重启并更新」后设置界面仍在与更新失败**：`WM_IPC_QUIT_FOR_UPDATE` 退出前主动终止非 `update` UI 子进程释放文件句柄；重写更新批处理脚本（等待旧 PID 上限 5 秒、按精确路径清理同目录残留、`%TEMP%\scrshot_updater_last.log` 日志记录与 `copy /Y` 兜底覆盖）；`update.rs` 缺失 `--parent-pid` 时自动反查守护进程 PID。
- **精简托盘菜单并整合插件中心**：移除托盘菜单独立「插件中心...」「检查更新...」项（保留新版本红点与 tooltip 提示）；将 `ui/plugins.slint` 重构为 `PluginsPanel` 作为「设置」第 3 标签页（兼容 `--ui plugins` 参数直达）。

### v2.0.1 (2026-12-25)
- **修复自动保存提示条偶发黑边与阴影裁切**：边框改用柔和 `pal.card_border` 向内缩进描边，阴影改为固定 8 步柔化并留足底边余量，绘制前清零 DIB 缓冲区、禁用 DWM 非客户区边框并先以 `alpha=0` 更新分层窗口再显示。
- **新增点击提示条打开文件位置**：副标题为现有文件或目录时启用真实 Win32 消息循环，显示手型光标与「点击打开位置 ›」，悬停暂停淡出，左键调用 `explorer.exe /select,"<path>"` 高亮定位，右键关闭；非文件路径提示继续保持点击穿透。
- **版本号收敛**：同步更新 `Cargo.toml`、`resources/app.rc`、`installer/scrshot.iss` 及 Slint 默认版本至 `2.0.1`，清理 `formula.rs` / `ocr.rs` 硬编码版本号。

### v2.0.0 (2026-12-25)
- **Rust + Win32/Direct2D + Slint 全面重写**：完整替代原 C++/Qt6 实现（旧代码归档至 `legacy-qt/`），采用守护进程 + 按需 UI 子进程双模式架构。
- **体积与内存大幅下降**：安装包 `22.85 MB → 8.88 MB`（-61.1%），便携包 `32.37 MB → 10.80 MB`（-66.6%），解压目录 `77.08 MB → 22.58 MB`（-70.7%，0 外部 DLL），常驻专用工作集 `50.58 MB → 0.90 MiB`（-98.2%），句柄数 `1,128 → 194`（-82.8%）。
- **稳定性加固与 Miuix / HyperOS 精修**：管道持续抽干防死锁、配置原子保存、剪贴板重试、Zip Slip 防护与体积上限、托盘 `TaskbarCreated` 自愈；全部弹窗升级 Miuix 组件与 WCAG 2.2 AA 对比度，内置全套 SVG 矢量图标；更新检查改为防限流三层通道。
- **完全兼容与协议升级**：100% 兼容旧版 `config/scrshot.ini` 与 4 个离线插件 ZIP；开源许可协议变更为 **GNU GPL v3.0**（`GPL-3.0-only`）。

<details>
<summary><b>查看 v1.x (C++/Qt6 时期) 历史更新日志</b></summary>

#### v1.3.2 (2026-12-25)
- 修复常规设置页「软件版本与更新」卡片错位遮挡问题。
- 将「设置」「关于」「检查更新」统一改为非模态单例，防止阻塞全局截屏与焦点丢失。
- 新增用户级开机自启动与静默启动（`--silent` / `-s`）开关，默认关闭。

#### v1.3.1 (2026-12-25)
- 自动更新支持在 Program Files 等保护目录按需请求 UAC 提权执行替换，保护 `plugins` / `config` / `logs` 目录。

#### v1.3.0 (2026-12-25)
- 新版本提醒改为托盘小红点 + 菜单文案标记，不再弹窗打扰。
- 修复插件下载超时失败（HTTP/1.1 直连与 60 秒无数据看门狗）。

#### v1.2.2 (2026-12-25)
- 新增「检查更新」功能与设置页版本更新卡片；安装器安装前自动关闭运行中的实例。

#### v1.2.1 (2026-10-21)
- 彻底修复多显示器混合缩放下的截屏错位、缩进与黑边问题，统一物理像素 1:1 合成。
- 新增自定义保存目录一键自动保存、保存提示浮层及 `logs\scrshot.log` 运行日志落盘。
- 全面绿色便携化改造，配置与日志内聚程序目录。

#### v1.2.0 (2026-10-14)
- 新增 `F2` 一键全屏截图、自定义保存路径与自动记忆上次位置、全局网络代理统一管理。
- 新增 `∑` 数学公式识别与 Word MathML 直粘、深色主题 DWM 原生标题栏适配、OCR 异步生命周期防崩溃修复。
- 常规设置采用卡片与滚动视口重构，文字标注支持多行排版与自定义回车规则。

#### v1.1.2 (2026-10-11)
- 优化 4K / 高 DPI 次像素抗锯齿渲染，增强插件多层级嵌套目录递归扫描。

#### v1.1.1 (2026-10-10)
- 长截图全面重构（1:1 物理像素拼接 + 全重叠 MSE 对齐 + 鼠标穿透滚动）。
- GIF 动态录屏可视化交互升级、贴图 3D 立体落影、文字标注基线对齐修复。

#### v1.1.0 (2026-10-09)
- 引入可插拔插件中心解耦离线模型，安装包由 96 MB 降至 21.46 MB。
- 升级双轨智能翻译与 OCR 引擎结果缓存秒切，更换全新品牌图标。

</details>

---

## 📄 开源许可协议

本项目自 v2.0.0 起采用 **[GNU GPL v3.0 许可协议](LICENSE)**（`GPL-3.0-only`）开源。详情请参阅仓库根目录下的 [LICENSE](LICENSE) 文件。
