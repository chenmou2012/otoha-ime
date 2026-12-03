#!/usr/bin/env bash
# 卸载用户目录下的 Otoha macOS 原生输入法、launchd 服务与本地套接字。
# 许可证：GPL-3.0-or-later
set -euo pipefail

if command -v otohactl >/dev/null 2>&1; then
  otohactl service uninstall >/dev/null 2>&1 || true
elif [[ -x "$HOME/.local/bin/otohactl" ]]; then
  "$HOME/.local/bin/otohactl" service uninstall >/dev/null 2>&1 || true
fi

pkill -x Otoha 2>/dev/null || true
pkill -x otoha-runtime 2>/dev/null || true
sleep 0.2

rm -rf "$HOME/Library/Input Methods/Otoha.app"
rm -f "$HOME/.local/bin/otoha-runtime" "$HOME/.local/bin/otohactl"
rm -f "$HOME/Library/Caches/otoha/worker.sock"
rm -f "/tmp/otoha/worker.sock"

echo "已移除 ~/Library/Input Methods/Otoha.app、launchd 服务与 ~/.local/bin/{otoha-runtime,otohactl}。"
echo "（您的 ~/.config/otoha 与 ~/.local/share/otoha 个人配置/模型已保留，如需彻底清除请手动删除。）"
