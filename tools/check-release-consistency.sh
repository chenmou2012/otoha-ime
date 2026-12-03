#!/usr/bin/env bash
# Otoha 跨平台发版一致性只读自检脚本。
#
# 许可证：GPL-3.0-or-later
# 用途：在打 Tag 或重打 Windows / Linux 软件包前，核验全仓版本号一致、无残留占位符、
#       Windows 安装脚本模型 SHA-256 合法、公钥文件完整、wrangler.toml 未误暂存，
#       并可选校验 otoha-runtime 零网络依赖约束。
# 用法：
#   ./tools/check-release-consistency.sh
#   ./tools/check-release-consistency.sh --expected-version 0.4.1
#   ./tools/check-release-consistency.sh --check-zero-net

set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "${script_dir}/.." && pwd)"

expected_version=""
check_zero_net=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --expected-version)
      expected_version="${2:-}"
      shift 2
      ;;
    --check-zero-net)
      check_zero_net=1
      shift
      ;;
    -h|--help)
      sed -n '2,12p' "$0"
      exit 0
      ;;
    *)
      echo "未知参数：$1" >&2
      exit 2
      ;;
  esac
done

python3 - "$repo_root" "$expected_version" <<'PY'
import json
import pathlib
import re
import subprocess
import sys

root = pathlib.Path(sys.argv[1])
expected_arg = sys.argv[2].strip()

errors: list[str] = []
warnings: list[str] = []


def read_text(rel: str) -> str:
    p = root / rel
    if not p.is_file():
        errors.append(f"缺少关键文件：{rel}")
        return ""
    return p.read_text(encoding="utf-8")


def extract_regex(rel: str, pattern: str, label: str) -> str:
    text = read_text(rel)
    if not text:
        return ""
    m = re.search(pattern, text, re.MULTILINE)
    if not m:
        errors.append(f"{rel} 未匹配到 {label}")
        return ""
    return m.group(1).strip()


# 1. 收集全仓软件版本号声明
versions: dict[str, str] = {
    "crates/otoha-protocol/Cargo.toml": extract_regex(
        "crates/otoha-protocol/Cargo.toml", r'^version\s*=\s*"([^"]+)"', "package.version"
    ),
    "crates/otoha-runtime/Cargo.toml": extract_regex(
        "crates/otoha-runtime/Cargo.toml", r'^version\s*=\s*"([^"]+)"', "package.version"
    ),
    "crates/otoha-ctl/Cargo.toml": extract_regex(
        "crates/otoha-ctl/Cargo.toml", r'^version\s*=\s*"([^"]+)"', "package.version"
    ),
    "apps/studio/src-tauri/Cargo.toml": extract_regex(
        "apps/studio/src-tauri/Cargo.toml", r'^version\s*=\s*"([^"]+)"', "package.version"
    ),
    "frontends/fcitx5/CMakeLists.txt": extract_regex(
        "frontends/fcitx5/CMakeLists.txt", r"project\(fcitx5-otoha\s+VERSION\s+([^\s\)]+)", "CMake VERSION"
    ),
    "frontends/fcitx5/otoha-addon.conf": extract_regex(
        "frontends/fcitx5/otoha-addon.conf", r"^Version=([^\s]+)", "Addon Version"
    ),
    "frontends/windows-weasel/otoha.schema.yaml": extract_regex(
        "frontends/windows-weasel/otoha.schema.yaml", r'^\s*version:\s*"([^"]+)"', "schema.version"
    ),
    "frontends/macos/Info.plist (CFBundleShortVersionString)": extract_regex(
        "frontends/macos/Info.plist",
        r"<key>CFBundleShortVersionString</key>\s*<string>([^<]+)</string>",
        "CFBundleShortVersionString",
    ),
    "frontends/macos/Info.plist (CFBundleVersion)": extract_regex(
        "frontends/macos/Info.plist",
        r"<key>CFBundleVersion</key>\s*<string>([^<]+)</string>",
        "CFBundleVersion",
    ),
    "packaging/windows/otoha-setup.iss": extract_regex(
        "packaging/windows/otoha-setup.iss", r'#define\s+MyAppVersion\s+"([^"]+)"', "MyAppVersion"
    ),
    "packaging/windows/build-installer.ps1": extract_regex(
        "packaging/windows/build-installer.ps1", r'\[string\]\$Version\s*=\s*"([^"]+)"', "$Version"
    ),
    "packaging/aur/otoha/PKGBUILD": extract_regex(
        "packaging/aur/otoha/PKGBUILD", r"^pkgver=([^\s]+)", "pkgver"
    ),
    "packaging/aur/otoha/.SRCINFO": extract_regex(
        "packaging/aur/otoha/.SRCINFO", r"^\s*pkgver\s*=\s*([^\s]+)", "pkgver"
    ),
}

