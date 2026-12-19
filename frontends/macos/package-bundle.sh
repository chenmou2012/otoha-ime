#!/usr/bin/env bash
# 打包 macOS 社区发行版双 App 便携归档（Otoha.app + Otoha Studio.app + 安装/卸载脚本）。
#
# 用法：
#   bash frontends/macos/package-bundle.sh [--version <ver>] [--no-bundle-model] [--skip-im-build] [--skip-studio-build]
#
# 许可证：GPL-3.0-or-later
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
MACOS_DIR="$ROOT/frontends/macos"
DIST_DIR="$ROOT/packaging/dist"

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "错误：frontends/macos/package-bundle.sh 仅支持在 macOS 上运行。" >&2
  exit 1
fi

export PATH="$HOME/.cargo/bin:$PATH"
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-13.0}"
# 规避 macOS 上 Rust 1.97+ 默认 strip=debuginfo 与 lto="thin" 组合导致 proc-macro 动态库加载失败的问题
export CARGO_PROFILE_RELEASE_STRIP="${CARGO_PROFILE_RELEASE_STRIP:-none}"

VERSION=""
BUNDLE_MODEL=1
SKIP_IM_BUILD=0
SKIP_STUDIO_BUILD=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --version)
      VERSION="${2:-}"
      shift 2
      ;;
    --no-bundle-model)
      BUNDLE_MODEL=0
      shift
      ;;
    --skip-im-build)
      SKIP_IM_BUILD=1
      shift
      ;;
    --skip-studio-build)
      SKIP_STUDIO_BUILD=1
      shift
      ;;
    -h|--help)
      sed -n '2,8p' "$0"
      exit 0
      ;;
    *)
      echo "未知参数：$1" >&2
      exit 1
      ;;
  esac
done

PLIST_BUDDY="/usr/libexec/PlistBuddy"
INFO_PLIST="$MACOS_DIR/Info.plist"
PLIST_VERSION=""
if [[ -x "$PLIST_BUDDY" && -f "$INFO_PLIST" ]]; then
  PLIST_VERSION="$("$PLIST_BUDDY" -c 'Print :CFBundleShortVersionString' "$INFO_PLIST" 2>/dev/null || true)"
fi

STUDIO_CONF="$ROOT/apps/studio/src-tauri/tauri.conf.json"
STUDIO_VERSION=""
if [[ -f "$STUDIO_CONF" ]]; then
  if command -v plutil >/dev/null 2>&1; then
    STUDIO_VERSION="$(plutil -extract version raw -o - "$STUDIO_CONF" 2>/dev/null || true)"
  fi
  if [[ -z "$STUDIO_VERSION" ]]; then
    STUDIO_VERSION="$(sed -n 's/.*"version"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$STUDIO_CONF" | head -n 1)"
  fi
fi

if [[ -n "$PLIST_VERSION" && -n "$STUDIO_VERSION" && "$PLIST_VERSION" != "$STUDIO_VERSION" ]]; then
  echo "警告：检测到版本号不一致！frontends/macos/Info.plist ($PLIST_VERSION) 与 apps/studio/src-tauri/tauri.conf.json ($STUDIO_VERSION) 不同，请在正式发版前确认是否需要统一。" >&2
fi

if [[ -z "$VERSION" ]]; then
  VERSION="$PLIST_VERSION"
  if [[ -z "$VERSION" ]]; then
    echo "错误：无法通过 PlistBuddy 从 $INFO_PLIST 读取 CFBundleShortVersionString，请使用 --version 显式指定。" >&2
    exit 1
  fi
fi

ARCH_RAW="$(uname -m)"
if [[ "$ARCH_RAW" == "arm64" ]]; then
  ARCH_TAG="arm64"
else
  ARCH_TAG="$ARCH_RAW"
fi

IM_APP="$MACOS_DIR/build/Otoha.app"
STUDIO_APP="$ROOT/target/release/bundle/macos/Otoha Studio.app"

if [[ "$SKIP_IM_BUILD" -eq 0 ]]; then
  echo "==> [1/4] 构建 Otoha.app（原生 InputMethodKit + 纯 Rust 运行时）..."
  if [[ "$BUNDLE_MODEL" -eq 1 ]]; then
    bash "$MACOS_DIR/build.sh"
  else
    bash "$MACOS_DIR/build.sh" --no-bundle-model
  fi
fi

if [[ ! -d "$IM_APP" ]]; then
  echo "错误：未找到已构建的 $IM_APP" >&2
  exit 1
fi

