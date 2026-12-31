# Scrshot 离线轻量大模型翻译插件（Qwen3-0.6B · llama.cpp CPU）

本插件提供基于 **Qwen3-0.6B（Q4_K_M GGUF，约 378 MiB）** 与精简 **llama.cpp CPU 运行时** 的纯本地离线翻译能力，运行时零联网请求。

- 整体插件压缩包约 **400 MiB**（相比 3B 大模型方案的 1.81 GiB 缩小约 4.6 倍）。
- 支持 中文、英语、日语、韩语、俄语、法语、德语 七种语言互译（含自动检测源语言）。
- 非思考模式（预填 `<think>\n\n</think>`）+ 专业翻译系统提示词，CPU 单段实测约 **2–5 秒**，显著快于 3B 模型。
- 主程序在调用前将 URL、文件路径、版本号、文件名与哈希替换为 `<keep_N>` 占位符，译后精确还原，避免路径内插空格或被改写；并清理 `[end of text]` 与行尾多余空格。
- 自动检测发现源文本已是目标语言时直接返回原文，不调用模型。
- 长文本按 ≤900 字符分段顺序翻译后拼回。

## 目录结构

```text
plugins/translation/
├── config.json
├── llama/
│   ├── llama-server.exe              # llama.cpp b13850 本地常驻推理服务（仅监听 127.0.0.1 随机端口）
│   ├── llama-completion.exe          # 兼容保留的 CLI 推理程序
│   └── *.dll                         # ggml / llama / OpenMP 运行时（精简集合）
└── models/
    └── qwen3-0.6b-q4_k_m.gguf        # Qwen3-0.6B Q4_K_M (~378 MiB)
```

集成方式：Scrshot 主程序 `src/core/translation.rs` 自动定位 `llama/llama-server.exe` 与 `models/*.gguf`，在本机回环随机端口启动常驻 `llama-server`（禁用思考模板参数 `enable_thinking=false`），通过 HTTP `/v1/chat/completions` 复用已加载模型翻译（模型只加载一次，后续段落亚秒级响应）。服务进程绑定 Win32 Job Object（`KILL_ON_JOB_CLOSE`）并绑定主进程生命周期，关闭应用后自动回收，不留孤儿进程；同时禁用系统代理直连 `127.0.0.1`。旧版 Argos Translate / CTranslate2 插件仍保持向后兼容。

## 构建说明

```bash
python scripts/package_translation_plugin.py
```

脚本下载固定版本 `llama.cpp b13850` CPU 运行时（校验 SHA-256）与 `unsloth/Qwen3-0.6B-GGUF` 的 `Qwen3-0.6B-Q4_K_M.gguf`（固定 revision，校验 HF LFS SHA-256），打包为 `dist/scrshot-plugin-translation-en-zh.zip`（可上传至 GitHub `plugins` Release 或在「设置 → 插件中心 → 本地导入 ZIP」安装）。可通过 `SCRRSHOT_LLAMA_DIR`、`SCRRSHOT_QWEN_GGUF`（或 `SCRRSHOT_MODEL_GGUF`）、`SCRRSHOT_TRANS_BUILD_ROOT` 复用本地缓存加速构建。
