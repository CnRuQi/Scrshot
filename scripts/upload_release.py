import argparse
import re
import shutil
import subprocess
import sys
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


def main() -> int:
    parser = argparse.ArgumentParser(description="通过 gh CLI 创建或上传 Scrshot GitHub Release")
    parser.add_argument("--tag", default="", help="指定发布 tag（默认 v + Cargo.toml 版本号）")
    parser.add_argument("--title", default="", help="Release 标题")
    parser.add_argument("--notes-file", default="", help="Release 正文 Markdown 文件路径")
    parser.add_argument("--repo", default=GITHUB_REPO, help="GitHub 仓库（owner/repo）")
    args = parser.parse_args()

    if not shutil.which("gh"):
        print("[ERROR] 未找到 gh CLI，请先安装并登录 GitHub CLI", file=sys.stderr)
        return 1

    root_dir = Path(__file__).resolve().parent.parent
    version = parse_version(root_dir / "Cargo.toml")
    tag = args.tag or f"v{version}"
    dist_dir = root_dir / "dist"

    assets = [
        dist_dir / f"Scrshot-Setup-{tag}-windows-x64.exe",
        dist_dir / f"scrshot-{tag}-windows-x64.zip",
        dist_dir / "SHA256SUMS.txt",
        dist_dir / "version.json",
    ]
    missing = [str(p) for p in assets if not p.is_file()]
    if missing:
        print(f"[ERROR] 缺少待上传资产: {', '.join(missing)}", file=sys.stderr)
        return 1

    exists = (
        subprocess.run(
            ["gh", "release", "view", tag, "--repo", args.repo],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        ).returncode
        == 0
    )

    if exists:
        print(f"[INFO] Release {tag} 已存在，覆盖上传资产...")
        cmd = ["gh", "release", "upload", tag, "--repo", args.repo, "--clobber", *[str(p) for p in assets]]
    else:
        title = args.title or f"Scrshot {tag}"
        cmd = ["gh", "release", "create", tag, "--repo", args.repo, "--title", title]
        if args.notes_file:
            cmd.extend(["--notes-file", args.notes_file])
        else:
            cmd.extend(["--notes", f"Scrshot {tag} 发布说明。"])
        cmd.extend(str(p) for p in assets)

    subprocess.run(cmd, check=True)
    print(f"[OK] Release {tag} 上传完成: https://github.com/{args.repo}/releases/tag/{tag}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
