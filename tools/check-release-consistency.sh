#!/usr/bin/env bash
# Otoha 发版一致性只读自检脚本（Linux Fcitx5 + Studio + Website + Update-Server + 6-Crate 零网络审计）。
#
# 许可证：GPL-3.0-or-later
# 用途：在打 Tag 或打包发布前，核验活跃组件版本号一致、无残留占位符、默认模型清单一致、
#       OpenPGP 公钥格式完整、wrangler.toml 未误暂存，并可选校验 6-crate 零网络依赖约束。
# 用法：
#   ./tools/check-release-consistency.sh
#   ./tools/check-release-consistency.sh --expected-version 0.5.0-rc.1
#   ./tools/check-release-consistency.sh --check-zero-net
#   ./tools/check-release-consistency.sh --expected-version 0.5.0-rc.1 --check-zero-net --strict-catalog

set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "${script_dir}/.." && pwd)"

expected_version=""
check_zero_net=0
strict_catalog=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --expected-version)
      [[ $# -ge 2 ]] || { echo "错误：--expected-version 需要指定版本号" >&2; exit 2; }
      expected_version="$2"
      shift 2
      ;;
    --check-zero-net)
      check_zero_net=1
      shift
      ;;
    --strict-catalog)
      strict_catalog=1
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

python3 - "$repo_root" "$expected_version" "$strict_catalog" <<'PY'
import json
import pathlib
import re
import subprocess
import sys

root = pathlib.Path(sys.argv[1])
expected_arg = sys.argv[2].strip()
strict_catalog = sys.argv[3] == "1"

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


