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
pkill -x Otoha 2>/dev/null || true
pkill -x otoha-runtime 2>/dev/null || true
sleep 0.3

echo "正在安装至 $TARGET_APP ..."
mkdir -p "$TARGET_DIR" "$LOCAL_BIN"
rm -rf "$TARGET_APP"
cp -R "$BUILD_APP" "$TARGET_APP"
cp "$TARGET_APP/Contents/MacOS/otoha-runtime" "$LOCAL_BIN/otoha-runtime"
chmod 755 "$LOCAL_BIN/otoha-runtime"

echo
echo "安装完成！"
echo "后续启用步骤："
echo "  1. 打开「系统设置 → 键盘 → 文字输入 → 输入法 → 编辑…」"
echo "  2. 点击左下角「+」，在「简体中文」下选择「Otoha 音羽输入法」并添加"
echo "  3. 若列表中尚未刷新，请注销并重新登录当前 macOS 用户会话"
echo "  4. 安装模型包：otoha-runtime import /path/to/otoha-*.omp 或通过 Otoha Studio 导入"
echo "  5. 若本机未安装 ONNX Runtime，可执行：brew install onnxruntime"
