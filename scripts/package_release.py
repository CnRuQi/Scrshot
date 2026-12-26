import argparse
import hashlib
import json
import re
import sys
import zipfile
from pathlib import Path


GITHUB_REPO = "CnRuQi/Scrshot"


def parse_version(cargo_toml: Path) -> str:
    content = cargo_toml.read_text(encoding="utf-8")
    in_package = False
    for raw_line in content.splitlines():
        line = raw_line.strip()
        if line.startswith("[") and line.endswith("]"):
            in_package = line == "[package]"
            continue
        if in_package:
            match = re.match(r'^version\s*=\s*"([^"]+)"', line)
            if match:
                return match.group(1)
    raise RuntimeError(f"无法从 {cargo_toml} 解析版本号")


def calc_sha256(file_path: Path) -> str:
    h = hashlib.sha256()
    with file_path.open("rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def main() -> int:
    parser = argparse.ArgumentParser(description="生成 Scrshot 便携 ZIP、SHA256SUMS.txt 与 version.json")
    parser.add_argument("--notes", default="", help="写入 version.json 的更新说明文本")
    parser.add_argument("--notes-file", default="", help="从 UTF-8 文件读取更新说明文本")
    args = parser.parse_args()

    root_dir = Path(__file__).resolve().parent.parent
    version = parse_version(root_dir / "Cargo.toml")
    tag_name = f"v{version}"
    dist_dir = root_dir / "dist"
    dist_scrshot = dist_dir / "scrshot"
    exe_path = dist_scrshot / "scrshot.exe"

    if not exe_path.is_file():
        print(f"[ERROR] 未找到 {exe_path}，请先运行 scripts/package_installer.py", file=sys.stderr)
        return 1

    zip_name = f"scrshot-{tag_name}-windows-x64.zip"
    zip_path = dist_dir / zip_name
    if zip_path.exists():
        zip_path.unlink()

    print(f">>> 正在压制便携包: {zip_path} ...")
    with zipfile.ZipFile(zip_path, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as zipf:
        for file_path in sorted(dist_scrshot.rglob("*")):
            if not file_path.is_file():
                continue
            arcname = file_path.relative_to(dist_scrshot).as_posix()
            zipf.write(file_path, arcname)

    zip_bytes = zip_path.stat().st_size
    zip_sha256 = calc_sha256(zip_path)

    setup_name = f"Scrshot-Setup-{tag_name}-windows-x64.exe"
    setup_path = dist_dir / setup_name
    sums_lines: list[str] = []
    if setup_path.is_file():
        sums_lines.append(f"{calc_sha256(setup_path)}  {setup_name}")
    sums_lines.append(f"{zip_sha256}  {zip_name}")

    sums_path = dist_dir / "SHA256SUMS.txt"
    sums_path.write_text("\n".join(sums_lines) + "\n", encoding="utf-8")

    notes = args.notes
    if args.notes_file:
        notes = Path(args.notes_file).read_text(encoding="utf-8").strip()
    if not notes:
        notes = f"Scrshot {tag_name} 更新：详见 GitHub Releases 发布说明。"

    version_data = {
        "version": version,
        "tagName": tag_name,
        "zipName": zip_name,
        "zipUrl": f"https://github.com/{GITHUB_REPO}/releases/download/{tag_name}/{zip_name}",
        "sha256": zip_sha256,
        "sizeBytes": zip_bytes,
        "notes": notes,
        "minAllowed": "2.0.0",
    }
    version_json_path = dist_dir / "version.json"
    version_json_path.write_text(
        json.dumps(version_data, indent=2, ensure_ascii=False) + "\n",
        encoding="utf-8",
    )

    print("==================================================")
    print(f"  便携包: {zip_path} ({zip_bytes / (1024 * 1024):.2f} MB)")
    print(f"  SHA-256: {zip_sha256}")
    print(f"  校验清单: {sums_path}")
    print(f"  升级元数据: {version_json_path}")
    print("==================================================")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
