import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path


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
    raise RuntimeError(f"无法从 {cargo_toml} 的 [package] 段解析版本号")


def find_iscc() -> Path | None:
    env_iscc = os.environ.get("ISCC_PATH")
    if env_iscc and Path(env_iscc).is_file():
        return Path(env_iscc)
    which_iscc = shutil.which("iscc")
    if which_iscc:
        return Path(which_iscc)
    candidates = [
        Path(os.environ.get("LOCALAPPDATA", "")) / "Programs" / "Inno Setup 6" / "ISCC.exe",
        Path(r"C:\Program Files (x86)\Inno Setup 6\ISCC.exe"),
        Path(r"C:\Program Files\Inno Setup 6\ISCC.exe"),
    ]
    for cand in candidates:
        if str(cand) and cand.is_file():
            return cand
    return None


def find_cargo() -> Path | None:
    which_cargo = shutil.which("cargo")
    if which_cargo:
        return Path(which_cargo)
    candidates = [
        Path(os.environ.get("CARGO_HOME", "")) / "bin" / "cargo.exe",
        Path.home() / ".cargo" / "bin" / "cargo.exe",
    ]
    for cand in candidates:
        if str(cand) and cand.is_file():
            return cand
    return None


def resolve_release_exe(cargo_exe: Path | None, root_dir: Path) -> Path:
    """按 Cargo 实际生效的 target 目录定位 release 主程序。

    .cargo/config.toml 或 CARGO_TARGET_DIR 重定向 target-dir 时，写死仓库内
    target/release/scrshot.exe 会误打包残留的旧二进制。
    """
    fallback = root_dir / "target" / "release" / "scrshot.exe"
    if cargo_exe is None:
        return fallback
    try:
        proc = subprocess.run(
            [str(cargo_exe), "metadata", "--format-version", "1", "--no-deps", "--locked"],
            cwd=str(root_dir),
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=60,
            check=True,
        )
        target_dir = Path(json.loads(proc.stdout)["target_directory"])
        return target_dir / "release" / "scrshot.exe"
    except Exception as exc:
        print(f"  [提示] 无法通过 cargo metadata 解析 target 目录，回退默认路径: {exc}")
        return fallback


