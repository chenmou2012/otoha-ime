#!/usr/bin/env bash
# 构建 Otoha macOS (Apple Silicon / arm64) 统一分发包（.tar.gz 与 .pkg），包含：
#   1. Otoha.app（原生 InputMethodKit 前端 + 内嵌 otoha-runtime + 微软官方独立 libonnxruntime.dylib）
#   2. Otoha Studio.app（Tauri 2 + Vue 3 控制面板）
#   3. LaunchAgent 自启模板、开源许可证及自动解除隔离/注册输入源安装脚本
#
# 可选签名环境变量（未设置时自动使用本地 ad-hoc 签名，符合开源方案 B）：
#   APPLE_APP_IDENTITY       - Developer ID Application 证书名
#   APPLE_INSTALLER_IDENTITY - Developer ID Installer 证书名
#
# 许可证：GPL-3.0-or-later
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
VERSION="${OTOHA_VERSION:-$(awk -F'"' '/^version =/{print $2; exit}' "$ROOT/runtime/Cargo.toml")}"
ARCH="${OTOHA_ARCH:-$(uname -m)}"
case "$ARCH" in
  arm64|aarch64) ARCH="arm64" ;;
  *)
    echo "错误：官方预编译安装包仅支持 Apple Silicon (arm64)，当前架构：$ARCH" >&2
    exit 1
    ;;
esac

export PATH="$HOME/.cargo/bin:$PATH"
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-14.0}"

DIST_DIR="$ROOT/packaging/macos/dist"
WORK_DIR="$ROOT/packaging/macos/work/stage-${ARCH}"
PKG_ROOT="$WORK_DIR/pkg-root"
PKG_SCRIPTS="$WORK_DIR/pkg-scripts"
TAR_ROOT="$WORK_DIR/Otoha-${VERSION}-macos-${ARCH}"

mkdir -p "$DIST_DIR"
rm -rf "$WORK_DIR"
mkdir -p "$PKG_ROOT/Library/Input Methods" "$PKG_ROOT/Applications" "$PKG_ROOT/Library/Application Support/Otoha" "$PKG_SCRIPTS" "$TAR_ROOT"

echo "[1/5] 获取微软官方独立 ONNX Runtime（${ARCH}）..."
bash "$ROOT/packaging/macos/fetch-ort-macos.sh" "$ARCH"
ORT_VER="${ORT_VERSION:-1.24.4}"
ORT_DYLIB="$ROOT/packaging/macos/work/deps/onnxruntime-osx-${ARCH}-${ORT_VER}/libonnxruntime.dylib"
ORT_LICENSE="$ROOT/packaging/macos/work/deps/onnxruntime-osx-${ARCH}-${ORT_VER}/LICENSE-ONNXRUNTIME-MIT.txt"

echo "[2/5] 构建 Otoha.app（InputMethodKit + otoha-runtime，目标 macOS ${MACOSX_DEPLOYMENT_TARGET}）..."
ORT_DYLIB_PATH="$ORT_DYLIB" ORT_LICENSE_PATH="$ORT_LICENSE" bash "$ROOT/macos/build.sh"

echo "[3/5] 构建 Otoha Studio.app（Tauri 2 + Vue 3，目标 macOS ${MACOSX_DEPLOYMENT_TARGET}）..."
(
  cd "$ROOT/studio"
  pnpm install --frozen-lockfile
  pnpm tauri build --bundles app --ignore-version-mismatches
)

STUDIO_APP="$ROOT/target/release/bundle/macos/Otoha Studio.app"
if [[ ! -d "$STUDIO_APP" ]]; then
  STUDIO_APP="$ROOT/studio/src-tauri/target/release/bundle/macos/Otoha Studio.app"
fi
if [[ ! -d "$STUDIO_APP" ]]; then
  echo "错误：未找到构建产物 Otoha Studio.app" >&2
  exit 1
fi

OTOHA_APP="$ROOT/macos/build/Otoha.app"

