"""Build Scrshot offline translation plugin ZIP bundled with a compact Qwen3-0.6B LLM (llama.cpp CPU).

Layout inside the ZIP:
    config.json
    llama/llama-completion.exe + required DLLs   (~40 MB, llama.cpp b13850 CPU build)
    models/qwen3-0.6b-q4_k_m.gguf                 (~378 MiB, Qwen3-0.6B Q4_K_M)

The GGUF is stored without recompression; the resulting plugin ZIP is ~400 MB.
"""

from __future__ import annotations

import hashlib
import os
import shutil
import sys
import threading
import urllib.request
import zipfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

LLAMA_TAG = "b13850"
LLAMA_ZIP_URL = (
    f"https://github.com/ggml-org/llama.cpp/releases/download/{LLAMA_TAG}/llama-{LLAMA_TAG}-bin-win-cpu-x64.zip"
)
LLAMA_ZIP_SIZE = 27_840_480
LLAMA_ZIP_SHA256 = "7e726229af21718fe16856011a298da695005ad8fabb89fcbf8413726a1b0f85"

QWEN_REPO = "unsloth/Qwen3-0.6B-GGUF"
QWEN_REVISION = "50968a4468ef4233ed78cd7c3de230dd1d61a56b"
QWEN_URL = (
    f"https://huggingface.co/{QWEN_REPO}/resolve/{QWEN_REVISION}/Qwen3-0.6B-Q4_K_M.gguf"
)
QWEN_FILENAME = "qwen3-0.6b-q4_k_m.gguf"
QWEN_SIZE = 396_705_472
QWEN_BLOB_SHA256 = "ac2d97712095a558e31573f62f466a3f9d93990898b0ec79d7c974c1780d524a"

RUNTIME_FILES = [
    "llama-completion.exe",
    "llama-completion-impl.dll",
    "llama-server.exe",
    "llama-server-impl.dll",
    "llama-common.dll",
    "llama.dll",
    "ggml.dll",
    "ggml-base.dll",
    "libomp.dll",
    "mtmd.dll",
    "LICENSE-LLVM-OpenMP",
]


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def verify_integrity(path: Path, expected_size: int, expected_sha256: str) -> None:
    if expected_size and path.stat().st_size != expected_size:
        path.unlink(missing_ok=True)
        raise RuntimeError(f"{path.name} 大小不符: 期望 {expected_size}，实际文件已删除")
    actual = sha256_file(path)
    if actual.lower() != expected_sha256.lower():
        path.unlink(missing_ok=True)
        raise RuntimeError(f"{path.name} SHA-256 校验失败（期望 {expected_sha256}，实际 {actual}），已删除损坏文件")


def download_file(url: str, dst: Path, expected_size: int = 0, expected_sha256: str = "") -> None:
    if dst.is_file() and (expected_size == 0 or dst.stat().st_size == expected_size):
        try:
            if expected_sha256:
                verify_integrity(dst, expected_size, expected_sha256)
            print(f"  [CACHE] 复用已校验文件: {dst}")
            return
        except RuntimeError as exc:
            print(f"  [WARN] 缓存文件校验未过，重新下载: {exc}")
    dst.parent.mkdir(parents=True, exist_ok=True)
    tmp = dst.with_suffix(dst.suffix + ".part")
    print(f"  [DL] {url}")
    req = urllib.request.Request(url, headers={"User-Agent": "Scrshot-Plugin-Builder/4.0"})
    with urllib.request.urlopen(req, timeout=120) as resp, tmp.open("wb") as out:
        shutil.copyfileobj(resp, out, 1024 * 1024)
    tmp.replace(dst)
    if expected_sha256:
        verify_integrity(dst, expected_size, expected_sha256)
    print(f"  [OK] {dst.name} ({dst.stat().st_size / 1048576:.2f} MB)")


def download_range_parallel(url: str, dst: Path, total: int, sha256: str, workers: int = 8) -> None:
    """Parallel HTTP range download (for large GGUF from slow single-connection hosts)."""
    if dst.is_file() and dst.stat().st_size == total:
        if sha256_file(dst) == sha256.lower():
            print(f"  [CACHE] 复用已校验 GGUF: {dst}")
            return
        print("  [WARN] 缓存 GGUF 哈希不符，删除后重新下载")
        dst.unlink(missing_ok=True)
    dst.parent.mkdir(parents=True, exist_ok=True)
    chunk = (total + workers - 1) // workers
    ranges = []
    for i in range(workers):
        start = i * chunk
        end = min(total - 1, start + chunk - 1)
        if start > end:
            break
        ranges.append((i, start, end, end - start + 1))
    done = [0] * len(ranges)
    lock = threading.Lock()
    parts: list[Path] = []

    def fetch(item):
        idx, start, end, size = item
        part = dst.with_name(f"{dst.name}.part{idx}")
        parts.append(part)
        for attempt in range(4):
            try:
                have = part.stat().st_size if part.exists() else 0
                if have == size:
                    done[idx] = size
                    return
                req = urllib.request.Request(
                    url,
                    headers={
                        "User-Agent": "Scrshot-Plugin-Builder/4.0",
                        "Range": f"bytes={start + have}-{end}",
                    },
                )
                with urllib.request.urlopen(req, timeout=120) as resp, part.open("ab" if have else "wb") as out:
                    while True:
                        buf = resp.read(512 * 1024)
                        if not buf:
                            break
                        out.write(buf)
                        with lock:
                            done[idx] += len(buf)
                if part.stat().st_size == size:
                    return
            except Exception as exc:
                print(f"    [WARN] chunk {idx} attempt {attempt + 1} failed: {exc}")
        raise RuntimeError(f"下载分片 {idx} 失败")

    print(f"  [DL] {QWEN_FILENAME} ({total / 1048576:.1f} MB, {workers} 并发分段) ...")
    with ThreadPoolExecutor(max_workers=workers) as pool:
        list(pool.map(fetch, ranges))
    with dst.open("wb") as out:
        for part in sorted(parts, key=lambda p: int(p.name.rsplit("part", 1)[1])):
            with part.open("rb") as f:
                shutil.copyfileobj(f, out, 8 * 1024 * 1024)
    for part in parts:
        part.unlink(missing_ok=True)
    if dst.stat().st_size != total:
        raise RuntimeError(f"GGUF 合并后大小不符: {dst.stat().st_size} != {total}")
    verify_integrity(dst, total, sha256)
    print(f"  [OK] {dst.name} 已通过 SHA-256 校验 ({dst.stat().st_size / 1048576:.2f} MB)")


