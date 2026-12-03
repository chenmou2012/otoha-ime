#!/usr/bin/env bash
# 卸载 macOS 上的 Otoha 音羽输入法（兼容用户级安装与 .pkg 系统级安装）、LaunchAgent 启动项与本地套接字。
# 用法：
#   bash macos/uninstall.sh                # 卸载输入法与后台服务（保留个人模型与配置）
#   bash macos/uninstall.sh --with-studio  # 同时移除 Otoha Studio.app（/Applications 与 ~/Applications）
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

remove_path_with_auth() {
  local target="$1"
  [[ -e "$target" || -L "$target" ]] || return 0
  if rm -rf "$target" 2>/dev/null; then
    return 0
  fi
  echo "移除系统路径需要管理员权限：$target"
  if ! sudo rm -rf "$target"; then
    echo "错误：无法移除 $target，已中止卸载（您的个人配置与模型已保留）。" >&2
    exit 1
  fi
}

pkill -x otoha-studio 2>/dev/null || true
pkill -x Otoha 2>/dev/null || true
pkill -x otoha-runtime 2>/dev/null || true
sleep 0.2

# 先处理可能需要管理员权限的系统级目录，若授权取消或移除失败立即中止，避免误删个人数据
remove_path_with_auth "/Library/Input Methods/Otoha.app"
remove_path_with_auth "/Library/Application Support/Otoha"
if [[ "$WITH_STUDIO" == "1" ]]; then
  remove_path_with_auth "/Applications/Otoha Studio.app"
  rm -rf "$HOME/Applications/Otoha Studio.app"
fi

UID_NUM="$(id -u)"
for plist in \
  "$HOME/Library/LaunchAgents/dev.otoha.worker.plist" \
  "$HOME/Library/LaunchAgents/dev.otoha.studio.plist"; do
  if [[ -f "$plist" ]]; then
    launchctl bootout "gui/$UID_NUM" "$plist" 2>/dev/null || launchctl unload "$plist" 2>/dev/null || true
    rm -f "$plist"
  fi
done

rm -rf "$HOME/Library/Input Methods/Otoha.app"
rm -f "$HOME/.local/bin/otoha-runtime"
rm -f "$HOME/Library/Caches/otoha/worker.sock"
rm -f "/tmp/otoha/worker.sock"

if [[ "$PURGE_DATA" == "1" ]]; then
  rm -rf "$HOME/.config/otoha" "$HOME/.local/share/otoha" "$HOME/.cache/otoha" "$HOME/Library/Caches/otoha"
  echo "已卸载 Otoha 音羽输入法并彻底清除本地配置、模型与统计数据。"
else
  echo "已移除 Otoha.app、LaunchAgent 启动项与 ~/.local/bin/otoha-runtime。"
  echo "（您的 ~/.config/otoha 与 ~/.local/share/otoha 个人配置/模型已保留；如需彻底清除可追加 --purge。）"
fi

killall TextInputMenuAgent TextInputSwitcher 2>/dev/null || true
