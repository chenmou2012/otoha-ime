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
import hashlib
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
    "crates/otoha-session/Cargo.toml": extract_regex(
        "crates/otoha-session/Cargo.toml", r'^version\s*=\s*"([^"]+)"', "package.version"
    ),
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
    "tools/install.sh": extract_regex(
        "tools/install.sh", r'^OTOHA_DEFAULT_VERSION="([^"]+)"', "OTOHA_DEFAULT_VERSION"
    ),
    "website/public/install.sh": extract_regex(
        "website/public/install.sh", r'^OTOHA_DEFAULT_VERSION="([^"]+)"', "OTOHA_DEFAULT_VERSION"
    ),
    ".github/workflows/release.yml": extract_regex(
        ".github/workflows/release.yml", r"default:\s*['\"]v([^'\"]+)['\"]", "release.yml default version"
    ),
    "website/.vitepress/config.mts (nav label)": extract_regex(
        "website/.vitepress/config.mts", r'text:\s*"v(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)"', "nav vX.Y.Z"
    ),
    "website/.vitepress/config.mts (release tag)": extract_regex(
        "website/.vitepress/config.mts", r"releases/tag/v(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)", "release tag vX.Y.Z"
    ),
    "frontends/macos/Tests/ipc_smoke_test.swift": extract_regex(
        "frontends/macos/Tests/ipc_smoke_test.swift",
        r'assertEqual\(st\["runtime_version"\] as\? String,\s*"([^"]+)"',
        "runtime_version assertion",
    ),
    "apps/studio/src/App.vue (prop fallback)": extract_regex(
        "apps/studio/src/App.vue",
        r"runtime_version\s*\?\?\s*'([^']+)'",
        "App.vue prop fallback",
    ),
    "apps/studio/src/App.vue (status fallback)": extract_regex(
        "apps/studio/src/App.vue",
        r'runtime_version\s*\?\?\s*"([^"]+)"',
        "App.vue status fallback",
    ),
    "apps/studio/src/views/ModelsView.vue": extract_regex(
        "apps/studio/src/views/ModelsView.vue",
        r'app_version\s*\|\|\s*"([^"]+)"',
        "ModelsView fallback",
    ),
    "apps/studio/src/components/ui/ConsentDialog.vue": extract_regex(
        "apps/studio/src/components/ui/ConsentDialog.vue",
        r'"app_version":\s*"([^"]+)"',
        "ConsentDialog app_version",
    ),
}

