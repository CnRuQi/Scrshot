# Scrshot 离线中英神经网络翻译插件（CTranslate2 int8）

本插件提供基于 **CTranslate2 int8 量化模型（Argos Translate 1.9 EN↔ZH）** 的纯本地离线中英互译能力，运行时零联网请求。

## 目录结构

```text
plugins/translation/
├── config.json
├── translator-engine.exe
├── _internal/                 # CTranslate2 / SentencePiece 运行库
└── models/
    ├── en-zh/                 # 英语 → 中文 int8 权重与分词器
    └── zh-en/                 # 中文 → 英语 int8 权重与分词器
```

## 命令行协议

```bash
translator-engine.exe --from <auto|en|zh> --to <zh|en> --input <in.txt> --output <out.txt> [--models <models_dir>]
```

仅支持 `en↔zh` / `auto→zh` / `auto→en`；其他语种会向 `stderr` 输出中文提示并返回非零退出码，请切换「在线通道」或本机 Ollama。

## 构建说明

使用隔离 Python 3.12 环境打包（不污染系统 Python）：

```bash
python scripts/package_translation_plugin.py
```

输出：`dist/scrshot-plugin-translation-en-zh.zip`（可直接上传至 GitHub `plugins` Release 或在「设置 → 插件中心 → 本地导入 ZIP」安装）。
