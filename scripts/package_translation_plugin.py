"""Build standalone CTranslate2 int8 EN<->ZH offline translation plugin ZIP for Scrshot."""

from __future__ import annotations

import hashlib
import os
import shutil
import subprocess
import sys
import urllib.request
import zipfile
from pathlib import Path

ARGOS_MODELS = {
    "en-zh": "https://argos-net.com/v1/translate-en_zh-1_9.argosmodel",
    "zh-en": "https://argos-net.com/v1/translate-zh_en-1_9.argosmodel",
}

KEEP_SUFFIXES = {".bin", ".json", ".txt", ".spm", ".model", ".vocab"}


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def download_file(url: str, dst: Path) -> None:
    if dst.is_file() and dst.stat().st_size > 10 * 1024 * 1024:
        print(f"  [CACHE] 复用已下载模型: {dst} ({dst.stat().st_size / 1048576:.2f} MB)")
        return
    dst.parent.mkdir(parents=True, exist_ok=True)
    tmp = dst.with_suffix(dst.suffix + ".part")
    print(f"  [DL] 下载 {url} ...")
    req = urllib.request.Request(url, headers={"User-Agent": "Scrshot-Plugin-Builder/2.0"})
    with urllib.request.urlopen(req, timeout=60) as resp, tmp.open("wb") as out:
        total = int(resp.headers.get("Content-Length", 0))
        got = 0
        last_pct = -10
        while True:
            buf = resp.read(256 * 1024)
            if not buf:
                break
            out.write(buf)
            got += len(buf)
            if total > 0:
                pct = int(got * 100 / total)
                if pct >= last_pct + 20:
                    last_pct = pct
                    print(f"    ... {pct}% ({got / 1048576:.1f} / {total / 1048576:.1f} MB)")
    tmp.replace(dst)
    print(f"  [OK] 完成: {dst} ({dst.stat().st_size / 1048576:.2f} MB)")


def extract_argos_model(archive_path: Path, out_dir: Path) -> None:
    if out_dir.exists():
        shutil.rmtree(out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)

    with zipfile.ZipFile(archive_path, "r") as zf:
        names = [n for n in zf.namelist() if not n.endswith("/")]
        top_dirs = {n.split("/", 1)[0] for n in names if "/" in n}
        strip_prefix = f"{next(iter(top_dirs))}/" if len(top_dirs) == 1 else ""

        print(f"  [EXTRACT] {archive_path.name} ({len(names)} files, strip={strip_prefix!r})")
        for info in zf.infolist():
            if info.is_dir():
                continue
            rel = info.filename
            if strip_prefix and rel.startswith(strip_prefix):
                rel = rel[len(strip_prefix):]
            rel_path = Path(rel)
            if ".." in rel_path.parts or rel_path.is_absolute():
                raise RuntimeError(f"非法模型包路径: {info.filename}")
            if rel_path.parts and rel_path.parts[0].lower() == "stanza":
                continue
            if rel_path.suffix.lower() not in KEEP_SUFFIXES:
                continue
            target = out_dir / rel_path
            target.parent.mkdir(parents=True, exist_ok=True)
            with zf.open(info, "r") as src, target.open("wb") as dst:
                shutil.copyfileobj(src, dst)

    kept = sorted(p.relative_to(out_dir).as_posix() for p in out_dir.rglob("*") if p.is_file())
    print(f"  [OK] 保留运行文件 ({len(kept)}): {kept}")


def ensure_build_venv(work_root: Path) -> Path:
    uv = shutil.which("uv")
    if not uv:
        raise RuntimeError("未找到 uv，请先安装 uv")
    venv_dir = work_root / "venv"
    py_exe = venv_dir / "Scripts" / "python.exe"
    if not py_exe.is_file():
        print(f">>> [1/4] 创建隔离 Python 3.12 构建环境: {venv_dir}")
        subprocess.run([uv, "venv", "--python", "3.12", str(venv_dir)], check=True)
    else:
        print(f">>> [1/4] 复用隔离构建环境: {venv_dir}")

    print(">>> [2/4] 安装 ctranslate2==4.9.5, sentencepiece==0.2.3, pyinstaller ...")
    subprocess.run(
        [
            uv,
            "pip",
            "install",
            "--python",
            str(py_exe),
            "ctranslate2==4.9.5",
            "sentencepiece==0.2.3",
            "pyinstaller",
        ],
        check=True,
    )
    return py_exe


def main() -> int:
    root_dir = Path(__file__).resolve().parent.parent
    plugin_src = root_dir / "plugins" / "translation"
    runner_py = plugin_src / "translator_runner.py"
    config_json = plugin_src / "config.json"
    dist_dir = root_dir / "dist"
    dist_dir.mkdir(parents=True, exist_ok=True)

    work_root = Path(os.environ.get("TEMP", str(root_dir))) / "scrshot_trans_build"
    cache_dir = work_root / "cache"
    models_stage = work_root / "models"
    pyi_dist = work_root / "pyi_dist"
    pyi_work = work_root / "pyi_work"
    stage_dir = work_root / "stage"

    py_exe = ensure_build_venv(work_root)

    print(">>> [3/4] 下载并解包 Argos 1.9 CTranslate2 int8 模型 ...")
    for pair, url in ARGOS_MODELS.items():
        fname = url.rsplit("/", 1)[-1]
        dst = cache_dir / fname
        download_file(url, dst)
        extract_argos_model(dst, models_stage / pair)

    print(">>> [4/4] PyInstaller 打包 translator-engine.exe 并压制插件 ZIP ...")
    for d in (pyi_dist, pyi_work, stage_dir):
        if d.exists():
            shutil.rmtree(d)

    pyi_cmd = [
        str(py_exe),
        "-m",
        "PyInstaller",
        "--onedir",
        "--console",
        "--noconfirm",
        "--clean",
        "--name",
        "translator-engine",
        "--distpath",
        str(pyi_dist),
        "--workpath",
        str(pyi_work),
        "--specpath",
        str(work_root),
        "--collect-submodules",
        "ctranslate2",
        "--collect-binaries",
        "ctranslate2",
        "--collect-submodules",
        "sentencepiece",
        "--collect-binaries",
        "sentencepiece",
        "--exclude-module",
        "tkinter",
        "--exclude-module",
        "unittest",
        "--exclude-module",
        "test",
        "--exclude-module",
        "pydoc",
        "--exclude-module",
        "doctest",
        "--exclude-module",
        "sqlite3",
        "--exclude-module",
        "xmlrpc",
        str(runner_py),
    ]
    subprocess.run(pyi_cmd, check=True)

    built_dir = pyi_dist / "translator-engine"
    if not (built_dir / "translator-engine.exe").is_file():
        raise RuntimeError(f"未生成 {built_dir / 'translator-engine.exe'}")

    shutil.copytree(built_dir, stage_dir, dirs_exist_ok=True)
    shutil.copytree(models_stage, stage_dir / "models", dirs_exist_ok=True)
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
            zf.write(fp, arcname)

    zip_bytes = zip_path.stat().st_size
    zip_sha = sha256_file(zip_path)
    print("==================================================")
    print(f"  插件包: {zip_path}")
    print(f"  压缩大小: {zip_bytes / 1048576:.2f} MB ({zip_bytes} bytes)")
    print(f"  解压大小: {total_raw / 1048576:.2f} MB | 文件数: {entry_count}")
    print(f"  SHA-256: {zip_sha}")
    print("==================================================")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