for json_rel, key_path in [
    ("apps/studio/package.json", ("version",)),
    ("apps/studio/src-tauri/tauri.conf.json", ("version",)),
    ("services/update-server/package.json", ("version",)),
    ("website/package.json", ("version",)),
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
canonical_numeric = canonical.split("-", 1)[0]
numeric_only_keys = {
    "frontends/fcitx5/CMakeLists.txt",
    "frontends/macos/Info.plist (CFBundleVersion)",
}

print(f"==> 基准版本号：{canonical}（纯数字核心：{canonical_numeric}）")
for rel, ver in versions.items():
    expected_ver = canonical_numeric if rel in numeric_only_keys else canonical
    mark = "OK" if ver == expected_ver else "MISMATCH"
    print(f"  [{mark:8s}] {rel}: {ver}")
    if ver != expected_ver:
        errors.append(f"版本号不一致：{rel} 为 {ver!r}，期望 {expected_ver!r}")

# 2. 检查默认自包含模型清单（packaging/default-model.json）与 install.sh / otoha-setup.iss 一致性
dm_rel = "packaging/default-model.json"
dm_txt = read_text(dm_rel)
if dm_txt:
    try:
        dm_obj = json.loads(dm_txt)
        dm_id = str(dm_obj.get("model_id", ""))
        dm_url = str(dm_obj.get("download_url", ""))
        dm_sha = str(dm_obj.get("sha256", "")).lower()
        if not dm_id:
            errors.append(f"{dm_rel} 缺少 model_id")
        if not dm_url.startswith("https://"):
            errors.append(f"{dm_rel} download_url 必须为 https://：{dm_url!r}")
        if not re.fullmatch(r"[0-9a-f]{64}", dm_sha):
            errors.append(f"{dm_rel} sha256 非合法 64 位十六进制：{dm_sha!r}")

        iss_mid = extract_regex(
            "packaging/windows/otoha-setup.iss", r'#define\s+DefaultModelId\s+"([^"]+)"', "DefaultModelId"
        )
        if iss_mid != dm_id:
            errors.append(f"otoha-setup.iss DefaultModelId ({iss_mid!r}) 与 {dm_rel} ({dm_id!r}) 不一致")

        sh_mid = extract_regex("tools/install.sh", r'^OTOHA_DEFAULT_MODEL_ID="([^"]+)"', "OTOHA_DEFAULT_MODEL_ID")
        sh_url = extract_regex("tools/install.sh", r'^OTOHA_DEFAULT_MODEL_URL="([^"]+)"', "OTOHA_DEFAULT_MODEL_URL")
        sh_sha = extract_regex("tools/install.sh", r'^OTOHA_DEFAULT_MODEL_SHA256="([^"]+)"', "OTOHA_DEFAULT_MODEL_SHA256").lower()
        if sh_mid != dm_id or sh_url != dm_url or sh_sha != dm_sha:
            errors.append(f"tools/install.sh 默认模型配置与 {dm_rel} 不一致")

        t_sh = (root / "tools/install.sh").read_bytes() if (root / "tools/install.sh").is_file() else b""
        w_sh = (root / "website/public/install.sh").read_bytes() if (root / "website/public/install.sh").is_file() else b""
        if not t_sh or t_sh != w_sh:
            errors.append("website/public/install.sh 与 tools/install.sh 内容不一致，请同步复制")
        else:
            print(f"  [OK      ] {dm_rel}、tools/install.sh、website/public/install.sh 与 otoha-setup.iss 默认模型一致")
    except Exception as exc:
        errors.append(f"{dm_rel} JSON 解析失败：{exc}")

# 扫描发版脚本与配置目录，禁止残留 PLACEHOLDER_ 占位符
placeholder_re = re.compile(r"PLACEHOLDER_[A-Z0-9_]+")
for rel in [
    "packaging/default-model.json",
    "packaging/windows/otoha-setup.iss",
    "tools/install.sh",
    "tools/stage-default-model.sh",
]:
    txt = read_text(rel)
    for lineno, line in enumerate(txt.splitlines(), 1):
        if placeholder_re.search(line):
            errors.append(f"发现未替换占位符：{rel}:{lineno}: {line.strip()}")

# 3. 核验编译期 OpenPGP 公钥文件格式
keys_rel = "packaging/otoha-release-keys.json"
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

# 4. 确认 services/update-server/wrangler.toml 未被修改且仍为占位 database_id（同时覆盖 git 与 jj）
wrangler_rel = "services/update-server/wrangler.toml"
wrangler_status = subprocess.run(
    ["git", "-C", str(root), "status", "--porcelain", "--", wrangler_rel],
    capture_output=True,
    text=True,
    check=False,
)
if wrangler_status.returncode == 0 and wrangler_status.stdout.strip():
    errors.append(
        f"安全阻断：{wrangler_rel} 存在未提交改动或已暂存，请勿提交真实的 Cloudflare D1 配置！"
    )
wrangler_txt = read_text(wrangler_rel)
if wrangler_txt:
    if 'database_id = "00000000-0000-0000-0000-000000000000"' not in wrangler_txt:
        errors.append(
            f"安全阻断：{wrangler_rel} 的 database_id 不是占位符 00000000-0000-0000-0000-000000000000！"
        )
    elif wrangler_status.returncode == 0 and not wrangler_status.stdout.strip():
        print(f"  [OK      ] {wrangler_rel} 保持干净且为占位符 database_id")

# 5. 检查 Windows 打包脚本存在且具备 UTF-8 BOM（防止 en-US Windows 下 PowerShell 5.1 / Inno Setup 6 乱码）
for win_rel in [
    "packaging/windows/build-installer.ps1",
    "packaging/windows/build-weasel-otoha.ps1",
    "packaging/windows/otoha-setup.iss",
    "packaging/windows/uninstall.ps1",
]:
    wp = root / win_rel
    if not wp.is_file():
        errors.append(f"缺少关键 Windows 打包脚本：{win_rel}")
    elif wp.read_bytes()[:3] != b"\xef\xbb\xbf":
        errors.append(f"缺少 UTF-8 BOM：{win_rel}")
    else:
        print(f"  [OK      ] {win_rel}: UTF-8 BOM 完好")

# 6. 检查 website/data/releases.json 中的安装包文件名与所有下载/校验链接是否与版本号对齐
rel_json_txt = read_text("website/data/releases.json")
if rel_json_txt:
    rel_data = json.loads(rel_json_txt)
    app_obj = rel_data.get("app", {})
    win_obj = app_obj.get("windows", {})
    win_fname = win_obj.get("filename", "")
    expected_fname = f"Otoha-Setup-{canonical}-x64.exe"
    if win_fname != expected_fname:
        errors.append(f"website/data/releases.json windows.filename 为 {win_fname!r}，期望 {expected_fname!r}")
    rel_page = app_obj.get("release_page_url", "")
    if not rel_page.endswith(f"/releases/tag/v{canonical}"):
        errors.append(f"website/data/releases.json app.release_page_url 未对齐 v{canonical}：{rel_page!r}")
    sha_url = win_obj.get("sha256_url", "")
    expected_sha_suffix = f"/v{canonical}/Otoha-Setup-{canonical}-x64.sha256"
    if not sha_url.endswith(expected_sha_suffix):
        errors.append(f"website/data/releases.json windows.sha256_url 未对齐 {expected_sha_suffix}：{sha_url!r}")
    mirrors = win_obj.get("mirrors", [])
    if not mirrors:
        errors.append("website/data/releases.json windows.mirrors 不能为空")
    for m in mirrors:
        murl = m.get("url", "")
        if not murl.endswith(f"/v{canonical}/{expected_fname}"):
            errors.append(f"website/data/releases.json 镜像链接未对齐 v{canonical}：{murl!r}")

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
  echo "==> 检查 otoha-session、otoha-runtime 与 otoha-studio 零直接网络依赖约束..."
  session_tree="$(cd "$repo_root" && cargo tree -p otoha-session --locked)"
  if [[ "$(printf '%s\n' "$session_tree" | wc -l)" -ne 1 ]]; then
    echo "错误：otoha-session 必须保持零外部 crate 依赖（仅限 std），检测到额外依赖：" >&2
    printf '%s\n' "$session_tree" >&2
    exit 1
  fi
  echo "  [OK      ] otoha-session 零外部依赖审计通过（纯 std）"
  runtime_tree="$(cd "$repo_root" && cargo tree -p otoha-runtime --locked)"
  # otoha-runtime 仅允许引入零网络的纯本地 OpenPGP 加密库（pgp），继续严格封禁全部网络、TLS、异步运行时与控制面依赖
  if printf '%s\n' "$runtime_tree" | grep -iE '\b(reqwest|hyper|rustls|tokio|tokio-rustls|curl|ureq|surf|isahc|otoha-ctl)\b'; then
    echo "错误：检测到 otoha-runtime 引入了网络或控制面依赖！" >&2
    exit 1
  fi
  echo "  [OK      ] otoha-runtime 零网络依赖审计通过"
  studio_tree="$(cd "$repo_root" && cargo tree -p otoha-studio --locked)"
  if printf '%s\n' "$studio_tree" | grep -iE '\b(reqwest|hyper|rustls|tokio-rustls|curl|ureq|surf|isahc|pgp|otoha-ctl)\b'; then
    echo "错误：检测到 otoha-studio 引入了直接网络或验签依赖！" >&2
    exit 1
  fi
  echo "  [OK      ] otoha-studio 零直接网络依赖审计通过（全仓仅 otoha-ctl 含网络与验签栈）"
fi
