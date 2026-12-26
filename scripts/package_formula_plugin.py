from pathlib import Path
import sys
import zipfile


def package_formula_plugin() -> int:
    root_dir = Path(__file__).resolve().parent.parent
    plugin_src = root_dir / "plugins" / "latex_ocr"
    exe_path = plugin_src / "rapid_latex_ocr.exe"
    if not exe_path.is_file():
        print(f"[ERROR] 缺少公式离线插件可执行文件: {exe_path}", file=sys.stderr)
        return 1

    dist_dir = root_dir / "dist"
    dist_dir.mkdir(parents=True, exist_ok=True)
    zip_path = dist_dir / "scrshot-plugin-latex-ocr.zip"
    if zip_path.exists():
        zip_path.unlink()

    excluded_exts = {".cpp", ".c", ".h", ".hpp", ".py", ".pyc", ".md"}
    excluded_dirs = {"__pycache__"}

    print(f">>> 正在打包离线公式识别插件包: {zip_path} ...")
    with zipfile.ZipFile(zip_path, "w", zipfile.ZIP_DEFLATED) as zipf:
        for file_path in sorted(plugin_src.rglob("*")):
            if not file_path.is_file():
                continue
            rel = file_path.relative_to(plugin_src)
            if any(part in excluded_dirs for part in rel.parts):
                continue
            if file_path.suffix.lower() in excluded_exts or file_path.name == "main.cpp":
                continue
            arcname = (Path("latex_ocr") / rel).as_posix()
            zipf.write(file_path, arcname)

    size_mb = zip_path.stat().st_size / (1024 * 1024)
    print(f"[OK] 离线公式识别插件包打包完成: {zip_path} ({size_mb:.2f} MB)")
    return 0


if __name__ == "__main__":
    raise SystemExit(package_formula_plugin())
