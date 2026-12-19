#!/usr/bin/env bash
# 构建 macOS 原生 InputMethodKit 输入法包（Otoha.app）与本地 otoha-runtime。
# 许可证：GPL-3.0-or-later
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
MACOS_DIR="$ROOT/frontends/macos"
BUILD_DIR="$MACOS_DIR/build"
APP_BUNDLE="$BUILD_DIR/Otoha.app"
CONTENTS="$APP_BUNDLE/Contents"
MACOS_BIN_DIR="$CONTENTS/MacOS"
RESOURCES_DIR="$CONTENTS/Resources"
FRAMEWORKS_DIR="$CONTENTS/Frameworks"

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "错误：frontends/macos/build.sh 仅支持在 macOS 上运行。" >&2
  exit 1
fi

export PATH="$HOME/.cargo/bin:$PATH"
# 对齐 Info.plist 中声明的 LSMinimumSystemVersion（macOS 13.0 Ventura），防止高版本宿主机产出无法在 macOS 13/14 启动的二进制
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-13.0}"
# 规避 macOS 上 Rust 1.97+ 默认 strip=debuginfo 与 lto="thin" 组合导致 proc-macro 动态库加载失败的问题
export CARGO_PROFILE_RELEASE_STRIP="${CARGO_PROFILE_RELEASE_STRIP:-none}"

BUNDLE_MODEL=1
for arg in "$@"; do
  case "$arg" in
    --no-bundle-model) BUNDLE_MODEL=0 ;;
  esac
done

echo "[1/5] 编译 otoha-runtime、otoha-session、otoha-ui-renderer 与控制面 otohactl（release）..."
KEYS_JSON="$ROOT/packaging/otoha-release-keys.json"
RT_UPDATE_URL="${OTOHA_UPDATE_BASE_URL:-https://api.otoha.madoromi.dev}"
RT_PGP_KEYS="${OTOHA_UPDATE_PGP_KEYS_JSON:-}"
if [[ -z "$RT_PGP_KEYS" && -f "$KEYS_JSON" ]]; then
  RT_PGP_KEYS="$(< "$KEYS_JSON")"
fi
OTOHA_UPDATE_BASE_URL="$RT_UPDATE_URL" \
OTOHA_UPDATE_PGP_KEYS_JSON="$RT_PGP_KEYS" \
OTOHA_UPDATE_PUBKEYS_JSON="${OTOHA_UPDATE_PUBKEYS_JSON:-}" \
  cargo build --release --locked --manifest-path "$ROOT/Cargo.toml" -p otoha-runtime
env -u OTOHA_UPDATE_BASE_URL -u OTOHA_UPDATE_PUBKEYS_JSON -u OTOHA_UPDATE_PGP_KEYS_JSON \
  cargo build --release --locked --manifest-path "$ROOT/Cargo.toml" -p otoha-session -p otoha-ui-renderer
env -u OTOHA_UPDATE_BASE_URL -u OTOHA_UPDATE_PUBKEYS_JSON -u OTOHA_UPDATE_PGP_KEYS_JSON \
  cargo build --release --locked --manifest-path "$ROOT/Cargo.toml" -p otoha-ctl --bin otohactl

echo "[2/5] 组装 Otoha.app 目录结构与图标资源..."
rm -rf "$APP_BUNDLE"
mkdir -p "$MACOS_BIN_DIR" "$RESOURCES_DIR" "$FRAMEWORKS_DIR"
cp "$MACOS_DIR/Info.plist" "$CONTENTS/Info.plist"
cp "$ROOT/target/release/otoha-runtime" "$MACOS_BIN_DIR/otoha-runtime"
cp "$ROOT/target/release/otohactl" "$MACOS_BIN_DIR/otohactl"
chmod 755 "$MACOS_BIN_DIR/otoha-runtime" "$MACOS_BIN_DIR/otohactl"

if [[ -d "$MACOS_DIR/Resources" ]]; then
  cp -R "$MACOS_DIR/Resources/"* "$RESOURCES_DIR/"
fi

ICON_SRC="$ROOT/apps/studio/src-tauri/icons/icon.png"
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

# v0.5.0+ 已切换为纯 Rust 原生推理后端（OMP v2.0），不再内嵌 ONNX Runtime 动态库。

echo "[3/5] 预解包默认自包含基础模型..."
if [[ "$BUNDLE_MODEL" -eq 1 ]]; then
  bash "$ROOT/tools/stage-default-model.sh" "$RESOURCES_DIR/models" --runtime-bin "$MACOS_BIN_DIR/otoha-runtime"
else
  echo "    已通过 --no-bundle-model 跳过基础模型内嵌。"
fi

echo "[4/5] 编译 Swift InputMethodKit 前端（Otoha）..."
SDK_PATH="$(xcrun --show-sdk-path)"
SWIFT_ARCH="$(uname -m)"
swiftc \
  -O \
  -swift-version 5 \
  -target "${SWIFT_ARCH}-apple-macos${MACOSX_DEPLOYMENT_TARGET}" \
  -sdk "$SDK_PATH" \
  -import-objc-header "$MACOS_DIR/Sources/OtohaBridge.h" \
  -framework Cocoa \
  -framework QuartzCore \
  -framework InputMethodKit \
  -framework Carbon \
  "$MACOS_DIR/Sources/OtohaTypes.swift" \
  "$MACOS_DIR/Sources/OtohaIPC.swift" \
  "$MACOS_DIR/Sources/CandidatePanel.swift" \
  "$MACOS_DIR/Sources/OtohaSharedEngine.swift" \
  "$MACOS_DIR/Sources/OtohaInputController.swift" \
  "$MACOS_DIR/Sources/OtohaKeyHandler.swift" \
  "$MACOS_DIR/Sources/OtohaPanelAndTelemetry.swift" \
  "$MACOS_DIR/Sources/main.swift" \
  "$ROOT/target/release/libotoha_session.a" \
  "$ROOT/target/release/libotoha_ui_renderer.a" \
  -o "$MACOS_BIN_DIR/Otoha"
chmod 755 "$MACOS_BIN_DIR/Otoha"

echo "[5/5] 对 Otoha.app 执行由内向外的本地 ad-hoc 签名..."
# 按 Apple 推荐的由内向外顺序逐个签名，避免使用已弃用的 codesign --deep
if [[ -d "$FRAMEWORKS_DIR" ]]; then
  while IFS= read -r -d '' item; do
    codesign --force --sign - "$item"
  done < <(find "$FRAMEWORKS_DIR" -depth \( -name "*.dylib" -o -name "*.so" -o -name "*.framework" -o -name "*.app" \) -print0)
fi
codesign --force --sign - "$MACOS_BIN_DIR/otoha-runtime"
codesign --force --sign - "$MACOS_BIN_DIR/otohactl"
codesign --force --sign - "$MACOS_BIN_DIR/Otoha"
codesign --force --sign - "$APP_BUNDLE"
codesign --verify --deep --strict "$APP_BUNDLE"

echo "构建完成：$APP_BUNDLE"
