"""Standalone CTranslate2 int8 EN<->ZH offline translator CLI for Scrshot."""

from __future__ import annotations

import argparse
import os
import re
import sys
from pathlib import Path

VERSION = "2.0.0"

_ASCII_LETTER_RE = re.compile(r"[A-Za-z]")
_CJK_CHAR_RE = re.compile(r"[\u4e00-\u9fff]")
_CJK_SPACE_RE = re.compile(
    r"(?<=[\u4e00-\u9fff\u3000-\u303f\uff00-\uffef])\s+(?=[\u4e00-\u9fff\u3000-\u303f\uff00-\uffef])"
)
_EN_SENT_SPLIT_RE = re.compile(r"(?<=[.!?])\s+")
_ZH_SENT_SPLIT_RE = re.compile(r"[^。！？]+[。！？]*")
_ASCII_TO_FULLWIDTH = {
    ",": "，",
    ".": "。",
    ";": "；",
    ":": "：",
    "!": "！",
    "?": "？",
}
_SPECIAL_TOKENS = {"<s>", "</s>", "<pad>", "<unk>"}
_UNSUPPORTED_MSG = "离线中英翻译包仅支持中↔英互译，其他语种请切换「在线通道」或本机 Ollama"
_TERMINAL_PUNCT = (".", "!", "?", ":", ";", "。", "！", "？", "：", "；")


def app_dir() -> Path:
    if getattr(sys, "frozen", False):
        return Path(sys.executable).resolve().parent
    return Path(__file__).resolve().parent


def normalize_lang(code: str) -> str:
    c = (code or "").strip().lower()
    if c in ("", "auto"):
        return "auto"
    if c.startswith("zh"):
        return "zh"
    if c.startswith("en"):
        return "en"
    return c


def resolve_direction(src: str, tgt: str) -> str | None:
    s = normalize_lang(src)
    t = normalize_lang(tgt)
    if s in ("en", "auto") and t == "zh":
        return "en-zh"
    if s in ("zh", "auto") and t == "en":
        return "zh-en"
    return None


def find_pair_paths(models_root: Path, pair: str) -> tuple[Path, Path, Path]:
    pair_dir = models_root / pair
    if not pair_dir.is_dir():
        alt = pair.replace("-", "_")
        cand = models_root / alt
        if cand.is_dir():
            pair_dir = cand
        else:
            raise FileNotFoundError(f"未找到语言模型目录: {pair_dir}")

    model_bin = next(pair_dir.rglob("model.bin"), None)
    if model_bin is None:
        raise FileNotFoundError(f"模型目录缺少 model.bin: {pair_dir}")
    model_dir = model_bin.parent

    sp_shared = (
        pair_dir / "sentencepiece.model"
        if (pair_dir / "sentencepiece.model").is_file()
        else next(pair_dir.rglob("sentencepiece.model"), None)
    )
    if sp_shared is None:
        bpe = next(pair_dir.rglob("bpe.model"), None)
        if bpe is not None:
            sp_shared = bpe

    if sp_shared is not None:
        return model_dir, sp_shared, sp_shared

    src_spm = next(pair_dir.rglob("source.spm"), None)
    tgt_spm = next(pair_dir.rglob("target.spm"), None)
    if src_spm is not None and tgt_spm is not None:
        return model_dir, src_spm, tgt_spm

    raise FileNotFoundError(f"模型目录缺少 SentencePiece 分词模型: {pair_dir}")


def should_keep_verbatim_en_to_zh(line: str) -> bool:
    stripped = line.strip()
    if not stripped:
        return True
    if not _ASCII_LETTER_RE.search(stripped):
        return True
    if " " not in stripped and "\t" not in stripped:
        if any(tok in stripped for tok in ("_", "\\", "/", "://", "::")):
            return True
    return False


def should_keep_verbatim_zh_to_en(line: str) -> bool:
    stripped = line.strip()
    if not stripped:
        return True
    return not _CJK_CHAR_RE.search(stripped)


def split_english_sentences(text: str) -> list[str]:
    # Protect version numbers (v2.1.1), decimals (3.14), and common abbreviations.
    sentinel = "\uE000"
    protected = re.sub(r"(\d)\.(\d)", rf"\1{sentinel}\2", text)
    protected = re.sub(r"\b(e\.g|i\.e|vs|Mr|Mrs|Ms|Dr|Prof|etc)\.", lambda m: m.group(0).replace(".", sentinel), protected)
    parts = [p.replace(sentinel, ".").strip() for p in _EN_SENT_SPLIT_RE.split(protected)]
    return [p for p in parts if p]


def split_chinese_sentences(text: str) -> list[str]:
    parts = [p.strip() for p in _ZH_SENT_SPLIT_RE.findall(text)]
    return [p for p in parts if p]


def decode_pieces(tokens: list[str]) -> str:
    filtered = [tok for tok in tokens if tok not in _SPECIAL_TOKENS]
    return "".join(filtered).replace("\u2581", " ").strip()


def merge_wrapped_en_lines(lines: list[str]) -> list[str]:
    merged: list[str] = []
    for line in lines:
        stripped = line.strip()
        if (
            merged
            and not should_keep_verbatim_en_to_zh(merged[-1])
            and len(merged[-1].split()) >= 3
            and not merged[-1].rstrip().endswith(_TERMINAL_PUNCT)
            and not should_keep_verbatim_en_to_zh(line)
            and stripped
            and "a" <= stripped[0] <= "z"
        ):
            merged[-1] = f"{merged[-1].rstrip()} {stripped}"
        else:
            merged.append(line)
    return merged


