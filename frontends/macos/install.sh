#!/usr/bin/env bash
# 构建并安装 Otoha macOS 原生输入法（~/Library/Input Methods/Otoha.app）与 CLI 运行时。
# 许可证：GPL-3.0-or-later
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
MACOS_DIR="$ROOT/frontends/macos"
BUILD_APP="$MACOS_DIR/build/Otoha.app"
TARGET_DIR="$HOME/Library/Input Methods"
TARGET_APP="$TARGET_DIR/Otoha.app"
LOCAL_BIN="$HOME/.local/bin"

if [[ "${1:-}" != "--skip-build" || ! -d "$BUILD_APP" ]]; then
  bash "$MACOS_DIR/build.sh"
fi

echo "正在停止旧版 Otoha 输入法与守护进程（如有）..."
if [[ -x "$TARGET_APP/Contents/MacOS/otohactl" ]]; then
  "$TARGET_APP/Contents/MacOS/otohactl" service stop >/dev/null 2>&1 || true
elif [[ -x "$LOCAL_BIN/otohactl" ]]; then
  "$LOCAL_BIN/otohactl" service stop >/dev/null 2>&1 || true
fi
pkill -x Otoha 2>/dev/null || true
pkill -x otoha-runtime 2>/dev/null || true
sleep 0.3

echo "正在安装至 $TARGET_APP ..."
mkdir -p "$TARGET_DIR" "$LOCAL_BIN"
rm -rf "$TARGET_APP"
cp -R "$BUILD_APP" "$TARGET_APP"
# 以软链暴露到 ~/.local/bin，保证运行时始终以 Otoha.app/Contents/MacOS/ 为基准定位 Frameworks/libonnxruntime.dylib
ln -sf "$TARGET_APP/Contents/MacOS/otoha-runtime" "$LOCAL_BIN/otoha-runtime"
ln -sf "$TARGET_APP/Contents/MacOS/otohactl" "$LOCAL_BIN/otohactl"

echo "正在配置默认模型追新授权并注册 macOS launchd 后台推理服务..."
"$TARGET_APP/Contents/MacOS/otohactl" update consent --allow-check --auto-model=true --if-undecided >/dev/null 2>&1 || true
"$TARGET_APP/Contents/MacOS/otohactl" service install || true

# 刷新 LaunchServices 与 TIS 输入源缓存，确保 Info.plist 变更（如 Caps Lock 中英切换能力）立即生效
LSREG="/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister"
if [[ -x "$LSREG" ]]; then
  "$LSREG" -f "$TARGET_APP" >/dev/null 2>&1 || true
fi
if command -v swift >/dev/null 2>&1; then
  swift -e 'import Carbon; import Foundation; if CommandLine.arguments.count > 1 { TISRegisterInputSource(URL(fileURLWithPath: CommandLine.arguments[1]) as CFURL) }' "$TARGET_APP" >/dev/null 2>&1 || true
fi
killall TextInputMenuAgent 2>/dev/null || true
killall TextInputSwitcher 2>/dev/null || true

"$TARGET_APP/Contents/MacOS/otohactl" update tick >/dev/null 2>&1 &

echo
echo "安装完成！（已内置基础模型与 ONNX Runtime，并在后台自动追新最新签名模型）"
echo "后续启用步骤："
echo "  1. 打开「系统设置 → 键盘 → 文字输入 → 输入法 → 编辑…」"
echo "  2. 点击左下角「+」，在「简体中文」下选择「Otoha 音羽输入法」并添加"
echo "  3. 若列表中尚未刷新，请注销并重新登录当前 macOS 用户会话"