# 1. 收集活跃组件软件版本号声明（Linux Fcitx5 + 8 Rust Crates + Studio + Update-Server + Website）
versions: dict[str, str] = {
    "crates/otoha-rt/Cargo.toml": extract_regex(
        "crates/otoha-rt/Cargo.toml", r'^version\s*=\s*"([^"]+)"', "package.version"
    ),
    "crates/otoha-session/Cargo.toml": extract_regex(
        "crates/otoha-session/Cargo.toml", r'^version\s*=\s*"([^"]+)"', "package.version"
    ),
    "crates/otoha-ui-renderer/Cargo.toml": extract_regex(
        "crates/otoha-ui-renderer/Cargo.toml", r'^version\s*=\s*"([^"]+)"', "package.version"
    ),
    "crates/otoha-storage/Cargo.toml": extract_regex(
        "crates/otoha-storage/Cargo.toml", r'^version\s*=\s*"([^"]+)"', "package.version"
    ),
    "crates/otoha-protocol/Cargo.toml": extract_regex(
        "crates/otoha-protocol/Cargo.toml", r'^version\s*=\s*"([^"]+)"', "package.version"
    ),
    "crates/otoha-updater/Cargo.toml": extract_regex(
        "crates/otoha-updater/Cargo.toml", r'^version\s*=\s*"([^"]+)"', "package.version"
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
    "frontends/fcitx5-ui/CMakeLists.txt": extract_regex(
        "frontends/fcitx5-ui/CMakeLists.txt", r"project\(fcitx5-otoha-ui\s+VERSION\s+([^\s\)]+)", "CMake VERSION"
    ),
    "frontends/fcitx5-ui/otohaui-addon.conf": extract_regex(
        "frontends/fcitx5-ui/otohaui-addon.conf", r"^Version=([^\s]+)", "UI Addon Version"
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
    "frontends/fcitx5-ui/CMakeLists.txt",
}

print(f"==> 基准版本号：{canonical}（纯数字核心：{canonical_numeric}）")
for rel, ver in versions.items():
    expected_ver = canonical_numeric if rel in numeric_only_keys else canonical
    mark = "OK" if ver == expected_ver else "MISMATCH"
    print(f"  [{mark:8s}] {rel}: {ver}")
    if ver != expected_ver:
        errors.append(f"版本号不一致：{rel} 为 {ver!r}，期望 {expected_ver!r}")

# 2. 检查默认自包含模型清单（packaging/default-model.json）与 install.sh 一致性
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
            print(f"  [OK      ] {dm_rel}、tools/install.sh 与 website/public/install.sh 默认模型一致")
    except Exception as exc:
        errors.append(f"{dm_rel} JSON 解析失败：{exc}")

# 2.5 检查默认 OLP 词库组合清单（packaging/default-lexicons.json）与 install.sh 一致性
dl_rel = "packaging/default-lexicons.json"
dl_txt = read_text(dl_rel)
if dl_txt:
    try:
        dl_obj = json.loads(dl_txt)
        by_id = {str(p.get("lexicon_id", "")): p for p in dl_obj.get("packs", [])}
        for lex_id, var_prefix in [
            ("otoha-culture-zh", "OTOHA_DEFAULT_LEXICON_CULTURE"),
            ("otoha-base-zh-max", "OTOHA_DEFAULT_LEXICON_BASE"),
        ]:
            pkg = by_id.get(lex_id)
            if not pkg:
                errors.append(f"{dl_rel} 缺少默认词库包 {lex_id}")
                continue
            dl_url = str(pkg.get("download_url", ""))
            dl_sha = str(pkg.get("sha256", "")).lower()
            if not dl_url.startswith("https://") or not re.fullmatch(r"[0-9a-f]{64}", dl_sha):
                errors.append(f"{dl_rel} 中 {lex_id} URL 或 SHA-256 非法")
                continue
            sh_lid = extract_regex("tools/install.sh", rf'^{var_prefix}_ID="([^"]+)"', f"{var_prefix}_ID")
            sh_lurl = extract_regex("tools/install.sh", rf'^{var_prefix}_URL="([^"]+)"', f"{var_prefix}_URL")
            sh_lsha = extract_regex("tools/install.sh", rf'^{var_prefix}_SHA256="([^"]+)"', f"{var_prefix}_SHA256").lower()
            if sh_lid != lex_id or sh_lurl != dl_url or sh_lsha != dl_sha:
                errors.append(f"tools/install.sh 默认词库 {lex_id} 配置与 {dl_rel} 不一致")
        print(f"  [OK      ] {dl_rel} 与 tools/install.sh 默认 OLP 词库组合一致")
    except Exception as exc:
        errors.append(f"{dl_rel} JSON 解析失败：{exc}")

# 扫描发版脚本与配置目录，禁止残留 PLACEHOLDER_ 占位符
placeholder_re = re.compile(r"PLACEHOLDER_[A-Z0-9_]+")
for rel in [
    "packaging/default-model.json",
    "packaging/default-lexicons.json",
    "tools/install.sh",
    "tools/stage-default-model.sh",
]:
    txt = read_text(rel)
    for lineno, line in enumerate(txt.splitlines(), 1):
        if placeholder_re.search(line):
            errors.append(f"发现未替换占位符：{rel}:{lineno}: {line.strip()}")

# 确认旧版 systemd 定时更新单元已彻底删除
for legacy_unit in [
    "packaging/systemd/otoha-update.service",
    "packaging/systemd/otoha-update.timer",
]:
    if (root / legacy_unit).exists():
        errors.append(f"检测到应已删除的旧版定时更新单元：{legacy_unit}")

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

# 4. 确认 services/update-server/wrangler.toml 未被修改且仍为占位 database_id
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

# 5. 检查 website/data/releases.json 结构有效（发版同步后可通过 --strict-catalog 强制对齐版本号）
rel_json_txt = read_text("website/data/releases.json")
if rel_json_txt:
    try:
        rel_data = json.loads(rel_json_txt)
        app_obj = rel_data.get("app", {})
        rel_ver = str(app_obj.get("version", ""))
        rel_page = str(app_obj.get("release_page_url", ""))
        if not rel_ver or not rel_page.endswith(f"/releases/tag/v{rel_ver}"):
            errors.append(f"website/data/releases.json 自身 version ({rel_ver!r}) 与 release_page_url ({rel_page!r}) 不一致")
        elif rel_ver != canonical:
            msg = f"website/data/releases.json 仍指向已发布版本 {rel_ver}（目标版本 {canonical}，待线上 catalog 发布后运行 sync-catalog.mjs 同步）"
            if strict_catalog:
                errors.append(msg)
            else:
                warnings.append(msg)
        else:
            print(f"  [OK      ] website/data/releases.json 已与 {canonical} 对齐")
    except Exception as exc:
        errors.append(f"website/data/releases.json JSON 解析失败：{exc}")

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
  echo "==> 检查 7-crate 编译期零网络依赖边界（全仓仅 otoha-updater 允许含网络栈）..."
  session_tree="$(cd "$repo_root" && cargo tree -p otoha-session --locked)"
  if [[ "$(printf '%s\n' "$session_tree" | wc -l)" -ne 1 ]]; then
    echo "错误：otoha-session 必须保持零外部 crate 依赖（仅限 std），检测到额外依赖：" >&2
    printf '%s\n' "$session_tree" >&2
    exit 1
  fi
  echo "  [OK      ] otoha-session 零外部依赖审计通过（纯 std）"

  rt_tree="$(cd "$repo_root" && cargo tree -p otoha-rt --locked)"
  if printf '%s\n' "$rt_tree" | grep -iE '\b(reqwest|hyper|rustls|native-tls|tokio|rusqlite|ort|libloading|curl|ureq|surf|isahc|otoha-updater)\b'; then
    echo "错误：检测到 otoha-rt 引入了网络、异步、SQLite、ORT 或更新器依赖！" >&2
    exit 1
  fi
  echo "  [OK      ] otoha-rt 纯推理核心零网络/零异步/零 ORT 审计通过"

  for pkg in otoha-ui-renderer otoha-storage otoha-protocol otoha-ctl otoha-studio; do
    pkg_tree="$(cd "$repo_root" && cargo tree -p "$pkg" --locked)"
    if printf '%s\n' "$pkg_tree" | grep -iE '\b(reqwest|hyper|rustls|native-tls|curl|ureq|surf|isahc|otoha-updater)\b'; then
      echo "错误：检测到 ${pkg} 引入了网络或更新器依赖！" >&2
      exit 1
    fi
    if [[ "$pkg" == "otoha-studio" ]] && printf '%s\n' "$pkg_tree" | grep -iE '\bpgp\b'; then
      echo "错误：检测到 otoha-studio 引入了直接 OpenPGP 依赖！" >&2
      exit 1
    fi
    echo "  [OK      ] ${pkg} 零网络依赖审计通过"
  done
fi