for json_rel, key_path in [
    ("apps/studio/package.json", ("version",)),
    ("apps/studio/src-tauri/tauri.conf.json", ("version",)),
    ("services/update-server/package.json", ("version",)),
    ("website/data/releases.json", ("app", "version")),
]:
    txt = read_text(json_rel)
    if txt:
        try:
            cur = json.loads(txt)
            for k in key_path:
                cur = cur[k]
            versions[json_rel] = str(cur)
        except Exception as exc:
            errors.append(f"{json_rel} 解析版本号失败：{exc}")

canonical = expected_arg or versions.get("crates/otoha-runtime/Cargo.toml", "")
if not re.fullmatch(r"\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?", canonical):
    errors.append(f"基准版本号非法：{canonical!r}")

print(f"==> 基准版本号：{canonical}")
for rel, ver in versions.items():
    mark = "OK" if ver == canonical else "MISMATCH"
    print(f"  [{mark:8s}] {rel}: {ver}")
    if ver != canonical:
        errors.append(f"版本号不一致：{rel} 为 {ver!r}，期望 {canonical!r}")

# 2. 检查 Windows 安装脚本模型配置与占位符残留
iss_text = read_text("packaging/windows/otoha-setup.iss")
if iss_text:
    model_url = extract_regex(
        "packaging/windows/otoha-setup.iss", r'#define\s+DefaultModelUrl\s+"([^"]+)"', "DefaultModelUrl"
    )
    model_sha = extract_regex(
        "packaging/windows/otoha-setup.iss", r'#define\s+DefaultModelSha256\s+"([^"]+)"', "DefaultModelSha256"
    )
    if model_url and not model_url.startswith("https://"):
        errors.append(f"packaging/windows/otoha-setup.iss DefaultModelUrl 必须为 https://：{model_url}")
    if not re.fullmatch(r"[0-9a-fA-F]{64}", model_sha):
        errors.append(f"packaging/windows/otoha-setup.iss DefaultModelSha256 非合法 64 位十六进制：{model_sha!r}")

# 扫描发版脚本与配置目录，排除代码分支里检测 PLACEHOLDER_ 字面量的防护逻辑本身
placeholder_re = re.compile(r"PLACEHOLDER_[A-Z0-9_]+")
for rel in [
    "packaging/windows/otoha-setup.iss",
    "packaging/aur/otoha/PKGBUILD",
    "packaging/aur/otoha/.SRCINFO",
    "packaging/repos/build-arch.sh",
    "packaging/repos/build-apt.sh",
    "packaging/repos/build-rpm.sh",
]:
    txt = read_text(rel)
    for lineno, line in enumerate(txt.splitlines(), 1):
        # 允许 Inno Setup 防护判断语句 `Pos('PLACEHOLDER_', ...)`
        if "Pos('PLACEHOLDER_'" in line:
            continue
        if placeholder_re.search(line):
            errors.append(f"发现未替换占位符：{rel}:{lineno}: {line.strip()}")