if [[ "$SKIP_STUDIO_BUILD" -eq 0 ]]; then
  echo "==> [2/4] 构建 Otoha Studio.app（零更新变量隔离构建 + ad-hoc 签名）..."
  (
    cd "$ROOT/apps/studio"
    pnpm install --frozen-lockfile
    # 上游 Linux 构建直接调用 cargo build，Cargo.lock 与 pnpm-lock.yaml 的 tauri 次版本偶尔存在偏差；
    # 通过 --ignore-version-mismatches 避免在下游强改锁文件引入 rebase 冲突
    env -u OTOHA_UPDATE_BASE_URL -u OTOHA_UPDATE_PUBKEYS_JSON -u OTOHA_UPDATE_PGP_KEYS_JSON \
      pnpm tauri build --bundles app --ignore-version-mismatches
  )
fi

if [[ ! -d "$STUDIO_APP" ]]; then
  echo "错误：未找到已构建的 $STUDIO_APP" >&2
  exit 1
fi

echo "==> 对 Otoha Studio.app 执行由内向外的本地 ad-hoc 签名..."
# 按由内向外顺序逐个签名，避免使用已弃用的 codesign --deep
sign_bundle_inside_out() {
  local bundle="$1"
  if [[ -d "$bundle/Contents/Frameworks" ]]; then
    while IFS= read -r -d '' item; do
      codesign --force --sign - "$item"
    done < <(find "$bundle/Contents/Frameworks" -depth \( -name "*.dylib" -o -name "*.so" -o -name "*.framework" -o -name "*.app" \) -print0)
  fi
  if [[ -d "$bundle/Contents/MacOS" ]]; then
    while IFS= read -r -d '' bin; do
      codesign --force --sign - "$bin"
    done < <(find "$bundle/Contents/MacOS" -type f -perm -u+x -print0)
  fi
  codesign --force --sign - "$bundle"
}
sign_bundle_inside_out "$STUDIO_APP"
codesign --verify --deep --strict "$STUDIO_APP"

echo "==> [3/4] 审计二进制零网络隔离边界..."
UPDATE_URL="${OTOHA_UPDATE_BASE_URL:-https://api.otoha.madoromi.dev}"
if ! grep -aFq "$UPDATE_URL" "$IM_APP/Contents/MacOS/otoha-runtime"; then
  echo "错误：otoha-runtime 缺少编译期注入的更新地址：$UPDATE_URL" >&2
  exit 1
fi
if grep -aFq "$UPDATE_URL" "$IM_APP/Contents/MacOS/otohactl"; then
  echo "错误：otohactl 意外包含更新服务地址：$UPDATE_URL" >&2
  exit 1
fi
STUDIO_BIN="$STUDIO_APP/Contents/MacOS/otoha-studio"
if [[ -f "$STUDIO_BIN" ]] && grep -aFq "$UPDATE_URL" "$STUDIO_BIN"; then
  echo "错误：otoha-studio 意外包含更新服务地址：$UPDATE_URL" >&2
  exit 1
fi

echo "==> [4/4] 组装双 App 发行归档与 SHA256SUMS.txt..."
BUNDLE_NAME="Otoha-${VERSION}-macos-${ARCH_TAG}"
STAGE_ROOT="$(mktemp -d "${TMPDIR:-/tmp}/otoha-mac-pkg.XXXXXX")"
trap 'rm -rf "$STAGE_ROOT"' EXIT
STAGE_DIR="$STAGE_ROOT/$BUNDLE_NAME"
mkdir -p "$STAGE_DIR" "$DIST_DIR"

cp -R "$IM_APP" "$STAGE_DIR/Otoha.app"
cp -R "$STUDIO_APP" "$STAGE_DIR/Otoha Studio.app"
cp "$MACOS_DIR/install-macos.sh" "$STAGE_DIR/install-macos.sh"
cp "$MACOS_DIR/uninstall-macos.sh" "$STAGE_DIR/uninstall-macos.sh"
cp "$ROOT/LICENSE" "$STAGE_DIR/LICENSE"
cp "$ROOT/NOTICE" "$STAGE_DIR/NOTICE"
chmod 755 "$STAGE_DIR/install-macos.sh" "$STAGE_DIR/uninstall-macos.sh"

ARCHIVE_NAME="${BUNDLE_NAME}.tar.gz"
ARCHIVE_PATH="$DIST_DIR/$ARCHIVE_NAME"
rm -f "$ARCHIVE_PATH"
tar -czf "$ARCHIVE_PATH" -C "$STAGE_ROOT" "$BUNDLE_NAME"

(
  cd "$DIST_DIR"
  shasum -a 256 "$ARCHIVE_NAME" > SHA256SUMS.txt
)

echo "打包完成：$ARCHIVE_PATH"
cat "$DIST_DIR/SHA256SUMS.txt"