# 核验包内全部 Mach-O 二进制的最低系统版本不高于声明的 MACOSX_DEPLOYMENT_TARGET
check_macho_minos() {
  local bin="$1"
  local max_ver="$MACOSX_DEPLOYMENT_TARGET"
  if ! command -v vtool >/dev/null 2>&1; then
    return 0
  fi
  local minos
  minos="$(vtool -show-build "$bin" 2>/dev/null | awk '/minos /{print $2; exit}')"
  if [[ -n "$minos" ]]; then
    python3 - "$bin" "$minos" "$max_ver" <<'PY'
import sys
bin_path, minos, max_ver = sys.argv[1:4]
def parse(v):
    parts = [int(x) for x in v.split(".") if x.isdigit()]
    return tuple(parts + [0] * (3 - len(parts)))
if parse(minos) > parse(max_ver):
    sys.stderr.write(f"错误：{bin_path} 的 Mach-O minos={minos} 高于声明的最低系统版本 {max_ver}\n")
    sys.exit(1)
PY
  fi
}

check_macho_minos "$OTOHA_APP/Contents/MacOS/Otoha"
check_macho_minos "$OTOHA_APP/Contents/MacOS/otoha-runtime"
check_macho_minos "$OTOHA_APP/Contents/Frameworks/libonnxruntime.dylib"
check_macho_minos "$STUDIO_APP/Contents/MacOS/otoha-studio"

# 可选 Developer ID 应用签名；未配置时执行标准 ad-hoc 签名
sign_app() {
  local app_path="$1"
  if [[ -n "${APPLE_APP_IDENTITY:-}" ]]; then
    codesign --force --deep --options runtime --timestamp --sign "$APPLE_APP_IDENTITY" "$app_path"
  else
    codesign --force --deep --sign - "$app_path"
  fi
}

echo "[4/5] 组装 .tar.gz 便携归档与 .pkg 安装包..."
cp -R "$OTOHA_APP" "$TAR_ROOT/Otoha.app"
cp -R "$STUDIO_APP" "$TAR_ROOT/Otoha Studio.app"
cp "$ROOT/packaging/macos/dev.otoha.worker.plist" "$TAR_ROOT/dev.otoha.worker.plist"
cp "$ROOT/macos/uninstall.sh" "$TAR_ROOT/uninstall.sh"
cp "$ROOT/LICENSE" "$TAR_ROOT/LICENSE-GPL-3.0.txt"
cp "$ROOT/NOTICE" "$TAR_ROOT/NOTICE.md"
[[ -f "$ORT_LICENSE" ]] && cp "$ORT_LICENSE" "$TAR_ROOT/LICENSE-ONNXRUNTIME-MIT.txt"

sign_app "$TAR_ROOT/Otoha.app"
sign_app "$TAR_ROOT/Otoha Studio.app"

TAR_OUT="$DIST_DIR/Otoha-${VERSION}-macos-${ARCH}.tar.gz"
tar -C "$WORK_DIR" -czf "$TAR_OUT" "Otoha-${VERSION}-macos-${ARCH}"

# 组装 .pkg（将 Otoha.app 安装至 /Library/Input Methods，Otoha Studio.app 安装至 /Applications）
cp -R "$TAR_ROOT/Otoha.app" "$PKG_ROOT/Library/Input Methods/Otoha.app"
cp -R "$TAR_ROOT/Otoha Studio.app" "$PKG_ROOT/Applications/Otoha Studio.app"
cp "$ROOT/packaging/macos/dev.otoha.worker.plist" "$PKG_ROOT/Library/Application Support/Otoha/dev.otoha.worker.plist"
cp "$ROOT/macos/uninstall.sh" "$PKG_ROOT/Library/Application Support/Otoha/uninstall.sh"
chmod 755 "$PKG_ROOT/Library/Application Support/Otoha/uninstall.sh"

cat > "$PKG_SCRIPTS/preinstall" <<'PRE_EOF'
#!/usr/bin/env bash
set -euo pipefail
pkill -x otoha-studio 2>/dev/null || true
pkill -x Otoha 2>/dev/null || true
pkill -x otoha-runtime 2>/dev/null || true
sleep 0.3
exit 0
PRE_EOF
chmod 755 "$PKG_SCRIPTS/preinstall"

cat > "$PKG_SCRIPTS/postinstall" <<'POST_EOF'
#!/usr/bin/env bash
set -euo pipefail

IM_APP="/Library/Input Methods/Otoha.app"
STUDIO_APP="/Applications/Otoha Studio.app"
PLIST_SRC="/Library/Application Support/Otoha/dev.otoha.worker.plist"

# 仅以 root 身份操作受系统保护的全局目录（清除隔离属性）
xattr -dr com.apple.quarantine "$IM_APP" "$STUDIO_APP" 2>/dev/null || true

