#!/usr/bin/env bash
# 构建 macOS 原生 InputMethodKit 输入法包（Otoha.app）与本地 otoha-runtime。
# 许可证：GPL-3.0-or-later
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
MACOS_DIR="$ROOT/macos"
BUILD_DIR="$MACOS_DIR/build"
APP_BUNDLE="$BUILD_DIR/Otoha.app"
CONTENTS="$APP_BUNDLE/Contents"
MACOS_BIN_DIR="$CONTENTS/MacOS"
RESOURCES_DIR="$CONTENTS/Resources"
FRAMEWORKS_DIR="$CONTENTS/Frameworks"

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "错误：macos/build.sh 仅支持在 macOS 上运行。" >&2
  exit 1
fi

export PATH="$HOME/.cargo/bin:$PATH"
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-14.0}"

echo "[1/4] 编译 otoha-runtime（release，目标 macOS ${MACOSX_DEPLOYMENT_TARGET}）..."
cargo build --release --locked --manifest-path "$ROOT/Cargo.toml" -p otoha-runtime

echo "[2/4] 组装 Otoha.app 目录结构与图标资源..."
rm -rf "$APP_BUNDLE"
mkdir -p "$MACOS_BIN_DIR" "$RESOURCES_DIR" "$FRAMEWORKS_DIR"
cp "$MACOS_DIR/Info.plist" "$CONTENTS/Info.plist"
cp "$ROOT/target/release/otoha-runtime" "$MACOS_BIN_DIR/otoha-runtime"
chmod 755 "$MACOS_BIN_DIR/otoha-runtime"

# 拷贝多语言 InfoPlist.strings，确保系统菜单栏与输入法设置显示「Otoha 音羽输入法」而非原始模式 ID
if [[ -d "$MACOS_DIR/Resources" ]]; then
  cp -R "$MACOS_DIR/Resources/"* "$RESOURCES_DIR/"
fi

ICON_SRC="$ROOT/studio/src-tauri/icons/icon.png"
if [[ -f "$ICON_SRC" ]] && command -v sips >/dev/null 2>&1; then
  # 生成 16x16pt 标准 Retina 菜单栏多分辨率 TIFF（16px@1x + 32px@2x），
  # 避免 72 DPI 的 32x32 PNG 被 TextInputMenuAgent 当作 32pt 绘制导致向下错位。
  MENU_1X="$BUILD_DIR/MenuIcon_1x.png"
  MENU_2X="$BUILD_DIR/MenuIcon_2x.png"
  sips -z 16 16 "$ICON_SRC" --out "$MENU_1X" >/dev/null
  sips -z 32 32 "$ICON_SRC" --out "$MENU_2X" >/dev/null
  if command -v tiffutil >/dev/null 2>&1; then
    tiffutil -cathidpicheck "$MENU_1X" "$MENU_2X" -out "$RESOURCES_DIR/MenuIcon.tiff" >/dev/null
  else
    sips -s format tiff "$MENU_1X" --out "$RESOURCES_DIR/MenuIcon.tiff" >/dev/null
  fi
  rm -f "$MENU_1X" "$MENU_2X"
  # 生成标准 macOS .icns 图标
  if command -v iconutil >/dev/null 2>&1; then
    ICONSET_DIR="$BUILD_DIR/Otoha.iconset"
    rm -rf "$ICONSET_DIR"
    mkdir -p "$ICONSET_DIR"
    for sz in 16 32 128 256 512; do
      sips -z "$sz" "$sz" "$ICON_SRC" --out "$ICONSET_DIR/icon_${sz}x${sz}.png" >/dev/null
      sz2=$((sz * 2))
      sips -z "$sz2" "$sz2" "$ICON_SRC" --out "$ICONSET_DIR/icon_${sz}x${sz}@2x.png" >/dev/null
    done
    iconutil -c icns "$ICONSET_DIR" -o "$RESOURCES_DIR/Otoha.icns"
    rm -rf "$ICONSET_DIR"
  fi
fi

# 优先内嵌微软官方独立 libonnxruntime.dylib（零 Homebrew 外部依赖，支持跨机分发）；
# 仅本地开发调试且显式允许时才回退至 Homebrew 动态库并提示不可直接分发。
ARCH_RAW="$(uname -m)"
case "$ARCH_RAW" in
  arm64|aarch64) ORT_ARCH="arm64" ;;
  *) ORT_ARCH="x86_64" ;;