def clean_zh_output(text: str) -> str:
    s = re.sub(r"\s+", " ", text).strip()
    s = re.sub(r"\s+([,.;:!?，。；：！？、）\)\]])", r"\1", s)
    s = re.sub(r"([（\(\[])\s+", r"\1", s)
    s = re.sub(
        r"(?<=[\u4e00-\u9fff])([,.;:!?])(?![0-9A-Za-z])",
        lambda m: _ASCII_TO_FULLWIDTH[m.group(1)],
        s,
    )
    s = re.sub(r"(?<=[A-Za-z0-9]),(?=\s*[\u4e00-\u9fff])", "，", s)
    if _CJK_CHAR_RE.search(s):
        s = re.sub(r"(?<!\d)\.$", "。", s)
    s = _CJK_SPACE_RE.sub("", s)
    return s.strip()


def clean_en_output(text: str) -> str:
    s = re.sub(r"\s+", " ", text).strip()
    s = re.sub(r"\s+([,.;:!?\)\]])", r"\1", s)
    s = re.sub(r"([\(\[])\s+", r"\1", s)
    return s.strip()


def translate_text(models_root: Path, pair: str, text: str) -> str:
    import ctranslate2
    import sentencepiece as spm

    model_dir, src_sp_path, tgt_sp_path = find_pair_paths(models_root, pair)
    src_sp = spm.SentencePieceProcessor()
    src_sp.load(str(src_sp_path))
    if tgt_sp_path == src_sp_path:
        tgt_sp = src_sp
    else:
        tgt_sp = spm.SentencePieceProcessor()
        tgt_sp.load(str(tgt_sp_path))

    lines = text.replace("\r\n", "\n").split("\n")
    if pair == "en-zh":
        lines = merge_wrapped_en_lines(lines)
    line_slots: list[tuple[bool, str | list[int]]] = []
    batch_texts: list[str] = []

    for line in lines:
        if pair == "en-zh":
            if should_keep_verbatim_en_to_zh(line):
                line_slots.append((True, line))
                continue
            parts = split_english_sentences(line.strip())
        else:
            if should_keep_verbatim_zh_to_en(line):
                line_slots.append((True, line))
                continue
            parts = split_chinese_sentences(line.strip())

        if not parts:
            line_slots.append((True, line))
            continue

        indices: list[int] = []
        for p in parts:
            indices.append(len(batch_texts))
            batch_texts.append(p)
        line_slots.append((False, indices))

    if not batch_texts:
        return "\n".join(lines)

    intra_threads = max(1, min(4, os.cpu_count() or 2))
    translator = ctranslate2.Translator(
        str(model_dir),
        device="cpu",
        compute_type="int8",
        inter_threads=1,
        intra_threads=intra_threads,
    )

    tokens_batch = [src_sp.encode(seg, out_type=str) for seg in batch_texts]
    results = translator.translate_batch(
        tokens_batch,
        beam_size=4,
        max_decoding_length=256,
        replace_unknowns=True,
    )

    translated_segs: list[str] = []
    for res, orig in zip(results, batch_texts):
        if res.hypotheses and res.hypotheses[0]:
            decoded = decode_pieces(res.hypotheses[0])
            cleaned = clean_zh_output(decoded) if pair == "en-zh" else clean_en_output(decoded)
            translated_segs.append(cleaned if cleaned else orig)
        else:
            translated_segs.append(orig)

    out_lines: list[str] = []
    joiner = " "
    for is_verbatim, payload in line_slots:
        if is_verbatim:
            out_lines.append(str(payload))
        else:
            assert isinstance(payload, list)
            out_lines.append(joiner.join(translated_segs[i] for i in payload))
    return "\n".join(out_lines)


def main(argv: list[str] | None = None) -> int:
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            try:
                stream.reconfigure(encoding="utf-8", errors="replace")
            except Exception:
                pass
    parser = argparse.ArgumentParser(description="Scrshot CTranslate2 EN<->ZH offline translator")
    parser.add_argument("--from", dest="src", default="auto")
    parser.add_argument("--to", dest="tgt", default="zh")
    parser.add_argument("--input", dest="input_path", default="")
    parser.add_argument("--output", dest="output_path", default="")
    parser.add_argument("--models", dest="models_dir", default="")
    parser.add_argument("--version", action="store_true")
    args = parser.parse_args(argv)

    if args.version:
        print(f"scrshot-translator-ct2 {VERSION}")
        return 0

    if not args.input_path:
        sys.stderr.write("缺少 --input 参数\n")
        return 1

    pair = resolve_direction(args.src, args.tgt)
    if pair is None:
        sys.stderr.write(_UNSUPPORTED_MSG + "\n")
        return 2

    in_path = Path(args.input_path)
    if not in_path.is_file():
        sys.stderr.write(f"无法读取输入文件: {in_path}\n")
        return 1

    models_root = Path(args.models_dir) if args.models_dir else (app_dir() / "models")
    text = in_path.read_text(encoding="utf-8", errors="replace").lstrip("\ufeff")

    try:
        translated = translate_text(models_root, pair, text)
    except Exception as exc:
        sys.stderr.write(f"离线翻译失败: {exc}\n")
        return 1

    if args.output_path:
        out_path = Path(args.output_path)
        out_path.parent.mkdir(parents=True, exist_ok=True)
        out_path.write_text(translated, encoding="utf-8")
    else:
        sys.stdout.buffer.write(translated.encode("utf-8"))
        sys.stdout.buffer.flush()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