def calc_sha256(file_path: Path) -> str:
    h = hashlib.sha256()
    with file_path.open("rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def ensure_utf8_bom(file_path: Path) -> None:
    data = file_path.read_bytes()
    if not data.startswith(b"\xef\xbb\xbf"):
        file_path.write_bytes(b"\xef\xbb\xbf" + data)
        print(f"  [编码] 已补齐 UTF-8 BOM: {file_path}")


def main() -> int:
    parser = argparse.ArgumentParser(description="Scrshot v2 (Rust) Windows Inno Setup 安装包自动化打包脚本")
    parser.add_argument("--skip-build", action="store_true", help="跳过 cargo build --release，直接复用 Cargo target 目录中的 release/scrshot.exe")
    parser.add_argument("--include-models", action="store_true", help="一并打包 plugins 目录中的 *.onnx / models 离线模型")
    args = parser.parse_args()

    root_dir = Path(__file__).resolve().parent.parent
    cargo_toml = root_dir / "Cargo.toml"
    dist_dir = root_dir / "dist"
    dist_scrshot = dist_dir / "scrshot"
    installer_dir = root_dir / "installer"
    iss_path = installer_dir / "scrshot.iss"
    isl_path = installer_dir / "ChineseSimplified.isl"

    version = parse_version(cargo_toml)
    output_base = f"Scrshot-Setup-v{version}-windows-x64"
    installer_exe = dist_dir / f"{output_base}.exe"

    print("==================================================")
    print(f"  Scrshot v{version} (Rust) - Windows Installer Packaging Script")
    print("==================================================")

    cargo_exe = find_cargo()
    iscc_exe = find_iscc()
    release_exe = resolve_release_exe(cargo_exe, root_dir)

    print(f"[探测] 版本号: {version}")
    print(f"[探测] Cargo: {cargo_exe or '未找到'}")
    print(f"[探测] ISCC: {iscc_exe or '未找到'}")
    print(f"[探测] Release 主程序路径: {release_exe}")

    missing: list[str] = []
    if not iscc_exe:
        missing.append("Inno Setup 6 编译器 (ISCC.exe)")
    if not args.skip_build and not cargo_exe:
        missing.append("Rust Cargo (cargo.exe)")
    if missing:
        print(f"\n[ERROR] 缺少以下构建/打包工具: {', '.join(missing)}", file=sys.stderr)
        return 1

    if not iss_path.is_file():
        print(f"\n[ERROR] 找不到 Inno Setup 脚本: {iss_path}", file=sys.stderr)
        return 1

    ensure_utf8_bom(iss_path)
    if isl_path.is_file():
        ensure_utf8_bom(isl_path)

    # 1. 编译 Release 主程序
    if args.skip_build:
        print(f"\n>>> [1/4] 跳过编译，复用现有 {release_exe} ...")
    else:
        print("\n>>> [1/4] 正在执行 cargo build --release ...")
        assert cargo_exe is not None
        subprocess.run([str(cargo_exe), "build", "--release"], cwd=str(root_dir), check=True)

    if not release_exe.is_file():
        print(f"\n[ERROR] 未找到 Release 主程序: {release_exe}", file=sys.stderr)
        return 1

    # 2. 准备部署目录 dist/scrshot（纯静态单文件：所有图标资源已内嵌，仅保留空 plugins/ 目录）
    print("\n>>> [2/4] 正在准备部署目录 dist/scrshot ...")
    if dist_scrshot.exists():
        shutil.rmtree(dist_scrshot)
    dist_scrshot.mkdir(parents=True, exist_ok=True)

    dst_exe = dist_scrshot / "scrshot.exe"
    shutil.copy2(release_exe, dst_exe)
    exe_mb = dst_exe.stat().st_size / (1024 * 1024)
    print(f"  [OK] 已复制主程序: {dst_exe} ({exe_mb:.2f} MB)")

    plugins_src = root_dir / "plugins"
    plugins_dst = dist_scrshot / "plugins"
    plugins_dst.mkdir(parents=True, exist_ok=True)
    if args.include_models and plugins_src.is_dir():
        ignore_fn = shutil.ignore_patterns(
            "*.cpp", "*.c", "*.h", "*.hpp", "*.py", "*.md", "__pycache__", "*.pyc", "CMakeLists.txt"
        )
        shutil.copytree(plugins_src, plugins_dst, dirs_exist_ok=True, ignore=ignore_fn)
        print("  [OK] 已复制 plugins/ 运行时与离线模型（已排除源码与文档）")
    else:
        print("  [OK] 已创建空 plugins/ 目录（主程序资源已内嵌，不打包源码/资源散文件）")

    # 3. 清理任何运行期残留目录/文件
    print("\n>>> [3/4] 正在清理运行期残留...")
    for unwanted_name in ("config", "logs"):
        unwanted_dir = dist_scrshot / unwanted_name
        if unwanted_dir.exists():
            shutil.rmtree(unwanted_dir)
            print(f"  [清理] 移除运行期目录: {unwanted_name}/")

    # 4. 调用 Inno Setup 生成安装包
    print("\n>>> [4/4] 正在调用 Inno Setup 编译安装包...")
    assert iscc_exe is not None
    dist_dir.mkdir(parents=True, exist_ok=True)
    if installer_exe.exists():
        installer_exe.unlink()

    iscc_cmd = [
        str(iscc_exe),
        f"/DMyAppVersion={version}",
        f"/DSourceDir={dist_scrshot}",
        f"/DOutputDir={dist_dir}",
        f"/DOutputBaseFilename={output_base}",
        str(iss_path),
    ]
    subprocess.run(iscc_cmd, check=True)

    if not installer_exe.is_file():
        print(f"\n[ERROR] 未生成预期安装包: {installer_exe}", file=sys.stderr)
        return 1

    size_bytes = installer_exe.stat().st_size
    size_mb = size_bytes / (1024 * 1024)
    sha256 = calc_sha256(installer_exe)

    print("\n==================================================")
    print(f"  安装包打包完成: {installer_exe}")
    print(f"  文件大小: {size_mb:.2f} MB ({size_bytes} bytes)")
    print(f"  SHA-256: {sha256}")
    print("==================================================")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