esac
ORT_VER="${ORT_VERSION:-1.24.4}"
CACHED_OFFICIAL_ORT="$ROOT/packaging/macos/work/deps/onnxruntime-osx-${ORT_ARCH}-${ORT_VER}/libonnxruntime.dylib"
CACHED_OFFICIAL_LIC="$ROOT/packaging/macos/work/deps/onnxruntime-osx-${ORT_ARCH}-${ORT_VER}/LICENSE-ONNXRUNTIME-MIT.txt"

if [[ "${1:-}" == "--fetch-ort" && ! -f "$CACHED_OFFICIAL_ORT" ]]; then
  bash "$ROOT/packaging/macos/fetch-ort-macos.sh" "$ORT_ARCH"
fi

ORT_SRC="${ORT_DYLIB_PATH:-}"
ORT_LIC="${ORT_LICENSE_PATH:-}"
if [[ -z "$ORT_SRC" && -f "$CACHED_OFFICIAL_ORT" ]]; then
  ORT_SRC="$CACHED_OFFICIAL_ORT"
  [[ -z "$ORT_LIC" && -f "$CACHED_OFFICIAL_LIC" ]] && ORT_LIC="$CACHED_OFFICIAL_LIC"
fi
if [[ -z "$ORT_SRC" ]]; then
  for cand in \
    /opt/homebrew/lib/libonnxruntime.dylib \
    /usr/local/lib/libonnxruntime.dylib; do
    if [[ -f "$cand" ]]; then
      ORT_SRC="$cand"
      break
    fi
  done
fi
if [[ -n "$ORT_SRC" && -f "$ORT_SRC" ]]; then
  echo "    内嵌 ONNX Runtime 动态库：$ORT_SRC"
  cp -L "$ORT_SRC" "$FRAMEWORKS_DIR/libonnxruntime.dylib"
  chmod 755 "$FRAMEWORKS_DIR/libonnxruntime.dylib"
  if command -v otool >/dev/null 2>&1; then
    HB_DEPS="$(otool -L "$FRAMEWORKS_DIR/libonnxruntime.dylib" | tail -n +2 | grep -E '/opt/homebrew/|/usr/local/' || true)"
    if [[ -n "$HB_DEPS" ]]; then
      echo "    警告：当前内嵌的 libonnxruntime.dylib 依赖宿主机 Homebrew 动态库，仅限本机开发运行！" >&2
      echo "    如需制作可跨机分发的安装包，请先执行：bash packaging/macos/fetch-ort-macos.sh" >&2
    fi
  fi
fi

mkdir -p "$RESOURCES_DIR/licenses"
[[ -f "$ROOT/LICENSE" ]] && cp "$ROOT/LICENSE" "$RESOURCES_DIR/licenses/LICENSE-GPL-3.0.txt"
[[ -f "$ROOT/NOTICE" ]] && cp "$ROOT/NOTICE" "$RESOURCES_DIR/licenses/NOTICE.md"
[[ -n "$ORT_LIC" && -f "$ORT_LIC" ]] && cp "$ORT_LIC" "$RESOURCES_DIR/licenses/LICENSE-ONNXRUNTIME-MIT.txt"

echo "[3/4] 编译 Swift InputMethodKit 前端（Otoha，目标 macOS ${MACOSX_DEPLOYMENT_TARGET}）..."
SDK_PATH="$(xcrun --show-sdk-path)"
SWIFT_ARCH="$(uname -m)"
swiftc \
  -O \
  -swift-version 5 \
  -target "${SWIFT_ARCH}-apple-macos${MACOSX_DEPLOYMENT_TARGET}" \
  -sdk "$SDK_PATH" \
  -framework Cocoa \
  -framework InputMethodKit \
  -framework Carbon \
  "$MACOS_DIR/Sources/OtohaTypes.swift" \
  "$MACOS_DIR/Sources/OtohaIPC.swift" \
  "$MACOS_DIR/Sources/CandidatePanel.swift" \
  "$MACOS_DIR/Sources/OtohaInputController.swift" \
  "$MACOS_DIR/Sources/main.swift" \
  -o "$MACOS_BIN_DIR/Otoha"
chmod 755 "$MACOS_BIN_DIR/Otoha"

echo "[4/4] 对 Otoha.app 执行本地 ad-hoc 签名..."
codesign --force --deep --sign - "$APP_BUNDLE"

echo "构建完成：$APP_BUNDLE"
