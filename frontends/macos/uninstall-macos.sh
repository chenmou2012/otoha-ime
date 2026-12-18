#!/usr/bin/env bash
# Otoha 音羽输入法 macOS 发行包一键卸载脚本。
# 默认保留用户配置、模型包与习惯学习库；传入 --purge 时一并清理本地数据目录。
#
# 许可证：GPL-3.0-or-later
set -euo pipefail

PURGE=0
for arg in "$@"; do
  case "$arg" in
    --purge) PURGE=1 ;;
  esac
done

TARGET_IM_APP="$HOME/Library/Input Methods/Otoha.app"
LOCAL_BIN="$HOME/.local/bin"

echo "==> 停止并卸载 Otoha macOS launchd 服务..."
if [[ -x "$TARGET_IM_APP/Contents/MacOS/otohactl" ]]; then
  "$TARGET_IM_APP/Contents/MacOS/otohactl" service uninstall >/dev/null 2>&1 || true
elif [[ -x "$LOCAL_BIN/otohactl" ]]; then
  "$LOCAL_BIN/otohactl" service uninstall >/dev/null 2>&1 || true
fi

pkill -x Otoha 2>/dev/null || true
pkill -x otoha-runtime 2>/dev/null || true
sleep 0.2

echo "==> 移除应用包与命令行软链..."
rm -rf "$TARGET_IM_APP"
rm -rf "/Applications/Otoha Studio.app" "$HOME/Applications/Otoha Studio.app" 2>/dev/null || true
rm -f "$LOCAL_BIN/otoha-runtime" "$LOCAL_BIN/otohactl"

if [[ "$PURGE" -eq 1 ]]; then
  echo "==> 已指定 --purge，正在清理本地配置、缓存与学习数据..."
  rm -rf \
    "$HOME/.config/otoha" \
    "$HOME/.local/share/otoha" \
    "$HOME/.local/state/otoha" \
    "$HOME/.cache/otoha" \
    "$HOME/Library/Application Support/otoha" \
    "$HOME/Library/Caches/otoha" \
    "$HOME/Library/Logs/otoha"
fi

killall TextInputMenuAgent 2>/dev/null || true
killall TextInputSwitcher 2>/dev/null || true

echo "卸载完成。"
if [[ "$PURGE" -eq 0 ]]; then
  echo "提示：已保留 ~/.config/otoha 与 ~/.local/share/otoha 中的模型与配置；如需彻底清理请附加 --purge 参数。"
fi