def resolve_llama_dir(work_root: Path) -> Path:
    override = os.environ.get("SCRRSHOT_LLAMA_DIR", "").strip()
    if override and Path(override).is_dir():
        return Path(override)
    cache_dir = work_root / "cache"
    zip_path = cache_dir / f"llama-{LLAMA_TAG}-bin-win-cpu-x64.zip"
    extract_dir = cache_dir / f"llama-{LLAMA_TAG}"
    marker = extract_dir / "llama-completion.exe"
    if not marker.is_file():
        download_file(LLAMA_ZIP_URL, zip_path, LLAMA_ZIP_SIZE, LLAMA_ZIP_SHA256)
        if extract_dir.exists():
            shutil.rmtree(extract_dir)
        extract_dir.mkdir(parents=True, exist_ok=True)
        with zipfile.ZipFile(zip_path) as zf:
            zf.extractall(extract_dir)
    return extract_dir


def resolve_qwen_gguf(work_root: Path) -> Path:
    override = (
        os.environ.get("SCRRSHOT_MODEL_GGUF", "").strip()
        or os.environ.get("SCRRSHOT_QWEN_GGUF", "").strip()
    )
    candidates = [Path(override)] if override else []
    candidates.append(work_root / "cache" / QWEN_FILENAME)
    for cand in candidates:
        if cand.is_file():
            verify_integrity(cand, QWEN_SIZE, QWEN_BLOB_SHA256)
            print(f"  [CACHE] 复用已校验 GGUF: {cand}")
            return cand
    target = work_root / "cache" / QWEN_FILENAME
    download_range_parallel(QWEN_URL, target, QWEN_SIZE, QWEN_BLOB_SHA256)
    return target


def main() -> int:
    root_dir = Path(__file__).resolve().parent.parent
    plugin_src = root_dir / "plugins" / "translation"
    config_json = plugin_src / "config.json"
    dist_dir = root_dir / "dist"
    dist_dir.mkdir(parents=True, exist_ok=True)

    work_root = Path(
        os.environ.get("SCRRSHOT_TRANS_BUILD_ROOT")
        or (Path(os.environ.get("TEMP", str(root_dir))) / "scrshot_trans_build")
    )
    work_root.mkdir(parents=True, exist_ok=True)

    print(">>> [1/3] 准备 llama.cpp CPU 运行时 ...")
    llama_dir = resolve_llama_dir(work_root)

    print(">>> [2/3] 准备 Qwen3-0.6B Q4_K_M GGUF 轻量大模型 ...")
    qwen_path = resolve_qwen_gguf(work_root)

    print(">>> [3/3] 组装插件目录并压制 ZIP ...")
    stage_dir = work_root / "stage"
    if stage_dir.exists():
        shutil.rmtree(stage_dir)
    llama_dst = stage_dir / "llama"
    llama_dst.mkdir(parents=True, exist_ok=True)
    for name in RUNTIME_FILES + sorted(p.name for p in llama_dir.glob("ggml-cpu-*.dll")):
        src = llama_dir / name
        if not src.is_file():
            raise RuntimeError(f"llama.cpp 运行时缺少文件: {src}")
        shutil.copy2(src, llama_dst / name)
    models_dst = stage_dir / "models"
    models_dst.mkdir(parents=True, exist_ok=True)
    shutil.copy2(qwen_path, models_dst / QWEN_FILENAME)
    shutil.copy2(config_json, stage_dir / "config.json")

    zip_path = dist_dir / "scrshot-plugin-translation-en-zh.zip"
    if zip_path.exists():
        zip_path.unlink()

    files = sorted(p for p in stage_dir.rglob("*") if p.is_file())
    entry_count = len(files)
    total_raw = sum(p.stat().st_size for p in files)
    if entry_count >= 4096:
        raise RuntimeError(f"插件包条目数超出上限 ({entry_count} >= 4096)")
    if total_raw >= 2 * 1024 * 1024 * 1024:
        raise RuntimeError(f"插件包解压总大小超出 2 GiB ({total_raw})")

    with zipfile.ZipFile(zip_path, "w", zipfile.ZIP_DEFLATED, compresslevel=6) as zf:
        for fp in files:
            arcname = fp.relative_to(stage_dir).as_posix()
            if fp.suffix.lower() in (".gguf", ".bin"):
                zf.write(fp, arcname, compress_type=zipfile.ZIP_STORED)
            else:
                zf.write(fp, arcname)

    zip_bytes = zip_path.stat().st_size
    zip_sha = sha256_file(zip_path)
    print("==================================================")
    print(f"  插件包: {zip_path}")
    print(f"  压缩大小: {zip_bytes / 1048576:.2f} MiB ({zip_bytes} bytes)")
    print(f"  解压大小: {total_raw / 1048576:.2f} MiB | 文件数: {entry_count}")
    print(f"  SHA-256: {zip_sha}")
    print("==================================================")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
