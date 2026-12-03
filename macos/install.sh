#!/usr/bin/env bash
# 构建并安装 Otoha macOS 原生输入法（~/Library/Input Methods/Otoha.app）与 CLI 运行时。
# 许可证：GPL-3.0-or-later
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
MACOS_DIR="$ROOT/macos"
BUILD_APP="$MACOS_DIR/build/Otoha.app"
TARGET_DIR="$HOME/Library/Input Methods"
TARGET_APP="$TARGET_DIR/Otoha.app"
LOCAL_BIN="$HOME/.local/bin"

if [[ "${1:-}" != "--skip-build" || ! -d "$BUILD_APP" ]]; then
  bash "$MACOS_DIR/build.sh"
fi

echo "正在停止旧版 Otoha 输入法与守护进程（如有）..."
LA_PLIST="$HOME/Library/LaunchAgents/dev.otoha.worker.plist"
UID_NUM="$(id -u)"
if [[ -f "$LA_PLIST" ]]; then
  launchctl bootout "gui/$UID_NUM" "$LA_PLIST" 2>/dev/null || true
fi
pkill -x Otoha 2>/dev/null || true
pkill -x otoha-runtime 2>/dev/null || true
sleep 0.3

echo "正在安装至 $TARGET_APP ..."
mkdir -p "$TARGET_DIR" "$LOCAL_BIN" "$HOME/Library/LaunchAgents"
rm -rf "$TARGET_APP"
cp -R "$BUILD_APP" "$TARGET_APP"
# 以 Otoha.app 内部 otoha-runtime 为唯一主源建立软链接，避免升级后出现双副本版本分裂
ln -sf "$TARGET_APP/Contents/MacOS/otoha-runtime" "$LOCAL_BIN/otoha-runtime"
xattr -dr com.apple.quarantine "$TARGET_APP" 2>/dev/null || true

# 安装并启动用户级 LaunchAgent，确保登录时自动预热 otoha-runtime 推理后台
PLIST_TPL="$ROOT/packaging/macos/dev.otoha.worker.plist"
if [[ -f "$PLIST_TPL" ]]; then
  sed "s|__RUNTIME_BIN__|$TARGET_APP/Contents/MacOS/otoha-runtime|g" "$PLIST_TPL" > "$LA_PLIST"
  chmod 644 "$LA_PLIST"
  launchctl bootstrap "gui/$UID_NUM" "$LA_PLIST" 2>/dev/null || launchctl load -w "$LA_PLIST" 2>/dev/null || true
fi

# 刷新 LaunchServices 与 TIS 输入源缓存，确保 Info.plist 变更（如 Caps Lock 中英切换能力）立即生效
LSREG="/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister"
if [[ -x "$LSREG" ]]; then
  "$LSREG" -f "$TARGET_APP" >/dev/null 2>&1 || true
fi
if command -v swift >/dev/null 2>&1; then
  swift -e "import Carbon; import Foundation; TISRegisterInputSource(URL(fileURLWithPath: \"$TARGET_APP\") as CFURL)" >/dev/null 2>&1 || true
fi
killall TextInputMenuAgent 2>/dev/null || true
killall TextInputSwitcher 2>/dev/null || true

echo
echo "安装完成！"
echo "后续启用步骤："
echo "  1. 打开「系统设置 → 键盘 → 文字输入 → 输入法 → 编辑…」"
echo "  2. 点击左下角「+」，在「简体中文」下选择「Otoha 音羽输入法」并添加"
echo "  3. 若列表中尚未刷新，请注销并重新登录当前 macOS 用户会话"
echo "  4. 安装模型包：otoha-runtime import /path/to/otoha-*.omp 或通过 Otoha Studio 导入"
echo "  5. 若需构建可跨机分发的独立 ONNX Runtime，请先运行：bash packaging/macos/fetch-ort-macos.sh"