# 所有涉及用户家目录的文件创建、软链接、LaunchAgent 写入与服务加载均严格降权为当前登录用户执行，
# 避免以 root 权限穿越用户可控路径或将 ~/.local 属主写为 root。
CONSOLE_USER="$(stat -f%Su /dev/console 2>/dev/null || true)"
if [[ -n "$CONSOLE_USER" && "$CONSOLE_USER" != "root" && "$CONSOLE_USER" != "loginwindow" ]]; then
  su - "$CONSOLE_USER" -c '
    set -euo pipefail
    IM_APP="/Library/Input Methods/Otoha.app"
    PLIST_SRC="/Library/Application Support/Otoha/dev.otoha.worker.plist"
    UID_NUM="$(id -u)"

    # 移除用户目录下的旧开发版 Otoha.app，避免与系统目录 /Library/Input Methods/Otoha.app 冲突
    rm -rf "$HOME/Library/Input Methods/Otoha.app" 2>/dev/null || true

    mkdir -p "$HOME/.local/bin" "$HOME/Library/LaunchAgents"
    ln -sf "$IM_APP/Contents/MacOS/otoha-runtime" "$HOME/.local/bin/otoha-runtime"

    USER_PLIST="$HOME/Library/LaunchAgents/dev.otoha.worker.plist"
    TMP_PLIST="$(mktemp "$HOME/Library/LaunchAgents/.dev.otoha.worker.XXXXXX")"
    sed "s|__RUNTIME_BIN__|$IM_APP/Contents/MacOS/otoha-runtime|g" "$PLIST_SRC" > "$TMP_PLIST"
    chmod 644 "$TMP_PLIST"
    mv -f "$TMP_PLIST" "$USER_PLIST"

    launchctl bootout "gui/$UID_NUM" "$USER_PLIST" 2>/dev/null || true
    launchctl bootstrap "gui/$UID_NUM" "$USER_PLIST" 2>/dev/null || true
    if command -v swift >/dev/null 2>&1; then
      swift -e "import Carbon; import Foundation; TISRegisterInputSource(URL(fileURLWithPath: \"$IM_APP\") as CFURL)" >/dev/null 2>&1 || true
    fi
  ' || true
fi

LSREG="/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister"
if [[ -x "$LSREG" ]]; then
  "$LSREG" -f "$IM_APP" "$STUDIO_APP" >/dev/null 2>&1 || true
fi
killall TextInputMenuAgent TextInputSwitcher 2>/dev/null || true
exit 0
POST_EOF
chmod 755 "$PKG_SCRIPTS/postinstall"

COMPONENT_PLIST="$WORK_DIR/components.plist"
COMPONENT_PKG="$WORK_DIR/otoha-component.pkg"
PKG_OUT="$DIST_DIR/Otoha-${VERSION}-macos-${ARCH}.pkg"

# 禁用 macOS Installer 默认的 BundleIsRelocatable，防止安装器将 Otoha.app 误重定位至历史构建目录
pkgbuild --analyze --root "$PKG_ROOT" "$COMPONENT_PLIST" >/dev/null
python3 - "$COMPONENT_PLIST" <<'PY'
import plistlib, sys
p = sys.argv[1]
with open(p, "rb") as f:
    items = plistlib.load(f)
for item in items:
    if isinstance(item, dict):
        item["BundleIsRelocatable"] = False
with open(p, "wb") as f:
    plistlib.dump(items, f)
PY

pkgbuild \
  --root "$PKG_ROOT" \
  --component-plist "$COMPONENT_PLIST" \
  --scripts "$PKG_SCRIPTS" \
  --identifier "dev.otoha.installer" \
  --version "$VERSION" \
  --install-location "/" \
  "$COMPONENT_PKG"

if [[ -n "${APPLE_INSTALLER_IDENTITY:-}" ]]; then
  productbuild \
    --package "$COMPONENT_PKG" \
    --sign "$APPLE_INSTALLER_IDENTITY" \
    "$PKG_OUT"
else
  productbuild \
    --package "$COMPONENT_PKG" \
    "$PKG_OUT"
fi

echo "[5/5] 生成 SHA-256 校验清单..."
(
  cd "$DIST_DIR"
  shasum -a 256 "Otoha-${VERSION}-macos-${ARCH}.pkg" "Otoha-${VERSION}-macos-${ARCH}.tar.gz" > "SHA256SUMS-macos-${ARCH}.txt"
)

echo "打包完成："
ls -lh "$PKG_OUT" "$TAR_OUT"
