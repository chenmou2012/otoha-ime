#!/usr/bin/env bash
# Otoha 音羽输入法 macOS 发行包一键安装脚本（面向直接下载归档的非 Homebrew 用户）。
# 安装 Otoha.app（输入法）与 Otoha Studio.app（控制面板），并注册 launchd 后台推理服务。
#
# 许可证：GPL-3.0-or-later
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SRC_IM_APP="$SCRIPT_DIR/Otoha.app"
SRC_STUDIO_APP="$SCRIPT_DIR/Otoha Studio.app"

TARGET_IM_DIR="$HOME/Library/Input Methods"
TARGET_IM_APP="$TARGET_IM_DIR/Otoha.app"
LOCAL_BIN="$HOME/.local/bin"

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "错误：本脚本仅适用于 macOS。" >&2
  exit 1
fi

if [[ ! -d "$SRC_IM_APP" ]]; then
  echo "错误：当前目录下未找到 Otoha.app，请在解压后的发行目录内运行本脚本。" >&2
  exit 1
fi

echo "==> [1/4] 停止旧版 Otoha 输入法与后台守护进程（如有）..."
if [[ -x "$TARGET_IM_APP/Contents/MacOS/otohactl" ]]; then
  "$TARGET_IM_APP/Contents/MacOS/otohactl" service stop >/dev/null 2>&1 || true
elif [[ -x "$LOCAL_BIN/otohactl" ]]; then
  "$LOCAL_BIN/otohactl" service stop >/dev/null 2>&1 || true
fi
pkill -x Otoha 2>/dev/null || true
pkill -x otoha-runtime 2>/dev/null || true
sleep 0.3

echo "==> [2/4] 安装 Otoha.app 至 $TARGET_IM_APP ..."
mkdir -p "$TARGET_IM_DIR" "$LOCAL_BIN"
rm -rf "$TARGET_IM_APP"
cp -R "$SRC_IM_APP" "$TARGET_IM_APP"
xattr -dr com.apple.quarantine "$TARGET_IM_APP" >/dev/null 2>&1 || true

ln -sf "$TARGET_IM_APP/Contents/MacOS/otoha-runtime" "$LOCAL_BIN/otoha-runtime"
ln -sf "$TARGET_IM_APP/Contents/MacOS/otohactl" "$LOCAL_BIN/otohactl"

if [[ -d "$SRC_STUDIO_APP" ]]; then
  if [[ -w "/Applications" ]]; then
    TARGET_STUDIO_APP="/Applications/Otoha Studio.app"
  else
    mkdir -p "$HOME/Applications"
    TARGET_STUDIO_APP="$HOME/Applications/Otoha Studio.app"
  fi
  echo "==> [3/4] 安装 Otoha Studio.app 至 $TARGET_STUDIO_APP ..."
  rm -rf "$TARGET_STUDIO_APP"
  cp -R "$SRC_STUDIO_APP" "$TARGET_STUDIO_APP"
  xattr -dr com.apple.quarantine "$TARGET_STUDIO_APP" >/dev/null 2>&1 || true
else
  echo "==> [3/4] 未检测到 Otoha Studio.app，跳过控制面板安装。"
fi

echo "==> [4/4] 注册 macOS launchd 后台推理服务并刷新系统输入法列表..."
"$TARGET_IM_APP/Contents/MacOS/otohactl" service install || true
"$TARGET_IM_APP/Contents/MacOS/otohactl" update consent --allow-check --auto-model=true --if-undecided >/dev/null 2>&1 || true

LSREG="/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister"
if [[ -x "$LSREG" ]]; then
  "$LSREG" -f "$TARGET_IM_APP" >/dev/null 2>&1 || true
fi
if command -v swift >/dev/null 2>&1; then
  swift -e 'import Carbon; import Foundation; if CommandLine.arguments.count > 1 { TISRegisterInputSource(URL(fileURLWithPath: CommandLine.arguments[1]) as CFURL) }' "$TARGET_IM_APP" >/dev/null 2>&1 || true
fi
killall TextInputMenuAgent 2>/dev/null || true
killall TextInputSwitcher 2>/dev/null || true

"$TARGET_IM_APP/Contents/MacOS/otohactl" update run >/dev/null 2>&1 &

echo
echo "安装完成！"
echo "后续启用步骤："
echo "  1. 打开「系统设置 → 键盘 → 文字输入 → 输入法 → 编辑…」"
echo "  2. 点击左下角「+」，在「简体中文」下选择「Otoha 音羽输入法」并添加"
echo "  3. 若列表中尚未刷新，请注销并重新登录当前 macOS 用户会话"
