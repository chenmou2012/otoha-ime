#!/usr/bin/env bash
# 卸载 macOS 上的 Otoha 音羽输入法、LaunchAgent 启动项与本地套接字。
# 用法：
#   bash macos/uninstall.sh                # 卸载输入法与后台服务（保留个人模型与配置）
#   bash macos/uninstall.sh --with-studio  # 同时移除 /Applications/Otoha Studio.app
#   bash macos/uninstall.sh --purge        # 彻底清除个人配置、模型与统计数据
# 许可证：GPL-3.0-or-later
set -euo pipefail

WITH_STUDIO=0
PURGE_DATA=0
for arg in "$@"; do
  case "$arg" in
    --with-studio) WITH_STUDIO=1 ;;
    --purge) PURGE_DATA=1 ;;
  esac
done

UID_NUM="$(id -u)"
for plist in \
  "$HOME/Library/LaunchAgents/dev.otoha.worker.plist" \
  "$HOME/Library/LaunchAgents/dev.otoha.studio.plist"; do
  if [[ -f "$plist" ]]; then
    launchctl bootout "gui/$UID_NUM" "$plist" 2>/dev/null || launchctl unload "$plist" 2>/dev/null || true
    rm -f "$plist"
  fi
done

pkill -x "Otoha Studio" 2>/dev/null || true
pkill -x Otoha 2>/dev/null || true
pkill -x otoha-runtime 2>/dev/null || true
sleep 0.2

rm -rf "$HOME/Library/Input Methods/Otoha.app"
rm -f "$HOME/.local/bin/otoha-runtime"
rm -f "$HOME/Library/Caches/otoha/worker.sock"
rm -f "/tmp/otoha/worker.sock"

if [[ "$WITH_STUDIO" == "1" ]]; then
  rm -rf "/Applications/Otoha Studio.app" "$HOME/Applications/Otoha Studio.app" 2>/dev/null || true
fi

if [[ "$PURGE_DATA" == "1" ]]; then
  rm -rf "$HOME/.config/otoha" "$HOME/.local/share/otoha" "$HOME/.cache/otoha" "$HOME/Library/Caches/otoha"
  echo "已卸载 Otoha 音羽输入法并彻底清除本地配置、模型与统计数据。"
else
  echo "已移除 ~/Library/Input Methods/Otoha.app、LaunchAgent 启动项与 ~/.local/bin/otoha-runtime。"
  echo "（您的 ~/.config/otoha 与 ~/.local/share/otoha 个人配置/模型已保留；如需彻底清除可追加 --purge。）"
fi

killall TextInputMenuAgent TextInputSwitcher 2>/dev/null || true