# 3. 核验编译期 OpenPGP 公钥文件格式合法
keys_rel = "packaging/aur/otoha/otoha-release-keys.json"
keys_txt = read_text(keys_rel)
if keys_txt:
    try:
        keys_obj = json.loads(keys_txt)
        if not isinstance(keys_obj, dict) or len(keys_obj) < 1:
            errors.append(f"{keys_rel} 必须包含至少一把受信任 OpenPGP 公钥")
        else:
            for fpr, armor in keys_obj.items():
                if not re.fullmatch(r"[0-9A-F]{40}", fpr):
                    errors.append(f"{keys_rel} 存在非法 40 位主指纹：{fpr}")
                if not isinstance(armor, str) or "-----BEGIN PGP PUBLIC KEY BLOCK-----" not in armor:
                    errors.append(f"{keys_rel} 指纹 {fpr} 缺少合法 PGP 公钥块")
            print(f"  [OK      ] {keys_rel}: {len(keys_obj)} 把 OpenPGP 公钥格式有效")
    except Exception as exc:
        errors.append(f"{keys_rel} JSON 解析失败：{exc}")

# 4. 确认 services/update-server/wrangler.toml 未被暂存至 Git 索引
staged = subprocess.run(
    ["git", "-C", str(root), "diff", "--cached", "--name-only"],
    capture_output=True,
    text=True,
    check=False,
)
if staged.returncode == 0:
    staged_files = {l.strip() for l in staged.stdout.splitlines() if l.strip()}
    if "services/update-server/wrangler.toml" in staged_files:
        errors.append("安全阻断：services/update-server/wrangler.toml 已加入 Git 暂存区，请立即 git reset 取消暂存！")
    else:
        print("  [OK      ] Git 暂存区未包含 services/update-server/wrangler.toml")

# 5. 检查 Windows 打包脚本 UTF-8 BOM（防止 en-US Windows 下 PowerShell 5.1 / Inno Setup 6 乱码）
for win_rel in [
    "packaging/windows/build-installer.ps1",
    "packaging/windows/build-weasel-otoha.ps1",
    "packaging/windows/otoha-setup.iss",
    "packaging/windows/uninstall.ps1",
]:
    wp = root / win_rel
    if wp.is_file():
        if wp.read_bytes()[:3] != b"\xef\xbb\xbf":
            errors.append(f"缺少 UTF-8 BOM：{win_rel}")
        else:
            print(f"  [OK      ] {win_rel}: UTF-8 BOM 完好")

# 6. 检查 website/data/releases.json 中的安装包文件名是否与版本号对齐
rel_json_txt = read_text("website/data/releases.json")
if rel_json_txt:
    rel_data = json.loads(rel_json_txt)
    win_fname = rel_data.get("app", {}).get("windows", {}).get("filename", "")
    expected_fname = f"Otoha-Setup-{canonical}-x64.exe"
    if win_fname and win_fname != expected_fname:
        errors.append(f"website/data/releases.json windows.filename 为 {win_fname!r}，期望 {expected_fname!r}")

if warnings:
    print("\n警告：")
    for w in warnings:
        print(f"  - {w}")

if errors:
    print("\n发版一致性自检未通过：", file=sys.stderr)
    for e in errors:
        print(f"  - {e}", file=sys.stderr)
    sys.exit(1)

print("\n==> 全部发版一致性检查项通过！")
PY

if [[ "$check_zero_net" -eq 1 ]]; then
  echo "==> 检查 otoha-runtime 与 otoha-studio 双重零直接网络依赖约束..."
  if (cd "$repo_root" && cargo tree -p otoha-runtime --locked | grep -iE 'reqwest|hyper|rustls|tokio-rustls|curl|ureq|surf|pgp|otoha-ctl'); then
    echo "错误：检测到 otoha-runtime 引入了网络或控制面依赖！" >&2
    exit 1
  fi
  echo "  [OK      ] otoha-runtime 零网络依赖审计通过"
  if (cd "$repo_root" && cargo tree -p otoha-studio --locked | grep -iE 'reqwest|hyper|rustls|tokio-rustls|curl|ureq|surf|pgp|otoha-ctl'); then
    echo "错误：检测到 otoha-studio 引入了直接网络或验签依赖！" >&2
    exit 1
  fi
  echo "  [OK      ] otoha-studio 零直接网络依赖审计通过（全仓仅 otoha-ctl 含网络与验签栈）"
fi
